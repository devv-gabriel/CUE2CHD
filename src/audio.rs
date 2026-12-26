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

//! Decodificação de arquivos de áudio citados no CUE (experimental):
//! WAVE (RIFF/RF64/BW64, PCM/float/A-law/mu-law; mais de 2 canais
//! passam por downmix estéreo) e MP3 viram PCM estéreo de 16 bits a
//! 44,1 kHz, o formato de uma trilha de áudio de CD (588 amostras por
//! quadro). Reamostragem linear quando a taxa difere de 44,1 kHz —
//! simples e declarada; quem quer precisão de estúdio converte antes
//! para BIN. Duração acima de 2 horas é recusada antes de alocar a
//! saída: sem o teto pela duração (e não pela contagem de amostras),
//! um WAVE pequeno com taxa declarada baixíssima (ex.: 10 Hz) fazia a
//! reamostragem tentar alocar gigabytes e abortar o processo.

use crate::disco::Resultado;
use crate::mp3;
use std::path::Path;

/// Amostras por canal em um quadro de CD (44100/75).
pub const AMOSTRAS_POR_QUADRO: usize = 588;

/// Teto de duração do áudio experimental: 2 horas. Um CD tem no
/// máximo ~90 minutos; acima disso é arquivo errado ou declaração
/// absurda tentando expandir a saída sem limite.
pub const MAXIMO_SEGUNDOS_AUDIO: u64 = 7200;

fn ler_u16(d: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([d[p], d[p + 1]])
}
fn ler_u32(d: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]])
}

/// Reamostra (linear) e ajusta canais para estéreo 44,1 kHz i16.
/// `amostras` intercaladas com `canais` canais na taxa `taxa`.
/// Mono é duplicado; com mais de 2 canais usa os dois primeiros
/// (o downmix de WAVE multicanal é feito em `decodificar_wave`).
pub fn para_cd(amostras: &[i16], canais: u16, taxa: u32) -> Resultado<Vec<i16>> {
    if canais == 0 || canais > 64 || taxa == 0 || taxa > 768_000 {
        return Err(format!(
            "áudio com {canais} canais e taxa de {taxa} Hz (fora do esperado)"
        ));
    }
    let quadros_entrada = amostras.len() / canais as usize;
    if quadros_entrada == 0 {
        return Err("áudio sem nenhuma amostra".into());
    }
    // Teto pela DURAÇÃO e pela saída, conferido antes de alocar:
    // contar só amostras de entrada deixava taxa baixa declarada
    // (10 Hz num WAVE de 882 KB) expandir para bilhões de quadros.
    if quadros_entrada as u64 > taxa as u64 * MAXIMO_SEGUNDOS_AUDIO {
        return Err("áudio longo demais para um CD (mais de 2 horas)".into());
    }
    let quadros_saida_u64 = ((quadros_entrada as u64 * 44100) / taxa as u64).max(1);
    if quadros_saida_u64 > 44100 * MAXIMO_SEGUNDOS_AUDIO {
        return Err("áudio longo demais para um CD (mais de 2 horas)".into());
    }
    let quadros_saida = quadros_saida_u64 as usize;
    let mut saida = Vec::with_capacity(quadros_saida * 2);
    let canal = |quadro: usize, lado: usize| -> f32 {
        let q = quadro.min(quadros_entrada - 1);
        let c = if canais == 1 {
            0
        } else {
            lado.min(canais as usize - 1)
        };
        amostras[q * canais as usize + c] as f32
    };
    for i in 0..quadros_saida {
        let pos = i as f64 * taxa as f64 / 44100.0;
        let base = pos.floor() as usize;
        let frac = (pos - base as f64) as f32;
        for lado in 0..2 {
            let a = canal(base, lado);
            let b = canal(base + 1, lado);
            let v = a + (b - a) * frac;
            saida.push(v.round().clamp(-32768.0, 32767.0) as i16);
        }
    }
    Ok(saida)
}

