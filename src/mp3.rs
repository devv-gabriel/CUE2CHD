//! Decodificador MP3 (MPEG-1/2/2.5, Layer III) próprio, sem dependências.
//!
//! Implementação escrita a partir da especificação do formato
//! (ISO/IEC 11172-3 e 13818-3): cabeçalho de quadro, informação lateral,
//! reservatório de bits, fatores de escala (MPEG-1 com `scfsi` e LSF com
//! partições), Huffman (tabelas de pares e quádruplas), requantização,
//! estéreo MS e de intensidade, reordenação, redução de alias, IMDCT com
//! sobreposição e banco de filtros polifásico de síntese de 32 subbandas.
//! As tabelas numéricas são as tabelas padrão do formato (bandas de fator
//! de escala, códigos de Huffman, janela de síntese D); nenhum código de
//! terceiros foi copiado.
//!
//! Cobertura e limites honestos:
//! - Suporta: MPEG-1 (32/44,1/48 kHz), MPEG-2 (16/22,05/24 kHz) e
//!   MPEG-2.5 (8/11,025/12 kHz), mono, estéreo, dual channel e joint
//!   stereo (MS e intensidade), CBR e VBR, quadros com ou sem CRC
//!   (o CRC não é verificado), blocos longos, curtos, mistos e de
//!   transição (start/stop), reservatório de bits entre quadros.
//! - Ignora: tags ID3v1/ID3v2 (inclusive rodapé da v2.4), bytes de lixo
//!   entre quadros (ressincroniza procurando o próximo quadro válido),
//!   ênfase, copyright e bits privados. Um quadro inicial Xing/Info é
//!   decodificado para manter o estado, mas suas amostras são descartadas
//!   (é um quadro de metadados, não de áudio).
//! - Recusa com erro claro: Layer I/II, "free format" (índice de bitrate
//!   0), versão reservada, mudança de taxa de amostragem ou de canais no
//!   meio do fluxo, e dados sem nenhum quadro Layer III válido.
//! - Quadros corrompidos ou sem reservatório suficiente (ex.: logo após
//!   um corte no meio do arquivo) viram silêncio no lugar, mantendo a
//!   duração e a sincronia dos quadros seguintes, em vez de abortar tudo.
//! - Remove o atraso/enchimento do codificador quando o quadro
//!   Xing/Info traz a tag LAME/Lavc com delay/padding (corte gapless,
//!   como o ffmpeg faz); sem a tag, a saída tem 1152 amostras por
//!   canal por quadro MPEG-1 (576 no LSF), menos o quadro Xing/Info
//!   inicial quando presente. Duração acima de 2 horas é recusada
//!   durante a decodificação (quadros mínimos repetidos expandiam
//!   sem teto e abortavam por falta de memória).
//! - Estéreo de intensidade e blocos mistos estão implementados conforme
//!   a especificação, mas não foram validados contra um codificador real
//!   (LAME e shine, disponíveis no ambiente de teste, não emitiram esses
//!   recursos nos arquivos gerados); o restante foi validado contra o
//!   ffmpeg com correlação ~1,0. Na intensidade LSF, a posição ilegal é
//!   tratada como >= 31, o que pode divergir em partições estreitas.
//! - A conversão para 44,1 kHz estéreo usa reamostragem linear simples,
//!   sem filtro anti-alias: adequada para taxas próximas ou múltiplas
//!   exatas (22,05/11,025 kHz), audivelmente inferior a um reamostrador
//!   polifásico em taxas como 48 kHz com conteúdo agudo forte.

/// Decodifica um fluxo MP3 completo para PCM i16 intercalado.
///
/// Retorna `(taxa_de_amostragem_hz, canais, amostras)`, com `canais`
/// valendo 1 (mono) ou 2. As amostras vêm intercaladas por quadro de
/// amostra: `L, R, L, R, ...` no estéreo.
pub fn decodificar_mp3(dados: &[u8]) -> Result<(u32, u16, Vec<i16>), String> {
    let mut decodificador = Decodificador::novo();
    decodificador.decodificar(dados)
}

/// Decodifica MP3 e entrega PCM i16 estéreo a 44 100 Hz (formato de CD).
///
/// Mono é duplicado nos dois canais. Taxas diferentes de 44,1 kHz passam
/// por reamostragem linear (interpolação entre amostras vizinhas, sem
/// filtro anti-alias; ver o limite documentado no topo do módulo). A
/// duração é preservada: o número de quadros de saída é
/// `round(quadros_de_entrada * 44100 / taxa_de_entrada)`.
pub fn decodificar_mp3_para_pcm_44100_estereo(dados: &[u8]) -> Result<Vec<i16>, String> {
    let (taxa, canais, amostras) = decodificar_mp3(dados)?;
    Ok(reamostrar_para_44100_estereo(taxa, canais, &amostras))
}

/// Reamostragem linear para 44,1 kHz estéreo (mono duplicado).
fn reamostrar_para_44100_estereo(taxa: u32, canais: u16, amostras: &[i16]) -> Vec<i16> {
    let canais = canais.max(1) as usize;
    let quadros_entrada = amostras.len() / canais;
    if quadros_entrada == 0 {
        return Vec::new();
    }
    let quadros_saida = ((quadros_entrada as u64 * 44_100) + (taxa as u64 / 2)) / taxa as u64;
    let mut saida = Vec::with_capacity(quadros_saida as usize * 2);
    let passo = taxa as f64 / 44_100.0;
    for i in 0..quadros_saida as usize {
        let posicao = i as f64 * passo;
        let indice = posicao.floor() as usize;
        let fracao = (posicao - indice as f64) as f32;
        let proximo = (indice + 1).min(quadros_entrada - 1);
        for canal in 0..2 {
            let canal_fonte = canal.min(canais - 1);
            let a = amostras[indice * canais + canal_fonte] as f32;
            let b = amostras[proximo * canais + canal_fonte] as f32;
            saida.push((a + (b - a) * fracao).round().clamp(-32768.0, 32767.0) as i16);
        }
    }
    saida
}

// ---------------------------------------------------------------------------
// Cabeçalho de quadro
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Versao {
    Mpeg1,
    Mpeg2,
    Mpeg25,
}

impl Versao {
    fn eh_lsf(self) -> bool {
        self != Versao::Mpeg1
    }
    fn granulos_por_quadro(self) -> usize {
        if self.eh_lsf() {
            1
        } else {
            2
        }
    }
    fn amostras_por_quadro(self) -> usize {
        if self.eh_lsf() {
            576
        } else {
            1152
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Cabecalho {
    versao: Versao,
    taxa: u32,
    /// Índice na tabela de bandas: 0..2 MPEG-1, 3..5 MPEG-2, 6..8 MPEG-2.5.
    indice_taxa: usize,
    bitrate_bps: u32,
    preenchimento: bool,
    tem_crc: bool,
    /// 0 estéreo, 1 joint stereo, 2 dual channel, 3 mono.
    modo_canal: u8,
    /// Extensão do joint stereo: bit0 = intensidade, bit1 = MS.
    extensao_modo: u8,
}

impl Cabecalho {
    fn canais(&self) -> usize {
        if self.modo_canal == 3 {
            1
        } else {
            2
        }
    }
    fn tamanho_quadro(&self) -> usize {
        let coeficiente = if self.versao.eh_lsf() { 72 } else { 144 };
        coeficiente * self.bitrate_bps as usize / self.taxa as usize + self.preenchimento as usize
    }
    fn tamanho_info_lateral(&self) -> usize {
        match (self.versao.eh_lsf(), self.canais()) {
            (false, 1) => 17,
            (false, _) => 32,
            (true, 1) => 9,
            (true, _) => 17,
        }
    }
    fn intensidade_ligada(&self) -> bool {
        self.modo_canal == 1 && self.extensao_modo & 0b01 != 0
    }
    fn ms_ligado(&self) -> bool {
        self.modo_canal == 1 && self.extensao_modo & 0b10 != 0
    }
}

/// Resultado da tentativa de ler um cabeçalho numa posição.
enum LeituraCabecalho {
    Valido(Cabecalho),
    /// Não há sincronismo aqui.
    SemSincronismo,
    /// Há sincronismo, mas é algo que recusamos (Layer I/II, free format…).
    Recusado(&'static str),
}

const BITRATES_MPEG1_L3: [u32; 16] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
];
const BITRATES_LSF_L3: [u32; 16] = [
    0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
];
const TAXAS: [[u32; 3]; 3] = [
    [44_100, 48_000, 32_000], // MPEG-1
    [22_050, 24_000, 16_000], // MPEG-2
    [11_025, 12_000, 8_000],  // MPEG-2.5
];

fn ler_cabecalho(dados: &[u8], pos: usize) -> LeituraCabecalho {
    if pos + 4 > dados.len() {
        return LeituraCabecalho::SemSincronismo;
    }
    let b = &dados[pos..pos + 4];
    if b[0] != 0xFF || b[1] & 0xE0 != 0xE0 {
        return LeituraCabecalho::SemSincronismo;
    }
    let versao = match (b[1] >> 3) & 0b11 {
        0b11 => Versao::Mpeg1,
        0b10 => Versao::Mpeg2,
        0b00 => Versao::Mpeg25,
        _ => return LeituraCabecalho::Recusado("versão MPEG reservada"),
    };
    match (b[1] >> 1) & 0b11 {
        0b01 => {} // Layer III
        0b10 => return LeituraCabecalho::Recusado("Layer II não suportado (só Layer III/MP3)"),
        0b11 => return LeituraCabecalho::Recusado("Layer I não suportado (só Layer III/MP3)"),
        _ => return LeituraCabecalho::Recusado("layer reservada"),
    }
    let tem_crc = b[1] & 0b1 == 0;
    let indice_bitrate = (b[2] >> 4) as usize;
    if indice_bitrate == 0 {
        return LeituraCabecalho::Recusado("MP3 \"free format\" (bitrate livre) não suportado");
    }
    if indice_bitrate == 15 {
        return LeituraCabecalho::SemSincronismo;
    }
    let indice_taxa_bruto = ((b[2] >> 2) & 0b11) as usize;
    if indice_taxa_bruto == 3 {
        return LeituraCabecalho::SemSincronismo;
    }
    let linha_versao = match versao {
        Versao::Mpeg1 => 0,
        Versao::Mpeg2 => 1,
        Versao::Mpeg25 => 2,
    };
    let taxa = TAXAS[linha_versao][indice_taxa_bruto];
    let bitrate_kbps = if versao.eh_lsf() {
        BITRATES_LSF_L3[indice_bitrate]
    } else {
        BITRATES_MPEG1_L3[indice_bitrate]
    };
    let cabecalho = Cabecalho {
        versao,
        taxa,
        indice_taxa: linha_versao * 3 + indice_taxa_bruto,
        bitrate_bps: bitrate_kbps * 1000,
        preenchimento: b[2] & 0b10 != 0,
        tem_crc,
        modo_canal: b[3] >> 6,
        extensao_modo: (b[3] >> 4) & 0b11,
    };
    // Quadro precisa caber cabeçalho + CRC + informação lateral + algo.
    let minimo = 4 + cabecalho.tem_crc as usize * 2 + cabecalho.tamanho_info_lateral();
    if cabecalho.tamanho_quadro() <= minimo {
        return LeituraCabecalho::SemSincronismo;
    }
    LeituraCabecalho::Valido(cabecalho)
}

/// Se houver uma tag ID3v2 em `pos`, devolve a posição logo após ela.
fn pular_id3v2(dados: &[u8], pos: usize) -> Option<usize> {
    if dados.len() < pos + 10 || &dados[pos..pos + 3] != b"ID3" {
        return None;
    }
    let flags = dados[pos + 5];
    let tamanho = ((dados[pos + 6] as usize & 0x7F) << 21)
        | ((dados[pos + 7] as usize & 0x7F) << 14)
        | ((dados[pos + 8] as usize & 0x7F) << 7)
        | (dados[pos + 9] as usize & 0x7F);
    let mut fim = pos + 10 + tamanho;
    if flags & 0x10 != 0 {
        fim += 10; // rodapé da ID3v2.4
    }
    Some(fim.min(dados.len()))
}

// ---------------------------------------------------------------------------
// Leitor de bits (MSB primeiro, como no fluxo MPEG)
// ---------------------------------------------------------------------------

struct LeitorBits<'a> {
    dados: &'a [u8],
    /// Posição absoluta em bits dentro de `dados`.
    posicao: usize,
}

impl<'a> LeitorBits<'a> {
    fn novo(dados: &'a [u8], byte_inicial: usize) -> Self {
        LeitorBits {
            dados,
            posicao: byte_inicial * 8,
        }
    }
    fn ler(&mut self, n: u32) -> u32 {
        let mut valor = 0u32;
        for _ in 0..n {
            valor = (valor << 1) | self.ler_bit();
        }
        valor
    }
    fn ler_bit(&mut self) -> u32 {
        let byte = self.posicao / 8;
        let bit = if byte < self.dados.len() {
            (self.dados[byte] >> (7 - (self.posicao % 8))) & 1
        } else {
            0 // além do fim: zeros (o chamador limita pelo part2_3_length)
        };
        self.posicao += 1;
        bit as u32
    }
}

// ---------------------------------------------------------------------------
// Tabelas padrão do formato: bandas de fator de escala
// ---------------------------------------------------------------------------

/// Início de cada banda longa (22 bandas + fim em 576), por índice de taxa
/// (44,1 / 48 / 32 / 22,05 / 24 / 16 / 11,025 / 12 / 8 kHz).
const BANDAS_LONGAS: [[usize; 23]; 9] = [
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342,
        418, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330,
        384, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448,
        550, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464,
        540, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570,
        572, 574, 576,
    ],
];

/// Início de cada banda curta dentro de uma janela (13 bandas + fim em
/// 192), por índice de taxa.
const BANDAS_CURTAS: [[usize; 14]; 9] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
    [0, 4, 8, 12, 18, 24, 32, 42, 56, 74, 100, 132, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 136, 180, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 8, 16, 24, 36, 52, 72, 96, 124, 160, 162, 164, 166, 192],
];

