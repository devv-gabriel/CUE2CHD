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
    Modo1,      // MODE1/2048
    Modo1Raw,   // MODE1/2352
    Modo2,      // MODE2/2336
    Modo2Raw,   // MODE2/2352
    Modo2Form1, // MODE2/2048 (raro)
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
            TipoTrilha::Audio if tamanho == 2448 => "AUDIO/2448".to_string(),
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
        // Saturante: `quadros` é campo público e um Disco montado à mão
        // com valor absurdo não pode derrubar o processo com overflow.
        self.quadros.div_ceil(4).saturating_mul(4)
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
        self.trilhas
            .iter()
            .map(|t| t.quadros_alinhados())
            .fold(0u64, u64::saturating_add)
    }
    pub fn tem_audio(&self) -> bool {
        self.trilhas.iter().any(|t| t.tipo == TipoTrilha::Audio)
    }
    pub fn primeira_dados(&self) -> Option<&Trilha> {
        self.trilhas.iter().find(|t| t.tipo.eh_dados())
    }
}

/// Combinação (tipo, tamanho de setor no BIN) que o formato aceita.
pub(crate) fn combinacao_valida(tipo: TipoTrilha, tamanho_setor: usize) -> bool {
    matches!(
        (tipo, tamanho_setor),
        (TipoTrilha::Audio, 2352 | 2448)
            | (TipoTrilha::Modo1, 2048)
            | (TipoTrilha::Modo1Raw, 2352 | 2448)
            | (TipoTrilha::Modo2, 2336)
            | (TipoTrilha::Modo2Raw, 2352 | 2448)
            | (TipoTrilha::Modo2Form1, 2048)
    )
}

/// Valida um disco (vindo do CUE ou montado à mão pela API pública)
/// antes de qualquer escrita: sem isto, campos absurdos viravam panic
/// de overflow/fatia ou alocação gigante nos escritores.
pub(crate) fn validar_disco(disco: &Disco) -> Resultado<()> {
    if disco.trilhas.is_empty() {
        return Err("disco sem nenhuma trilha".to_string());
    }
    // Teto de sanidade para conversão: 16 milhões de quadros são
    // ~59 horas de CD. Acima disso é BIN esparso/corrompido tentando
    // fazer a conversão escrever dezenas de GB de zeros.
    if disco.total_quadros() > 16_000_000 {
        return Err(format!(
            "disco com {} quadros: grande demais para um CD; o BIN é mesmo uma imagem de CD?",
            disco.total_quadros()
        ));
    }
    if disco.trilhas.len() > 99 {
        return Err(format!(
            "disco com {} trilhas: um CD tem no máximo 99",
            disco.trilhas.len()
        ));
    }
    let mut anterior = 0u32;
    for trilha in &disco.trilhas {
        if !(1..=99).contains(&trilha.numero) {
            return Err(format!(
                "número de trilha inválido: {} (esperado de 1 a 99)",
                trilha.numero
            ));
        }
        if trilha.numero <= anterior {
            return Err(format!(
                "trilha {} fora de ordem ou repetida (a anterior era a {})",
                trilha.numero, anterior
            ));
        }
        anterior = trilha.numero;
        if !combinacao_valida(trilha.tipo, trilha.tamanho_setor) {
            return Err(format!(
                "trilha {}: setor de {} bytes não combina com o tipo {}",
                trilha.numero,
                trilha.tamanho_setor,
                trilha.tipo.nome_chd()
            ));
        }
        if trilha.quadros == 0 {
            return Err(format!("trilha {} sem nenhum quadro", trilha.numero));
        }
        if trilha.pregap_fisico && trilha.pregap >= trilha.quadros {
            return Err(format!(
                "trilha {}: pregap físico de {} quadros não cabe nos {} quadros da trilha (INDEX 01 fora do arquivo?)",
                trilha.numero, trilha.pregap, trilha.quadros
            ));
        }
        // O último byte lido da trilha tem de caber num deslocamento u64.
        trilha
            .inicio_no_arquivo
            .checked_add(trilha.quadros)
            .and_then(|fim| fim.checked_mul(trilha.tamanho_setor as u64))
            .ok_or_else(|| format!("trilha {}: posição no arquivo grande demais", trilha.numero))?;
        match std::fs::metadata(&trilha.arquivo) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => {
                return Err(format!(
                    "'{}' não é um arquivo comum (é pasta ou dispositivo?)",
                    trilha.arquivo.display()
                ))
            }
            Err(e) => {
                return Err(format!(
                    "não consegui abrir '{}': {e}",
                    trilha.arquivo.display()
                ))
            }
        }
    }
    Ok(())
}

