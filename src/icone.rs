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

//! Ícone oficial do CUE2CHD embutido no executável único, para a janela
//! das GUIs (Linux `_NET_WM_ICON`, macOS `NSImage`; no Windows a janela
//! usa o recurso RT_GROUP_ICON embutido pelo `build.rs`). Os arquivos em
//! `icones/` são gerados da arte oficial por `ferramentas/gerar-icones.py`;
//! aqui entram já prontos, sem decodificador de imagem e sem dependência.

/// Ícone 64×64 em RGBA cru (4 bytes por pixel, linha a linha).
pub const ICONE_64_RGBA: &[u8] = include_bytes!("../icones/cue2chd-64.rgba");
/// Ícone 32×32 em RGBA cru.
pub const ICONE_32_RGBA: &[u8] = include_bytes!("../icones/cue2chd-32.rgba");
/// Ícone 256×256 em PNG (para o `NSImage` do macOS).
pub const ICONE_256_PNG: &[u8] = include_bytes!("../icones/cue2chd-256.png");

// Tamanhos conferidos em tempo de compilação: as GUIs montam o ícone a
// partir destes bytes assumindo exatamente estas dimensões (no Linux,
// `chunks_exact(4)` descartaria em silêncio um resto parcial).
const _: () = assert!(ICONE_64_RGBA.len() == 64 * 64 * 4);
const _: () = assert!(ICONE_32_RGBA.len() == 32 * 32 * 4);
const _: () = assert!(ICONE_256_PNG.len() > 8);

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn icones_embutidos_com_tamanho_certo() {
        assert_eq!(ICONE_64_RGBA.len(), 64 * 64 * 4);
        assert_eq!(ICONE_32_RGBA.len(), 32 * 32 * 4);
        assert_eq!(ICONE_256_PNG.get(..8), Some(&b"\x89PNG\r\n\x1a\n"[..]));
    }
}
