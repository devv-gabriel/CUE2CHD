#!/bin/sh
# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
# Gera o executável único da plataforma em dist/, pronto para distribuir:
# GUI + CLI no mesmo binário (sem argumentos abre a GUI onde há GUI;
# com comandos, é a CLI). Nos outros sistemas, versão CLI.
#
# O nome do arquivo sai do alvo real do Rust (rustc -vV / variável
# CARGO_BUILD_TARGET), não do uname: sob Rosetta ou compilação cruzada
# o uname mentiria a arquitetura. No Linux, aarch64 vira arm64 no nome
# (cue2chd-<versão>-linux-arm64.elf), igual ao Windows: o arquivo se
# identifica sozinho. Rodando em Linux x86_64, se o alvo
# aarch64-unknown-linux-gnu, o linker cruzado e a libX11 arm64
# estiverem disponíveis, gera também o .elf ARM64 em dist/; faltando
# qualquer um, avisa exatamente o que instalar e mantém o sucesso do
# nativo. Defina CUE2CHD_SEM_CRUZADO=1 para pular a tentativa cruzada.
# Falha no build nativo aborta com mensagem em português e código
# diferente de zero; nada é copiado para dist/ pela metade (cópia via
# temporário + renomeação).
set -eu
CDPATH= cd -- "$(dirname -- "$0")/.."

erro() {
  echo "erro: $1" >&2
  exit 1
}

command -v cargo >/dev/null 2>&1 || erro "cargo não encontrado no PATH: instale o Rust estável (https://rustup.rs) e tente de novo"
command -v rustc >/dev/null 2>&1 || erro "rustc não encontrado no PATH: instale o Rust estável (https://rustup.rs) e tente de novo"

# .cargo/config.toml do projeto com build.target/target-dir mudaria
# onde o cargo grava sem este script saber: ele copiaria binário
# velho ou falharia sem explicar. Recusa clara em vez disso.
for config in .cargo/config.toml .cargo/config; do
  if [ -f "$config" ] && grep -Eq '^[[:space:]]*(target|target-dir)[[:space:]]*=' "$config"; then
    erro "$config define target/target-dir: este script não lê essa configuração (use CARGO_BUILD_TARGET/CARGO_TARGET_DIR no ambiente ou remova a linha)"
  fi
done

HOST=$(rustc -vV | sed -n 's/^host: //p')
[ -n "$HOST" ] || erro "não consegui descobrir o alvo do rustc (rustc -vV sem linha host:)"
ALVO=${CARGO_BUILD_TARGET:-$HOST}
ARQ_BRUTA=$(printf '%s' "$ALVO" | cut -d- -f1)
case "$ARQ_BRUTA" in
  aarch64) ARQ=arm64 ;;
  i686|i586) ARQ=x86 ;;
  *) ARQ=$ARQ_BRUTA ;;
esac
case "$ALVO" in
  *windows*) erro "alvo Windows ($ALVO): use ferramentas/compilar.ps1 no Windows" ;;
  *apple-darwin*) SISTEMA=macos ;;
  *linux*) SISTEMA=linux ;;
  *) SISTEMA=$(printf '%s' "$ALVO" | cut -d- -f3) ;;
esac
[ -n "$SISTEMA" ] && [ -n "$ARQ" ] || erro "alvo do Rust não reconhecido: $ALVO"

# Pré-conferências por sistema, antes de compilar: descobrir no fim
# que falta o hdiutil desperdiçaria a compilação inteira.
if [ "$SISTEMA" = macos ]; then
  command -v hdiutil >/dev/null 2>&1 || erro "hdiutil não encontrado: o .dmg só é gerado num Mac, com a ferramenta do próprio macOS"
  [ -f icones/cue2chd.icns ] || erro "icones/cue2chd.icns não encontrado (ícone oficial do .app)"
fi
if [ "$SISTEMA" = linux ]; then
  for icone in icones/cue2chd-16.png icones/cue2chd-256.png icones/cue2chd.png; do
    [ -f "$icone" ] || erro "$icone não encontrado (ícones PNG oficiais do Linux)"
  done
fi

