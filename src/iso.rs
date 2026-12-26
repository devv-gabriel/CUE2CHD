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

//! Extração da trilha de dados para ISO 9660 padrão (setores de 2048),
//! o formato que qualquer emulador lê. ISO não carrega trilhas de áudio:
//! quem chama recebe o aviso explícito para mostrar ao usuário.

use crate::disco::{
    concluir_parcial, criar_parcial, recusar_saida_sobre_entrada, validar_disco, Disco, Resultado,
    TipoTrilha, Trilha,
};
use crate::hash::{hex, Md5, Sha1};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Tamanho do setor de saída do ISO. 2048 é o padrão estável que
/// qualquer emulador lê; 2324/2336 são experimentais, para quem
/// precisa dos dados MODE2 forma 2 completos (2324) ou do setor
/// MODE2 sem sync/cabeçalho (2336) — muitos emuladores NÃO leem
/// esses tamanhos como ISO.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TamanhoSetorIso {
    #[default]
    Padrao2048,
    Experimental2324,
    Experimental2336,
}

impl TamanhoSetorIso {
    pub fn bytes(&self) -> usize {
        match self {
            TamanhoSetorIso::Padrao2048 => 2048,
            TamanhoSetorIso::Experimental2324 => 2324,
            TamanhoSetorIso::Experimental2336 => 2336,
        }
    }
    pub fn nome(&self) -> &'static str {
        match self {
            TamanhoSetorIso::Padrao2048 => "2048 (padrão, estável)",
            TamanhoSetorIso::Experimental2324 => "2324 (experimental, MODE2 forma 2 completo)",
            TamanhoSetorIso::Experimental2336 => "2336 (experimental, MODE2 sem sync/cabeçalho)",
        }
    }
    pub fn de_bytes(bytes: usize) -> Option<Self> {
        match bytes {
            2048 => Some(TamanhoSetorIso::Padrao2048),
            2324 => Some(TamanhoSetorIso::Experimental2324),
            2336 => Some(TamanhoSetorIso::Experimental2336),
            _ => None,
        }
    }
}

pub struct RelatorioIso {
    pub bytes_saida: u64,
    pub setores: u64,
    pub trilha: u32,
    pub sha1: String,
    pub md5: String,
    pub avisos: Vec<String>,
    pub estrutura: Vec<String>,
    pub tamanho_setor: usize,
}

/// Setor de usuário de 2048 bytes a partir do setor bruto da trilha.
/// Erro (não panic de fatia) se o setor bruto vier curto demais.
fn setor_usuario(trilha: &Trilha, bruto: &[u8]) -> Resultado<([u8; 2048], Option<String>)> {
    let necessario = match trilha.tipo {
        TipoTrilha::Modo1 | TipoTrilha::Modo2Form1 => 2048,
        TipoTrilha::Modo1Raw => 16 + 2048,
        TipoTrilha::Modo2 => 8 + 2048,
        TipoTrilha::Modo2Raw => 24 + 2048,
        TipoTrilha::Audio => 0,
    };
    if bruto.len() < necessario {
        return Err(format!(
            "trilha {}: setor bruto de {} bytes, curto demais para {} (precisa de pelo menos {necessario})",
            trilha.numero,
            bruto.len(),
            trilha.tipo.nome_chd()
        ));
    }
    let mut saida = [0u8; 2048];
    Ok(match trilha.tipo {
        TipoTrilha::Modo1 | TipoTrilha::Modo2Form1 => {
            saida.copy_from_slice(&bruto[..2048]);
            (saida, None)
        }
        TipoTrilha::Modo1Raw => {
            // sync(12) + cabeçalho(4) + dados(2048) + EDC/ECC
            saida.copy_from_slice(&bruto[16..16 + 2048]);
            (saida, None)
        }
        TipoTrilha::Modo2 => {
            // subcabeçalho(8) + dados; forma 2 guarda 2324 bytes
            let forma2 = bruto.get(2).map(|b| b & 0x20 != 0).unwrap_or(false);
            saida.copy_from_slice(&bruto[8..8 + 2048]);
            (
                saida,
                forma2.then(|| {
                    "setores MODE2 forma 2 (2324 bytes): o ISO guarda os primeiros 2048 de cada setor".to_string()
                }),
            )
        }
        TipoTrilha::Modo2Raw => {
            // sync(12) + cabeçalho(4) + subcabeçalho(8) + dados(2048)
            let forma2 = bruto.get(18).map(|b| b & 0x20 != 0).unwrap_or(false);
            saida.copy_from_slice(&bruto[24..24 + 2048]);
            (
                saida,
                forma2.then(|| {
                    "setores MODE2 forma 2 (2324 bytes): o ISO guarda os primeiros 2048 de cada setor".to_string()
                }),
            )
        }
        TipoTrilha::Audio => (saida, Some("trilha de áudio não vai para ISO".into())),
    })
}