/// Coeficientes (esquerda, direita) do downmix estéreo por posição
/// de canal da máscara WAVE_FORMAT_EXTENSIBLE (bit = posição):
/// FL FR FC LFE BL BR FLC FRC BC SL SR e demais (altura etc.).
/// Centro e surrounds entram com 0,707 (ITU), LFE fica de fora.
/// Os coeficientes são normalizados pela maior soma de um lado,
/// para o downmix não saturar quando todos os canais estão altos.
fn coeficientes_downmix(posicao: u32) -> (f32, f32) {
    const C: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match posicao {
        0 | 6 => (1.0, 0.0), // FL, FLC
        1 | 7 => (0.0, 1.0), // FR, FRC
        2 => (C, C),         // FC
        3 => (0.0, 0.0),     // LFE
        4 | 9 => (C, 0.0),   // BL, SL
        5 | 10 => (0.0, C),  // BR, SR
        _ => (0.5, 0.5),     // BC e canais de altura
    }
}

/// Posições assumidas quando não há máscara de canais, pela ordem
/// padrão do WAVE para cada contagem (3.0, quad, 5.0, 5.1, 6.1, 7.1).
fn posicoes_padrao(canais: u16) -> Vec<u32> {
    match canais {
        3 => vec![0, 1, 2],
        4 => vec![0, 1, 4, 5],
        5 => vec![0, 1, 2, 4, 5],
        6 => vec![0, 1, 2, 3, 4, 5],
        7 => vec![0, 1, 2, 3, 4, 5, 8],
        8 => vec![0, 1, 2, 3, 4, 5, 9, 10],
        _ => (0..canais as u32).collect(),
    }
}

/// Amostra G.711 A-law (formato WAVE 6) para i16.
fn decodificar_alaw(byte: u8) -> i32 {
    let v = byte ^ 0x55;
    // No A-law o bit de sinal ligado é positivo (conferido no ffmpeg).
    let sinal = if v & 0x80 != 0 { 1 } else { -1 };
    let expoente = (v >> 4) & 0x07;
    let mantissa = (v & 0x0f) as i32;
    let mut magnitude = (mantissa << 4) + 8;
    if expoente > 0 {
        magnitude += 0x100;
    }
    if expoente > 1 {
        magnitude <<= expoente - 1;
    }
    sinal * magnitude
}

/// Amostra G.711 mu-law (formato WAVE 7) para i16.
fn decodificar_mulaw(byte: u8) -> i32 {
    let v = !byte;
    let sinal = if v & 0x80 != 0 { -1 } else { 1 };
    let expoente = (v >> 4) & 0x07;
    let mantissa = (v & 0x0f) as i32;
    let magnitude = (((mantissa << 3) + 0x84) << expoente) - 0x84;
    sinal * magnitude
}

