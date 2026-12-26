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

/// Texto vindo de arquivo não confiável (CUE, metadado de CHD) pronto
/// para exibição: caracteres de controle viram `?`. Sem isto, um ESC
/// plantado no CUE/CHD injetava sequência ANSI no terminal de quem
/// roda `info`/`info-chd` (o metadado e o rótulo ISO já eram tratados;
/// comando CUE desconhecido, nome de FILE, tag de metadado e codec
/// do cabeçalho não eram).
pub(crate) fn texto_seguro(texto: &str) -> String {
    texto
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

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

/// Origem dos dados da trilha: BIN binário (estável) ou arquivo de
/// áudio WAVE/MP3 decodificado (experimental, atrás de opção).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum OrigemTrilha {
    #[default]
    Binario,
    Wave,
    Mp3,
}

impl OrigemTrilha {
    pub fn eh_audio_arquivo(&self) -> bool {
        !matches!(self, OrigemTrilha::Binario)
    }
    pub fn nome(&self) -> &'static str {
        match self {
            OrigemTrilha::Binario => "BIN",
            OrigemTrilha::Wave => "WAVE (experimental)",
            OrigemTrilha::Mp3 => "MP3 (experimental)",
        }
    }
}

/// Como tratar o subcanal (96 bytes por quadro) ao gravar o CHD.
/// `Preservar` é o caminho estável e padrão; `Gerar` e `Descartar`
/// são opções experimentais explícitas do usuário.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ModoSubcanal {
    /// Real quando o BIN vem em 2448; zeros (NONE) quando não vem.
    #[default]
    Preservar,
    /// Gera subcanal Q/P sintético a partir da estrutura das trilhas.
    /// Não é o subcanal original do disco: é uma reconstrução declarada.
    Gerar,
    /// Zera o subcanal mesmo se o BIN trouxer um real (NONE).
    Descartar,
}

