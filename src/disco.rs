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

//! Leitura de folha CUE + arquivos BIN e modelo do disco em quadros
//! (frames) de CD: 2352 bytes de setor + 96 de subcanal = 2448, como no CHD.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const BYTES_SETOR: usize = 2352;
pub const BYTES_SUBCANAL: usize = 96;
pub const BYTES_QUADRO: usize = BYTES_SETOR + BYTES_SUBCANAL; // 2448

pub type Resultado<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TipoTrilha {
    Audio,
    Modo1,       // MODE1/2048
    Modo1Raw,    // MODE1/2352
    Modo2,       // MODE2/2336
    Modo2Raw,    // MODE2/2352
    Modo2Form1,  // MODE2/2048 (raro)
}

impl TipoTrilha {
    pub fn nome_chd(&self) -> &'static str {
        match self {
            TipoTrilha::Audio => "AUDIO",
            TipoTrilha::Modo1 => "MODE1",
            TipoTrilha::Modo1Raw => "MODE1_RAW",
            TipoTrilha::Modo2 => "MODE2",
            TipoTrilha::Modo2Raw => "MODE2_RAW",
            TipoTrilha::Modo2Form1 => "MODE2_FORM1",
        }
    }
    pub fn nome_cue(&self, tamanho: usize) -> String {
        match self {
            TipoTrilha::Audio => "AUDIO".to_string(),
            TipoTrilha::Modo1 => "MODE1/2048".to_string(),
            TipoTrilha::Modo1Raw => format!("MODE1/{tamanho}"),
            TipoTrilha::Modo2 => "MODE2/2336".to_string(),
            TipoTrilha::Modo2Raw => format!("MODE2/{tamanho}"),
            TipoTrilha::Modo2Form1 => "MODE2/2048".to_string(),
        }
    }
    pub fn eh_dados(&self) -> bool {
        !matches!(self, TipoTrilha::Audio)
    }
    /// Bytes de setor úteis guardados por quadro no CHD.
    pub fn bytes_uteis(&self) -> usize {
        match self {
            TipoTrilha::Audio | TipoTrilha::Modo1Raw | TipoTrilha::Modo2Raw => 2352,
            TipoTrilha::Modo1 | TipoTrilha::Modo2Form1 => 2048,
            TipoTrilha::Modo2 => 2336,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Trilha {
    pub numero: u32,
    pub tipo: TipoTrilha,
    /// Tamanho do setor no arquivo BIN (2048, 2336, 2352 ou 2448 com subcanal).
    pub tamanho_setor: usize,
    pub arquivo: PathBuf,
    /// Quadro inicial dentro do arquivo (INDEX 00 se houver, senão INDEX 01).
    pub inicio_no_arquivo: u64,
    /// Quadros guardados (inclui pregap físico, exclui pregap virtual).
    pub quadros: u64,
    pub pregap: u64,
    /// true = pregap gravado no BIN (INDEX 00); false = virtual (comando PREGAP).
    pub pregap_fisico: bool,
    pub postgap: u64,
}

impl Trilha {
    pub fn quadros_alinhados(&self) -> u64 {
        self.quadros.div_ceil(4) * 4
    }
    pub fn tem_subcanal(&self) -> bool {
        self.tamanho_setor == 2448
    }
}

#[derive(Clone, Debug)]
pub struct Disco {
    pub trilhas: Vec<Trilha>,
    pub avisos: Vec<String>,
}

impl Disco {
    pub fn total_quadros(&self) -> u64 {
        self.trilhas.iter().map(|t| t.quadros_alinhados()).sum()
    }
    pub fn tem_audio(&self) -> bool {
        self.trilhas.iter().any(|t| t.tipo == TipoTrilha::Audio)
    }
    pub fn primeira_dados(&self) -> Option<&Trilha> {
        self.trilhas.iter().find(|t| t.tipo.eh_dados())
    }
}

struct TrilhaBruta {
    numero: u32,
    tipo: TipoTrilha,
    tamanho_setor: usize,
    arquivo: PathBuf,
    indice00: Option<u64>,
    indice01: Option<u64>,
    pregap_cmd: u64,
    postgap_cmd: u64,
}

fn tempo_para_quadros(texto: &str) -> Resultado<u64> {
    let partes: Vec<&str> = texto.trim().split(':').collect();
    if partes.len() != 3 {
        return Err(format!("tempo inválido no CUE: '{texto}' (esperado mm:ss:ff)"));
    }
    let m: u64 = partes[0].parse().map_err(|_| format!("tempo inválido: '{texto}'"))?;
    let s: u64 = partes[1].parse().map_err(|_| format!("tempo inválido: '{texto}'"))?;
    let f: u64 = partes[2].parse().map_err(|_| format!("tempo inválido: '{texto}'"))?;
    if s >= 60 || f >= 75 {
        return Err(format!("tempo fora do padrão no CUE: '{texto}'"));
    }
    Ok((m * 60 + s) * 75 + f)
}

fn analisar_tipo(texto: &str) -> Resultado<(TipoTrilha, usize)> {
    let t = texto.to_ascii_uppercase();
    let (base, tamanho) = match t.split_once('/') {
        Some((b, n)) => (
            b.to_string(),
            n.parse::<usize>()
                .map_err(|_| format!("tamanho de setor inválido em '{texto}'"))?,
        ),
        None => (t.clone(), 2352),
    };
    let tipo = match (base.as_str(), tamanho) {
        ("AUDIO", 2352) | ("AUDIO", 2448) => TipoTrilha::Audio,
        ("MODE1", 2048) => TipoTrilha::Modo1,
        ("MODE1", 2352) | ("MODE1", 2448) => TipoTrilha::Modo1Raw,
        ("MODE2", 2336) => TipoTrilha::Modo2,
        ("MODE2", 2352) | ("MODE2", 2448) => TipoTrilha::Modo2Raw,
        ("MODE2", 2048) => TipoTrilha::Modo2Form1,
        ("CDI", 2352) | ("CDI", 2448) => TipoTrilha::Modo2Raw,
        ("CDI", 2336) => TipoTrilha::Modo2,
        _ => {
            return Err(format!(
                "tipo de trilha não suportado: '{texto}'. Suportados: AUDIO, MODE1/2048, MODE1/2352, MODE2/2336, MODE2/2352 (e variantes /2448 com subcanal)"
            ))
        }
    };
    Ok((tipo, tamanho))
}

/// Lê a folha CUE e resolve as trilhas contra os arquivos BIN vizinhos.
pub fn ler_cue(caminho_cue: &Path) -> Resultado<Disco> {
    let conteudo = std::fs::read(caminho_cue)
        .map_err(|e| format!("não consegui ler '{}': {e}", caminho_cue.display()))?;
    // CUE antigo costuma ser Latin-1; perda mínima aceitável nos nomes.
    let texto = String::from_utf8_lossy(&conteudo).into_owned();
    let pasta = caminho_cue.parent().unwrap_or_else(|| Path::new("."));

    let mut brutas: Vec<TrilhaBruta> = Vec::new();
    let mut arquivo_atual: Option<PathBuf> = None;
    let mut avisos: Vec<String> = Vec::new();

    for (n_linha, linha) in texto.lines().enumerate() {
        let linha = linha.trim();
        if linha.is_empty() {
            continue;
        }
        let mut partes = linha.splitn(2, char::is_whitespace);
        let comando = partes.next().unwrap_or("").to_ascii_uppercase();
        let resto = partes.next().unwrap_or("").trim();
        match comando.as_str() {
            "FILE" => {
                let nome = if let Some(inicio) = resto.find('"') {
                    let fim = resto[inicio + 1..]
                        .find('"')
                        .map(|i| inicio + 1 + i)
                        .ok_or_else(|| format!("linha {}: FILE sem aspas fechando", n_linha + 1))?;
                    resto[inicio + 1..fim].to_string()
                } else {
                    resto.split_whitespace().next().unwrap_or("").to_string()
                };
                if nome.is_empty() {
                    return Err(format!("linha {}: FILE sem nome", n_linha + 1));
                }
                let tipo_arquivo = resto.split_whitespace().last().unwrap_or("").to_ascii_uppercase();
                if tipo_arquivo == "WAVE" || tipo_arquivo == "MP3" || tipo_arquivo == "AIFF" {
                    return Err(format!(
                        "arquivo '{nome}' é {tipo_arquivo}: só converto BIN binário (converta o áudio para BIN antes)"
                    ));
                }
                arquivo_atual = Some(resolver_arquivo(pasta, &nome)?);
            }
            "TRACK" => {
                let mut campos = resto.split_whitespace();
                let numero: u32 = campos
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| format!("linha {}: TRACK sem número", n_linha + 1))?;
                let tipo_texto = campos
                    .next()
                    .ok_or_else(|| format!("linha {}: TRACK sem tipo", n_linha + 1))?;
                let (tipo, tamanho) = analisar_tipo(tipo_texto)?;
                let arquivo = arquivo_atual.clone().ok_or_else(|| {
                    format!("linha {}: TRACK antes de qualquer FILE", n_linha + 1)
                })?;
                brutas.push(TrilhaBruta {
                    numero,
                    tipo,
                    tamanho_setor: tamanho,
                    arquivo,
                    indice00: None,
                    indice01: None,
                    pregap_cmd: 0,
                    postgap_cmd: 0,
                });
            }
            "INDEX" => {
                let mut campos = resto.split_whitespace();
                let indice: u32 = campos
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| format!("linha {}: INDEX inválido", n_linha + 1))?;
                let tempo = campos
                    .next()
                    .ok_or_else(|| format!("linha {}: INDEX sem tempo", n_linha + 1))?;
                let quadros = tempo_para_quadros(tempo)?;
                let trilha = brutas
                    .last_mut()
                    .ok_or_else(|| format!("linha {}: INDEX fora de trilha", n_linha + 1))?;
                match indice {
                    0 => trilha.indice00 = Some(quadros),
                    1 => trilha.indice01 = Some(quadros),
                    _ => {} // sub-índices: ignorados, dados continuam na trilha
                }
            }
            "PREGAP" => {
                if let Some(trilha) = brutas.last_mut() {
                    trilha.pregap_cmd = tempo_para_quadros(resto)?;
                }
            }
            "POSTGAP" => {
                if let Some(trilha) = brutas.last_mut() {
                    trilha.postgap_cmd = tempo_para_quadros(resto)?;
                }
            }
            "REM" | "CATALOG" | "ISRC" | "PERFORMER" | "TITLE" | "SONGWRITER" | "FLAGS"
            | "CDTEXTFILE" => {}
            outro => {
                avisos.push(format!(
                    "linha {}: comando CUE ignorado: {outro}",
                    n_linha + 1
                ));
            }
        }
    }

    if brutas.is_empty() {
        return Err("a folha CUE não tem nenhuma trilha (TRACK)".to_string());
    }

    // Tamanho de cada arquivo em quadros, pelo tamanho de setor da 1ª trilha dele.
    let mut tamanhos: HashMap<PathBuf, u64> = HashMap::new();
    for b in &brutas {
        if !tamanhos.contains_key(&b.arquivo) {
            let bytes = std::fs::metadata(&b.arquivo)
                .map_err(|e| format!("não consegui abrir '{}': {e}", b.arquivo.display()))?
                .len();
            if bytes % b.tamanho_setor as u64 != 0 {
                avisos.push(format!(
                    "'{}' tem {bytes} bytes, que não é múltiplo do setor de {}: o resto final será ignorado",
                    b.arquivo.display(),
                    b.tamanho_setor
                ));
            }
            tamanhos.insert(b.arquivo.clone(), bytes / b.tamanho_setor as u64);
        }
    }

    let mut trilhas: Vec<Trilha> = Vec::new();
    for (i, b) in brutas.iter().enumerate() {
        let indice01 = b
            .indice01
            .ok_or_else(|| format!("trilha {} sem INDEX 01", b.numero))?;
        let (inicio, pregap, pregap_fisico) = if let Some(i00) = b.indice00 {
            if i00 > indice01 {
                return Err(format!(
                    "trilha {}: INDEX 00 depois do INDEX 01",
                    b.numero
                ));
            }
            (i00, indice01 - i00, true)
        } else if b.pregap_cmd > 0 {
            (indice01, b.pregap_cmd, false)
        } else if i == 0 && indice01 > 0 {
            // Quadros antes do INDEX 01 da primeira trilha estão gravados no
            // BIN: são o pregap físico dela.
            (0, indice01, true)
        } else {
            (indice01, 0, false)
        };
        // Fim: início da próxima trilha no mesmo arquivo, ou fim do arquivo.
        let fim = brutas[i + 1..]
            .iter()
            .find(|p| p.arquivo == b.arquivo)
            .map(|p| p.indice00.unwrap_or_else(|| p.indice01.unwrap_or(0)))
            .unwrap_or_else(|| tamanhos[&b.arquivo]);
        if fim <= inicio {
            return Err(format!(
                "trilha {} vazia ou fora do arquivo (início {inicio}, fim {fim})",
                b.numero
            ));
        }
        trilhas.push(Trilha {
            numero: b.numero,
            tipo: b.tipo,
            tamanho_setor: b.tamanho_setor,
            arquivo: b.arquivo.clone(),
            inicio_no_arquivo: inicio,
            quadros: fim - inicio,
            pregap,
            pregap_fisico,
            postgap: b.postgap_cmd,
        });
    }

    Ok(Disco { trilhas, avisos })
}

