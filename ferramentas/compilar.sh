#!/bin/sh
# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
# Gera o executável único da plataforma em dist/, pronto para distribuir:
# GUI + CLI no mesmo binário (sem argumentos abre a GUI onde há GUI;
# com comandos, é a CLI). Nos outros sistemas, versão CLI.
set -e
cd "$(dirname "$0")/.."
cargo build --release
VERSAO=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
SISTEMA=$(uname -s | tr '[:upper:]' '[:lower:]')
ARQ=$(uname -m)
mkdir -p dist
case "$(uname -s)" in
  Linux)
    NOME="cue2chd-$VERSAO-linux-$ARQ.elf"
    cp target/release/cue2chd "dist/$NOME"
    chmod +x "dist/$NOME"
    # Ícones PNG oficiais ao lado, para atalho/menu do ambiente gráfico.
    mkdir -p dist/icones
    cp icones/cue2chd-*.png dist/icones/
    echo ""
    echo "Executável único pronto (Linux .elf — GUI nativa X11 + CLI completa):"
    echo "  dist/$NOME"
    echo "  Ícones PNG em dist/icones/ (janela já abre com o ícone oficial)"
    echo "  GUI: ./dist/$NOME          CLI: ./dist/$NOME ajuda"
    echo "Dependências dinâmicas (só bibliotecas do próprio sistema):"
    ldd "dist/$NOME" || true
    ;;
  Darwin)
    NOME="cue2chd-$VERSAO-macos-$ARQ"
    cp target/release/cue2chd "dist/$NOME"
    # .app com ícone oficial: o mesmo executável único dentro do pacote.
    APP="dist/CUE2CHD.app"
    mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
    cp target/release/cue2chd "$APP/Contents/MacOS/cue2chd"
    cp icones/cue2chd.icns "$APP/Contents/Resources/cue2chd.icns"
    cat > "$APP/Contents/Info.plist" <<PLIST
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
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    # Imagem de disco .dmg com o .app (hdiutil é do próprio macOS;
    # o DMG final só nasce num Mac).
    DMG="dist/CUE2CHD-$VERSAO.dmg"
    rm -f "$DMG"
    hdiutil create -volname "CUE2CHD" -srcfolder "$APP" -ov -format UDZO "$DMG"
    echo ""
    echo "Pronto (macOS .dmg — GUI nativa Cocoa/AppKit + CLI completa):"
    echo "  $DMG (contém CUE2CHD.app com ícone oficial; sem assinatura/notarização)"
    echo "  dist/$NOME (executável único solto, mesmo binário do .app)"
    echo "  GUI: open $DMG          CLI: ./dist/$NOME ajuda"
    echo "Dependências dinâmicas (só bibliotecas do próprio sistema):"
    otool -L "dist/$NOME" || true
    ;;
  *)
    NOME="cue2chd-$VERSAO-$SISTEMA-$ARQ"
    cp target/release/cue2chd "dist/$NOME"
    echo ""
    echo "Executável único pronto ($(uname -s) — versão CLI, sem GUI neste sistema):"
    echo "  dist/$NOME"
    echo "  CLI: ./dist/$NOME ajuda"
    ;;
esac
