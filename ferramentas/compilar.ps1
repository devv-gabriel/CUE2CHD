# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
# Gera o executavel unico do Windows em dist\, pronto para distribuir:
# GUI + CLI no mesmo .exe (sem argumentos abre a GUI Win32; com comandos,
# e a CLI completa). Sem DLL do projeto, sem runtime para instalar.
#
# O nome do arquivo sai do alvo real do Rust (rustc -vV / variavel
# CARGO_BUILD_TARGET), nao de PROCESSOR_ARCHITECTURE: um PowerShell
# 32 bits ou emulado mentiria a arquitetura (x86 chamado de x86_64).
# Compilacao cruzada: rodando em Windows x86-64, se o alvo
# aarch64-pc-windows-msvc estiver instalado (rustup target add
# aarch64-pc-windows-msvc), gera tambem o .exe ARM64 em dist\; sem o
# alvo, avisa como instalar e gera so o nativo, sem quebrar. O
# cruzado ainda precisa do linker ARM64 do Visual Studio (componente
# "MSVC v143 - VS 2022 C++ ARM64 build tools"); se ele faltar, o
# script avisa que o ARM64 nao saiu e mantem o sucesso do nativo.
# Defina CUE2CHD_SEM_CRUZADO=1 para pular a tentativa cruzada.
# Falha no build nativo aborta com mensagem clara e codigo != 0.
# Este arquivo e ASCII de proposito: o Windows PowerShell 5.1 le .ps1
# sem BOM como ANSI e acento viraria lixo na tela.
$ErrorActionPreference = "Stop"

if (-not $PSScriptRoot) {
    throw "Nao consegui descobrir a pasta do script: rode com powershell -File .\ferramentas\compilar.ps1"
}
$raiz = Split-Path -Parent $PSScriptRoot

foreach ($ferramenta in @("cargo", "rustc")) {
    if (-not (Get-Command $ferramenta -ErrorAction SilentlyContinue)) {
        throw "$ferramenta nao encontrado no PATH: instale o Rust estavel (https://rustup.rs), feche e reabra o PowerShell e tente de novo"
    }
}