fn resolver_arquivo(pasta: &Path, nome: &str) -> Resultado<PathBuf> {
    // CUE feito no Windows pode trazer barras invertidas.
    let nome_limpo = nome.replace('\\', "/");
    let candidato = pasta.join(&nome_limpo);
    if candidato.exists() {
        return Ok(candidato);
    }
    // Tenta só o nome do arquivo, e depois sem diferenciar maiúsculas.
    let base = Path::new(&nome_limpo)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| nome_limpo.clone());
    let candidato2 = pasta.join(&base);
    if candidato2.exists() {
        return Ok(candidato2);
    }
    if let Ok(entradas) = std::fs::read_dir(pasta) {
        for entrada in entradas.flatten() {
            if entrada
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(&base)
            {
                return Ok(entrada.path());
            }
        }
    }
    Err(format!(
        "arquivo do CUE não encontrado: '{nome}' (procurei em '{}')",
        pasta.display()
    ))
}

/// Lê os quadros do disco em ordem, já no formato CHD (2448 bytes/quadro),
/// incluindo o alinhamento de cada trilha a múltiplo de 4 quadros.
pub struct LeitorQuadros {
    disco: Disco,
    arquivos: HashMap<PathBuf, File>,
    trilha_atual: usize,
    quadro_na_trilha: u64,
}

