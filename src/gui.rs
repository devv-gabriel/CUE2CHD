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
//! - Outros sistemas: **versão CLI** — sem GUI, diz isso explicitamente.
//!
//! Executável único: GUI e CLI moram no mesmo binário `cue2chd`.
//! Sem argumentos (ou com `gui`) abre a janela; com comandos, é a CLI.

#[cfg(windows)]
#[path = "gui_windows.rs"]
mod janela;

#[cfg(target_os = "linux")]
#[path = "gui_linux.rs"]
mod janela;

#[cfg(target_os = "macos")]
#[path = "gui_macos.rs"]
mod janela;

/// Abre a GUI nativa desta versão-sistema (Windows/Linux/macOS).
/// Nos demais sistemas, explica que é a versão CLI.
pub fn executar() {
    executar_com_caminho(None);
}

/// Idem, já com um `.cue` preenchido no campo (abrir com o CUE2CHD,
/// arrastar para o ícone, `cue2chd gui jogo.cue`, `cue2chd jogo.cue`).
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub fn executar_com_caminho(caminho: Option<std::path::PathBuf>) {
    janela::executar_com_caminho(caminho);
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn executar_com_caminho(caminho: Option<std::path::PathBuf>) {
    use crate::plataforma;
    use crate::{NOME, VERSAO};
    println!("{NOME} {VERSAO} — conversor CUE/BIN para CHD e ISO");
    println!("{}", plataforma::linha_versao_sistema());
    println!();
    println!("{}", plataforma::TABELA_PLATAFORMAS);
    println!();
    if let Some(caminho) = caminho {
        println!("Arquivo recebido: {}", caminho.display());
    }
    println!("Neste sistema não há GUI: use a CLI completa, por exemplo:");
    println!("  cue2chd ambos jogo.cue");
    println!("  cue2chd ajuda");
}