/// Setor de saída nos tamanhos experimentais 2324/2336.
fn setor_experimental(
    trilha: &Trilha,
    bruto: &[u8],
    tamanho: TamanhoSetorIso,
) -> Resultado<(Vec<u8>, Option<String>)> {
    let (usuario, aviso_forma2) = setor_usuario(trilha, bruto)?;
    let mut saida = vec![0u8; tamanho.bytes()];
    let inicio_dados = match trilha.tipo {
        TipoTrilha::Modo1 | TipoTrilha::Modo2Form1 => 0,
        TipoTrilha::Modo1Raw => 16,
        TipoTrilha::Modo2 => 8,
        TipoTrilha::Modo2Raw => 24,
        TipoTrilha::Audio => 0,
    };
    let aviso = match tamanho {
        TamanhoSetorIso::Experimental2324 => {
            let forma2 = matches!(trilha.tipo, TipoTrilha::Modo2 | TipoTrilha::Modo2Raw)
                && bruto
                    .get(inicio_dados - 6)
                    .map(|b| b & 0x20 != 0)
                    .unwrap_or(false);
            if forma2 && bruto.len() >= inicio_dados + 2324 {
                saida.copy_from_slice(&bruto[inicio_dados..inicio_dados + 2324]);
                None
            } else {
                saida[..2048].copy_from_slice(&usuario);
                Some(
                    "setor 2324 experimental: setores que não são MODE2 forma 2 levam os 2048 de dados e zeros no resto"
                        .to_string(),
                )
            }
        }
        TamanhoSetorIso::Experimental2336 => match trilha.tipo {
            TipoTrilha::Modo2 if bruto.len() >= 2336 => {
                saida.copy_from_slice(&bruto[..2336]);
                None
            }
            TipoTrilha::Modo2Raw | TipoTrilha::Modo1Raw if bruto.len() >= 2352 => {
                saida.copy_from_slice(&bruto[16..2352]);
                None
            }
            _ => {
                saida[..2048].copy_from_slice(&usuario);
                Some(
                    "setor 2336 experimental: trilha sem setor bruto MODE2/MODE1 de 2352 leva os 2048 de dados e zeros no resto"
                        .to_string(),
                )
            }
        },
        TamanhoSetorIso::Padrao2048 => {
            saida.copy_from_slice(&usuario);
            aviso_forma2
        }
    };
    Ok((saida, aviso))
}