Push-Location $raiz
try {
    $hostRust = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
    $alvo = if ($env:CARGO_BUILD_TARGET) { $env:CARGO_BUILD_TARGET } else { $hostRust }
    if ($alvo -notmatch 'windows') {
        throw "Alvo do Rust nao e Windows ($alvo): no Linux/macOS/outros use ferramentas/compilar.sh"
    }
    $arqBruta = ($alvo -split '-')[0]
    $arq = switch ($arqBruta) {
        "aarch64" { "arm64" }
        "i686"    { "x86" }
        "i586"    { "x86" }
        default   { $arqBruta }
    }

    if ($env:CARGO_BUILD_TARGET) {
        cargo build --release --target $alvo
        $binario = "target\$alvo\release\cue2chd.exe"
    } else {
        cargo build --release
        $binario = "target\release\cue2chd.exe"
    }
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release falhou com codigo $LASTEXITCODE (veja as mensagens acima)"
    }
    if (-not (Test-Path $binario)) {
        throw "Compilacao terminou sem gerar $binario"
    }

    $achado = Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $achado) {
        throw "Nao consegui ler a versao do Cargo.toml (linha version = `"...`" nao encontrada)"
    }
    $versao = $achado.Matches[0].Groups[1].Value
    if ($versao -notmatch '^[A-Za-z0-9.+-]+$') {
        throw "Versao lida do Cargo.toml nao serve para nome de arquivo: '$versao'"
    }

    New-Item -ItemType Directory -Force dist | Out-Null
    function Copiar-ParaDist($origem, $nomeDestino) {
        # Copia via temporario: dist\ nunca fica com .exe parcial.
        $temporario = "dist\.cue2chd-tmp-$PID.exe"
        try {
            Copy-Item $origem $temporario -Force
            Move-Item $temporario "dist\$nomeDestino" -Force
        } finally {
            if (Test-Path $temporario) { Remove-Item $temporario -Force -ErrorAction SilentlyContinue }
        }
    }
    $nome = "cue2chd-$versao-windows-$arq.exe"
    Copiar-ParaDist $binario $nome

    # --- Compilacao cruzada para a outra arquitetura Windows ---
    $nomeCruzado = $null
    if ($env:CARGO_BUILD_TARGET) {
        Write-Host "CARGO_BUILD_TARGET definido ($alvo): gerando so esse alvo, sem cruzado extra."
    } elseif ($env:CUE2CHD_SEM_CRUZADO) {
        Write-Host "CUE2CHD_SEM_CRUZADO definido: pulando a compilacao cruzada."
    } else {
        $alvoCruzado = if ($arq -eq "arm64") { "x86_64-pc-windows-msvc" } else { "aarch64-pc-windows-msvc" }
        $arqCruzada = if ($arq -eq "arm64") { "x86_64" } else { "arm64" }
        $instalados = @()
        if (Get-Command rustup -ErrorAction SilentlyContinue) {
            $instalados = @(rustup target list --installed 2>$null)
        }
        # Detecta o linker da arquitetura cruzada antes de compilar:
        # sem ele o cargo falha com mensagem confusa do linker.
        function Testar-LinkerCruzado($arqAlvo) {
            if (Get-Command link.exe -ErrorAction SilentlyContinue) { return $true }
            $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
            if (Test-Path $vswhere) {
                $instalacoes = & $vswhere -all -products * -property installationPath 2>$null
                foreach ($inst in @($instalacoes)) {
                    $pastaArq = if ($arqAlvo -eq "x86_64") { "x64" } else { $arqAlvo }
                    $padrao = Join-Path $inst "VC\Tools\MSVC\*\bin\Host*\$pastaArq\link.exe"
                    if (Get-ChildItem $padrao -ErrorAction SilentlyContinue) { return $true }
                }
            }
            return $false
        }
        if ($instalados -contains $alvoCruzado -and -not (Testar-LinkerCruzado $arqCruzada)) {
            Write-Warning "Alvo $alvoCruzado instalado, mas o linker $arqCruzada do Visual Studio nao foi encontrado: o .exe $arqCruzada NAO foi gerado. Instale pelo Visual Studio Installer o componente 'MSVC v143 - VS 2022 C++ ARM64 build tools' (e o Windows SDK) e rode este script de novo. O .exe nativo abaixo esta pronto e nao foi afetado."
        } elseif ($instalados -contains $alvoCruzado) {
            Write-Host ""
            Write-Host "Alvo cruzado $alvoCruzado instalado e linker $arqCruzada encontrado: compilando tambem o .exe $arqCruzada..."
            cargo build --release --target $alvoCruzado
            $binarioCruzado = "target\$alvoCruzado\release\cue2chd.exe"
            if ($LASTEXITCODE -eq 0 -and (Test-Path $binarioCruzado)) {
                $nomeCruzado = "cue2chd-$versao-windows-$arqCruzada.exe"
                Copiar-ParaDist $binarioCruzado $nomeCruzado
            } else {
                Write-Warning "A compilacao cruzada $alvoCruzado falhou (codigo $LASTEXITCODE): o .exe $arqCruzada NAO foi gerado. Alem do alvo do Rust, ela precisa do linker $arqCruzada do Visual Studio (instalador do VS, componente 'MSVC v143 - VS 2022 C++ ARM64 build tools'). O .exe nativo abaixo esta pronto."
            }
        } else {
            Write-Host ""
            Write-Host "Para gerar tambem o .exe $arqCruzada (compilacao cruzada), instale o alvo:"
            Write-Host "  rustup target add $alvoCruzado"
            Write-Host "e rode este script de novo (tambem e preciso o linker $arqCruzada do Visual Studio)."
        }
    }

    Write-Host ""
    Write-Host "Executavel unico pronto (Windows $arq .exe com icone oficial embutido - GUI nativa Win32 + CLI completa):"
    Write-Host "  dist\$nome"
    Write-Host "  GUI: .\dist\$nome          CLI: .\dist\$nome ajuda"
    Write-Host "SHA-256: $((Get-FileHash "dist\$nome" -Algorithm SHA256).Hash.ToLower())"
    if ($nomeCruzado) {
        Write-Host "Executavel cruzado pronto (Windows $arqCruzada .exe, GUI + CLI):"
        Write-Host "  dist\$nomeCruzado"
        Write-Host "SHA-256: $((Get-FileHash "dist\$nomeCruzado" -Algorithm SHA256).Hash.ToLower())"
        Write-Host "Obs.: o .exe cruzado so e confirmado executando numa maquina $arqCruzada de verdade."
    }
    Write-Host "Dependencias dinamicas: somente DLLs do proprio Windows"
    Write-Host "(kernel32/user32/gdi32/comctl32 e runtime do sistema; nada para instalar)."
} finally {
    Pop-Location
}