/// Caminho comparável para detectar "saída é a própria entrada":
/// resolve links e `.`/`..` quando existe; senão resolve a pasta.
pub(crate) fn caminho_comparavel(caminho: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(caminho) {
        return real;
    }
    if let (Some(pasta), Some(nome)) = (caminho.parent(), caminho.file_name()) {
        let pasta = if pasta.as_os_str().is_empty() {
            Path::new(".")
        } else {
            pasta
        };
        if let Ok(real) = std::fs::canonicalize(pasta) {
            return real.join(nome);
        }
    }
    std::path::absolute(caminho).unwrap_or_else(|_| caminho.to_path_buf())
}

pub(crate) fn mesmo_arquivo(a: &Path, b: &Path) -> bool {
    let (a, b) = (caminho_comparavel(a), caminho_comparavel(b));
    if a == b {
        return true;
    }
    // Windows e macOS (APFS comum) não diferenciam maiúsculas no nome.
    #[cfg(any(windows, target_os = "macos"))]
    {
        return a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    false
}

/// Recusa gravar por cima de um dos arquivos de entrada do disco:
/// truncar o BIN antes de lê-lo destruía a fonte e a conversão.
pub(crate) fn recusar_saida_sobre_entrada(disco: &Disco, destino: &Path) -> Resultado<()> {
    for trilha in &disco.trilhas {
        if mesmo_arquivo(destino, &trilha.arquivo) {
            return Err(format!(
                "a saída '{}' é o próprio arquivo de entrada da trilha {}: escolha outro nome",
                destino.display(),
                trilha.numero
            ));
        }
    }
    Ok(())
}

/// Nome temporário ao lado do destino: grava-se nele e só no fim ele
/// vira o destino (rename). Erro no meio não deixa saída parcial com
/// cara de pronta, nem destrói um arquivo bom que já estava lá.
pub(crate) fn caminho_parcial(destino: &Path) -> Resultado<PathBuf> {
    let nome = destino
        .file_name()
        .ok_or_else(|| format!("caminho de saída inválido: '{}'", destino.display()))?
        .to_string_lossy();
    let parcial = format!(".{nome}.parcial-{}", std::process::id());
    Ok(match destino.parent() {
        Some(pasta) if !pasta.as_os_str().is_empty() => pasta.join(parcial),
        _ => PathBuf::from(parcial),
    })
}

pub(crate) fn concluir_parcial(parcial: &Path, destino: &Path) -> Resultado<()> {
    std::fs::rename(parcial, destino).map_err(|e| {
        let _ = std::fs::remove_file(parcial);
        format!("não consegui gravar '{}': {e}", destino.display())
    })
}

struct TrilhaBruta {
    numero: u32,
    tipo: TipoTrilha,
    tamanho_setor: usize,
    arquivo: PathBuf,
    indice00: Option<u64>,
    indice01: Option<u64>,
    pregap_cmd: Option<u64>,
    postgap_cmd: Option<u64>,
}

fn tempo_para_quadros(texto: &str) -> Resultado<u64> {
    let partes: Vec<&str> = texto.trim().split(':').collect();
    if partes.len() != 3 {
        return Err(format!(
            "tempo inválido no CUE: '{texto}' (esperado mm:ss:ff)"
        ));
    }
    let m: u64 = partes[0]
        .parse()
        .map_err(|_| format!("tempo inválido: '{texto}'"))?;
    let s: u64 = partes[1]
        .parse()
        .map_err(|_| format!("tempo inválido: '{texto}'"))?;
    let f: u64 = partes[2]
        .parse()
        .map_err(|_| format!("tempo inválido: '{texto}'"))?;
    if s >= 60 || f >= 75 {
        return Err(format!("tempo fora do padrão no CUE: '{texto}'"));
    }
    // Aritmética conferida: minutos absurdos num CUE quebrado davam
    // panic de overflow (debug) ou tempo enrolado em silêncio (release).
    m.checked_mul(60)
        .and_then(|v| v.checked_add(s))
        .and_then(|v| v.checked_mul(75))
        .and_then(|v| v.checked_add(f))
        .ok_or_else(|| format!("tempo grande demais no CUE: '{texto}'"))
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
/// Teto para a folha CUE: ela é texto de poucas linhas; acima disso é
/// arquivo errado ou tentativa de fazer o programa engolir memória.
const MAXIMO_BYTES_CUE: u64 = 16 * 1024 * 1024;

fn decodificar_cue(conteudo: &[u8]) -> String {
    // CUE salvo pelo Bloco de Notas pode vir em UTF-16 com BOM.
    let (unidades, grande_primeiro): (Vec<u16>, bool) = if conteudo.starts_with(&[0xff, 0xfe]) {
        (
            conteudo[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            false,
        )
    } else if conteudo.starts_with(&[0xfe, 0xff]) {
        (
            conteudo[2..]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect(),
            true,
        )
    } else {
        // CUE antigo costuma ser Latin-1; perda mínima aceitável nos nomes.
        // O BOM UTF-8 inicial, se houver, não faz parte do primeiro comando.
        let sem_bom = conteudo
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(conteudo);
        return String::from_utf8_lossy(sem_bom).into_owned();
    };
    let _ = grande_primeiro;
    char::decode_utf16(unidades)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

pub fn ler_cue(caminho_cue: &Path) -> Resultado<Disco> {
    let meta = std::fs::metadata(caminho_cue)
        .map_err(|e| format!("não consegui ler '{}': {e}", caminho_cue.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "'{}' não é um arquivo comum (é pasta ou dispositivo?)",
            caminho_cue.display()
        ));
    }
    if meta.len() > MAXIMO_BYTES_CUE {
        return Err(format!(
            "'{}' tem {} bytes: grande demais para uma folha CUE (máximo {} bytes); é mesmo um .cue?",
            caminho_cue.display(),
            meta.len(),
            MAXIMO_BYTES_CUE
        ));
    }
    let mut arquivo_cue = File::open(caminho_cue)
        .map_err(|e| format!("não consegui ler '{}': {e}", caminho_cue.display()))?;
    let mut conteudo = Vec::new();
    // Lê no máximo o teto + 1 mesmo se o arquivo crescer depois do metadata.
    arquivo_cue
        .by_ref()
        .take(MAXIMO_BYTES_CUE + 1)
        .read_to_end(&mut conteudo)
        .map_err(|e| format!("não consegui ler '{}': {e}", caminho_cue.display()))?;
    if conteudo.len() as u64 > MAXIMO_BYTES_CUE {
        return Err(format!(
            "'{}' é grande demais para uma folha CUE",
            caminho_cue.display()
        ));
    }
    let texto = decodificar_cue(&conteudo);
    let pasta = caminho_cue.parent().unwrap_or_else(|| Path::new("."));

    let mut brutas: Vec<TrilhaBruta> = Vec::new();
    let mut arquivo_atual: Option<PathBuf> = None;
    let mut trilhas_no_arquivo_atual = 0usize;
    let mut avisos: Vec<String> = Vec::new();
    // Um CUE quebrado pode ter milhões de linhas estranhas: os avisos
    // são limitados para não inundar memória nem a tela de registro.
    let registrar_aviso = |avisos: &mut Vec<String>, aviso: String| {
        if avisos.len() < 50 {
            avisos.push(aviso);
        } else if avisos.len() == 50 {
            avisos.push("… outros avisos do CUE omitidos".to_string());
        }
    };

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
                let tipo_arquivo = resto
                    .split_whitespace()
                    .last()
                    .unwrap_or("")
                    .to_ascii_uppercase();
                if tipo_arquivo == "WAVE" || tipo_arquivo == "MP3" || tipo_arquivo == "AIFF" {
                    return Err(format!(
                        "arquivo '{nome}' é {tipo_arquivo}: só converto BIN binário (converta o áudio para BIN antes)"
                    ));
                }
                if arquivo_atual.is_some() && trilhas_no_arquivo_atual == 0 {
                    registrar_aviso(
                        &mut avisos,
                        format!("linha {}: FILE anterior sem nenhuma trilha", n_linha + 1),
                    );
                }
                arquivo_atual = Some(resolver_arquivo(pasta, &nome)?);
                trilhas_no_arquivo_atual = 0;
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
                if !(1..=99).contains(&numero) {
                    return Err(format!(
                        "linha {}: número de trilha inválido: {numero} (esperado de 1 a 99)",
                        n_linha + 1
                    ));
                }
                if let Some(anterior) = brutas.last() {
                    if numero <= anterior.numero {
                        return Err(format!(
                            "linha {}: trilha {numero} fora de ordem ou repetida (a anterior era a {})",
                            n_linha + 1,
                            anterior.numero
                        ));
                    }
                }
                let arquivo = arquivo_atual.clone().ok_or_else(|| {
                    format!("linha {}: TRACK antes de qualquer FILE", n_linha + 1)
                })?;
                trilhas_no_arquivo_atual += 1;
                brutas.push(TrilhaBruta {
                    numero,
                    tipo,
                    tamanho_setor: tamanho,
                    arquivo,
                    indice00: None,
                    indice01: None,
                    pregap_cmd: None,
                    postgap_cmd: None,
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
                    0 => {
                        if trilha.indice00.is_some() {
                            return Err(format!(
                                "linha {}: INDEX 00 repetido na trilha {}",
                                n_linha + 1,
                                trilha.numero
                            ));
                        }
                        if trilha.indice01.is_some() {
                            return Err(format!(
                                "linha {}: INDEX 00 depois do INDEX 01 na trilha {}",
                                n_linha + 1,
                                trilha.numero
                            ));
                        }
                        trilha.indice00 = Some(quadros)
                    }
                    1 => {
                        if trilha.indice01.is_some() {
                            return Err(format!(
                                "linha {}: INDEX 01 repetido na trilha {}",
                                n_linha + 1,
                                trilha.numero
                            ));
                        }
                        trilha.indice01 = Some(quadros)
                    }
                    _ => {} // sub-índices: ignorados, dados continuam na trilha
                }
            }
            "PREGAP" => {
                let quadros = tempo_para_quadros(resto)?;
                let trilha = brutas
                    .last_mut()
                    .ok_or_else(|| format!("linha {}: PREGAP fora de trilha", n_linha + 1))?;
                if trilha.pregap_cmd.is_some() {
                    return Err(format!(
                        "linha {}: PREGAP repetido na trilha {}",
                        n_linha + 1,
                        trilha.numero
                    ));
                }
                trilha.pregap_cmd = Some(quadros);
            }
            "POSTGAP" => {
                let quadros = tempo_para_quadros(resto)?;
                let trilha = brutas
                    .last_mut()
                    .ok_or_else(|| format!("linha {}: POSTGAP fora de trilha", n_linha + 1))?;
                if trilha.postgap_cmd.is_some() {
                    return Err(format!(
                        "linha {}: POSTGAP repetido na trilha {}",
                        n_linha + 1,
                        trilha.numero
                    ));
                }
                trilha.postgap_cmd = Some(quadros);
            }
            "REM" | "CATALOG" | "ISRC" | "PERFORMER" | "TITLE" | "SONGWRITER" | "FLAGS"
            | "CDTEXTFILE" => {}
            outro => {
                registrar_aviso(
                    &mut avisos,
                    format!("linha {}: comando CUE ignorado: {outro}", n_linha + 1),
                );
            }
        }
    }

    if brutas.is_empty() {
        return Err("a folha CUE não tem nenhuma trilha (TRACK)".to_string());
    }

    // Tamanho de cada arquivo em quadros. Todas as trilhas de um mesmo
    // BIN têm de usar o mesmo tamanho de setor: misturar (ex.: MODE1/2048
    // e AUDIO no mesmo arquivo) fazia as contas de posição saírem erradas
    // em silêncio e a leitura estourar o fim do arquivo no meio.
    let mut tamanhos: HashMap<PathBuf, u64> = HashMap::new();
    let mut setores: HashMap<PathBuf, usize> = HashMap::new();
    for b in &brutas {
        if let Some(&setor) = setores.get(&b.arquivo) {
            if setor != b.tamanho_setor {
                return Err(format!(
                    "trilha {}: setor de {} bytes, mas outra trilha do mesmo arquivo '{}' usa setor de {setor} bytes; um BIN só pode ter um tamanho de setor",
                    b.numero,
                    b.tamanho_setor,
                    b.arquivo.display()
                ));
            }
            continue;
        }
        setores.insert(b.arquivo.clone(), b.tamanho_setor);
        let meta = std::fs::metadata(&b.arquivo)
            .map_err(|e| format!("não consegui abrir '{}': {e}", b.arquivo.display()))?;
        if !meta.is_file() {
            return Err(format!(
                "'{}' não é um arquivo comum (é pasta ou dispositivo?)",
                b.arquivo.display()
            ));
        }
        let bytes = meta.len();
        if bytes == 0 {
            return Err(format!("'{}' está vazio (0 bytes)", b.arquivo.display()));
        }
        if bytes % b.tamanho_setor as u64 != 0 {
            registrar_aviso(
                &mut avisos,
                format!(
                    "'{}' tem {bytes} bytes, que não é múltiplo do setor de {}: o resto final será ignorado",
                    b.arquivo.display(),
                    b.tamanho_setor
                ),
            );
        }
        tamanhos.insert(b.arquivo.clone(), bytes / b.tamanho_setor as u64);
    }

    let mut trilhas: Vec<Trilha> = Vec::new();
    for (i, b) in brutas.iter().enumerate() {
        let indice01 = b
            .indice01
            .ok_or_else(|| format!("trilha {} sem INDEX 01", b.numero))?;
        let (inicio, pregap, pregap_fisico) = if let Some(i00) = b.indice00 {
            if i00 > indice01 {
                return Err(format!("trilha {}: INDEX 00 depois do INDEX 01", b.numero));
            }
            if b.pregap_cmd.is_some() {
                registrar_aviso(
                    &mut avisos,
                    format!(
                        "trilha {}: comando PREGAP ignorado porque ela já tem INDEX 00 (pregap físico)",
                        b.numero
                    ),
                );
            }
            (i00, indice01 - i00, true)
        } else if let Some(pregap_cmd) = b.pregap_cmd.filter(|&p| p > 0) {
            (indice01, pregap_cmd, false)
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
        let quadros_arquivo = tamanhos[&b.arquivo];
        if fim > quadros_arquivo {
            return Err(format!(
                "trilha {}: o início da próxima trilha (quadro {fim}) passa do fim de '{}' ({quadros_arquivo} quadros): BIN truncado ou CUE de outro disco",
                b.numero,
                b.arquivo.display()
            ));
        }
        if fim <= indice01 {
            // Inclui o caso pregap físico maior que a trilha (INDEX 01
            // além do fim): antes isso passava e o ISO subtraía pregap
            // de quadros com underflow (panic em debug, volta absurda
            // em release).
            return Err(format!(
                "trilha {} sem dados depois do INDEX 01 (INDEX 01 no quadro {indice01}, trilha termina no quadro {fim}, arquivo tem {quadros_arquivo} quadros): BIN truncado ou CUE de outro disco",
                b.numero
            ));
        }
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
            postgap: b.postgap_cmd.unwrap_or(0),
        });
    }

    Ok(Disco { trilhas, avisos })
}