# CARGO_TARGET_DIR muda onde o cargo grava: ignorar a variável fazia o
# script falhar ("terminou sem gerar") ou, pior, copiar um binário
# velho de target/ com nome da versão nova.
PASTA_TARGET=${CARGO_TARGET_DIR:-target}
if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
  cargo build --release --target "$ALVO" || erro "cargo build --release --target $ALVO falhou (veja as mensagens acima)"
  BINARIO="$PASTA_TARGET/$ALVO/release/cue2chd"
else
  cargo build --release || erro "cargo build --release falhou (veja as mensagens acima)"
  BINARIO="$PASTA_TARGET/release/cue2chd"
fi
[ -f "$BINARIO" ] || erro "compilação terminou sem gerar $BINARIO"

VERSAO=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' Cargo.toml | head -1)
case "$VERSAO" in
  ''|*[!A-Za-z0-9.+-]*) erro "não consegui ler a versão do Cargo.toml (lido: '$VERSAO')" ;;
esac

mkdir -p dist
TEMPORARIO="dist/.cue2chd-tmp-$$"
trap 'rm -f "$TEMPORARIO" "$TEMPORARIO.dmg"; rm -rf "$TEMPORARIO-pasta"' EXIT INT TERM

# Copia via temporário: dist/ nunca fica com executável parcial.
copiar_executavel() {
  # rm antes do cp: nome previsível em dist/ com link plantado era
  # seguido pelo cp, sobrescrevendo o alvo do link.
  rm -f "$TEMPORARIO"
  cp "${2:-$BINARIO}" "$TEMPORARIO"
  chmod +x "$TEMPORARIO"
  mv -f "$TEMPORARIO" "dist/$1"
}

mostrar_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "dist/$1"
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "dist/$1"
  fi
}


# Compilação cruzada Linux x86_64 -> ARM64 (e o caminho inverso):
# só tenta com alvo, linker e libX11 da outra arquitetura presentes;
# faltando algo, diz o que instalar sem quebrar o executável nativo.
GEROU_CRUZADO=""
compilar_cruzado_linux() {
  if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
    echo "CARGO_BUILD_TARGET definido ($ALVO): gerando só esse alvo, sem cruzado extra."
    return 0
  fi
  if [ -n "${CUE2CHD_SEM_CRUZADO:-}" ]; then
    echo "CUE2CHD_SEM_CRUZADO definido: pulando a compilação cruzada."
    return 0
  fi
  case "$ARQ" in
    x86_64)
      ALVO_CRUZADO=aarch64-unknown-linux-gnu
      ARQ_CRUZADA=arm64
      LINKER_CRUZADO=aarch64-linux-gnu-gcc
      PACOTE_LINKER=gcc-aarch64-linux-gnu
      PACOTE_X11="libx11-dev:arm64 (antes: sudo dpkg --add-architecture arm64 e sudo apt update)"
      ;;
    arm64)
      ALVO_CRUZADO=x86_64-unknown-linux-gnu
      ARQ_CRUZADA=x86_64
      LINKER_CRUZADO=x86_64-linux-gnu-gcc
      PACOTE_LINKER=gcc-x86-64-linux-gnu
      PACOTE_X11="libx11-dev:amd64 (antes: sudo dpkg --add-architecture amd64 e sudo apt update)"
      ;;
    *)
      echo "Arquitetura $ARQ: sem compilação cruzada automática (só x86_64 <-> arm64)."
      return 0
      ;;
  esac
  NOME_CRUZADO="cue2chd-$VERSAO-linux-$ARQ_CRUZADA.elf"
  FALTANDO=""
  if command -v rustup >/dev/null 2>&1; then
    rustup target list --installed 2>/dev/null | grep -qx "$ALVO_CRUZADO" \
      || FALTANDO="$FALTANDO
  - alvo Rust $ALVO_CRUZADO: rustup target add $ALVO_CRUZADO"
  else
    FALTANDO="$FALTANDO
  - rustup não encontrado para conferir o alvo $ALVO_CRUZADO"
  fi
  if ! command -v "$LINKER_CRUZADO" >/dev/null 2>&1; then
    FALTANDO="$FALTANDO
  - linker cruzado $LINKER_CRUZADO: sudo apt install -y $PACOTE_LINKER"
  else
    CAMINHO_X11=$("$LINKER_CRUZADO" -print-file-name=libX11.so 2>/dev/null || echo libX11.so)
    if [ "$CAMINHO_X11" = "libX11.so" ] || [ ! -e "$CAMINHO_X11" ]; then
      FALTANDO="$FALTANDO
  - libX11 da arquitetura $ARQ_CRUZADA: sudo apt install -y $PACOTE_X11"
    fi
  fi
  if [ -n "$FALTANDO" ]; then
    echo ""
    echo "Executável Linux $ARQ_CRUZADA não gerado — falta:$FALTANDO"
    echo "O executável nativo acima está pronto; instale o que falta e rode de novo para gerar os dois."
    return 0
  fi
  echo ""
  echo "Compilando também para Linux $ARQ_CRUZADA ($ALVO_CRUZADO)..."
  VAR_LINKER=$(printf 'CARGO_TARGET_%s_LINKER' "$(printf '%s' "$ALVO_CRUZADO" | tr 'a-z-' 'A-Z_')")
  if env "$VAR_LINKER=$LINKER_CRUZADO" cargo build --release --target "$ALVO_CRUZADO"; then
    BINARIO_CRUZADO="$PASTA_TARGET/$ALVO_CRUZADO/release/cue2chd"
    if [ -f "$BINARIO_CRUZADO" ]; then
      copiar_executavel "$NOME_CRUZADO" "$BINARIO_CRUZADO"
      GEROU_CRUZADO=$NOME_CRUZADO
      echo "Executável cruzado pronto (Linux $ARQ_CRUZADA .elf — GUI nativa X11 + CLI completa):"
      echo "  dist/$NOME_CRUZADO"
      mostrar_sha256 "$NOME_CRUZADO"
    else
      echo "aviso: compilação cruzada terminou sem gerar $BINARIO_CRUZADO; o nativo está pronto." >&2
    fi
  else
    echo "aviso: compilação cruzada para $ARQ_CRUZADA falhou (veja acima); o executável nativo está pronto." >&2
  fi
}

