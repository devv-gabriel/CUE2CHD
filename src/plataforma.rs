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

//! Qual interface cada versão-sistema do CUE2CHD tem, dito explicitamente.
//!
//! Executável único `cue2chd` por plataforma, GUI + CLI no mesmo binário:
//! - Windows: GUI nativa Win32 + CLI completa.
//! - Linux: GUI nativa X11 (via XWayland em sessão Wayland) + CLI completa.
//! - macOS: GUI nativa Cocoa/AppKit + CLI completa.
//! - Qualquer outro sistema que compilar: **versão CLI** — só a linha de
//!   comando, completa, e ela avisa isso ao iniciar.

/// Nome do sistema desta compilação, para exibição.
pub const SISTEMA: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "linux") {
    "Linux"
} else if cfg!(target_os = "macos") {
    "macOS"
} else if cfg!(target_os = "freebsd") {
    "FreeBSD"
} else if cfg!(target_os = "netbsd") {
    "NetBSD"
} else if cfg!(target_os = "openbsd") {
    "OpenBSD"
} else if cfg!(target_os = "dragonfly") {
    "DragonFly BSD"
} else if cfg!(target_os = "android") {
    "Android"
} else if cfg!(target_os = "ios") {
    "iOS"
} else {
    "outro sistema"
};

/// Esta versão-sistema tem GUI nativa? (Windows, Linux e macOS têm;
/// os demais sistemas são versão CLI.)
pub const TEM_GUI: bool = cfg!(any(windows, target_os = "linux", target_os = "macos"));

/// Descrição explícita da interface desta versão-sistema.
pub const INTERFACE: &str = if cfg!(windows) {
    "executável único cue2chd (.exe com ícone oficial embutido): GUI nativa Win32 (sem argumentos) + CLI completa (com comandos)"
} else if cfg!(target_os = "linux") {
    "executável único cue2chd (.elf, ícone oficial na janela): GUI nativa X11 (sem argumentos; Wayland via XWayland) + CLI completa (com comandos)"
} else if cfg!(target_os = "macos") {
    "CUE2CHD.app dentro de imagem de disco .dmg (com ícone oficial): GUI nativa Cocoa/AppKit (sem argumentos) + CLI completa (com comandos)"
} else {
    "executável único cue2chd, versão CLI (sem GUI neste sistema): linha de comando completa"
};

/// Linha "versão-sistema" mostrada na ajuda, no Sobre e ao iniciar a CLI
/// dos sistemas sem GUI.
pub fn linha_versao_sistema() -> String {
    format!("Versão-sistema: {SISTEMA} — {INTERFACE}")
}

/// Tabela de plataformas, igual no README, na ajuda e no Sobre.
pub const TABELA_PLATAFORMAS: &str = "\
Plataformas e interfaces do CUE2CHD (executável único por plataforma):
  Windows ........ .exe com ícone oficial embutido: GUI nativa Win32
                   + CLI completa
  Linux .......... .elf com ícone oficial na janela: GUI nativa X11 (Wayland via
                   XWayland) + CLI completa
  macOS .......... .dmg com CUE2CHD.app e ícone oficial: GUI nativa
                   Cocoa/AppKit + CLI completa
  Outros sistemas  versão CLI: só a linha de comando completa,
                   que avisa isso ao iniciar. Sem GUI nesses sistemas.
  Sem argumentos abre a GUI onde há GUI; com comandos, é a CLI.";

/// Texto "Sobre" comum às três GUIs e à CLI.
pub fn texto_sobre() -> String {
    format!(
        "{} {}\nConversor de CUE/BIN para CHD v5 e ISO 9660\n\n\
         Desenvolvedor: {} <{}>\nLicença: {}\n\n\
         {}\n\n{}\n\n\
         Rust puro, sem dependências externas: só a biblioteca padrão e a\n\
         API gráfica do próprio sistema. ISO guarda só a trilha de dados;\n\
         CHD guarda o disco completo, com áudio.",
        crate::NOME,
        crate::VERSAO,
        crate::DESENVOLVEDOR,
        crate::EMAIL,
        crate::LICENCA,
        linha_versao_sistema(),
        TABELA_PLATAFORMAS,
    )
}

/// Texto explicativo sobre o ISO, visível nas três GUIs.
pub const TEXTO_ISO: &str =
    "Sobre o ISO: guarda só a trilha de dados e funciona em qualquer emulador. \
É completo quando o jogo é só dados ou tem a música dentro dos dados, mas perde trilhas de áudio \
separadas (PS1, Sega CD, Saturn, PC Engine CD). Nesses casos, o CHD guarda o disco inteiro.";

/// Aviso específico quando o .cue tem áudio e o destino inclui ISO.
pub const AVISO_AUDIO_ISO: &str =
    "ATENÇÃO: este .cue tem trilha(s) de áudio e o ISO NÃO as carrega: \
o ISO guarda só a trilha de dados. Para o disco completo, converta para CHD.";

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn interface_coerente_com_o_sistema() {
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            assert!(TEM_GUI);
            assert!(INTERFACE.contains("GUI nativa"));
        } else {
            assert!(!TEM_GUI);
            assert!(INTERFACE.contains("versão CLI"));
        }
        assert!(linha_versao_sistema().contains(SISTEMA));
        assert!(texto_sobre().contains("GPL"));
        assert!(TABELA_PLATAFORMAS.contains("Outros sistemas"));
        // A tabela promete, por plataforma: Windows .exe, Linux .elf,
        // macOS .dmg — todos GUI + CLI — e versão CLI explícita nos demais.
        for trecho in [
            ".exe",
            ".elf",
            ".dmg",
            "GUI nativa Win32",
            "GUI nativa X11",
            "Cocoa/AppKit",
            "versão CLI",
        ] {
            assert!(TABELA_PLATAFORMAS.contains(trecho), "tabela sem: {trecho}");
        }
    }
}
