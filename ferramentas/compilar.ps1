# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
# Gera o executavel unico do Windows em dist\, pronto para distribuir:
# GUI + CLI no mesmo .exe (sem argumentos abre a GUI Win32; com comandos,
# e a CLI completa). Sem DLL do projeto, sem runtime para instalar.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$versao = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$arq = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x86_64" }
New-Item -ItemType Directory -Force dist | Out-Null
$nome = "cue2chd-$versao-windows-$arq.exe"
Copy-Item target\release\cue2chd.exe "dist\$nome" -Force
Write-Host ""
Write-Host "Executavel unico pronto (Windows .exe com icone oficial embutido - GUI nativa Win32 + CLI completa):"
Write-Host "  dist\$nome"
Write-Host "  GUI: .\dist\$nome          CLI: .\dist\$nome ajuda"
Write-Host "Dependencias dinamicas: somente DLLs do proprio Windows"
Write-Host "(kernel32/user32/gdi32/comctl32 e runtime do sistema; nada para instalar)."