case "$SISTEMA" in
  linux)
    NOME="cue2chd-$VERSAO-linux-$ARQ.elf"
    copiar_executavel "$NOME"
    # Ícones PNG oficiais ao lado, para atalho/menu do ambiente gráfico.
    mkdir -p dist/icones
    cp icones/cue2chd-*.png icones/cue2chd.png dist/icones/
    echo ""
    echo "Executável único pronto (Linux .elf — GUI nativa X11 + CLI completa):"
    echo "  dist/$NOME"
    echo "  Ícones PNG em dist/icones/ (janela já abre com o ícone oficial)"
    echo "  GUI: ./dist/$NOME          CLI: ./dist/$NOME ajuda"
    mostrar_sha256 "$NOME"
    echo "Dependências dinâmicas (só bibliotecas do próprio sistema):"
    if [ "$ALVO" != "$HOST" ]; then
      echo "  (alvo $ALVO diferente do host $HOST: ldd pulado, ele não lê binário de outra arquitetura)"
    elif command -v ldd >/dev/null 2>&1; then
      DEPENDENCIAS=$(ldd "dist/$NOME" 2>&1) || DEPENDENCIAS="$DEPENDENCIAS
(ldd não listou: binário estático ou ldd indisponível)"
      echo "$DEPENDENCIAS"
      case "$DEPENDENCIAS" in
        *"not found"*) erro "dependência dinâmica não encontrada neste sistema (veja o ldd acima): o .elf foi gerado, mas não roda aqui sem ela" ;;
      esac
    else
      echo "  (ldd não encontrado; conferência de dependências pulada)"
    fi
    compilar_cruzado_linux
    echo ""
    echo "Resumo dos executáveis Linux gerados nesta execução:"
    echo "  dist/$NOME"
    mostrar_sha256 "$NOME"
    if [ -n "$GEROU_CRUZADO" ]; then
      echo "  dist/$GEROU_CRUZADO"
      mostrar_sha256 "$GEROU_CRUZADO"
    fi
    # Arquivo da outra arquitetura de execução anterior não entra no
    # resumo como se fosse novo: ele pode ser de código velho.
    ;;
  macos)
    NOME="cue2chd-$VERSAO-macos-$ARQ"
    copiar_executavel "$NOME"
    # .app com ícone oficial: o mesmo executável único dentro do pacote.
    # Monta em pasta temporária e só troca o .app final no fim. O
    # .app dentro da pasta já nasce com o nome final: o hdiutil copia
    # o nome da pasta de origem para dentro do .dmg.
    APP_TEMPORARIO="$TEMPORARIO-pasta/CUE2CHD.app"
    mkdir -p "$APP_TEMPORARIO/Contents/MacOS" "$APP_TEMPORARIO/Contents/Resources"
    cp "$BINARIO" "$APP_TEMPORARIO/Contents/MacOS/cue2chd"
    chmod +x "$APP_TEMPORARIO/Contents/MacOS/cue2chd"
    cp icones/cue2chd.icns "$APP_TEMPORARIO/Contents/Resources/cue2chd.icns"
    # Versão mínima do macOS conforme a arquitetura (arm64 só existe
    # do macOS 11 em diante).
    if [ "$ARQ" = arm64 ]; then MINIMO_MACOS=11.0; else MINIMO_MACOS=10.13; fi
    cat > "$APP_TEMPORARIO/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>CUE2CHD</string>
  <key>CFBundleDisplayName</key><string>CUE2CHD</string>
  <key>CFBundleIdentifier</key><string>br.dev.os.cue2chd</string>
  <key>CFBundleVersion</key><string>$VERSAO</string>
  <key>CFBundleShortVersionString</key><string>$VERSAO</string>
  <key>CFBundleExecutable</key><string>cue2chd</string>
  <key>CFBundleIconFile</key><string>cue2chd</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSMinimumSystemVersion</key><string>$MINIMO_MACOS</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Folha CUE</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>cue</string><string>CUE</string></array>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
    </dict>
  </array>