pub fn escrever_iso(
    disco: &Disco,
    destino: &Path,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioIso> {
    escrever_iso_com_opcoes(disco, destino, TamanhoSetorIso::Padrao2048, progresso)
}

pub fn escrever_iso_com_opcoes(
    disco: &Disco,
    destino: &Path,
    tamanho_setor: TamanhoSetorIso,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioIso> {
    validar_disco(disco)?;
    recusar_saida_sobre_entrada(disco, destino)?;
    // Grava em arquivo parcial e só renomeia no fim: erro no meio não
    // deixa ISO parcial com cara de pronto nem destrói o que já havia.
    let (parcial, arquivo_parcial) = criar_parcial(destino)?;
    match escrever_iso_para(disco, &parcial, arquivo_parcial, tamanho_setor, progresso) {
        Ok(relatorio) => {
            concluir_parcial(&parcial, destino)?;
            Ok(relatorio)
        }
        Err(erro) => {
            let _ = std::fs::remove_file(&parcial);
            Err(erro)
        }
    }
}

fn escrever_iso_para(
    disco: &Disco,
    destino: &Path,
    mut arquivo: File,
    tamanho_setor: TamanhoSetorIso,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioIso> {
    let trilha = disco
        .primeira_dados()
        .ok_or(
            "este disco não tem trilha de dados: ISO só guarda dados (use CHD para disco de áudio)",
        )?
        .clone();
    let mut avisos: Vec<String> = Vec::new();
    let audios = disco
        .trilhas
        .iter()
        .filter(|t| t.tipo == TipoTrilha::Audio)
        .count();
    if audios > 0 {
        avisos.push(format!(
            "ISO não carrega áudio: {audios} trilha(s) de áudio ficaram de fora. Para o disco completo, converta para CHD"
        ));
    }
    let outras_dados = disco
        .trilhas
        .iter()
        .filter(|t| t.tipo.eh_dados() && t.numero != trilha.numero)
        .count();
    if outras_dados > 0 {
        avisos.push(format!(
            "o disco tem {outras_dados} outra(s) trilha(s) de dados: o ISO guarda só a trilha {} (a primeira de dados)",
            trilha.numero
        ));
    }

    // Começa no INDEX 01 (pula o pregap físico gravado). validar_disco
    // já garante pregap físico < quadros; o checked é cinto e suspensório
    // (antes, pregap maior que a trilha dava underflow aqui).
    let inicio = if trilha.pregap_fisico {
        trilha.pregap
    } else {
        0
    };
    let setores = trilha.quadros.checked_sub(inicio).ok_or_else(|| {
        format!(
            "trilha {}: pregap físico de {} quadros maior que a trilha ({} quadros)",
            trilha.numero, inicio, trilha.quadros
        )
    })?;
    if setores == 0 {
        return Err(format!(
            "trilha {} sem setores de dados depois do pregap",
            trilha.numero
        ));
    }
    // Abre o BIN uma vez e lê em sequência (antes abria o arquivo a
    // cada setor: centenas de milhares de aberturas num disco cheio).
    let mut bin = File::open(&trilha.arquivo)
        .map_err(|e| format!("não consegui abrir '{}': {e}", trilha.arquivo.display()))?;
    let deslocamento = trilha
        .inicio_no_arquivo
        .checked_add(inicio)
        .and_then(|q| q.checked_mul(trilha.tamanho_setor as u64))
        .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?;
    bin.seek(SeekFrom::Start(deslocamento))
        .map_err(|e| format!("erro de leitura em '{}': {e}", trilha.arquivo.display()))?;
    let mut sha = Sha1::novo();
    let mut md5 = Md5::novo();
    if tamanho_setor != TamanhoSetorIso::Padrao2048 {
        avisos.push(format!(
            "experimental: ISO com setores de {} bytes — não é o ISO padrão de 2048 e muitos emuladores não o leem; use só se souber que precisa dele",
            tamanho_setor.bytes()
        ));
    }
    let mut avisou_forma2 = false;
    let mut bruto = vec![0u8; trilha.tamanho_setor];
    for i in 0..setores {
        bin.read_exact(&mut bruto).map_err(|e| {
            format!(
                "erro de leitura em '{}' no setor {} da trilha {} (arquivo truncado?): {e}",
                trilha.arquivo.display(),
                inicio + i,
                trilha.numero
            )
        })?;
        let (setor, aviso) = if tamanho_setor == TamanhoSetorIso::Padrao2048 {
            let (setor, aviso) = setor_usuario(&trilha, &bruto)?;
            (setor.to_vec(), aviso)
        } else {
            setor_experimental(&trilha, &bruto, tamanho_setor)?
        };
        if let Some(aviso) = aviso {
            if !avisou_forma2 {
                avisos.push(aviso);
                avisou_forma2 = true;
            }
        }
        arquivo
            .write_all(&setor)
            .map_err(|e| format!("erro de escrita no ISO: {e}"))?;
        sha.atualizar(&setor);
        md5.atualizar(&setor);
        progresso(i + 1, setores);
    }
    arquivo
        .flush()
        .map_err(|e| format!("erro de escrita no ISO: {e}"))?;
    drop(arquivo);

    let estrutura = if tamanho_setor == TamanhoSetorIso::Padrao2048 {
        validar_iso(destino)?
    } else {
        vec![format!(
            "setores experimentais de {} bytes: estrutura ISO 9660 padrão (2048) não se aplica",
            tamanho_setor.bytes()
        )]
    };
    Ok(RelatorioIso {
        bytes_saida: setores.saturating_mul(tamanho_setor.bytes() as u64),
        setores,
        trilha: trilha.numero,
        sha1: hex(&sha.finalizar()),
        md5: hex(&md5.finalizar()),
        avisos,
        estrutura,
        tamanho_setor: tamanho_setor.bytes(),
    })
}

/// Valida a estrutura ISO 9660: tamanho múltiplo de 2048 e descritores
/// de volume (primário, suplementar/Joliet e terminador) a partir do setor 16.
pub fn validar_iso(caminho: &Path) -> Resultado<Vec<String>> {
    // Arquivo comum conferido ANTES de abrir: abrir um FIFO trava o
    // processo esperando quem escreva nele.
    let meta = std::fs::metadata(caminho)
        .map_err(|e| format!("não consegui abrir '{}': {e}", caminho.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "'{}' não é um arquivo comum (é pasta ou dispositivo?)",
            caminho.display()
        ));
    }
    let mut arquivo = File::open(caminho)
        .map_err(|e| format!("não consegui abrir '{}': {e}", caminho.display()))?;
    let tamanho = meta.len();
    let mut linhas: Vec<String> = Vec::new();
    if tamanho % 2048 != 0 {
        linhas.push(format!("ATENÇÃO: tamanho {tamanho} não é múltiplo de 2048"));
    } else {
        linhas.push(format!(
            "tamanho múltiplo de 2048: {} setores",
            tamanho / 2048
        ));
    }
    if tamanho < 17 * 2048 {
        linhas.push("arquivo pequeno demais para ISO 9660 (sem descritor de volume)".into());
        return Ok(linhas);
    }
    let mut achou_primario = false;
    let mut achou_terminador = false;
    for setor in 16..64u64 {
        if (setor + 1) * 2048 > tamanho {
            break;
        }
        arquivo
            .seek(SeekFrom::Start(setor * 2048))
            .map_err(|e| format!("erro de leitura em '{}': {e}", caminho.display()))?;
        let mut cabecalho = [0u8; 64];
        arquivo
            .read_exact(&mut cabecalho)
            .map_err(|e| format!("erro de leitura em '{}': {e}", caminho.display()))?;
        if &cabecalho[1..6] != b"CD001" {
            if setor == 16 {
                linhas.push(
                    "setor 16 sem assinatura CD001: a trilha de dados não é ISO 9660 (pode ser outro sistema de arquivos; o ISO foi extraído mesmo assim)"
                        .into(),
                );
            }
            break;
        }
        let tipo = cabecalho[0];
        match tipo {
            1 => {
                achou_primario = true;
                // Sem caracteres de controle: rótulo malformado com
                // ESC injetava sequência ANSI no terminal.
                let rotulo: String = String::from_utf8_lossy(&cabecalho[40..64])
                    .trim_matches(|c: char| c == ' ' || c == '\0')
                    .chars()
                    .map(|c| if c.is_control() { '?' } else { c })
                    .collect();
                linhas.push(format!(
                    "setor {setor}: descritor primário (PVD), volume '{rotulo}'"
                ));
                // Tamanho do volume declarado (both-endian, campo em 80).
                arquivo
                    .seek(SeekFrom::Start(setor * 2048 + 80))
                    .map_err(|e| format!("erro de leitura em '{}': {e}", caminho.display()))?;
                let mut campo = [0u8; 8];
                arquivo
                    .read_exact(&mut campo)
                    .map_err(|e| format!("erro de leitura em '{}': {e}", caminho.display()))?;
                let declarado = u32::from_le_bytes([campo[0], campo[1], campo[2], campo[3]]);
                if declarado as u64 == tamanho / 2048 {
                    linhas.push(format!(
                        "tamanho do volume declarado confere: {declarado} setores"
                    ));
                } else {
                    linhas.push(format!(
                        "volume declara {declarado} setores; o arquivo tem {} (diferença comum quando a trilha traz setores extras)",
                        tamanho / 2048
                    ));
                }
            }
            2 => linhas.push(format!("setor {setor}: descritor suplementar (Joliet/UDF)")),
            0 => linhas.push(format!("setor {setor}: registro de boot (El Torito)")),
            255 => {
                achou_terminador = true;
                linhas.push(format!("setor {setor}: terminador de descritores"));
                break;
            }
            outro => linhas.push(format!("setor {setor}: descritor tipo {outro}")),
        }
    }
    if achou_primario && !achou_terminador {
        linhas.push("ATENÇÃO: terminador de descritores não encontrado".into());
    }
    Ok(linhas)
}