fn resolver_arquivo(pasta: &Path, nome: &str) -> Resultado<PathBuf> {
    // CUE feito no Windows pode trazer barras invertidas.
    let nome_limpo = nome.replace('\\', "/");
    let candidato = pasta.join(&nome_limpo);
    if candidato.is_file() {
        return Ok(candidato);
    }
    // Tenta só o nome do arquivo, e depois sem diferenciar maiúsculas.
    let base = Path::new(&nome_limpo)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| nome_limpo.clone());
    let candidato2 = pasta.join(&base);
    if candidato2.is_file() {
        return Ok(candidato2);
    }
    if let Ok(entradas) = std::fs::read_dir(pasta) {
        for entrada in entradas.flatten() {
            if entrada
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(&base)
                && entrada.path().is_file()
            {
                return Ok(entrada.path());
            }
        }
    }
    if candidato.exists() || candidato2.exists() {
        return Err(format!(
            "arquivo do CUE '{nome}' existe mas não é um arquivo comum (é pasta?)"
        ));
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
        validar_disco(&disco)?;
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
            let arquivo = self
                .arquivos
                .get_mut(&trilha.arquivo)
                .ok_or_else(|| format!("arquivo da trilha {} não foi aberto", trilha.numero))?;
            let deslocamento = trilha
                .inicio_no_arquivo
                .checked_add(posicao)
                .and_then(|q| q.checked_mul(trilha.tamanho_setor as u64))
                .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?;
            arquivo
                .seek(SeekFrom::Start(deslocamento))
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
    if !combinacao_valida(trilha.tipo, trilha.tamanho_setor) {
        return Err(format!(
            "trilha {}: setor de {} bytes não combina com o tipo {}",
            trilha.numero,
            trilha.tamanho_setor,
            trilha.tipo.nome_chd()
        ));
    }
    let deslocamento = trilha
        .inicio_no_arquivo
        .checked_add(quadro)
        .and_then(|q| q.checked_mul(trilha.tamanho_setor as u64))
        .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?;
    let mut arquivo = File::open(&trilha.arquivo)
        .map_err(|e| format!("não consegui abrir '{}': {e}", trilha.arquivo.display()))?;
    if !arquivo.metadata().map(|m| m.is_file()).unwrap_or(false) {
        return Err(format!(
            "'{}' não é um arquivo comum (é pasta ou dispositivo?)",
            trilha.arquivo.display()
        ));
    }
    arquivo
        .seek(SeekFrom::Start(deslocamento))
        .map_err(|e| format!("erro de leitura em '{}': {e}", trilha.arquivo.display()))?;
    let mut setor = vec![0u8; trilha.tamanho_setor];
    arquivo.read_exact(&mut setor).map_err(|e| {
        format!(
            "erro de leitura em '{}' no quadro {quadro} da trilha {} (arquivo truncado?): {e}",
            trilha.arquivo.display(),
            trilha.numero
        )
    })?;
    Ok(setor)
}