/// Pré-ênfase somada aos fatores de escala longos quando `preflag` está ativo.
const PRETAB: [i32; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
];

/// (slen1, slen2) do MPEG-1 por `scalefac_compress`.
const SLEN_MPEG1: [(u32, u32); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];

/// Quantos fatores de escala cada partição LSF cobre, por tabela de
/// partição (0..2 normal, 3..5 canal direito em intensidade) e tipo de
/// bloco [longo, curto, misto].
const PARTICOES_LSF: [[[usize; 4]; 3]; 6] = [
    [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
    [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
    [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
    [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
    [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
    [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
];

// ---------------------------------------------------------------------------
// Informação lateral e fatores de escala
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct InfoGranulo {
    part2_3_length: usize,
    big_values: usize,
    global_gain: i32,
    scalefac_compress: u32,
    /// 0 normal, 1 start, 2 curto, 3 stop.
    tipo_bloco: u8,
    misto: bool,
    comutacao_janela: bool,
    tabela_select: [usize; 3],
    ganho_subbloco: [i32; 3],
    region0_count: usize,
    region1_count: usize,
    preflag: bool,
    scalefac_scale: bool,
    count1_tabela: usize,
}

struct InfoLateral {
    main_data_begin: usize,
    scfsi: [[bool; 4]; 2],
    /// [granulo][canal]
    granulos: [[InfoGranulo; 2]; 2],
}

fn ler_info_lateral(cab: &Cabecalho, dados: &[u8]) -> InfoLateral {
    let mut leitor = LeitorBits::novo(dados, 0);
    let canais = cab.canais();
    let main_data_begin = if cab.versao.eh_lsf() {
        leitor.ler(8) as usize
    } else {
        leitor.ler(9) as usize
    };
    let bits_privados = match (cab.versao.eh_lsf(), canais) {
        (false, 1) => 5,
        (false, _) => 3,
        (true, 1) => 1,
        (true, _) => 2,
    };
    leitor.ler(bits_privados);
    let mut scfsi = [[false; 4]; 2];
    if !cab.versao.eh_lsf() {
        for canal in 0..canais {
            for grupo in 0..4 {
                scfsi[canal][grupo] = leitor.ler_bit() == 1;
            }
        }
    }
    let mut granulos = [[InfoGranulo::default(); 2]; 2];
    for gr in 0..cab.versao.granulos_por_quadro() {
        for canal in 0..canais {
            let mut info = InfoGranulo::default();
            info.part2_3_length = leitor.ler(12) as usize;
            info.big_values = leitor.ler(9) as usize;
            info.global_gain = leitor.ler(8) as i32;
            info.scalefac_compress = if cab.versao.eh_lsf() {
                leitor.ler(9)
            } else {
                leitor.ler(4)
            };
            info.comutacao_janela = leitor.ler_bit() == 1;
            if info.comutacao_janela {
                info.tipo_bloco = leitor.ler(2) as u8;
                info.misto = leitor.ler_bit() == 1;
                info.tabela_select[0] = leitor.ler(5) as usize;
                info.tabela_select[1] = leitor.ler(5) as usize;
                for ganho in info.ganho_subbloco.iter_mut() {
                    *ganho = leitor.ler(3) as i32;
                }
            } else {
                info.tipo_bloco = 0;
                for tabela in info.tabela_select.iter_mut() {
                    *tabela = leitor.ler(5) as usize;
                }
                info.region0_count = leitor.ler(4) as usize;
                info.region1_count = leitor.ler(3) as usize;
            }
            if !cab.versao.eh_lsf() {
                info.preflag = leitor.ler_bit() == 1;
            }
            info.scalefac_scale = leitor.ler_bit() == 1;
            info.count1_tabela = leitor.ler_bit() as usize;
            granulos[gr][canal] = info;
        }
    }
    InfoLateral {
        main_data_begin,
        scfsi,
        granulos,
    }
}

/// Fatores de escala de um granulo/canal, separados por tipo de banda.
/// Em bloco misto, a parte longa cobre as primeiras subbandas e a curta,
/// as bandas curtas a partir da banda 3.
#[derive(Clone, Copy, Default)]
struct FatoresEscala {
    /// Bandas longas 0..21 (a 21 não é transmitida; vale 0).
    longo: [i32; 22],
    /// Bandas curtas [banda 0..12][janela 0..2] (a 12 não é transmitida).
    curto: [[i32; 3]; 13],
}

/// Quantas bandas longas a parte longa de um bloco misto cobre:
/// 8 no MPEG-1 (36 linhas), 6 no LSF (36 linhas; 72 linhas a 8 kHz,
/// onde são 4 subbandas longas em vez de 2).
fn bandas_longas_misto(cab: &Cabecalho) -> usize {
    if cab.versao.eh_lsf() {
        6
    } else {
        8
    }
}

/// Linhas cobertas pela parte longa de um bloco misto (2 subbandas,
/// 4 a 8 kHz).
fn linhas_longas_misto(cab: &Cabecalho) -> usize {
    if cab.taxa == 8_000 {
        72
    } else {
        36
    }
}

fn ler_fatores_escala(
    cab: &Cabecalho,
    info: &InfoGranulo,
    canal: usize,
    granulo: usize,
    scfsi: &[[bool; 4]; 2],
    anteriores: &FatoresEscala,
    leitor: &mut LeitorBits,
) -> FatoresEscala {
    let mut fatores = FatoresEscala::default();
    let curto = info.tipo_bloco == 2;
    if !cab.versao.eh_lsf() {
        let (slen1, slen2) = SLEN_MPEG1[(info.scalefac_compress & 0xF) as usize];
        if !curto {
            // Longo: bandas 0..10 com slen1, 11..20 com slen2; no segundo
            // granulo, grupos marcados no scfsi reutilizam o primeiro.
            const GRUPOS: [(usize, usize); 4] = [(0, 6), (6, 11), (11, 16), (16, 21)];
            for (grupo, &(inicio, fim)) in GRUPOS.iter().enumerate() {
                let reutilizar = granulo == 1 && scfsi[canal][grupo];
                for banda in inicio..fim {
                    fatores.longo[banda] = if reutilizar {
                        anteriores.longo[banda]
                    } else {
                        leitor.ler(if banda < 11 { slen1 } else { slen2 }) as i32
                    };
                }
            }
        } else if info.misto {
            for banda in 0..8 {
                fatores.longo[banda] = leitor.ler(slen1) as i32;
            }
            for banda in 3..12 {
                let slen = if banda < 6 { slen1 } else { slen2 };
                for janela in 0..3 {
                    fatores.curto[banda][janela] = leitor.ler(slen) as i32;
                }
            }
        } else {
            for banda in 0..12 {
                let slen = if banda < 6 { slen1 } else { slen2 };
                for janela in 0..3 {
                    fatores.curto[banda][janela] = leitor.ler(slen) as i32;
                }
            }
        }
        return fatores;
    }

    // LSF: scalefac_compress de 9 bits vira até 4 comprimentos (slen) e
    // uma tabela de partição. No canal direito com intensidade ligada, o
    // valor é dividido por 2 (o bit baixo escolhe o passo da intensidade)
    // e valem as partições 3..5.
    let intensidade_direita = canal == 1 && cab.intensidade_ligada();
    let c = info.scalefac_compress;
    let (slens, particao): ([u32; 4], usize) = if intensidade_direita {
        let c = c / 2;
        if c < 180 {
            ([c / 36, (c % 36) / 6, c % 6, 0], 3)
        } else if c < 244 {
            let c = c - 180;
            ([(c >> 4) & 3, (c >> 2) & 3, c & 3, 0], 4)
        } else {
            let c = c - 244;
            ([c / 3, c % 3, 0, 0], 5)
        }
    } else if c < 400 {
        ([(c >> 4) / 5, (c >> 4) % 5, (c % 16) >> 2, c % 4], 0)
    } else if c < 500 {
        let c = c - 400;
        ([(c >> 2) / 5, (c >> 2) % 5, c % 4, 0], 1)
    } else {
        let c = c - 500;
        ([c / 3, c % 3, 0, 0], 2)
    };
    let tipo = if curto && info.misto {
        2
    } else if curto {
        1
    } else {
        0
    };
    let contagens = PARTICOES_LSF[particao][tipo];
    // Lista sequencial de destinos na ordem transmitida.
    let mut destinos: Vec<DestinoFator> = Vec::with_capacity(39);
    if tipo == 0 {
        for banda in 0..21 {
            destinos.push(DestinoFator::Longo(banda));
        }
    } else if tipo == 2 {
        for banda in 0..bandas_longas_misto(cab) {
            destinos.push(DestinoFator::Longo(banda));
        }
        // Partição 2 (misto) cobre 15+18=33: as 6 longas mais 9 bandas
        // curtas x 3 janelas a partir da banda 3... exceto que a contagem
        // 15 inclui 6 longas + 9 curtas (bandas 3..5 x 3 janelas).
        for banda in 3..12 {
            for janela in 0..3 {
                destinos.push(DestinoFator::Curto(banda, janela));
            }
        }
    } else {
        for banda in 0..12 {
            for janela in 0..3 {
                destinos.push(DestinoFator::Curto(banda, janela));
            }
        }
    }
    let mut indice = 0usize;
    for (parte, &quantidade) in contagens.iter().enumerate() {
        for _ in 0..quantidade {
            if indice >= destinos.len() {
                break;
            }
            let valor = leitor.ler(slens[parte]) as i32;
            match destinos[indice] {
                DestinoFator::Longo(banda) => fatores.longo[banda] = valor,
                DestinoFator::Curto(banda, janela) => fatores.curto[banda][janela] = valor,
            }
            indice += 1;
        }
    }
    fatores
}

#[derive(Clone, Copy)]
enum DestinoFator {
    Longo(usize),
    Curto(usize, usize),
}

/// `preflag` efetivo: no LSF ele não é transmitido; vale 1 quando
/// scalefac_compress está na faixa 500..511 (e não é o canal de
/// intensidade, que usa outra partição).
fn preflag_efetivo(cab: &Cabecalho, info: &InfoGranulo, canal: usize) -> bool {
    if !cab.versao.eh_lsf() {
        info.preflag
    } else {
        !(canal == 1 && cab.intensidade_ligada()) && info.scalefac_compress >= 500
    }
}

// ---------------------------------------------------------------------------
// Tabelas de Huffman padrão (ISO/IEC 11172-3, tabela B.7)
// ---------------------------------------------------------------------------
//
// Cada tabela de pares é guardada como árvore de decodificação compacta:
// começa-se na primeira entrada; entrada negativa significa "leia um bit;
// se for 1, pule para frente o módulo da entrada" (e avance uma posição);
// entrada >= 0 é o valor decodificado, `x * 16 + y`. É exatamente o
// conjunto de códigos da tabela B.7, só com outra disposição em memória.

const HUFF_1: &[i16] = &[-5, -3, -1, 17, 1, 16, 0];
const HUFF_2: &[i16] = &[
    -15, -11, -9, -5, -3, -1, 34, 2, 18, -1, 33, 32, 17, -1, 1, 16, 0,
];
const HUFF_3: &[i16] = &[
    -13, -11, -9, -5, -3, -1, 34, 2, 18, -1, 33, 32, 16, 17, -1, 1, 0,
];
const HUFF_5: &[i16] = &[
    -29, -25, -23, -15, -7, -5, -3, -1, 51, 35, 50, 49, -3, -1, 19, 3, -1, 48, 34, -3, -1, 18, 33,
    -1, 2, 32, 17, -1, 1, 16, 0,
];
const HUFF_6: &[i16] = &[
    -25, -19, -13, -9, -5, -3, -1, 51, 3, 35, -1, 50, 48, -1, 19, 49, -3, -1, 34, 2, 18, -3, -1,
    33, 32, 1, -1, 17, -1, 16, 0,
];
const HUFF_7: &[i16] = &[
    -69, -65, -57, -39, -29, -17, -11, -7, -3, -1, 85, 69, -1, 84, 83, -1, 53, 68, -3, -1, 37, 82,
    21, -5, -1, 81, -1, 5, 52, -1, 80, -1, 67, 51, -5, -3, -1, 36, 66, 20, -1, 65, 64, -11, -7, -3,
    -1, 4, 35, -1, 50, 3, -1, 19, 49, -3, -1, 48, 34, 18, -5, -1, 33, -1, 2, 32, 17, -1, 1, 16, 0,
];
const HUFF_8: &[i16] = &[
    -65, -63, -59, -45, -31, -19, -13, -7, -5, -3, -1, 85, 84, 69, 83, -3, -1, 53, 68, 37, -3, -1,
    82, 5, 21, -5, -1, 81, -1, 52, 67, -3, -1, 80, 51, 36, -5, -3, -1, 66, 20, 65, -3, -1, 4, 64,
    -1, 35, 50, -9, -7, -3, -1, 19, 49, -1, 3, 48, 34, -1, 2, 32, -1, 18, 33, 17, -3, -1, 1, 16, 0,
];
const HUFF_9: &[i16] = &[
    -63, -53, -41, -29, -19, -11, -5, -3, -1, 85, 69, 53, -1, 83, -1, 84, 5, -3, -1, 68, 37, -1,
    82, 21, -3, -1, 81, 52, -1, 67, -1, 80, 4, -7, -3, -1, 36, 66, -1, 51, 64, -1, 20, 65, -5, -3,
    -1, 35, 50, 19, -1, 49, -1, 3, 48, -5, -3, -1, 34, 2, 18, -1, 33, 32, -3, -1, 17, 1, -1, 16, 0,
];
const HUFF_10: &[i16] = &[
    -125, -121, -111, -83, -55, -35, -21, -13, -7, -3, -1, 119, 103, -1, 118, 87, -3, -1, 117, 102,
    71, -3, -1, 116, 86, -1, 101, 55, -9, -3, -1, 115, 70, -3, -1, 85, 84, 99, -1, 39, 114, -11,
    -5, -3, -1, 100, 7, 112, -1, 98, -1, 69, 53, -5, -1, 6, -1, 83, 68, 23, -17, -5, -1, 113, -1,
    54, 38, -5, -3, -1, 37, 82, 21, -1, 81, -1, 52, 67, -3, -1, 22, 97, -1, 96, -1, 5, 80, -19,
    -11, -7, -3, -1, 36, 66, -1, 51, 4, -1, 20, 65, -3, -1, 64, 35, -1, 50, 3, -3, -1, 19, 49, -1,
    48, 34, -7, -3, -1, 18, 33, -1, 2, 32, 17, -1, 1, 16, 0,
];
const HUFF_11: &[i16] = &[
    -121, -113, -89, -59, -43, -27, -17, -7, -3, -1, 119, 103, -1, 118, 117, -3, -1, 102, 71, -1,
    116, -1, 87, 85, -5, -3, -1, 86, 101, 55, -1, 115, 70, -9, -7, -3, -1, 69, 84, -1, 53, 83, 39,
    -1, 114, -1, 100, 7, -5, -1, 113, -1, 23, 112, -3, -1, 54, 99, -1, 96, -1, 68, 37, -13, -7, -5,
    -3, -1, 82, 5, 21, 98, -3, -1, 38, 6, 22, -5, -1, 97, -1, 81, 52, -5, -1, 80, -1, 67, 51, -1,
    36, 66, -15, -11, -7, -3, -1, 20, 65, -1, 4, 64, -1, 35, 50, -1, 19, 49, -5, -3, -1, 3, 48, 34,
    33, -5, -1, 18, -1, 2, 32, 17, -3, -1, 1, 16, 0,
];
const HUFF_12: &[i16] = &[
    -115, -99, -73, -45, -27, -17, -9, -5, -3, -1, 119, 103, 118, -1, 87, 117, -3, -1, 102, 71, -1,
    116, 101, -3, -1, 86, 55, -3, -1, 115, 85, 39, -7, -3, -1, 114, 70, -1, 100, 23, -5, -1, 113,
    -1, 7, 112, -1, 54, 99, -13, -9, -3, -1, 69, 84, -1, 68, -1, 6, 5, -1, 38, 98, -5, -1, 97, -1,
    22, 96, -3, -1, 53, 83, -1, 37, 82, -17, -7, -3, -1, 21, 81, -1, 52, 67, -5, -3, -1, 80, 4, 36,
    -1, 66, 20, -3, -1, 51, 65, -1, 35, 50, -11, -7, -5, -3, -1, 64, 3, 48, 19, -1, 49, 34, -1, 18,
    33, -7, -5, -3, -1, 2, 32, 0, 17, -1, 1, 16,
];
const HUFF_13: &[i16] = &[
    -509, -503, -475, -405, -333, -265, -205, -153, -115, -83, -53, -35, -21, -13, -9, -7, -5, -3,
    -1, 254, 252, 253, 237, 255, -1, 239, 223, -3, -1, 238, 207, -1, 222, 191, -9, -3, -1, 251,
    206, -1, 220, -1, 175, 233, -1, 236, 221, -9, -5, -3, -1, 250, 205, 190, -1, 235, 159, -3, -1,
    249, 234, -1, 189, 219, -17, -9, -3, -1, 143, 248, -1, 204, -1, 174, 158, -5, -1, 142, -1, 127,
    126, 247, -5, -1, 218, -1, 173, 188, -3, -1, 203, 246, 111, -15, -7, -3, -1, 232, 95, -1, 157,
    217, -3, -1, 245, 231, -1, 172, 187, -9, -3, -1, 79, 244, -3, -1, 202, 230, 243, -1, 63, -1,
    141, 216, -21, -9, -3, -1, 47, 242, -3, -1, 110, 156, 15, -5, -3, -1, 201, 94, 171, -3, -1,
    125, 215, 78, -11, -5, -3, -1, 200, 214, 62, -1, 185, -1, 155, 170, -1, 31, 241, -23, -13, -5,
    -1, 240, -1, 186, 229, -3, -1, 228, 140, -1, 109, 227, -5, -1, 226, -1, 46, 14, -1, 30, 225,
    -15, -7, -3, -1, 224, 93, -1, 213, 124, -3, -1, 199, 77, -1, 139, 184, -7, -3, -1, 212, 154,
    -1, 169, 108, -1, 198, 61, -37, -21, -9, -5, -3, -1, 211, 123, 45, -1, 210, 29, -5, -1, 183,
    -1, 92, 197, -3, -1, 153, 122, 195, -7, -5, -3, -1, 167, 151, 75, 209, -3, -1, 13, 208, -1,
    138, 168, -11, -7, -3, -1, 76, 196, -1, 107, 182, -1, 60, 44, -3, -1, 194, 91, -3, -1, 181,
    137, 28, -43, -23, -11, -5, -1, 193, -1, 152, 12, -1, 192, -1, 180, 106, -5, -3, -1, 166, 121,
    59, -1, 179, -1, 136, 90, -11, -5, -1, 43, -1, 165, 105, -1, 164, -1, 120, 135, -5, -1, 148,
    -1, 119, 118, 178, -11, -3, -1, 27, 177, -3, -1, 11, 176, -1, 150, 74, -7, -3, -1, 58, 163, -1,
    89, 149, -1, 42, 162, -47, -23, -9, -3, -1, 26, 161, -3, -1, 10, 104, 160, -5, -3, -1, 134, 73,
    147, -3, -1, 57, 88, -1, 133, 103, -9, -3, -1, 41, 146, -3, -1, 87, 117, 56, -5, -1, 131, -1,
    102, 71, -3, -1, 116, 86, -1, 101, 115, -11, -3, -1, 25, 145, -3, -1, 9, 144, -1, 72, 132, -7,
    -5, -1, 114, -1, 70, 100, 40, -1, 130, 24, -41, -27, -11, -5, -3, -1, 55, 39, 23, -1, 113, -1,
    85, 7, -7, -3, -1, 112, 54, -1, 99, 69, -3, -1, 84, 38, -1, 98, 53, -5, -1, 129, -1, 8, 128,
    -3, -1, 22, 97, -1, 6, 96, -13, -9, -5, -3, -1, 83, 68, 37, -1, 82, 5, -1, 21, 81, -7, -3, -1,
    52, 67, -1, 80, 36, -3, -1, 66, 51, 20, -19, -11, -5, -1, 65, -1, 4, 64, -3, -1, 35, 50, 19,
    -3, -1, 49, 3, -1, 48, 34, -3, -1, 18, 33, -1, 2, 32, -3, -1, 17, 1, 16, 0,
];
const HUFF_15: &[i16] = &[
    -495, -445, -355, -263, -183, -115, -77, -43, -27, -13, -7, -3, -1, 255, 239, -1, 254, 223, -1,
    238, -1, 253, 207, -7, -3, -1, 252, 222, -1, 237, 191, -1, 251, -1, 206, 236, -7, -3, -1, 221,
    175, -1, 250, 190, -3, -1, 235, 205, -1, 220, 159, -15, -7, -3, -1, 249, 234, -1, 189, 219, -3,
    -1, 143, 248, -1, 204, 158, -7, -3, -1, 233, 127, -1, 247, 173, -3, -1, 218, 188, -1, 111, -1,
    174, 15, -19, -11, -3, -1, 203, 246, -3, -1, 142, 232, -1, 95, 157, -3, -1, 245, 126, -1, 231,
    172, -9, -3, -1, 202, 187, -3, -1, 217, 141, 79, -3, -1, 244, 63, -1, 243, 216, -33, -17, -9,
    -3, -1, 230, 47, -1, 242, -1, 110, 240, -3, -1, 31, 241, -1, 156, 201, -7, -3, -1, 94, 171, -1,
    186, 229, -3, -1, 125, 215, -1, 78, 228, -15, -7, -3, -1, 140, 200, -1, 62, 109, -3, -1, 214,
    227, -1, 155, 185, -7, -3, -1, 46, 170, -1, 226, 30, -5, -1, 225, -1, 14, 224, -1, 93, 213,
    -45, -25, -13, -7, -3, -1, 124, 199, -1, 77, 139, -1, 212, -1, 184, 154, -7, -3, -1, 169, 108,
    -1, 198, 61, -1, 211, 210, -9, -5, -3, -1, 45, 13, 29, -1, 123, 183, -5, -1, 209, -1, 92, 208,
    -1, 197, 138, -17, -7, -3, -1, 168, 76, -1, 196, 107, -5, -1, 182, -1, 153, 12, -1, 60, 195,
    -9, -3, -1, 122, 167, -1, 166, -1, 192, 11, -1, 194, -1, 44, 91, -55, -29, -15, -7, -3, -1,
    181, 28, -1, 137, 152, -3, -1, 193, 75, -1, 180, 106, -5, -3, -1, 59, 121, 179, -3, -1, 151,
    136, -1, 43, 90, -11, -5, -1, 178, -1, 165, 27, -1, 177, -1, 176, 105, -7, -3, -1, 150, 74, -1,
    164, 120, -3, -1, 135, 58, 163, -17, -7, -3, -1, 89, 149, -1, 42, 162, -3, -1, 26, 161, -3, -1,
    10, 160, 104, -7, -3, -1, 134, 73, -1, 148, 57, -5, -1, 147, -1, 119, 9, -1, 88, 133, -53, -29,
    -13, -7, -3, -1, 41, 103, -1, 118, 146, -1, 145, -1, 25, 144, -7, -3, -1, 72, 132, -1, 87, 117,
    -3, -1, 56, 131, -1, 102, 71, -7, -3, -1, 40, 130, -1, 24, 129, -7, -3, -1, 116, 8, -1, 128,
    86, -3, -1, 101, 55, -1, 115, 70, -17, -7, -3, -1, 39, 114, -1, 100, 23, -3, -1, 85, 113, -3,
    -1, 7, 112, 54, -7, -3, -1, 99, 69, -1, 84, 38, -3, -1, 98, 22, -3, -1, 6, 96, 53, -33, -19,
    -9, -5, -1, 97, -1, 83, 68, -1, 37, 82, -3, -1, 21, 81, -3, -1, 5, 80, 52, -7, -3, -1, 67, 36,
    -1, 66, 51, -1, 65, -1, 20, 4, -9, -3, -1, 35, 50, -3, -1, 64, 3, 19, -3, -1, 49, 48, 34, -9,
    -7, -3, -1, 18, 33, -1, 2, 32, 17, -3, -1, 1, 16, 0,
];
const HUFF_16: &[i16] = &[
    -509, -503, -461, -323, -103, -37, -27, -15, -7, -3, -1, 239, 254, -1, 223, 253, -3, -1, 207,
    252, -1, 191, 251, -5, -1, 175, -1, 250, 159, -3, -1, 249, 248, 143, -7, -3, -1, 127, 247, -1,
    111, 246, 255, -9, -5, -3, -1, 95, 245, 79, -1, 244, 243, -53, -1, 240, -1, 63, -29, -19, -13,
    -7, -5, -1, 206, -1, 236, 221, 222, -1, 233, -1, 234, 217, -1, 238, -1, 237, 235, -3, -1, 190,
    205, -3, -1, 220, 219, 174, -11, -5, -1, 204, -1, 173, 218, -3, -1, 126, 172, 202, -5, -3, -1,
    201, 125, 94, 189, 242, -93, -5, -3, -1, 47, 15, 31, -1, 241, -49, -25, -13, -5, -1, 158, -1,
    188, 203, -3, -1, 142, 232, -1, 157, 231, -7, -3, -1, 187, 141, -1, 216, 110, -1, 230, 156,
    -13, -7, -3, -1, 171, 186, -1, 229, 215, -1, 78, -1, 228, 140, -3, -1, 200, 62, -1, 109, -1,
    214, 155, -19, -11, -5, -3, -1, 185, 170, 225, -1, 212, -1, 184, 169, -5, -1, 123, -1, 183,
    208, 227, -7, -3, -1, 14, 224, -1, 93, 213, -3, -1, 124, 199, -1, 77, 139, -75, -45, -27, -13,
    -7, -3, -1, 154, 108, -1, 198, 61, -3, -1, 92, 197, 13, -7, -3, -1, 138, 168, -1, 153, 76, -3,
    -1, 182, 122, 60, -11, -5, -3, -1, 91, 137, 28, -1, 192, -1, 152, 121, -1, 226, -1, 46, 30,
    -15, -7, -3, -1, 211, 45, -1, 210, 209, -5, -1, 59, -1, 151, 136, 29, -7, -3, -1, 196, 107, -1,
    195, 167, -1, 44, -1, 194, 181, -23, -13, -7, -3, -1, 193, 12, -1, 75, 180, -3, -1, 106, 166,
    179, -5, -3, -1, 90, 165, 43, -1, 178, 27, -13, -5, -1, 177, -1, 11, 176, -3, -1, 105, 150, -1,
    74, 164, -5, -3, -1, 120, 135, 163, -3, -1, 58, 89, 42, -97, -57, -33, -19, -11, -5, -3, -1,
    149, 104, 161, -3, -1, 134, 119, 148, -5, -3, -1, 73, 87, 103, 162, -5, -1, 26, -1, 10, 160,
    -3, -1, 57, 147, -1, 88, 133, -9, -3, -1, 41, 146, -3, -1, 118, 9, 25, -5, -1, 145, -1, 144,
    72, -3, -1, 132, 117, -1, 56, 131, -21, -11, -5, -3, -1, 102, 40, 130, -3, -1, 71, 116, 24, -3,
    -1, 129, 128, -3, -1, 8, 86, 55, -9, -5, -1, 115, -1, 101, 70, -1, 39, 114, -5, -3, -1, 100,
    85, 7, 23, -23, -13, -5, -1, 113, -1, 112, 54, -3, -1, 99, 69, -1, 84, 38, -3, -1, 98, 22, -1,
    97, -1, 6, 96, -9, -5, -1, 83, -1, 53, 68, -1, 37, 82, -1, 81, -1, 21, 5, -33, -23, -13, -7,
    -3, -1, 52, 67, -1, 80, 36, -3, -1, 66, 51, 20, -5, -1, 65, -1, 4, 64, -1, 35, 50, -3, -1, 19,
    49, -3, -1, 3, 48, 34, -3, -1, 18, 33, -1, 2, 32, -3, -1, 17, 1, 16, 0,
];
const HUFF_24: &[i16] = &[
    -451, -117, -43, -25, -15, -7, -3, -1, 239, 254, -1, 223, 253, -3, -1, 207, 252, -1, 191, 251,
    -5, -1, 250, -1, 175, 159, -1, 249, 248, -9, -5, -3, -1, 143, 127, 247, -1, 111, 246, -3, -1,
    95, 245, -1, 79, 244, -71, -7, -3, -1, 63, 243, -1, 47, 242, -5, -1, 241, -1, 31, 240, -25, -9,
    -1, 15, -3, -1, 238, 222, -1, 237, 206, -7, -3, -1, 236, 221, -1, 190, 235, -3, -1, 205, 220,
    -1, 174, 234, -15, -7, -3, -1, 189, 219, -1, 204, 158, -3, -1, 233, 173, -1, 218, 188, -7, -3,
    -1, 203, 142, -1, 232, 157, -3, -1, 217, 126, -1, 231, 172, 255, -235, -143, -77, -45, -25,
    -15, -7, -3, -1, 202, 187, -1, 141, 216, -5, -3, -1, 14, 224, 13, 230, -5, -3, -1, 110, 156,
    201, -1, 94, 186, -9, -5, -1, 229, -1, 171, 125, -1, 215, 228, -3, -1, 140, 200, -3, -1, 78,
    46, 62, -15, -7, -3, -1, 109, 214, -1, 227, 155, -3, -1, 185, 170, -1, 226, 30, -7, -3, -1,
    225, 93, -1, 213, 124, -3, -1, 199, 77, -1, 139, 184, -31, -15, -7, -3, -1, 212, 154, -1, 169,
    108, -3, -1, 198, 61, -1, 211, 45, -7, -3, -1, 210, 29, -1, 123, 183, -3, -1, 209, 92, -1, 197,
    138, -17, -7, -3, -1, 168, 153, -1, 76, 196, -3, -1, 107, 182, -3, -1, 208, 12, 60, -7, -3, -1,
    195, 122, -1, 167, 44, -3, -1, 194, 91, -1, 181, 28, -57, -35, -19, -7, -3, -1, 137, 152, -1,
    193, 75, -5, -3, -1, 192, 11, 59, -3, -1, 176, 10, 26, -5, -1, 180, -1, 106, 166, -3, -1, 121,
    151, -3, -1, 160, 9, 144, -9, -3, -1, 179, 136, -3, -1, 43, 90, 178, -7, -3, -1, 165, 27, -1,
    177, 105, -1, 150, 164, -17, -9, -5, -3, -1, 74, 120, 135, -1, 58, 163, -3, -1, 89, 149, -1,
    42, 162, -7, -3, -1, 161, 104, -1, 134, 119, -3, -1, 73, 148, -1, 57, 147, -63, -31, -15, -7,
    -3, -1, 88, 133, -1, 41, 103, -3, -1, 118, 146, -1, 25, 145, -7, -3, -1, 72, 132, -1, 87, 117,
    -3, -1, 56, 131, -1, 102, 40, -17, -7, -3, -1, 130, 24, -1, 71, 116, -5, -1, 129, -1, 8, 128,
    -1, 86, 101, -7, -5, -1, 23, -1, 7, 112, 115, -3, -1, 55, 39, 114, -15, -7, -3, -1, 70, 100,
    -1, 85, 113, -3, -1, 54, 99, -1, 69, 84, -7, -3, -1, 38, 98, -1, 22, 97, -5, -3, -1, 6, 96, 53,
    -1, 83, 68, -51, -37, -23, -15, -9, -3, -1, 37, 82, -1, 21, -1, 5, 80, -1, 81, -1, 52, 67, -3,
    -1, 36, 66, -1, 51, 20, -9, -5, -1, 65, -1, 4, 64, -1, 35, 50, -1, 19, 49, -7, -5, -3, -1, 3,
    48, 34, 18, -1, 33, -1, 2, 32, -3, -1, 17, 1, -1, 16, 0,
];

/// (árvore, linbits) de uma tabela de pares; `None` para as tabelas 4 e
/// 14, que o formato não usa. A tabela 0 devolve árvore vazia (só zeros,
/// nenhum bit lido).
fn tabela_huffman(indice: usize) -> Option<(&'static [i16], u32)> {
    Some(match indice {
        0 => (&[], 0),
        1 => (HUFF_1, 0),
        2 => (HUFF_2, 0),
        3 => (HUFF_3, 0),
        5 => (HUFF_5, 0),
        6 => (HUFF_6, 0),
        7 => (HUFF_7, 0),
        8 => (HUFF_8, 0),
        9 => (HUFF_9, 0),
        10 => (HUFF_10, 0),
        11 => (HUFF_11, 0),
        12 => (HUFF_12, 0),
        13 => (HUFF_13, 0),
        15 => (HUFF_15, 0),
        16..=23 => (HUFF_16, [1, 2, 3, 4, 6, 8, 10, 13][indice - 16]),
        24..=31 => (HUFF_24, [4, 5, 6, 7, 8, 9, 11, 13][indice - 24]),
        _ => return None,
    })
}

/// Decodifica um par (x, y) com sinal de uma tabela de pares.
/// `None` se a árvore sair dos limites (fluxo corrompido).
fn decodificar_par(leitor: &mut LeitorBits, arvore: &[i16], linbits: u32) -> Option<(i32, i32)> {
    if arvore.is_empty() {
        return Some((0, 0));
    }
    let mut indice = 0usize;
    let valor = loop {
        let entrada = *arvore.get(indice)?;
        indice += 1;
        if entrada >= 0 {
            break entrada as i32;
        }
        if leitor.ler_bit() == 1 {
            indice += (-entrada) as usize;
        }
        if indice > arvore.len() {
            return None;
        }
    };
    let mut x = valor / 16;
    let mut y = valor % 16;
    if x == 15 && linbits > 0 {
        x += leitor.ler(linbits) as i32;
    }
    if x != 0 && leitor.ler_bit() == 1 {
        x = -x;
    }
    if y == 15 && linbits > 0 {
        y += leitor.ler(linbits) as i32;
    }
    if y != 0 && leitor.ler_bit() == 1 {
        y = -y;
    }
    Some((x, y))
}

/// Códigos da tabela count1 A: (código, comprimento) por padrão v,w,x,y
/// (valor = v<<3 | w<<2 | x<<1 | y).
const COUNT1_A: [(u32, u32); 16] = [
    (0b1, 1),      // 0000
    (0b0101, 4),   // 0001
    (0b0100, 4),   // 0010
    (0b00101, 5),  // 0011
    (0b0110, 4),   // 0100
    (0b000101, 6), // 0101
    (0b00100, 5),  // 0110
    (0b000100, 6), // 0111
    (0b0111, 4),   // 1000
    (0b00011, 5),  // 1001
    (0b00110, 5),  // 1010
    (0b000000, 6), // 1011
    (0b00111, 5),  // 1100
    (0b000010, 6), // 1101
    (0b000011, 6), // 1110
    (0b000001, 6), // 1111
];

/// Decodifica uma quádrupla count1 (quatro valores em -1, 0, 1).
fn decodificar_quadrupla(leitor: &mut LeitorBits, tabela_b: bool) -> [i32; 4] {
    let padrao = if tabela_b {
        // Tabela B: 4 bits fixos, padrão é o complemento do código.
        (!leitor.ler(4)) & 0xF
    } else {
        let mut codigo = 0u32;
        let mut comprimento = 0u32;
        loop {
            codigo = (codigo << 1) | leitor.ler_bit();
            comprimento += 1;
            if let Some(pos) = COUNT1_A
                .iter()
                .position(|&(c, l)| l == comprimento && c == codigo)
            {
                break pos as u32;
            }
            if comprimento >= 6 {
                break 0; // não deveria acontecer num fluxo válido
            }
        }
    };
    let mut valores = [0i32; 4];
    for (i, valor) in valores.iter_mut().enumerate() {
        if padrao & (0b1000 >> i) != 0 {
            *valor = if leitor.ler_bit() == 1 { -1 } else { 1 };
        }
    }
    valores
}

// ---------------------------------------------------------------------------
// Espectro de um granulo: Huffman + requantização
// ---------------------------------------------------------------------------

/// Grupo de fator de escala de uma linha espectral, na ordem transmitida.
/// Para blocos curtos/mistos as linhas vêm agrupadas por banda e janela;
/// a reordenação para frequência crescente acontece depois.
#[derive(Clone, Copy, PartialEq)]
enum Grupo {
    Longo(usize),
    Curto(usize, usize), // banda, janela
}

/// Mapa linha -> grupo, na ordem transmitida, para um tipo de bloco.
fn mapa_grupos(cab: &Cabecalho, info: &InfoGranulo) -> [Grupo; 576] {
    let mut mapa = [Grupo::Longo(21); 576];
    let bandas_longas = &BANDAS_LONGAS[cab.indice_taxa];
    let bandas_curtas = &BANDAS_CURTAS[cab.indice_taxa];
    if info.tipo_bloco != 2 {
        for banda in 0..22 {
            for linha in bandas_longas[banda]..bandas_longas[banda + 1] {
                mapa[linha] = Grupo::Longo(banda);
            }
        }
        return mapa;
    }
    let mut linha = 0usize;
    let primeira_banda_curta = if info.misto {
        let limite = linhas_longas_misto(cab);
        for banda in 0..22 {
            for l in bandas_longas[banda]..bandas_longas[banda + 1].min(limite) {
                if l < limite {
                    mapa[l] = Grupo::Longo(banda);
                }
            }
        }
        linha = limite;
        3
    } else {
        0
    };
    for banda in primeira_banda_curta..13 {
        let largura = bandas_curtas[banda + 1] - bandas_curtas[banda];
        for janela in 0..3 {
            for _ in 0..largura {
                if linha < 576 {
                    mapa[linha] = Grupo::Curto(banda, janela);
                }
                linha += 1;
            }
        }
    }
    mapa
}

/// Limites [início, fim) das três regiões Huffman dos big values.
fn regioes_huffman(cab: &Cabecalho, info: &InfoGranulo) -> [(usize, usize); 3] {
    let big = (info.big_values * 2).min(576);
    let (mut fim0, mut fim1) = if info.comutacao_janela {
        if info.tipo_bloco == 2 && !info.misto {
            // Bloco curto puro: região 0 são as 3 primeiras bandas curtas
            // nas 3 janelas.
            (3 * BANDAS_CURTAS[cab.indice_taxa][3], 576)
        } else if info.tipo_bloco == 2 {
            // Misto: região 0 é a parte longa.
            (linhas_longas_misto(cab), 576)
        } else {
            // Start/stop: região 0 são as 8 primeiras bandas longas.
            (BANDAS_LONGAS[cab.indice_taxa][8], 576)
        }
    } else {
        let bandas = &BANDAS_LONGAS[cab.indice_taxa];
        (
            bandas[(info.region0_count + 1).min(22)],
            bandas[(info.region0_count + info.region1_count + 2).min(22)],
        )
    };
    fim0 = fim0.min(big);
    fim1 = fim1.min(big).max(fim0);
    [(0, fim0), (fim0, fim1), (fim1, big)]
}

/// Decodifica os valores quantizados `is[576]` de um granulo/canal.
/// O leitor deve estar posicionado logo após os fatores de escala;
/// `fim_bits` é o fim do part2_3 (posição absoluta em bits).
/// Devolve também a posição do fim da região count1 (início do rzero),
/// usada para localizar a fronteira do estéreo de intensidade.
fn decodificar_valores(
    cab: &Cabecalho,
    info: &InfoGranulo,
    leitor: &mut LeitorBits,
    fim_bits: usize,
) -> Option<([i32; 576], usize)> {
    if info.big_values > 288 {
        return None;
    }
    let mut valores = [0i32; 576];
    for (regiao, &(inicio, fim)) in regioes_huffman(cab, info).iter().enumerate() {
        let (arvore, linbits) = tabela_huffman(info.tabela_select[regiao])?;
        let mut linha = inicio;
        while linha + 1 < fim + 1 && linha < fim {
            if leitor.posicao >= fim_bits && !arvore.is_empty() {
                break; // bits acabaram: o resto fica zero
            }
            let (x, y) = decodificar_par(leitor, arvore, linbits)?;
            // Par que cruza o fim do part2_3 usou bits do próximo
            // granulo: descarta (fica zero) em vez de aceitar lixo.
            if leitor.posicao > fim_bits {
                break;
            }
            valores[linha] = x;
            if linha + 1 < 576 {
                valores[linha + 1] = y;
            }
            linha += 2;
        }
    }
    // Região count1: quádruplas até acabar os bits do part2_3.
    let mut linha = (info.big_values * 2).min(576);
    while linha + 4 <= 576 && leitor.posicao < fim_bits {
        let quadrupla = decodificar_quadrupla(leitor, info.count1_tabela == 1);
        if leitor.posicao > fim_bits {
            break; // quádrupla cruzou o part2_3: descarta
        }
        valores[linha..linha + 4].copy_from_slice(&quadrupla);
        linha += 4;
    }
    Some((valores, linha))
}

/// Tabelas pré-computadas uma vez por decodificação.
struct Tabelas {
    /// |is|^(4/3) para is em 0..=8206 (máximo com linbits de 13 bits).
    potencia: Vec<f32>,
    /// Cossenos da IMDCT longa [saída 0..36][entrada 0..18].
    imdct_longa: [[f32; 18]; 36],
    /// Cossenos da IMDCT curta [saída 0..12][entrada 0..6].
    imdct_curta: [[f32; 6]; 12],
    /// Janelas [tipo de bloco 0..3][0..36] (a curta usa os 12 primeiros).
    janelas: [[f32; 36]; 4],
    /// Matriz de síntese polifásica N[i][k], i em 0..64, k em 0..32.
    matriz_sintese: [[f32; 32]; 64],
    /// Janela de síntese D[512].
    janela_sintese: [f32; 512],
    /// Coeficientes cs/ca da redução de alias.
    alias_cs: [f32; 8],
    alias_ca: [f32; 8],
}

impl Tabelas {
    fn novas() -> Self {
        let potencia = (0..=8206).map(|v| (v as f32).powf(4.0 / 3.0)).collect();
        let mut imdct_longa = [[0f32; 18]; 36];
        for (i, linha) in imdct_longa.iter_mut().enumerate() {
            for (k, coeficiente) in linha.iter_mut().enumerate() {
                *coeficiente =
                    (std::f32::consts::PI / 72.0 * (2 * i + 1 + 18) as f32 * (2 * k + 1) as f32)
                        .cos();
            }
        }
        let mut imdct_curta = [[0f32; 6]; 12];
        for (i, linha) in imdct_curta.iter_mut().enumerate() {
            for (k, coeficiente) in linha.iter_mut().enumerate() {
                *coeficiente =
                    (std::f32::consts::PI / 24.0 * (2 * i + 1 + 6) as f32 * (2 * k + 1) as f32)
                        .cos();
            }
        }
        let seno = |n: f32, i: usize| (std::f32::consts::PI / n * (i as f32 + 0.5)).sin();
        let mut janelas = [[0f32; 36]; 4];
        for i in 0..36 {
            janelas[0][i] = seno(36.0, i);
            janelas[1][i] = match i {
                0..=17 => seno(36.0, i),
                18..=23 => 1.0,
                24..=29 => seno(12.0, i - 18),
                _ => 0.0,
            };
            janelas[3][i] = match i {
                0..=5 => 0.0,
                6..=11 => seno(12.0, i - 6),
                12..=17 => 1.0,
                _ => seno(36.0, i),
            };
        }
        for i in 0..12 {
            janelas[2][i] = seno(12.0, i);
        }
        let mut matriz_sintese = [[0f32; 32]; 64];
        for (i, linha) in matriz_sintese.iter_mut().enumerate() {
            for (k, coeficiente) in linha.iter_mut().enumerate() {
                *coeficiente =
                    ((16 + i) as f32 * (2 * k + 1) as f32 * std::f32::consts::PI / 64.0).cos();
            }
        }
        // Janela D: os 257 primeiros coeficientes (inteiros / 65536) são a
        // tabela B.3 do formato; o restante segue por simetria
        // D[512-i] = -D[i], exceto nos múltiplos de 64, onde é igual.
        const D_INICIO: [i32; 257] = [
            0, -1, -1, -1, -1, -1, -1, -2, -2, -2, -2, -3, -3, -4, -4, -5, -5, -6, -7, -7, -8, -9,
            -10, -11, -13, -14, -16, -17, -19, -21, -24, -26, -29, -31, -35, -38, -41, -45, -49,
            -53, -58, -63, -68, -73, -79, -85, -91, -97, -104, -111, -117, -125, -132, -139, -147,
            -154, -161, -169, -176, -183, -190, -196, -202, -208, 213, 218, 222, 225, 227, 228,
            228, 227, 224, 221, 215, 208, 200, 189, 177, 163, 146, 127, 106, 83, 57, 29, -2, -36,
            -72, -111, -153, -197, -244, -294, -347, -401, -459, -519, -581, -645, -711, -779,
            -848, -919, -991, -1064, -1137, -1210, -1283, -1356, -1428, -1498, -1567, -1634, -1698,
            -1759, -1817, -1870, -1919, -1962, -2001, -2032, -2057, -2075, -2085, -2087, -2080,
            -2063, 2037, 2000, 1952, 1893, 1822, 1739, 1644, 1535, 1414, 1280, 1131, 970, 794, 605,
            402, 185, -45, -288, -545, -814, -1095, -1388, -1692, -2006, -2330, -2663, -3004,
            -3351, -3705, -4063, -4425, -4788, -5153, -5517, -5879, -6237, -6589, -6935, -7271,
            -7597, -7910, -8209, -8491, -8755, -8998, -9219, -9416, -9585, -9727, -9838, -9916,
            -9959, -9966, -9935, -9863, -9750, -9592, -9389, -9139, -8840, -8492, -8092, -7640,
            -7134, 6574, 5959, 5288, 4561, 3776, 2935, 2037, 1082, 70, -998, -2122, -3300, -4533,
            -5818, -7154, -8540, -9975, -11455, -12980, -14548, -16155, -17799, -19478, -21189,
            -22929, -24694, -26482, -28289, -30112, -31947, -33791, -35640, -37489, -39336, -41176,
            -43006, -44821, -46617, -48390, -50137, -51853, -53534, -55178, -56778, -58333, -59838,
            -61289, -62684, -64019, -65290, -66494, -67629, -68692, -69679, -70590, -71420, -72169,
            -72835, -73415, -73908, -74313, -74630, -74856, -74992, 75038,
        ];
        let mut janela_sintese = [0f32; 512];
        for i in 0..257 {
            janela_sintese[i] = D_INICIO[i] as f32 / 65536.0;
        }
        for i in 1..256 {
            janela_sintese[512 - i] = if i % 64 == 0 {
                janela_sintese[i]
            } else {
                -janela_sintese[i]
            };
        }
        // Redução de alias: c tabelado, cs = 1/sqrt(1+c²), ca = c/sqrt(1+c²).
        let c_alias = [
            -0.6f32, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037,
        ];
        let mut alias_cs = [0f32; 8];
        let mut alias_ca = [0f32; 8];
        for i in 0..8 {
            let denominador = (1.0 + c_alias[i] * c_alias[i]).sqrt();
            alias_cs[i] = 1.0 / denominador;
            alias_ca[i] = c_alias[i] / denominador;
        }
        Tabelas {
            potencia,
            imdct_longa,
            imdct_curta,
            janelas,
            matriz_sintese,
            janela_sintese,
            alias_cs,
            alias_ca,
        }
    }
}

/// Requantiza `is[576]` para linhas espectrais `xr[576]` (ordem transmitida).
fn requantizar(
    tabelas: &Tabelas,
    cab: &Cabecalho,
    info: &InfoGranulo,
    canal: usize,
    fatores: &FatoresEscala,
    valores: &[i32; 576],
) -> [f32; 576] {
    let mapa = mapa_grupos(cab, info);
    let multiplicador = if info.scalefac_scale { 1.0f32 } else { 0.5 };
    let preflag = preflag_efetivo(cab, info, canal);
    let mut xr = [0f32; 576];
    // Ganho por grupo, calculado uma vez por grupo distinto.
    let mut ganho_longo = [0f32; 22];
    for banda in 0..22 {
        let expoente = (info.global_gain - 210) as f32 / 4.0
            - multiplicador
                * (fatores.longo[banda] + if preflag { PRETAB[banda] } else { 0 }) as f32;
        ganho_longo[banda] = expoente.exp2();
    }
    let mut ganho_curto = [[0f32; 3]; 13];
    for banda in 0..13 {
        for janela in 0..3 {
            let expoente = (info.global_gain - 210 - 8 * info.ganho_subbloco[janela]) as f32 / 4.0
                - multiplicador * fatores.curto[banda][janela] as f32;
            ganho_curto[banda][janela] = expoente.exp2();
        }
    }
    for linha in 0..576 {
        let valor = valores[linha];
        if valor == 0 {
            continue;
        }
        let ganho = match mapa[linha] {
            Grupo::Longo(banda) => ganho_longo[banda],
            Grupo::Curto(banda, janela) => ganho_curto[banda][janela],
        };
        let magnitude = tabelas.potencia[(valor.unsigned_abs() as usize).min(8206)];
        xr[linha] = if valor < 0 { -magnitude } else { magnitude } * ganho;
    }
    xr
}

// ---------------------------------------------------------------------------
// Estéreo conjunto, reordenação e redução de alias
// ---------------------------------------------------------------------------

/// Posição de intensidade de um grupo, a partir dos fatores do canal
/// direito. A banda do topo (longa 21 / curta 12) usa a posição da banda
/// abaixo, pois não tem fator próprio.
fn posicao_intensidade(fatores_direita: &FatoresEscala, grupo: Grupo) -> i32 {
    match grupo {
        Grupo::Longo(banda) => fatores_direita.longo[banda.min(20)],
        Grupo::Curto(banda, janela) => fatores_direita.curto[banda.min(11)][janela],
    }
}

/// Aplica MS e/ou intensidade sobre os espectros requantizados dos dois
/// canais (na ordem transmitida). `fim_count1_direita` é onde terminam os
/// valores não nulos do canal direito: acima da banda que o contém, vale
/// a intensidade (se ligada e a posição for legal); abaixo, vale o MS
/// (se ligado). Posição ilegal com MS ligado cai para MS naquela banda.
fn aplicar_estereo_conjunto(
    cab: &Cabecalho,
    info_direita: &InfoGranulo,
    fatores_direita: &FatoresEscala,
    fim_count1_direita: usize,
    esquerda: &mut [f32; 576],
    direita: &mut [f32; 576],
) {
    if !cab.intensidade_ligada() && !cab.ms_ligado() {
        return;
    }
    let mapa = mapa_grupos(cab, info_direita);
    // Ordinal de cada grupo na ordem transmitida (grupos não se repetem
    // depois de sair deles nessa ordem).
    let mut ordinal = [0usize; 576];
    let mut grupos_vistos: Vec<Grupo> = Vec::new();
    for linha in 0..576 {
        if !grupos_vistos.contains(&mapa[linha]) {
            grupos_vistos.push(mapa[linha]);
        }
        ordinal[linha] = grupos_vistos
            .iter()
            .position(|g| *g == mapa[linha])
            .unwrap();
    }
    // Último grupo com algum valor no canal direito; a intensidade vale
    // para os grupos acima dele. Canal direito todo zero: vale para todos.
    let mut ultimo_ordinal_com_valor: Option<usize> = None;
    for linha in 0..fim_count1_direita.min(576) {
        if direita[linha] != 0.0 {
            ultimo_ordinal_com_valor = Some(ordinal[linha]);
        }
    }
    let na_regiao_intensidade = |linha: usize| match ultimo_ordinal_com_valor {
        None => true,
        Some(ultimo) => ordinal[linha] > ultimo,
    };
    let raiz2_inversa = std::f32::consts::FRAC_1_SQRT_2;
    for linha in 0..576 {
        let mut aplicou_intensidade = false;
        if cab.intensidade_ligada() && na_regiao_intensidade(linha) {
            let posicao = posicao_intensidade(fatores_direita, mapa[linha]);
            if !cab.versao.eh_lsf() {
                if posicao != 7 {
                    let razao = (posicao as f32 * std::f32::consts::PI / 12.0).tan();
                    let total = esquerda[linha];
                    esquerda[linha] = total * razao / (1.0 + razao);
                    direita[linha] = total / (1.0 + razao);
                    aplicou_intensidade = true;
                }
            } else {
                // LSF: posição ilegal é o maior valor que os bits do
                // fator comportam; na prática os codificadores usam 31
                // (ou o máximo da partição). Tratamos >= 31 como ilegal
                // apenas quando os bits permitem 31; posições menores
                // vindas de partições estreitas são sempre legais aqui,
                // o que pode divergir em fluxos exóticos de baixa taxa.
                let ilegal = posicao >= 31;
                if !ilegal {
                    let passo = if info_direita.scalefac_compress & 1 == 1 {
                        std::f32::consts::FRAC_1_SQRT_2
                    } else {
                        2.0f32.powf(-0.25)
                    };
                    let total = esquerda[linha];
                    if posicao == 0 {
                        esquerda[linha] = total;
                        direita[linha] = total;
                    } else if posicao % 2 == 1 {
                        esquerda[linha] = total * passo.powi((posicao + 1) / 2);
                        direita[linha] = total;
                    } else {
                        esquerda[linha] = total;
                        direita[linha] = total * passo.powi(posicao / 2);
                    }
                    aplicou_intensidade = true;
                }
            }
        }
        if !aplicou_intensidade && cab.ms_ligado() {
            let (m, s) = (esquerda[linha], direita[linha]);
            esquerda[linha] = (m + s) * raiz2_inversa;
            direita[linha] = (m - s) * raiz2_inversa;
        }
    }
}

/// Reordena blocos curtos/mistos da ordem transmitida (banda, janela,
/// linha) para frequência crescente dentro de cada subbanda, que é o que
/// a IMDCT espera: na subbanda, as linhas ficam intercaladas por janela
/// (linha 3k+janela é a entrada k da janela `janela`).
fn reordenar(cab: &Cabecalho, info: &InfoGranulo, xr: &mut [f32; 576]) {
    if info.tipo_bloco != 2 {
        return;
    }
    let bandas_curtas = &BANDAS_CURTAS[cab.indice_taxa];
    let inicio = if info.misto {
        linhas_longas_misto(cab)
    } else {
        0
    };
    let primeira_banda = if info.misto { 3 } else { 0 };
    let original = *xr;
    let mut leitura = inicio;
    for banda in primeira_banda..13 {
        let largura = bandas_curtas[banda + 1] - bandas_curtas[banda];
        let base_frequencia = bandas_curtas[banda] * 3;
        for janela in 0..3 {
            for k in 0..largura {
                let destino = base_frequencia + k * 3 + janela;
                if destino >= inicio && destino < 576 && leitura < 576 {
                    xr[destino] = original[leitura];
                }
                leitura += 1;
            }
        }
    }
}

/// Redução de alias nas fronteiras entre subbandas (só blocos longos;
/// no misto, só nas fronteiras da parte longa).
fn reduzir_alias(cab: &Cabecalho, tabelas: &Tabelas, info: &InfoGranulo, xr: &mut [f32; 576]) {
    let fronteiras = if info.tipo_bloco != 2 {
        31
    } else if info.misto {
        // 2 subbandas longas => fronteiras 1 e 2 (4 subbandas a 8 kHz).
        if cab.taxa == 8_000 {
            4
        } else {
            2
        }
    } else {
        0
    };
    for subbanda in 1..=fronteiras {
        for i in 0..8 {
            let acima = subbanda * 18 + i;
            let abaixo = subbanda * 18 - 1 - i;
            let (a, b) = (xr[abaixo], xr[acima]);
            xr[abaixo] = a * tabelas.alias_cs[i] - b * tabelas.alias_ca[i];
            xr[acima] = b * tabelas.alias_cs[i] + a * tabelas.alias_ca[i];
        }
    }
}

// ---------------------------------------------------------------------------
// IMDCT + sobreposição e síntese polifásica
// ---------------------------------------------------------------------------

/// Estado de um canal entre granulos/quadros.
#[derive(Clone)]
struct EstadoCanal {
    /// Últimas 18 saídas da IMDCT de cada subbanda (sobreposição).
    sobreposicao: [[f32; 18]; 32],
    /// Vetor V de 1024 valores do banco de filtros de síntese.
    vetor_sintese: [f32; 1024],
}

impl EstadoCanal {
    fn novo() -> Self {
        EstadoCanal {
            sobreposicao: [[0.0; 18]; 32],
            vetor_sintese: [0.0; 1024],
        }
    }
}

/// IMDCT de um granulo: 576 linhas -> 18 instantes x 32 subbandas,
/// já com sobreposição, inversão de frequência e janelas aplicadas.
fn imdct_granulo(
    tabelas: &Tabelas,
    cab: &Cabecalho,
    info: &InfoGranulo,
    xr: &[f32; 576],
    estado: &mut EstadoCanal,
) -> [[f32; 32]; 18] {
    let subbandas_longas = if info.tipo_bloco == 2 && info.misto {
        if cab.taxa == 8_000 {
            4
        } else {
            2
        }
    } else if info.tipo_bloco == 2 {
        0
    } else {
        32
    };
    let mut saida = [[0f32; 32]; 18];
    for subbanda in 0..32 {
        let entrada = &xr[subbanda * 18..subbanda * 18 + 18];
        let mut z = [0f32; 36];
        if subbanda < subbandas_longas {
            let tipo_janela = if info.tipo_bloco == 2 {
                0 // parte longa do misto usa janela normal
            } else {
                info.tipo_bloco as usize
            };
            for i in 0..36 {
                let mut soma = 0f32;
                for k in 0..18 {
                    soma += entrada[k] * tabelas.imdct_longa[i][k];
                }
                z[i] = soma * tabelas.janelas[tipo_janela][i];
            }
        } else {
            for janela in 0..3 {
                for i in 0..12 {
                    let mut soma = 0f32;
                    for k in 0..6 {
                        soma += entrada[k * 3 + janela] * tabelas.imdct_curta[i][k];
                    }
                    z[6 + janela * 6 + i] += soma * tabelas.janelas[2][i];
                }
            }
        }
        for instante in 0..18 {
            let mut amostra = z[instante] + estado.sobreposicao[subbanda][instante];
            estado.sobreposicao[subbanda][instante] = z[instante + 18];
            if subbanda % 2 == 1 && instante % 2 == 1 {
                amostra = -amostra; // inversão de frequência
            }
            saida[instante][subbanda] = amostra;
        }
    }
    saida
}

/// Um passo do banco de filtros: 32 amostras de subbanda -> 32 PCM (f32).
fn sintese_passo(tabelas: &Tabelas, estado: &mut EstadoCanal, subbandas: &[f32; 32]) -> [f32; 32] {
    // Desloca V de 64 posições.
    estado.vetor_sintese.copy_within(0..960, 64);
    // Matrizamento: V[0..64] = N * S.
    for i in 0..64 {
        let mut soma = 0f32;
        for k in 0..32 {
            soma += tabelas.matriz_sintese[i][k] * subbandas[k];
        }
        estado.vetor_sintese[i] = soma;
    }
    // Monta U (512) a partir de V, aplica a janela D e soma em blocos de 32.
    let mut saida = [0f32; 32];
    for bloco in 0..8 {
        for j in 0..32 {
            let u0 = estado.vetor_sintese[bloco * 128 + j];
            let u1 = estado.vetor_sintese[bloco * 128 + 96 + j];
            saida[j] += u0 * tabelas.janela_sintese[bloco * 64 + j]
                + u1 * tabelas.janela_sintese[bloco * 64 + 32 + j];
        }
    }
    saida
}

// ---------------------------------------------------------------------------
// Decodificador de fluxo
// ---------------------------------------------------------------------------

/// Atraso/enchimento (delay/padding) da tag LAME/Lavc que segue o
/// cabeçalho Xing/Info do primeiro quadro: campos de 12 bits nos
/// bytes 21..24 da tag de 36 bytes. Devolve `None` sem tag válida.
fn atraso_enchimento_lame(cab: &Cabecalho, quadro: &[u8]) -> Option<(usize, usize)> {
    let deslocamento = 4 + cab.tem_crc as usize * 2 + cab.tamanho_info_lateral();
    if quadro.len() < deslocamento + 8 {
        return None;
    }
    let flags = u32::from_be_bytes([
        quadro[deslocamento + 4],
        quadro[deslocamento + 5],
        quadro[deslocamento + 6],
        quadro[deslocamento + 7],
    ]);
    let mut pos = deslocamento + 8;
    if flags & 0x01 != 0 {
        pos += 4; // número de quadros
    }
    if flags & 0x02 != 0 {
        pos += 4; // número de bytes
    }
    if flags & 0x04 != 0 {
        pos += 100; // TOC
    }
    if flags & 0x08 != 0 {
        pos += 4; // qualidade
    }
    let tag = quadro.get(pos..pos + 36)?;
    if &tag[0..4] != b"LAME" && &tag[0..4] != b"Lavc" {
        return None;
    }
    let atraso = ((tag[21] as usize) << 4) | (tag[22] as usize >> 4);
    let enchimento = (((tag[22] & 0x0f) as usize) << 8) | tag[23] as usize;
    if atraso == 0 && enchimento == 0 {
        None
    } else {
        Some((atraso, enchimento))
    }
}

struct Decodificador {
    tabelas: Tabelas,
    estado: [EstadoCanal; 2],
    /// Bytes de dados principais de quadros anteriores (reservatório).
    reservatorio: Vec<u8>,
    taxa: Option<u32>,
    canais: Option<usize>,
    versao: Option<Versao>,
}

impl Decodificador {
    fn novo() -> Self {
        Decodificador {
            tabelas: Tabelas::novas(),
            estado: [EstadoCanal::novo(), EstadoCanal::novo()],
            reservatorio: Vec::new(),
            taxa: None,
            canais: None,
            versao: None,
        }
    }

    fn decodificar(&mut self, dados: &[u8]) -> Result<(u32, u16, Vec<i16>), String> {
        let mut amostras: Vec<i16> = Vec::new();
        let mut pos = 0usize;
        let mut primeiro_quadro = true;
        let mut atraso_enchimento: Option<(usize, usize)> = None;
        let mut recusado: Option<&'static str> = None;
        while pos < dados.len() {
            if let Some(depois) = pular_id3v2(dados, pos) {
                pos = depois;
                continue;
            }
            // ID3v1 no fim: para por aqui.
            if dados.len() - pos == 128 && &dados[pos..pos + 3] == b"TAG" {
                break;
            }
            let cab = match ler_cabecalho(dados, pos) {
                LeituraCabecalho::Valido(cab) => cab,
                LeituraCabecalho::Recusado(motivo) => {
                    if recusado.is_none() {
                        recusado = Some(motivo);
                    }
                    pos += 1;
                    continue;
                }
                LeituraCabecalho::SemSincronismo => {
                    pos += 1;
                    continue;
                }
            };
            let tamanho = cab.tamanho_quadro();
            if pos + tamanho > dados.len() {
                // Quadro truncado no fim (ou sincronismo falso dentro de
                // lixo): se já temos áudio, encerra; senão, segue buscando.
                if self.taxa.is_some() {
                    break;
                }
                pos += 1;
                continue;
            }
            // Confirmação do sincronismo: o próximo quadro (se houver
            // bytes suficientes) precisa ter cabeçalho válido compatível,
            // senão isto provavelmente é lixo com 0xFFEx dentro.
            if !self.confirmar_sincronismo(dados, pos, &cab) {
                pos += 1;
                continue;
            }
            match (self.taxa, self.canais, self.versao) {
                (None, None, None) => {
                    self.taxa = Some(cab.taxa);
                    self.canais = Some(cab.canais());
                    self.versao = Some(cab.versao);
                }
                (Some(taxa), Some(canais), Some(versao)) => {
                    if taxa != cab.taxa || canais != cab.canais() || versao != cab.versao {
                        return Err(format!(
                            "MP3 muda de formato no meio do fluxo ({} Hz/{} canais para {} Hz/{} canais); não suportado",
                            taxa,
                            canais,
                            cab.taxa,
                            cab.canais()
                        ));
                    }
                }
                _ => unreachable!(),
            }
            let quadro = &dados[pos..pos + tamanho];
            let eh_xing = primeiro_quadro && self.eh_quadro_xing(&cab, quadro);
            if eh_xing {
                // Sem tag LAME/Lavc, corta só o atraso do
                // decodificador (529), como o ffmpeg faz com Xing
                // de outros codificadores (ex.: shine).
                atraso_enchimento = Some(atraso_enchimento_lame(&cab, quadro).unwrap_or((0, 529)));
            }
            let pcm = self.decodificar_quadro(&cab, quadro);
            if !eh_xing {
                // Teto de duração durante a decodificação: quadros
                // mínimos repetidos (8 kbps a 8 kHz) expandiam um
                // arquivo de 14 MB para bilhões de amostras e o
                // processo abortava alocando, sem erro legível.
                let canais = cab.canais();
                if (amostras.len() + pcm.len()) / canais > cab.taxa as usize * 7200 {
                    return Err("MP3 longo demais para um CD (mais de 2 horas)".to_string());
                }
                amostras.extend_from_slice(&pcm);
            }
            primeiro_quadro = false;
            pos += tamanho;
        }
        // Corte gapless: remove o atraso no início e o enchimento no
        // fim, quando a tag LAME/Lavc os declara. O atraso total é o
        // do codificador mais 529 amostras do próprio decodificador
        // MP3 (IMDCT + banco polifásico): conferido contra o ffmpeg,
        // cujo start_pts é delay+529 e cuja saída alinha com a fonte
        // só com esse corte; cortar só o delay deixava tudo 529
        // amostras atrasado. No fim desconta os mesmos 529 do
        // enchimento (com zeros se o enchimento for menor que isso).
        if let (Some((atraso, enchimento)), Some(canais)) = (atraso_enchimento, self.canais) {
            const ATRASO_DECODIFICADOR: usize = 529;
            let total = amostras.len() / canais;
            let corte_inicio = atraso + ATRASO_DECODIFICADOR;
            // Tag forjada pode declarar atraso+enchimento maior que
            // o áudio inteiro: nesse caso não corta nada.
            if total > corte_inicio && total > atraso + enchimento {
                let desejado = total - atraso - enchimento;
                amostras.drain(..corte_inicio * canais);
                amostras.truncate(desejado * canais);
                if amostras.len() < desejado * canais {
                    amostras.resize(desejado * canais, 0);
                }
            }
        }
        match (self.taxa, self.canais) {
            (Some(taxa), Some(canais)) if !amostras.is_empty() => {
                Ok((taxa, canais as u16, amostras))
            }
            _ => Err(match recusado {
                Some(motivo) => format!("não é um MP3 decodificável: {motivo}"),
                None => "nenhum quadro MP3 (Layer III) válido encontrado nos dados".to_string(),
            }),
        }
    }

    /// O candidato em `pos` é confirmado se o quadro seguinte também tiver
    /// cabeçalho válido com mesma versão/taxa/canais, ou se não houver
    /// bytes suficientes para um próximo quadro (fim do fluxo/tag).
    fn confirmar_sincronismo(&self, dados: &[u8], pos: usize, cab: &Cabecalho) -> bool {
        let proximo = pos + cab.tamanho_quadro();
        if proximo >= dados.len() {
            return true;
        }
        if pular_id3v2(dados, proximo).is_some() {
            return true;
        }
        if dados.len() - proximo == 128 && &dados[proximo..proximo + 3] == b"TAG" {
            return true;
        }
        match ler_cabecalho(dados, proximo) {
            LeituraCabecalho::Valido(seguinte) => {
                seguinte.versao == cab.versao
                    && seguinte.taxa == cab.taxa
                    && seguinte.canais() == cab.canais()
            }
            _ => {
                // Sem próximo quadro confirmável: só aceita se já estamos
                // sincronizados (quadro isolado no fim ou lixo depois) ou
                // se restam poucos bytes.
                self.taxa.is_some() || dados.len() - proximo < 4
            }
        }
    }

    /// Quadro Xing/Info: assinatura logo após cabeçalho + CRC + informação
    /// lateral do primeiro quadro.
    fn eh_quadro_xing(&self, cab: &Cabecalho, quadro: &[u8]) -> bool {
        let deslocamento = 4 + cab.tem_crc as usize * 2 + cab.tamanho_info_lateral();
        quadro.len() >= deslocamento + 4
            && (&quadro[deslocamento..deslocamento + 4] == b"Xing"
                || &quadro[deslocamento..deslocamento + 4] == b"Info")
    }

    /// Decodifica um quadro inteiro para PCM intercalado. Quadros com
    /// reservatório insuficiente ou dados principais corrompidos geram
    /// silêncio (o estado avança como se fosse silêncio).
    fn decodificar_quadro(&mut self, cab: &Cabecalho, quadro: &[u8]) -> Vec<i16> {
        let canais = cab.canais();
        let inicio_info = 4 + cab.tem_crc as usize * 2;
        let info = ler_info_lateral(
            cab,
            &quadro[inicio_info..inicio_info + cab.tamanho_info_lateral()],
        );
        let dados_principais = &quadro[inicio_info + cab.tamanho_info_lateral()..];

        // Reservatório: concatena o que sobrou dos quadros anteriores com
        // os dados principais deste; a leitura começa main_data_begin
        // bytes antes do início dos dados deste quadro.
        let bytes_anteriores = self.reservatorio.len();
        let mut fluxo = std::mem::take(&mut self.reservatorio);
        fluxo.extend_from_slice(dados_principais);
        let inicio_leitura = bytes_anteriores as isize - info.main_data_begin as isize;

        let granulos = cab.versao.granulos_por_quadro();
        let mut pcm: Vec<i16> = Vec::with_capacity(cab.versao.amostras_por_quadro() * canais);
        if inicio_leitura < 0 {
            // Reservatório insuficiente (ex.: corte no meio do arquivo):
            // silêncio neste quadro, mantendo o estado coerente.
            for _ in 0..granulos {
                self.granulo_silencioso(cab, &mut pcm);
            }
        } else {
            let mut leitor = LeitorBits::novo(&fluxo, inicio_leitura as usize);
            let mut fatores_anteriores = [FatoresEscala::default(); 2];
            for gr in 0..granulos {
                // Primeiro lê fatores + valores dos dois canais (o estéreo
                // conjunto precisa dos dois espectros antes da IMDCT).
                let mut espectros: [[f32; 576]; 2] = [[0.0; 576]; 2];
                let mut fatores = [FatoresEscala::default(); 2];
                let mut fim_count1 = [0usize; 2];
                for canal in 0..canais {
                    let info_granulo = &info.granulos[gr][canal];
                    let inicio_part2_3 = leitor.posicao;
                    let fim_part2_3 = inicio_part2_3 + info_granulo.part2_3_length;
                    if info_granulo.tipo_bloco == 0 && info_granulo.comutacao_janela {
                        // Tipo reservado: granulo silencioso.
                        leitor.posicao = fim_part2_3;
                        continue;
                    }
                    fatores[canal] = ler_fatores_escala(
                        cab,
                        info_granulo,
                        canal,
                        gr,
                        &info.scfsi,
                        &fatores_anteriores[canal],
                        &mut leitor,
                    );
                    if leitor.posicao > fim_part2_3 {
                        // Fatores de escala além do part2_3 declarado:
                        // granulo corrompido vira silêncio, sem ler
                        // bits do próximo granulo/canal.
                        espectros[canal] = [0.0; 576];
                        leitor.posicao = fim_part2_3;
                        continue;
                    }
                    match decodificar_valores(cab, info_granulo, &mut leitor, fim_part2_3) {
                        Some((valores, fim)) => {
                            fim_count1[canal] = fim;
                            espectros[canal] = requantizar(
                                &self.tabelas,
                                cab,
                                info_granulo,
                                canal,
                                &fatores[canal],
                                &valores,
                            );
                        }
                        None => {
                            // Huffman inválido: silêncio neste granulo/canal.
                            espectros[canal] = [0.0; 576];
                        }
                    }
                    // O próximo granulo/canal começa exatamente após o
                    // part2_3 deste, tenha a leitura consumido o que for.
                    leitor.posicao = fim_part2_3;
                }
                fatores_anteriores = fatores;
                if canais == 2 {
                    let (esquerda, direita) = espectros.split_at_mut(1);
                    aplicar_estereo_conjunto(
                        cab,
                        &info.granulos[gr][1],
                        &fatores[1],
                        fim_count1[1],
                        &mut esquerda[0],
                        &mut direita[0],
                    );
                }
                let mut subbandas_canal: [[[f32; 32]; 18]; 2] = [[[0.0; 32]; 18]; 2];
                for canal in 0..canais {
                    reordenar(cab, &info.granulos[gr][canal], &mut espectros[canal]);
                    reduzir_alias(
                        cab,
                        &self.tabelas,
                        &info.granulos[gr][canal],
                        &mut espectros[canal],
                    );
                    subbandas_canal[canal] = imdct_granulo(
                        &self.tabelas,
                        cab,
                        &info.granulos[gr][canal],
                        &espectros[canal],
                        &mut self.estado[canal],
                    );
                }
                for instante in 0..18 {
                    let mut saidas = [[0f32; 32]; 2];
                    for canal in 0..canais {
                        saidas[canal] = sintese_passo(
                            &self.tabelas,
                            &mut self.estado[canal],
                            &subbandas_canal[canal][instante],
                        );
                    }
                    for i in 0..32 {
                        for canal in 0..canais {
                            pcm.push(
                                (saidas[canal][i] * 32767.0)
                                    .round()
                                    .clamp(-32768.0, 32767.0)
                                    as i16,
                            );
                        }
                    }
                }
            }
        }

        // Guarda a cauda do fluxo como reservatório do próximo quadro
        // (no máximo 511 bytes no MPEG-1, 255 no LSF).
        let limite = if cab.versao.eh_lsf() { 255 } else { 511 };
        let manter = fluxo.len().min(limite);
        self.reservatorio = fluxo[fluxo.len() - manter..].to_vec();
        pcm
    }

    fn granulo_silencioso(&mut self, cab: &Cabecalho, pcm: &mut Vec<i16>) {
        let canais = cab.canais();
        let info = InfoGranulo::default();
        let espectro = [0f32; 576];
        let mut subbandas_canal: [[[f32; 32]; 18]; 2] = [[[0.0; 32]; 18]; 2];
        for canal in 0..canais {
            subbandas_canal[canal] = imdct_granulo(
                &self.tabelas,
                cab,
                &info,
                &espectro,
                &mut self.estado[canal],
            );
        }
        for instante in 0..18 {
            let mut saidas = [[0f32; 32]; 2];
            for canal in 0..canais {
                saidas[canal] = sintese_passo(
                    &self.tabelas,
                    &mut self.estado[canal],
                    &subbandas_canal[canal][instante],
                );
            }
            for i in 0..32 {
                for canal in 0..canais {
                    pcm.push(
                        (saidas[canal][i] * 32767.0)
                            .round()
                            .clamp(-32768.0, 32767.0) as i16,
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Testes unitários (sintéticos; a validação contra MP3 real gerado por
// codificador é feita fora da suíte, comparando com PCM de referência)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cabecalho_mpeg1_128k_44100_estereo() {
        // 0xFFFB 0x90 0x00: MPEG-1 Layer III, sem CRC, 128 kbps,
        // 44,1 kHz, estéreo.
        let dados = [0xFF, 0xFB, 0x90, 0x00];
        match ler_cabecalho(&dados, 0) {
            LeituraCabecalho::Valido(cab) => {
                assert_eq!(cab.versao, Versao::Mpeg1);
                assert_eq!(cab.taxa, 44_100);
                assert_eq!(cab.bitrate_bps, 128_000);
                assert_eq!(cab.canais(), 2);
                assert_eq!(cab.tamanho_quadro(), 417);
                assert_eq!(cab.tamanho_info_lateral(), 32);
            }
            _ => panic!("cabeçalho deveria ser válido"),
        }
    }

    #[test]
    fn cabecalho_mpeg2_mono_e_recusas() {
        // MPEG-2 Layer III, 64 kbps, 22,05 kHz, mono: 0xFFF3 0x80 0xC0.
        let dados = [0xFF, 0xF3, 0x80, 0xC0];
        match ler_cabecalho(&dados, 0) {
            LeituraCabecalho::Valido(cab) => {
                assert_eq!(cab.versao, Versao::Mpeg2);
                assert_eq!(cab.taxa, 22_050);
                assert_eq!(cab.canais(), 1);
                assert_eq!(cab.tamanho_info_lateral(), 9);
            }
            _ => panic!("cabeçalho deveria ser válido"),
        }
        // Layer II (0xFFFD...) é recusado com motivo claro.
        assert!(matches!(
            ler_cabecalho(&[0xFF, 0xFD, 0x90, 0x00], 0),
            LeituraCabecalho::Recusado(_)
        ));
        // Free format (índice de bitrate 0) é recusado.
        assert!(matches!(
            ler_cabecalho(&[0xFF, 0xFB, 0x00, 0x00], 0),
            LeituraCabecalho::Recusado(_)
        ));
        // Sem sincronismo.
        assert!(matches!(
            ler_cabecalho(&[0x00, 0x11, 0x22, 0x33], 0),
            LeituraCabecalho::SemSincronismo
        ));
    }

    #[test]
    fn pular_id3v2_com_e_sem_rodape() {
        let mut dados = b"ID3\x04\x00\x10\x00\x00\x00\x05".to_vec();
        dados.extend_from_slice(&[0u8; 5]); // corpo
        dados.extend_from_slice(&[0u8; 10]); // rodapé
        dados.extend_from_slice(&[0xFF, 0xFB]);
        assert_eq!(pular_id3v2(&dados, 0), Some(25));
        let sem_rodape = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
        assert_eq!(pular_id3v2(&sem_rodape, 0), Some(10));
        assert_eq!(pular_id3v2(b"nada", 0), None);
    }

    #[test]
    fn huffman_tabela1_e_count1() {
        // Tabela 1: código "1" = (0,0); "01" + sinais 0,1 = (1,-0)... na
        // verdade (1,0) com sinal positivo; "000" = (1,1) + sinais.
        let mut leitor = LeitorBits::novo(&[0b1010_0000], 0);
        assert_eq!(decodificar_par(&mut leitor, HUFF_1, 0), Some((0, 0)));
        // bits restantes: 0100000 -> "01"=(1,0), sinal 0 => (1,0)
        assert_eq!(decodificar_par(&mut leitor, HUFF_1, 0), Some((1, 0)));
        // Count1 A: "1" = 0000; count1 B: "1111" = 0000, "0000" = 1111
        // seguido de 4 sinais 0 => (1,1,1,1).
        let mut leitor = LeitorBits::novo(&[0b1111_0000, 0b0000_0000], 0);
        assert_eq!(decodificar_quadrupla(&mut leitor, false), [0, 0, 0, 0]);
        // próximos 4 bits "1110": complemento 0001, sinal 0 => (0,0,0,1)
        assert_eq!(decodificar_quadrupla(&mut leitor, true), [0, 0, 0, 1]);
        // restam 10 bits zero: tabela B lê 0000 -> 1111, sinais 0000.
        assert_eq!(decodificar_quadrupla(&mut leitor, true), [1, 1, 1, 1]);
    }

    #[test]
    fn tabelas_huffman_sao_arvores_completas() {
        // Cada tabela de pares precisa alcançar todos os pares (x,y) até
        // seu máximo, com códigos únicos (soma de Kraft = 1).
        for (indice, maximo) in [
            (1, 1),
            (2, 2),
            (3, 2),
            (5, 3),
            (6, 3),
            (7, 5),
            (8, 5),
            (9, 5),
            (10, 7),
            (11, 7),
            (12, 7),
            (13, 15),
            (15, 15),
            (16, 15),
            (24, 15),
        ] {
            let (arvore, _) = tabela_huffman(indice).unwrap();
            let mut folhas = Vec::new();
            let mut pilha = vec![(0usize, 0u32)]; // (índice, profundidade)
            let mut kraft = 0f64;
            while let Some((i, profundidade)) = pilha.pop() {
                let entrada = arvore[i];
                if entrada >= 0 {
                    folhas.push(entrada);
                    kraft += 0.5f64.powi(profundidade as i32);
                } else {
                    pilha.push((i + 1, profundidade + 1));
                    pilha.push((i + 1 + (-entrada) as usize, profundidade + 1));
                }
            }
            folhas.sort_unstable();
            let esperado: Vec<i16> = (0..=maximo)
                .flat_map(|x| (0..=maximo).map(move |y| (x * 16 + y) as i16))
                .collect();
            assert_eq!(folhas, esperado, "tabela {indice}");
            assert!((kraft - 1.0).abs() < 1e-9, "tabela {indice}: Kraft {kraft}");
        }
    }

    #[test]
    fn janela_sintese_tem_pico_e_simetria() {
        let tabelas = Tabelas::novas();
        assert!((tabelas.janela_sintese[256] - 75038.0 / 65536.0).abs() < 1e-6);
        assert_eq!(tabelas.janela_sintese[0], 0.0);
        // D[512-64] = D[64] (múltiplo de 64); D[511] = -D[1].
        assert_eq!(tabelas.janela_sintese[448], tabelas.janela_sintese[64]);
        assert_eq!(tabelas.janela_sintese[511], -tabelas.janela_sintese[1]);
    }

    #[test]
    fn reamostragem_mono_22050_para_44100_estereo() {
        let entrada: Vec<i16> = vec![0, 1000, -1000, 0];
        let saida = reamostrar_para_44100_estereo(22_050, 1, &entrada);
        assert_eq!(saida.len(), 8 * 2);
        // Mono duplicado e interpolação linear no meio do caminho.
        assert_eq!(saida[0..2], [0, 0]);
        assert_eq!(saida[2..4], [500, 500]);
        assert_eq!(saida[4..6], [1000, 1000]);
        // 44,1 kHz estéreo passa intacto.
        let estereo: Vec<i16> = vec![1, -1, 2, -2, 3, -3];
        assert_eq!(reamostrar_para_44100_estereo(44_100, 2, &estereo), estereo);
    }

    #[test]
    fn dados_invalidos_dao_erro_claro() {
        assert!(decodificar_mp3(b"").is_err());
        assert!(decodificar_mp3(b"isto nao e mp3, e so texto comum...").is_err());
        // Só ID3, sem áudio.
        let mut so_tag = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
        so_tag.extend_from_slice(&[0u8; 64]);
        assert!(decodificar_mp3(&so_tag).is_err());
    }

    #[test]
    fn quadro_silencioso_sintetico_decodifica() {
        // Dois quadros MPEG-1 128 kbps/44,1 kHz estéreo com dados
        // principais zerados: big_values=0 e part2_3=0 => silêncio,
        // 2 * 1152 amostras por canal.
        let mut dados = Vec::new();
        for _ in 0..2 {
            let mut quadro = vec![0u8; 417];
            quadro[0..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            dados.extend_from_slice(&quadro);
        }
        let (taxa, canais, amostras) = decodificar_mp3(&dados).unwrap();
        assert_eq!((taxa, canais), (44_100, 2));
        assert_eq!(amostras.len(), 2 * 1152 * 2);
        assert!(amostras.iter().all(|&a| a == 0));
    }

    #[test]
    fn crc_lixo_id3v1_e_truncamento() {
        // Quadros silenciosos com CRC (bit de proteção 0: 0xFFFA),
        // precedidos de lixo, seguidos de ID3v1 e de um quadro truncado.
        let mut dados = b"lixo antes do audio".to_vec();
        for _ in 0..3 {
            let mut quadro = vec![0u8; 417];
            quadro[0..4].copy_from_slice(&[0xFF, 0xFA, 0x90, 0x00]);
            dados.extend_from_slice(&quadro);
        }
        let mut tag = vec![0u8; 128];
        tag[0..3].copy_from_slice(b"TAG");
        dados.extend_from_slice(&tag);
        let (taxa, canais, amostras) = decodificar_mp3(&dados).unwrap();
        assert_eq!((taxa, canais), (44_100, 2));
        assert_eq!(amostras.len(), 3 * 1152 * 2);

        // Último quadro truncado é ignorado, sem erro.
        let mut truncado = dados[..dados.len() - 128].to_vec();
        truncado.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00, 1, 2, 3]);
        let (_, _, amostras) = decodificar_mp3(&truncado).unwrap();
        assert_eq!(amostras.len(), 3 * 1152 * 2);
    }
}
