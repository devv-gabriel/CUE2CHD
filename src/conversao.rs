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
use crate::disco::{self, ModoSubcanal};
use crate::iso::{self, TamanhoSetorIso};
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

/// Opções de conversão. O padrão é o caminho estável de sempre;
/// cada campo fora do padrão é experimental e só entra por escolha
/// explícita do usuário na GUI/CLI.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpcoesConversao {
    /// Aceitar FILE WAVE/MP3 no CUE (experimental).
    pub aceitar_audio_experimental: bool,
    /// Preservar (estável) / gerar / descartar subcanal (experimentais).
    pub subcanal: ModoSubcanal,
    /// 2048 (estável) / 2324 / 2336 (experimentais).
    pub setor_iso: TamanhoSetorIso,
}

impl OpcoesConversao {
    pub fn tem_experimental(&self) -> bool {
        self.aceitar_audio_experimental
            || self.subcanal != ModoSubcanal::Preservar
            || self.setor_iso != TamanhoSetorIso::Padrao2048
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
    converter_com_opcoes(
        cue,
        formato,
        sem_compressao,
        OpcoesConversao::default(),
        registrar,
        progresso,
    )
}

/// Reescala o progresso de uma fase para a faixa `[inicio, fim]` de
/// 0..=1000 do total: escrever CHD, verificar e escrever ISO são
/// fases seguidas e a barra não pode voltar de 100% para o começo da
/// verificação (era o que acontecia: cada fase reportava 0..100%).
fn escalonar<'a>(
    progresso: &'a mut dyn FnMut(u64, u64),
    inicio: u64,
    fim: u64,
) -> impl FnMut(u64, u64) + 'a {
    move |feito, total| {
        let fracao = if total == 0 {
            1000
        } else {
            ((feito as u128 * 1000) / total as u128).min(1000) as u64
        };
        progresso(inicio + (fim - inicio) * fracao / 1000, 1000);
    }
}

pub fn converter_com_opcoes(
    cue: &Path,
    formato: Formato,
    sem_compressao: bool,
    opcoes: OpcoesConversao,
    registrar: &mut dyn FnMut(String),
    progresso: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    if opcoes.tem_experimental() {
        registrar(
            "opções experimentais ligadas por escolha sua; o caminho estável continua sendo o padrão"
                .to_string(),
        );
        if opcoes.subcanal == ModoSubcanal::Gerar {
            registrar(
                "experimental: subcanal gerado a partir da estrutura das trilhas (não é o subcanal original do disco)"
                    .to_string(),
            );
        }
        if opcoes.subcanal == ModoSubcanal::Descartar {
            registrar("experimental: subcanal descartado mesmo se o BIN trouxer um real".into());
        }
    }
    let disco = disco::ler_cue_com_opcoes(cue, opcoes.aceitar_audio_experimental)?;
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
        // Idem para um BIN com nome de saída (ex.: BIN chamado
        // "jogo.iso"): conferir agora, e não depois de o CHD do
        // "ambos" já ter sido gravado.
        if quer {
            disco::recusar_saida_sobre_entrada(&disco, &saida)?;
        }
    }
    // "Ambos" num disco só de áudio: sem esta conferência, o CHD era
    // gravado e verificado e só então o ISO falhava — sucesso parcial
    // reportado como erro (a CLI já conferia antes; a GUI, não).
    if formato.inclui_iso() && disco.primeira_dados().is_none() {
        return Err(
            "este disco não tem trilha de dados: ISO só guarda dados (use CHD para disco de áudio); nada foi gravado"
                .to_string(),
        );
    }
    // Faixas de progresso por fase (ver `escalonar`).
    let (faixa_chd, faixa_verificacao, faixa_iso) = match formato {
        Formato::Ambos => ((0, 450), (450, 650), (650, 1000)),
        Formato::Chd => ((0, 700), (700, 1000), (1000, 1000)),
        Formato::Iso => ((0, 0), (0, 0), (0, 1000)),
    };
    let mut chd_pronto = false;
    if formato.inclui_chd() {
        let saida = cue.with_extension("chd");
        let relatorio = chd::escrever_chd_com_opcoes(
            &disco,
            &saida,
            if sem_compressao {
                Compressao::Nenhuma
            } else {
                Compressao::Cdzl
            },
            opcoes.subcanal,
            &mut escalonar(progresso, faixa_chd.0, faixa_chd.1),
        )?;
        registrar(format!(
            "CHD pronto: {} ({} bytes)",
            saida.display(),
            relatorio.bytes_saida
        ));
        registrar(format!("SHA-1 dos dados: {}", relatorio.sha1_bruto));
        let verificacao = chd::verificar(
            &saida,
            &mut escalonar(progresso, faixa_verificacao.0, faixa_verificacao.1),
        )?;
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
        let relatorio = iso::escrever_iso_com_opcoes(
            &disco,
            &saida,
            opcoes.setor_iso,
            &mut escalonar(progresso, faixa_iso.0, faixa_iso.1),
        )
        .map_err(|erro| {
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
            "ISO pronto: {} ({} bytes, {} setores de {})",
            saida.display(),
            relatorio.bytes_saida,
            relatorio.setores,
            relatorio.tamanho_setor
        ));
        registrar(format!("SHA-1: {}", relatorio.sha1));
        for linha in relatorio.estrutura {
            registrar(format!("estrutura: {linha}"));
        }
    }
    registrar("Concluído.".to_string());
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn progresso_escalonado_nao_volta_atras_entre_fases() {
        let mut valores: Vec<(u64, u64)> = Vec::new();
        {
            let mut registrar = |feito: u64, total: u64| valores.push((feito, total));
            // Fases do "ambos": CHD 0..450, verificação 450..650,
            // ISO 650..1000 — o fim de uma é o começo da seguinte.
            escalonar(&mut registrar, 0, 450)(10, 10);
            escalonar(&mut registrar, 450, 650)(0, 10);
            escalonar(&mut registrar, 450, 650)(10, 10);
            escalonar(&mut registrar, 650, 1000)(0, 0);
        }
        assert_eq!(
            valores,
            vec![(450, 1000), (450, 1000), (650, 1000), (1000, 1000)]
        );
    }
}
