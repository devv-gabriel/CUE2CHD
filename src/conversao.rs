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
    // A saída é derivada do nome do CUE: um CUE chamado "jogo.chd"
    // (ou "jogo.iso") faria a conversão gravar por cima da própria
    // folha. Os escritores já recusam gravar sobre o BIN; aqui a
    // recusa é sobre o CUE.
    for extensao in ["chd", "iso"] {
        let saida = cue.with_extension(extensao);
        let quer = (extensao == "chd" && formato.inclui_chd())
            || (extensao == "iso" && formato.inclui_iso());
        if quer && disco::mesmo_arquivo(&saida, cue) {
            return Err(format!(
                "a saída '{}' seria o próprio arquivo CUE de entrada: renomeie a folha para .cue",
                saida.display()
            ));
        }
    }
    let mut chd_pronto = false;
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
            return Err(format!(
                "o CHD gravado em '{}' não passou na verificação: {}",
                saida.display(),
                verificacao.observacao
            ));
        }
        chd_pronto = true;
    }
    if formato.inclui_iso() {
        if disco.tem_audio() {
            registrar(AVISO_AUDIO_ISO.to_string());
        }
        let saida = cue.with_extension("iso");
        let relatorio = iso::escrever_iso(&disco, &saida, progresso).map_err(|erro| {
            if chd_pronto {
                format!("o CHD foi gravado e verificado, mas o ISO falhou: {erro}")
            } else {
                erro
            }
        })?;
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
