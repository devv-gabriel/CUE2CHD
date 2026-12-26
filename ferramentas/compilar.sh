#!/bin/sh
# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
set -e
cd "$(dirname "$0")/.."
cargo build --release
echo ""
case "$(uname -s)" in
  Linux)
    echo "Pronto (Linux — GUI nativa X11 + CLI completa):"
    echo "  GUI: ./target/release/cue2chd-gui"
    echo "  CLI: ./target/release/cue2chd ajuda"
    ;;
  Darwin)
    echo "Pronto (macOS — GUI nativa Cocoa/AppKit + CLI completa):"
    echo "  GUI: ./target/release/cue2chd-gui"
    echo "  CLI: ./target/release/cue2chd ajuda"
    ;;
  *)
    echo "Pronto ($(uname -s) — versão CLI, sem GUI neste sistema):"
    echo "  CLI: ./target/release/cue2chd ajuda"
    ;;
esac