impl LeitorQuadros {
    pub fn novo(disco: Disco) -> Resultado<Self> {
        let mut arquivos: HashMap<PathBuf, File> = HashMap::new();
        for t in &disco.trilhas {
            if !arquivos.contains_key(&t.arquivo) {
                let f = File::open(&t.arquivo)
                    .map_err(|e| format!("não consegui abrir '{}': {e}", t.arquivo.display()))?;
                arquivos.insert(t.arquivo.clone(), f);
            }
        }
        Ok(LeitorQuadros {
            disco,
            arquivos,
            trilha_atual: 0,
            quadro_na_trilha: 0,
        })
    }

    pub fn disco(&self) -> &Disco {
        &self.disco
    }

    /// Próximo quadro de 2448 bytes, ou None no fim do disco.
    pub fn proximo(&mut self) -> Resultado<Option<[u8; BYTES_QUADRO]>> {
        loop {
            if self.trilha_atual >= self.disco.trilhas.len() {
                return Ok(None);
            }
            let trilha = self.disco.trilhas[self.trilha_atual].clone();
            if self.quadro_na_trilha >= trilha.quadros_alinhados() {
                self.trilha_atual += 1;
                self.quadro_na_trilha = 0;
                continue;
            }
            let posicao = self.quadro_na_trilha;
            self.quadro_na_trilha += 1;
            let mut quadro = [0u8; BYTES_QUADRO];
            if posicao >= trilha.quadros {
                return Ok(Some(quadro)); // alinhamento da trilha: zeros
            }
            let arquivo = self.arquivos.get_mut(&trilha.arquivo).unwrap();
            arquivo
                .seek(SeekFrom::Start(
                    (trilha.inicio_no_arquivo + posicao) * trilha.tamanho_setor as u64,
                ))
                .map_err(|e| format!("erro de leitura em '{}': {e}", trilha.arquivo.display()))?;
            let mut setor = vec![0u8; trilha.tamanho_setor];
            arquivo
                .read_exact(&mut setor)
                .map_err(|e| format!("erro de leitura em '{}': {e}", trilha.arquivo.display()))?;
            let uteis = trilha.tipo.bytes_uteis();
            quadro[..uteis].copy_from_slice(&setor[..uteis]);
            if trilha.tipo == TipoTrilha::Audio {
                // No CHD, cada amostra de áudio de 16 bits fica com os
                // bytes trocados (ordem do MAME); a extração desfaz.
                for par in quadro[..BYTES_SETOR].chunks_exact_mut(2) {
                    par.swap(0, 1);
                }
            }
            if trilha.tem_subcanal() {
                quadro[BYTES_SETOR..].copy_from_slice(&setor[BYTES_SETOR..BYTES_QUADRO]);
            }
            return Ok(Some(quadro));
        }
    }
}

/// Lê um quadro bruto de uma trilha (setor como está no BIN), para o ISO.
pub fn ler_setor_bruto(trilha: &Trilha, quadro: u64) -> Resultado<Vec<u8>> {
    let mut arquivo = File::open(&trilha.arquivo)
        .map_err(|e| format!("não consegui abrir '{}': {e}", trilha.arquivo.display()))?;
    arquivo
        .seek(SeekFrom::Start(
            (trilha.inicio_no_arquivo + quadro) * trilha.tamanho_setor as u64,
        ))
        .map_err(|e| e.to_string())?;
    let mut setor = vec![0u8; trilha.tamanho_setor];
    arquivo.read_exact(&mut setor).map_err(|e| e.to_string())?;
    Ok(setor)
}
