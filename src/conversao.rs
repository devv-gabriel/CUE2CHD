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

//! Conversão compartilhada pelas três GUIs (Windows, Linux e macOS):
//! mesmo comportamento, mesmas mensagens, mesmo aviso de áudio no ISO.

use crate::chd::{self, Compressao};
use crate::disco;
use crate::iso;
use crate::plataforma::AVISO_AUDIO_ISO;
use std::path::Path;

/// Formato de saída escolhido na GUI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Formato {
    Chd,
    Iso,
    Ambos,
}

impl Formato {
    pub fn inclui_chd(self) -> bool {
        matches!(self, Formato::Chd | Formato::Ambos)
    }
    pub fn inclui_iso(self) -> bool {
        matches!(self, Formato::Iso | Formato::Ambos)
    }
}

/// Converte o `.cue` para CHD e/ou ISO ao lado dele, relatando cada linha
/// em `registrar` e o andamento (feito, total) em `progresso`.
pub fn converter(
    cue: &Path,
    formato: Formato,
    sem_compressao: bool,
    registrar: &mut dyn FnMut(String),
    progresso: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    let disco = disco::ler_cue(cue)?;
    for aviso in &disco.avisos {
        registrar(format!("aviso: {aviso}"));
    }
    for trilha in &disco.trilhas {
        registrar(format!(
            "trilha {:02}: {} · {} quadros",
            trilha.numero,
            trilha.tipo.nome_chd(),
            trilha.quadros
        ));
    }
    if formato.inclui_chd() {
        let saida = cue.with_extension("chd");
        let relatorio = chd::escrever_chd(
            &disco,
            &saida,
            if sem_compressao {
                Compressao::Nenhuma
            } else {
                Compressao::Cdzl
            },
            progresso,
        )?;
        registrar(format!(
            "CHD pronto: {} ({} bytes)",
            saida.display(),
            relatorio.bytes_saida
        ));
        registrar(format!("SHA-1 dos dados: {}", relatorio.sha1_bruto));
        let verificacao = chd::verificar(&saida, progresso)?;
        registrar(format!("verificação: {}", verificacao.observacao));
        if !verificacao.hashes_conferem {
            return Err("o CHD gravado não passou na verificação".into());
        }
    }
    if formato.inclui_iso() {
        if disco.tem_audio() {
            registrar(AVISO_AUDIO_ISO.to_string());
        }
        let saida = cue.with_extension("iso");
        let relatorio = iso::escrever_iso(&disco, &saida, progresso)?;
        for aviso in relatorio.avisos {
            registrar(format!("aviso: {aviso}"));
        }
        registrar(format!(
            "ISO pronto: {} ({} bytes, {} setores de 2048)",
            saida.display(),
            relatorio.bytes_saida,
            relatorio.setores
        ));
        registrar(format!("SHA-1: {}", relatorio.sha1));
        for linha in relatorio.estrutura {
            registrar(format!("estrutura: {linha}"));
        }
    }
    registrar("Concluído.".to_string());
    Ok(())
}