/// Decodifica WAVE (RIFF, RF64 ou BW64) PCM inteiro 8/16/24/32 bits,
/// float 32/64 ou G.711 A-law/mu-law, com ou sem
/// WAVE_FORMAT_EXTENSIBLE. Mono é duplicado; mais de 2 canais passam
/// por downmix estéreo (antes os canais extras eram descartados em
/// silêncio — um 5.1 perdia centro e surrounds sem aviso). Bloco
/// `data` com tamanho 0xFFFFFFFF (streaming/RF64) vale até o fim do
/// arquivo ou o tamanho do `ds64`. Devolve PCM estéreo 44,1 kHz i16.
pub fn decodificar_wave(dados: &[u8], nome: &str) -> Resultado<Vec<i16>> {
    if dados.len() < 44
        || !matches!(&dados[0..4], b"RIFF" | b"RF64" | b"BW64")
        || &dados[8..12] != b"WAVE"
    {
        return Err(format!(
            "'{nome}' não é um WAVE válido (cabeçalho RIFF/WAVE ausente)"
        ));
    }
    // tipo, canais, taxa, bits, máscara de canais (extensible)
    let mut formato: Option<(u16, u16, u32, u16, Option<u32>)> = None;
    let mut audio: Option<&[u8]> = None;
    let mut tamanho_data_ds64: Option<u64> = None;
    let mut pos = 12usize;
    while pos + 8 <= dados.len() {
        let id = &dados[pos..pos + 4];
        let tamanho_bruto = ler_u32(dados, pos + 4);
        let inicio = pos + 8;
        // 0xFFFFFFFF é o marcador de "tamanho real no ds64 / até o
        // fim" do RF64 e de gravadores em streaming; só vale no data.
        let tamanho = if tamanho_bruto == 0xffff_ffff && id == b"data" {
            let restante = (dados.len() - inicio) as u64;
            tamanho_data_ds64.unwrap_or(restante).min(restante) as usize
        } else {
            tamanho_bruto as usize
        };
        let fim = inicio
            .checked_add(tamanho)
            .ok_or_else(|| format!("'{nome}': bloco WAVE com tamanho absurdo"))?;
        if fim > dados.len() {
            return Err(format!(
                "'{nome}': bloco WAVE '{}' passa do fim do arquivo (truncado?)",
                String::from_utf8_lossy(id)
            ));
        }
        match id {
            b"ds64" => {
                // RF64/BW64: riffSize u64, dataSize u64, sampleCount u64.
                if tamanho >= 16 {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&dados[inicio + 8..inicio + 16]);
                    tamanho_data_ds64 = Some(u64::from_le_bytes(b));
                }
            }
            b"fmt " => {
                if tamanho < 16 {
                    return Err(format!("'{nome}': bloco fmt curto demais"));
                }
                let mut tipo = ler_u16(dados, inicio);
                let canais = ler_u16(dados, inicio + 2);
                let taxa = ler_u32(dados, inicio + 4);
                let bits = ler_u16(dados, inicio + 14);
                let mut mascara = None;
                if tipo == 0xfffe {
                    // WAVE_FORMAT_EXTENSIBLE: máscara de canais no
                    // deslocamento 20, SubFormat GUID no 24 (os 2
                    // primeiros bytes são o tipo real).
                    if tamanho < 40 {
                        return Err(format!("'{nome}': fmt extensível curto demais"));
                    }
                    mascara = Some(ler_u32(dados, inicio + 20));
                    tipo = ler_u16(dados, inicio + 24);
                }
                formato = Some((tipo, canais, taxa, bits, mascara));
            }
            b"data" => audio = Some(&dados[inicio..fim]),
            _ => {}
        }
        // Blocos RIFF têm alinhamento par.
        pos = fim + (tamanho % 2);
    }
    let (tipo, canais, taxa, bits, mascara) =
        formato.ok_or_else(|| format!("'{nome}': WAVE sem bloco fmt"))?;
    let audio = audio.ok_or_else(|| format!("'{nome}': WAVE sem bloco data"))?;
    if canais == 0 || canais > 64 {
        return Err(format!(
            "'{nome}': WAVE com {canais} canais (esperado de 1 a 64)"
        ));
    }
    if taxa == 0 || taxa > 768_000 {
        return Err(format!(
            "'{nome}': WAVE com taxa de {taxa} Hz (fora do esperado)"
        ));
    }
    let bytes_amostra = match (tipo, bits) {
        (1, 8) | (6, 8) | (7, 8) => 1,
        (1, 16) => 2,
        (1, 24) => 3,
        (1, 32) | (3, 32) => 4,
        (3, 64) => 8,
        (1, outro) => {
            return Err(format!(
            "'{nome}': WAVE PCM de {outro} bits não suportado (suporto 8/16/24/32, float 32/64 e A-law/mu-law)"
        ))
        }
        (outro, _) => {
            return Err(format!(
            "'{nome}': WAVE comprimido (formato {outro}) não suportado; exporte PCM sem compressão"
        ))
        }
    };
    let quadro_bytes = bytes_amostra * canais as usize;
    let total = audio.len() / quadro_bytes;
    if total == 0 {
        return Err(format!("'{nome}': WAVE sem amostras de áudio"));
    }
    // Duração conferida antes de decodificar/alocar (ver para_cd).
    if total as u64 > taxa as u64 * MAXIMO_SEGUNDOS_AUDIO {
        return Err(format!(
            "'{nome}': WAVE longo demais para um CD (mais de 2 horas)"
        ));
    }
    // Posição de cada canal para o downmix: máscara do extensible
    // quando a contagem confere; senão a ordem padrão do WAVE.
    let posicoes: Vec<u32> = match mascara {
        Some(m) if m.count_ones() == canais as u32 => {
            (0..32).filter(|p| m & (1u32 << p) != 0).collect()
        }
        _ => posicoes_padrao(canais),
    };
    let mut coeficientes: Vec<(f32, f32)> =
        posicoes.iter().map(|&p| coeficientes_downmix(p)).collect();
    if canais > 2 {
        let soma_e: f32 = coeficientes.iter().map(|c| c.0).sum();
        let soma_d: f32 = coeficientes.iter().map(|c| c.1).sum();
        let maior = soma_e.max(soma_d);
        if maior > 1.0 {
            for c in &mut coeficientes {
                c.0 /= maior;
                c.1 /= maior;
            }
        }
    }
    let ler_amostra = |p: usize| -> i32 {
        match (tipo, bits) {
            (1, 8) => (audio[p] as i32 - 128) << 8,
            (6, 8) => decodificar_alaw(audio[p]),
            (7, 8) => decodificar_mulaw(audio[p]),
            (1, 16) => i16::from_le_bytes([audio[p], audio[p + 1]]) as i32,
            (1, 24) => {
                let bruto = (audio[p] as i32)
                    | ((audio[p + 1] as i32) << 8)
                    | ((audio[p + 2] as i32) << 16);
                (bruto << 8) >> 16
            }
            (1, 32) => {
                i32::from_le_bytes([audio[p], audio[p + 1], audio[p + 2], audio[p + 3]]) >> 16
            }
            (3, 32) => {
                let f = f32::from_le_bytes([audio[p], audio[p + 1], audio[p + 2], audio[p + 3]]);
                if !f.is_finite() {
                    0
                } else {
                    (f.clamp(-1.0, 1.0) * 32767.0).round() as i32
                }
            }
            (3, 64) => {
                let mut b = [0u8; 8];
                b.copy_from_slice(&audio[p..p + 8]);
                let f = f64::from_le_bytes(b);
                if !f.is_finite() {
                    0
                } else {
                    (f.clamp(-1.0, 1.0) * 32767.0).round() as i32
                }
            }
            _ => 0,
        }
    };
    // Decodifica direto para estéreo: guardar todos os canais antes
    // (64 canais x 8 bits) expandia um arquivo de 1 GiB para 2 GiB.
    let mut amostras: Vec<i16> = Vec::with_capacity(total * 2);
    for quadro in 0..total {
        let base = quadro * quadro_bytes;
        if canais == 1 {
            let v = ler_amostra(base).clamp(-32768, 32767) as i16;
            amostras.push(v);
            amostras.push(v);
        } else if canais == 2 {
            amostras.push(ler_amostra(base).clamp(-32768, 32767) as i16);
            amostras.push(ler_amostra(base + bytes_amostra).clamp(-32768, 32767) as i16);
        } else {
            let (mut esquerda, mut direita) = (0f32, 0f32);
            for (canal, &(ce, cd)) in coeficientes.iter().enumerate().take(canais as usize) {
                let v = ler_amostra(base + canal * bytes_amostra) as f32;
                esquerda += v * ce;
                direita += v * cd;
            }
            amostras.push(esquerda.round().clamp(-32768.0, 32767.0) as i16);
            amostras.push(direita.round().clamp(-32768.0, 32767.0) as i16);
        }
    }
    para_cd(&amostras, 2, taxa)
}