impl ModoSubcanal {
    pub fn nome(&self) -> &'static str {
        match self {
            ModoSubcanal::Preservar => "preservar (estável)",
            ModoSubcanal::Gerar => "gerar (experimental)",
            ModoSubcanal::Descartar => "descartar (experimental)",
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
    pub origem: OrigemTrilha,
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

/// Teto de quadros de um disco (e de pregap/postgap) na conversão.
pub(crate) const MAXIMO_QUADROS_DISCO: u64 = 16_000_000;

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
    if disco.total_quadros() > MAXIMO_QUADROS_DISCO {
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
        if trilha.origem.eh_audio_arquivo()
            && (trilha.tipo != TipoTrilha::Audio || trilha.tamanho_setor != 2352)
        {
            return Err(format!(
                "trilha {}: arquivo {} só pode ser trilha AUDIO",
                trilha.numero,
                trilha.origem.nome()
            ));
        }
        if trilha.quadros == 0 {
            return Err(format!("trilha {} sem nenhum quadro", trilha.numero));
        }
        // Pregap virtual/postgap absurdos (PREGAP 999999:00:00 no CUE)
        // iam parar no metadado do CHD: nenhum CD tem gap de 59 horas,
        // e ferramenta nenhuma aceita isso de volta.
        if trilha.pregap > MAXIMO_QUADROS_DISCO || trilha.postgap > MAXIMO_QUADROS_DISCO {
            return Err(format!(
                "trilha {}: pregap de {} e postgap de {} quadros: grande demais para um CD; o CUE é mesmo deste disco?",
                trilha.numero, trilha.pregap, trilha.postgap
            ));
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

/// Os dois caminhos apontam para o mesmo arquivo? Resolve links
/// simbólicos e `.`/`..`; no Unix compara também dispositivo+inode,
/// o que pega link físico (hardlink) e volume que não diferencia
/// maiúsculas montado no Linux — a saída renomeada por cima de um
/// hardlink da entrada substituía a entrada sem aviso.
pub fn mesmo_arquivo(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) {
            if ma.dev() == mb.dev() && ma.ino() == mb.ino() {
                return true;
            }
        }
    }
    let (a, b) = (caminho_comparavel(a), caminho_comparavel(b));
    if a == b {
        return true;
    }
    // Windows e macOS (APFS comum) não diferenciam maiúsculas no nome.
    #[cfg(any(windows, target_os = "macos"))]
    {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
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
/// Cria o arquivo parcial ao lado do destino com `create_new`
/// (O_EXCL): o nome é previsível (`.nome.parcial-<pid>`), então um
/// link simbólico plantado nesse nome numa pasta compartilhada era
/// seguido pelo `File::create` e a conversão sobrescrevia o arquivo
/// apontado pelo link, entregando a saída como link para a vítima.
/// Com O_EXCL, nome já existente (link ou arquivo) só faz tentar o
/// próximo sufixo; nunca se escreve através de link plantado.
pub(crate) fn criar_parcial(destino: &Path) -> Resultado<(PathBuf, File)> {
    // Nome do parcial truncado: destino com nome perto do limite do
    // sistema de arquivos (255 bytes) + ".parcial-<pid>" estourava o
    // limite e a conversão falhava com "File name too long" num
    // destino válido. O nome final continua sendo o do destino.
    let nome: String = destino
        .file_name()
        .ok_or_else(|| format!("caminho de saída inválido: '{}'", destino.display()))?
        .to_string_lossy()
        .chars()
        .take(80)
        .collect();
    let pasta = match destino.parent() {
        Some(pasta) if !pasta.as_os_str().is_empty() => pasta.to_path_buf(),
        _ => PathBuf::from("."),
    };
    for tentativa in 0..1000u32 {
        let parcial = if tentativa == 0 {
            format!(".{nome}.parcial-{}", std::process::id())
        } else {
            format!(".{nome}.parcial-{}-{tentativa}", std::process::id())
        };
        let caminho = pasta.join(parcial);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&caminho)
        {
            Ok(arquivo) => return Ok((caminho, arquivo)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "não consegui criar o arquivo temporário '{}': {e}",
                    caminho.display()
                ))
            }
        }
    }
    Err(format!(
        "não consegui criar arquivo temporário ao lado de '{}': nomes demais já existem",
        destino.display()
    ))
}

pub(crate) fn concluir_parcial(parcial: &Path, destino: &Path) -> Resultado<()> {
    // Preserva as permissões do arquivo substituído: sem isto, um
    // destino 0600 virava 0644 (umask do parcial) a cada conversão.
    // Link simbólico no destino é substituído como link (o rename não
    // segue o link), então as permissões do alvo não se aplicam.
    if let Ok(meta) = std::fs::symlink_metadata(destino) {
        if !meta.file_type().is_symlink() {
            let _ = std::fs::set_permissions(parcial, meta.permissions());
        }
    }
    std::fs::rename(parcial, destino).map_err(|e| {
        let _ = std::fs::remove_file(parcial);
        format!("não consegui gravar '{}': {e}", destino.display())
    })
}

struct TrilhaBruta {
    /// Seção FILE do CUE: o mesmo arquivo pode aparecer em seções
    /// separadas (cada uma recomeça do INDEX 00:00:00), e trilhas de
    /// seções diferentes não delimitam umas às outras.
    secao: usize,
    origem: OrigemTrilha,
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
    // Sanitizado uma vez: o texto vai para as mensagens de erro e um
    // ESC plantado no tempo injetava ANSI no terminal.
    let texto = texto_seguro(texto);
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
    let texto = texto_seguro(texto);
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
        // O BOM UTF-8 inicial, se houver, não faz parte do primeiro comando.
        let sem_bom = conteudo
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(conteudo);
        return match std::str::from_utf8(sem_bom) {
            Ok(texto) => texto.to_string(),
            // CUE antigo costuma ser Latin-1 (Windows-1252 nos acentos
            // usuais do português): decodificar byte a byte preserva o
            // nome do BIN ("jogo ção.bin"); from_utf8_lossy trocava o
            // acento por U+FFFD e o arquivo não era encontrado.
            Err(_) => sem_bom.iter().map(|&b| b as char).collect(),
        };
    };
    let _ = grande_primeiro;
    char::decode_utf16(unidades)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

pub fn ler_cue(caminho_cue: &Path) -> Resultado<Disco> {
    ler_cue_com_opcoes(caminho_cue, false)
}

/// `aceitar_audio_experimental`: permite FILE WAVE/MP3 no CUE
/// (experimental, desligado por padrão; sem ele o comportamento é o
/// estável de sempre: recusa com motivo).
pub fn ler_cue_com_opcoes(
    caminho_cue: &Path,
    aceitar_audio_experimental: bool,
) -> Resultado<Disco> {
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
    // Cache de resolução de FILE: um CUE com centenas de milhares de
    // linhas FILE repetindo o mesmo nome (com caixa diferente da do
    // arquivo) varria a pasta inteira a cada linha.
    let mut cache_arquivos: HashMap<String, PathBuf> = HashMap::new();
    let mut arquivo_atual: Option<(PathBuf, OrigemTrilha, usize)> = None;
    let mut proxima_secao = 0usize;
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
                let nome_exibicao = texto_seguro(&nome);
                let tipo_arquivo = resto
                    .split_whitespace()
                    .last()
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let origem = match tipo_arquivo.as_str() {
                    "WAVE" => OrigemTrilha::Wave,
                    "MP3" => OrigemTrilha::Mp3,
                    "AIFF" => {
                        return Err(format!(
                            "arquivo '{nome_exibicao}' é AIFF: não suportado (WAVE/MP3 são a opção experimental; BIN é o caminho estável)"
                        ));
                    }
                    _ => OrigemTrilha::Binario,
                };
                if origem.eh_audio_arquivo() && !aceitar_audio_experimental {
                    return Err(format!(
                        "arquivo '{nome_exibicao}' é {tipo_arquivo}: aceitar WAVE/MP3 no CUE é experimental e está desligado (ligue a opção experimental de áudio no CUE, ou converta o áudio para BIN)"
                    ));
                }
                if origem.eh_audio_arquivo() {
                    registrar_aviso(
                        &mut avisos,
                        format!(
                            "experimental: '{nome_exibicao}' ({tipo_arquivo}) será decodificado para áudio de CD 44,1 kHz estéreo"
                        ),
                    );
                }
                if arquivo_atual.is_some() && trilhas_no_arquivo_atual == 0 {
                    registrar_aviso(
                        &mut avisos,
                        format!("linha {}: FILE anterior sem nenhuma trilha", n_linha + 1),
                    );
                }
                let resolvido = match cache_arquivos.get(&nome) {
                    Some(caminho) => caminho.clone(),
                    None => {
                        let caminho = resolver_arquivo(pasta, &nome)?;
                        cache_arquivos.insert(nome.clone(), caminho.clone());
                        caminho
                    }
                };
                arquivo_atual = Some((resolvido, origem, proxima_secao));
                proxima_secao += 1;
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
                let (arquivo, origem, secao) = arquivo_atual.clone().ok_or_else(|| {
                    format!("linha {}: TRACK antes de qualquer FILE", n_linha + 1)
                })?;
                if origem.eh_audio_arquivo() && tipo != TipoTrilha::Audio {
                    return Err(format!(
                        "linha {}: arquivo {} só pode conter trilha AUDIO",
                        n_linha + 1,
                        origem.nome()
                    ));
                }
                trilhas_no_arquivo_atual += 1;
                brutas.push(TrilhaBruta {
                    secao,
                    origem,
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
                    format!(
                        "linha {}: comando CUE ignorado: {}",
                        n_linha + 1,
                        texto_seguro(outro)
                    ),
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
    let mut tamanhos: HashMap<(PathBuf, OrigemTrilha), u64> = HashMap::new();
    let mut setores: HashMap<(PathBuf, OrigemTrilha), usize> = HashMap::new();
    for b in &brutas {
        if let Some(&setor) = setores.get(&(b.arquivo.clone(), b.origem)) {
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
        setores.insert((b.arquivo.clone(), b.origem), b.tamanho_setor);
        if b.origem.eh_audio_arquivo() {
            // Decodifica uma vez aqui para saber a duração em quadros;
            // erro de decodificação aparece já na leitura do CUE.
            let amostras = crate::audio::carregar_audio(&b.arquivo, b.origem == OrigemTrilha::Mp3)?;
            let quadros = crate::audio::quadros_do_audio(&amostras);
            if quadros == 0 {
                return Err(format!(
                    "'{}' não tem áudio aproveitável",
                    b.arquivo.display()
                ));
            }
            tamanhos.insert((b.arquivo.clone(), b.origem), quadros);
            continue;
        }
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
        tamanhos.insert(
            (b.arquivo.clone(), b.origem),
            bytes / b.tamanho_setor as u64,
        );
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
            .find(|p| p.secao == b.secao)
            .map(|p| p.indice00.unwrap_or_else(|| p.indice01.unwrap_or(0)))
            .unwrap_or_else(|| tamanhos[&(b.arquivo.clone(), b.origem)]);
        let quadros_arquivo = tamanhos[&(b.arquivo.clone(), b.origem)];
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
            tamanho_setor: if b.origem.eh_audio_arquivo() {
                2352
            } else {
                b.tamanho_setor
            },
            arquivo: b.arquivo.clone(),
            inicio_no_arquivo: inicio,
            quadros: fim - inicio,
            pregap,
            pregap_fisico,
            postgap: b.postgap_cmd.unwrap_or(0),
            origem: b.origem,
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
    // BIN gravado com nome em bytes Latin-1 no disco (Linux antigo):
    // o nome decodificado do CUE é Unicode; tenta também a forma em
    // bytes Latin-1, que é como o arquivo realmente se chama lá.
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        if base.chars().any(|c| (c as u32) > 127) && base.chars().all(|c| (c as u32) <= 255) {
            let bytes: Vec<u8> = base.chars().map(|c| c as u8).collect();
            let candidato3 = pasta.join(std::ffi::OsString::from_vec(bytes));
            if candidato3.is_file() {
                return Ok(candidato3);
            }
        }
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
            "arquivo do CUE '{}' existe mas não é um arquivo comum (é pasta?)",
            texto_seguro(nome)
        ));
    }
    Err(format!(
        "arquivo do CUE não encontrado: '{}' (procurei em '{}')",
        texto_seguro(nome),
        pasta.display()
    ))
}

/// Lê os quadros do disco em ordem, já no formato CHD (2448 bytes/quadro),
/// incluindo o alinhamento de cada trilha a múltiplo de 4 quadros.
pub struct LeitorQuadros {
    disco: Disco,
    arquivos: HashMap<PathBuf, File>,
    audios: HashMap<(PathBuf, OrigemTrilha), Vec<i16>>,
    modo_subcanal: ModoSubcanal,
    trilha_atual: usize,
    quadro_na_trilha: u64,
    /// Base do tempo absoluto de cada trilha no disco (sem o lead-in
    /// de 150 quadros): soma pregaps virtuais, quadros e postgaps das
    /// trilhas anteriores. O preenchimento de alinhamento do CHD não
    /// é tempo de disco e não entra na conta.
    bases_absolutas: Vec<u64>,
}

impl LeitorQuadros {
    pub fn novo(disco: Disco) -> Resultado<Self> {
        Self::novo_com_subcanal(disco, ModoSubcanal::Preservar)
    }

    pub fn novo_com_subcanal(disco: Disco, modo_subcanal: ModoSubcanal) -> Resultado<Self> {
        validar_disco(&disco)?;
        let mut arquivos: HashMap<PathBuf, File> = HashMap::new();
        let mut audios: HashMap<(PathBuf, OrigemTrilha), Vec<i16>> = HashMap::new();
        for t in &disco.trilhas {
            if t.origem.eh_audio_arquivo() {
                if let std::collections::hash_map::Entry::Vacant(e) =
                    audios.entry((t.arquivo.clone(), t.origem))
                {
                    let amostras =
                        crate::audio::carregar_audio(&t.arquivo, t.origem == OrigemTrilha::Mp3)?;
                    e.insert(amostras);
                }
            } else if !arquivos.contains_key(&t.arquivo) {
                let f = File::open(&t.arquivo)
                    .map_err(|e| format!("não consegui abrir '{}': {e}", t.arquivo.display()))?;
                arquivos.insert(t.arquivo.clone(), f);
            }
        }
        let mut bases_absolutas = Vec::with_capacity(disco.trilhas.len());
        let mut base = 0u64;
        for t in &disco.trilhas {
            bases_absolutas.push(base);
            let pregap_virtual = if t.pregap_fisico { 0 } else { t.pregap };
            base = base
                .saturating_add(pregap_virtual)
                .saturating_add(t.quadros)
                .saturating_add(t.postgap);
        }
        Ok(LeitorQuadros {
            disco,
            arquivos,
            audios,
            modo_subcanal,
            trilha_atual: 0,
            quadro_na_trilha: 0,
            bases_absolutas,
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
            let pregap_virtual = if trilha.pregap_fisico {
                0
            } else {
                trilha.pregap
            };
            let absoluto = self.bases_absolutas[self.trilha_atual]
                .saturating_add(pregap_virtual)
                .saturating_add(posicao);
            let mut quadro = [0u8; BYTES_QUADRO];
            if posicao >= trilha.quadros {
                if self.modo_subcanal == ModoSubcanal::Gerar {
                    quadro[BYTES_SETOR..]
                        .copy_from_slice(&gerar_subcanal(&trilha, posicao, absoluto));
                }
                return Ok(Some(quadro)); // alinhamento da trilha: zeros
            }
            let mut setor = vec![0u8; trilha.tamanho_setor];
            if trilha.origem.eh_audio_arquivo() {
                // Setor de áudio a partir do PCM decodificado (experimental).
                let amostras = self
                    .audios
                    .get(&(trilha.arquivo.clone(), trilha.origem))
                    .ok_or_else(|| {
                        format!("áudio da trilha {} não foi carregado", trilha.numero)
                    })?;
                let inicio_amostra = trilha
                    .inicio_no_arquivo
                    .checked_add(posicao)
                    .and_then(|q| q.checked_mul(crate::audio::AMOSTRAS_POR_QUADRO as u64))
                    .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?
                    as usize;
                for i in 0..crate::audio::AMOSTRAS_POR_QUADRO * 2 {
                    let amostra = inicio_amostra
                        .checked_mul(2)
                        .and_then(|base| amostras.get(base + i))
                        .copied()
                        .unwrap_or(0);
                    setor[i * 2..i * 2 + 2].copy_from_slice(&amostra.to_le_bytes());
                }
            } else {
                let arquivo = self
                    .arquivos
                    .get_mut(&trilha.arquivo)
                    .ok_or_else(|| format!("arquivo da trilha {} não foi aberto", trilha.numero))?;
                let deslocamento = trilha
                    .inicio_no_arquivo
                    .checked_add(posicao)
                    .and_then(|q| q.checked_mul(trilha.tamanho_setor as u64))
                    .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?;
                arquivo.seek(SeekFrom::Start(deslocamento)).map_err(|e| {
                    format!("erro de leitura em '{}': {e}", trilha.arquivo.display())
                })?;
                arquivo.read_exact(&mut setor).map_err(|e| {
                    format!("erro de leitura em '{}': {e}", trilha.arquivo.display())
                })?;
            }
            let uteis = trilha.tipo.bytes_uteis();
            quadro[..uteis].copy_from_slice(&setor[..uteis]);
            if trilha.tipo == TipoTrilha::Audio {
                // No CHD, cada amostra de áudio de 16 bits fica com os
                // bytes trocados (ordem do MAME); a extração desfaz.
                for par in quadro[..BYTES_SETOR].chunks_exact_mut(2) {
                    par.swap(0, 1);
                }
            }
            match self.modo_subcanal {
                ModoSubcanal::Preservar => {
                    if trilha.tem_subcanal() {
                        quadro[BYTES_SETOR..].copy_from_slice(&setor[BYTES_SETOR..BYTES_QUADRO]);
                    }
                }
                ModoSubcanal::Gerar => {
                    quadro[BYTES_SETOR..]
                        .copy_from_slice(&gerar_subcanal(&trilha, posicao, absoluto));
                }
                ModoSubcanal::Descartar => {}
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
    if trilha.origem.eh_audio_arquivo() {
        let amostras =
            crate::audio::carregar_audio(&trilha.arquivo, trilha.origem == OrigemTrilha::Mp3)?;
        let mut setor = vec![0u8; BYTES_SETOR];
        let inicio = trilha
            .inicio_no_arquivo
            .checked_add(quadro)
            .and_then(|q| q.checked_mul(crate::audio::AMOSTRAS_POR_QUADRO as u64))
            .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?
            as usize;
        for i in 0..crate::audio::AMOSTRAS_POR_QUADRO * 2 {
            let amostra = inicio
                .checked_mul(2)
                .and_then(|base| amostras.get(base + i))
                .copied()
                .unwrap_or(0);
            setor[i * 2..i * 2 + 2].copy_from_slice(&amostra.to_le_bytes());
        }
        return Ok(setor);
    }
    let deslocamento = trilha
        .inicio_no_arquivo
        .checked_add(quadro)
        .and_then(|q| q.checked_mul(trilha.tamanho_setor as u64))
        .ok_or_else(|| format!("trilha {}: posição grande demais", trilha.numero))?;
    // Arquivo comum conferido ANTES de abrir: abrir um FIFO trava o
    // processo esperando quem escreva nele.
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
    let mut arquivo = File::open(&trilha.arquivo)
        .map_err(|e| format!("não consegui abrir '{}': {e}", trilha.arquivo.display()))?;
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

fn bcd(valor: u64) -> u8 {
    let v = valor.min(99);
    (((v / 10) << 4) | (v % 10)) as u8
}

fn msf_bcd(quadros: u64) -> [u8; 3] {
    [
        bcd(quadros / 4500),
        bcd((quadros / 75) % 60),
        bcd(quadros % 75),
    ]
}

/// Subcanal sintético (experimental): canal P (pausa no pregap) e
/// canal Q de posição (controle/ADR, trilha, índice, tempo relativo e
/// absoluto em BCD, CRC-16 do Q invertido, como no padrão), canais
/// R–W zerados. É reconstrução a partir da estrutura do CUE, NÃO o
/// subcanal original gravado no disco.
pub fn gerar_subcanal(trilha: &Trilha, posicao_na_trilha: u64, quadro_absoluto: u64) -> [u8; 96] {
    let no_pregap = trilha.pregap_fisico && posicao_na_trilha < trilha.pregap;
    let indice: u8 = if no_pregap { 0 } else { 1 };
    let relativo = if no_pregap {
        trilha.pregap - posicao_na_trilha
    } else if trilha.pregap_fisico {
        posicao_na_trilha - trilha.pregap
    } else {
        posicao_na_trilha
    };
    // Tempo absoluto do disco começa em 00:02:00 (150 quadros).
    let absoluto = quadro_absoluto + 150;
    // Controle do Q (4 bits): 0b0000 áudio, 0b0100 dados. Os valores
    // antigos (0x01/0x41 já deslocados) geravam 0x11 nos dois casos.
    let controle: u8 = if trilha.tipo == TipoTrilha::Audio {
        0
    } else {
        4
    };
    let mut q = [0u8; 12];
    q[0] = (controle << 4) | 0x01; // controle + ADR=1 (posição)
    q[1] = bcd(trilha.numero as u64);
    q[2] = bcd(indice as u64);
    q[3..6].copy_from_slice(&msf_bcd(relativo));
    q[6] = 0;
    q[7..10].copy_from_slice(&msf_bcd(absoluto));
    let crc = crate::hash::crc16_ccitt_parcial(0, &q[..10]) ^ 0xffff;
    q[10] = (crc >> 8) as u8;
    q[11] = crc as u8;
    // Intercala P (bit 7) e Q (bit 6) nos 96 bytes crus.
    let mut saida = [0u8; 96];
    for i in 0..96 {
        let bit_p = if no_pregap { 0x80 } else { 0 };
        let bit_q = (q[i / 8] >> (7 - (i % 8))) & 1;
        saida[i] = bit_p | (bit_q << 6);
    }
    saida
}
