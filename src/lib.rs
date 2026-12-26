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
// Compatibilidade com Rust estável mais antigo: as sugestões do clippy
// abaixo usam APIs recentes (is_multiple_of, as_chunks, is_none_or).
#![allow(clippy::manual_is_multiple_of)]
#![allow(clippy::chunks_exact_to_as_chunks)]
#![allow(clippy::unnecessary_map_or)]
#![allow(clippy::assertions_on_constants)]

//! CUE2CHD — conversor de imagens CUE/BIN para CHD v5 e ISO 9660.
//! Rust puro, zero dependências externas, qualquer sistema operacional.

pub mod audio;
pub mod chd;
pub mod conversao;
pub mod deflate;
pub mod disco;
pub mod flac;
pub mod gui;
pub mod hash;
pub mod icone;
pub mod iso;
pub mod lzma;
#[allow(clippy::needless_range_loop, clippy::field_reassign_with_default)]
pub mod mp3;
pub mod plataforma;

pub const NOME: &str = "CUE2CHD";
pub const VERSAO: &str = env!("CARGO_PKG_VERSION");
pub const DESENVOLVEDOR: &str = "Gabriel Santos";
pub const EMAIL: &str = "dev.os@outlook.com";
pub const LICENCA: &str = "GNU GPL v3 (GPL-3.0-only)";