</dict>
</plist>
PLIST
    # Imagem de disco .dmg com o .app (hdiutil é do próprio macOS;
    # o DMG final só nasce num Mac). Gera em temporário: se o hdiutil
    # falhar, o DMG anterior continua intacto em dist/.
    DMG="CUE2CHD-$VERSAO-macos-$ARQ.dmg"
    hdiutil create -volname "CUE2CHD" -srcfolder "$TEMPORARIO-pasta" -ov -format UDZO "$TEMPORARIO.dmg" \
      || erro "hdiutil falhou ao criar o .dmg (o executável solto dist/$NOME foi gerado; o .dmg anterior, se havia, foi preservado)"
    mv -f "$TEMPORARIO.dmg" "dist/$DMG"
    rm -rf dist/CUE2CHD.app
    mv "$APP_TEMPORARIO" dist/CUE2CHD.app
    echo ""
    echo "Pronto (macOS .dmg — GUI nativa Cocoa/AppKit + CLI completa):"
    echo "  dist/$DMG (contém CUE2CHD.app com ícone oficial; sem assinatura/notarização)"
    echo "  dist/$NOME (executável único solto, mesmo binário do .app)"
    echo "  GUI: open dist/$DMG          CLI: ./dist/$NOME ajuda"
    mostrar_sha256 "$DMG"
    mostrar_sha256 "$NOME"
    echo "Dependências dinâmicas (só bibliotecas do próprio sistema):"
    if command -v otool >/dev/null 2>&1; then
      otool -L "dist/$NOME" || echo "  (otool não listou as dependências)"
    else
      echo "  (otool não encontrado; conferência de dependências pulada)"
    fi
    ;;
  *)
    NOME="cue2chd-$VERSAO-$SISTEMA-$ARQ"
    copiar_executavel "$NOME"
    echo ""
    echo "Executável único pronto ($SISTEMA — versão CLI, sem GUI neste sistema):"
    echo "  dist/$NOME"
    echo "  CLI: ./dist/$NOME ajuda"
    mostrar_sha256 "$NOME"
    ;;
esac
trap - EXIT INT TERM
