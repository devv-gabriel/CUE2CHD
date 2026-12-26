# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host ""
Write-Host "Pronto (Windows - GUI nativa Win32 + CLI completa):"
Write-Host "  GUI: .\target\release\cue2chd-gui.exe"
Write-Host "  CLI: .\target\release\cue2chd.exe ajuda"
