// CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
// Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
//
// Este programa é software livre: você pode redistribuí-lo e/ou modificá-lo
// sob os termos da GNU General Public License, versão 3, como publicada
// pela Free Software Foundation.
//
// Este programa é distribuído na esperança de ser útil, mas SEM NENHUMA
// GARANTIA. Veja a GNU General Public License para mais detalhes.
//
// SPDX-License-Identifier: GPL-3.0-only

//! GUI nativa do CUE2CHD, uma por sistema, sem dependência externa:
//! - Windows: Win32 (`gui_windows.rs`)
//! - Linux: X11 via FFI direto (`gui_linux.rs`; Wayland via XWayland)
//! - macOS: Cocoa/AppKit via FFI Objective-C (`gui_macos.rs`)
//! - Outros sistemas: **versão CLI** — este binário diz isso explicitamente
//!   e aponta para a CLI completa (`cue2chd`).

#[cfg(windows)]
#[path = "gui_windows.rs"]
mod janela;

#[cfg(target_os = "linux")]
#[path = "gui_linux.rs"]
mod janela;

#[cfg(target_os = "macos")]
#[path = "gui_macos.rs"]
mod janela;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn main() {
    janela::executar();
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn main() {
    use conversor_cue_bin::plataforma;
    use conversor_cue_bin::{NOME, VERSAO};
    println!("{NOME} {VERSAO} — conversor CUE/BIN para CHD e ISO");
    println!("{}", plataforma::linha_versao_sistema());
    println!();
    println!("{}", plataforma::TABELA_PLATAFORMAS);
    println!();
    println!("Neste sistema não há GUI: use a CLI completa, por exemplo:");
    println!("  cue2chd ambos jogo.cue");
    println!("  cue2chd ajuda");
}