/// Decodifica MP3 (decodificador próprio) para PCM estéreo 44,1 kHz.
pub fn decodificar_mp3_arquivo(dados: &[u8], nome: &str) -> Resultado<Vec<i16>> {
    let (taxa, canais, amostras) =
        mp3::decodificar_mp3(dados).map_err(|e| format!("'{nome}': {e}"))?;
    para_cd(&amostras, canais, taxa)
}

/// Lê e decodifica o arquivo de áudio inteiro (WAVE ou MP3).
pub fn carregar_audio(caminho: &Path, eh_mp3: bool) -> Resultado<Vec<i16>> {
    let meta = std::fs::metadata(caminho)
        .map_err(|e| format!("não consegui abrir '{}': {e}", caminho.display()))?;
    if !meta.is_file() {
        return Err(format!("'{}' não é um arquivo comum", caminho.display()));
    }
    // Teto: MP3/WAV de CD não passa de ~1 GiB nem com folga.
    if meta.len() > 1024 * 1024 * 1024 {
        return Err(format!(
            "'{}' tem {} bytes: grande demais para áudio de um CD",
            caminho.display(),
            meta.len()
        ));
    }
    let dados = std::fs::read(caminho)
        .map_err(|e| format!("não consegui ler '{}': {e}", caminho.display()))?;
    let nome = caminho.display().to_string();
    if eh_mp3 {
        decodificar_mp3_arquivo(&dados, &nome)
    } else {
        decodificar_wave(&dados, &nome)
    }
}

/// Quadros de CD que o áudio ocupa (arredonda para cima; o resto do
/// último quadro é silêncio).
pub fn quadros_do_audio(amostras_estereo: &[i16]) -> u64 {
    let por_canal = (amostras_estereo.len() / 2) as u64;
    por_canal.div_ceil(AMOSTRAS_POR_QUADRO as u64)
}
