// CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
// Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
//
// Este programa é software livre: você pode redistribuir-lo e/ou modificá-lo
// sob os termos da GNU General Public License, versão 3, como publicada
// pela Free Software Foundation.
//
// Este programa é distribuído na esperança de ser útil, mas SEM NENHUMA
// GARANTIA. Veja a GNU General Public License para mais detalhes.
//
// SPDX-License-Identifier: GPL-3.0-only

//! Decodificador FLAC implementado neste projeto, sem dependências,
//! a partir da especificação do formato (quadros, subquadros e resíduo
//! Rice). Pensado para o codec `cdfl` do CHD/chdman: quadros FLAC crus
//! de áudio estéreo de 16 bits a 44,1 kHz, sem cabeçalho `fLaC`, no
//! início do hunk; o restante do hunk (subcanal em DEFLATE cru) não é
//! tocado — quem chama recebe quantos bytes os quadros consumiram.
//!
//! Cobertura: fluxo completo `fLaC` (blocos de metadados pulados,
//! STREAMINFO lido) e quadros crus soltos; subquadros constante,
//! verbatim, preditor fixo (ordens 0–4) e LPC (ordens 1–32); resíduo
//! Rice de 4 e de 5 bits com partições e código de escape (amostras
//! cruas); bits desperdiçados por amostra; canais independentes
//! (1–8) e estéreo left/side, right/side e mid/side. O CRC-8 do
//! cabeçalho de cada quadro e o CRC-16 do quadro inteiro são
//! conferidos. Como a API devolve `i16`, amostras com mais de 16 bits
//! são recusadas com mensagem (o `cdfl` é sempre 16 bits); o MD5 do
//! STREAMINFO não é conferido.

/// Decodifica um fluxo FLAC completo (`fLaC` + metadados + quadros) ou,
/// se os dados já começarem com o sincronismo de um quadro
/// (`0xFF 0xF8`/`0xF9`), uma sequência de quadros crus até o fim dos
/// dados. Devolve `(taxa de amostragem, canais, amostras intercaladas)`.
/// Num quadro cru que não declara a taxa (código 0, "vem do STREAMINFO",
/// que não existe aqui), a taxa devolvida é 0; a profundidade não
/// declarada é assumida como 16 bits, que é o caso do `cdfl`.
pub fn decodificar_flac(dados: &[u8]) -> Result<(u32, u16, Vec<i16>), String> {
    let inicio = pular_id3(dados);
    let dados = &dados[inicio..];
    if dados.starts_with(b"fLaC") {
        decodificar_fluxo(dados)
    } else if comeca_com_quadro(dados) {
        decodificar_quadros_soltos(dados)
    } else {
        Err("não é FLAC: faltam o marcador fLaC e o sincronismo de quadro".to_string())
    }
}

/// Decodifica quadros FLAC crus a partir do byte 0 — o formato do codec
/// `cdfl` do CHD — até juntar `amostras_por_canal` amostras por canal.
/// Devolve as amostras intercaladas (valores `i16`; a troca de bytes em
/// relação ao setor de CD é de quem integra) e quantos bytes os quadros
/// consumiram, para o chamador achar onde começa o restante do hunk
/// (o subcanal em DEFLATE cru). Se o último quadro trouxer amostras a
/// mais que o pedido, o excedente é descartado, mas o quadro é
/// decodificado e conferido por inteiro (inclusive o CRC-16).
pub fn decodificar_quadros_crus(
    dados: &[u8],
    amostras_por_canal: usize,
) -> Result<(Vec<i16>, usize), String> {
    if amostras_por_canal == 0 {
        return Ok((Vec::new(), 0));
    }
    let mut saida: Vec<i16> = Vec::new();
    let mut posicao = 0usize;
    let mut restantes = amostras_por_canal;
    let mut canais_esperados: Option<u16> = None;
    while restantes > 0 {
        if posicao >= dados.len() {
            return Err(format!(
                "quadros FLAC crus truncados: faltam {restantes} amostras por canal"
            ));
        }
        let quadro = decodificar_quadro(&dados[posicao..], 0, 16)
            .map_err(|erro| format!("quadro FLAC cru no byte {posicao}: {erro}"))?;
        // O cdfl é, por definição, estéreo de 16 bits a 44,1 kHz
        // (taxa não declarada no quadro é o caso normal dele).
        // Aceitar 48 kHz/mono/8 bits em silêncio reinterpretava o
        // áudio errado em vez de recusar o hunk corrompido/estranho.
        if quadro.canais != 2 {
            return Err(format!(
                "quadro FLAC cru de {} canais (o cdfl é estéreo)",
                quadro.canais
            ));
        }
        if quadro.bits != 16 {
            return Err(format!(
                "quadro FLAC cru de {} bits (o cdfl é 16 bits)",
                quadro.bits
            ));
        }
        if quadro.taxa != 0 && quadro.taxa != 44_100 {
            return Err(format!(
                "quadro FLAC cru de {} Hz (o cdfl é 44100 Hz)",
                quadro.taxa
            ));
        }
        match canais_esperados {
            None => {
                canais_esperados = Some(quadro.canais);
                let capacidade = amostras_por_canal
                    .checked_mul(quadro.canais as usize)
                    .ok_or("pedido de amostras grande demais")?;
                saida.reserve(capacidade.min(1 << 20));
            }
            Some(canais) if canais != quadro.canais => {
                return Err(format!(
                    "quadro FLAC cru muda os canais de {canais} para {}",
                    quadro.canais
                ));
            }
            _ => {}
        }
        let aproveitar = quadro.amostras_por_canal().min(restantes);
        quadro.intercalar(&mut saida, aproveitar);
        restantes -= aproveitar;
        posicao += quadro.consumidos;
    }
    Ok((saida, posicao))
}

/// Fluxo completo: marcador, metadados e quadros até o fim.
fn decodificar_fluxo(dados: &[u8]) -> Result<(u32, u16, Vec<i16>), String> {
    let mut posicao = 4usize; // marcador "fLaC"
    let mut informacoes: Option<InformacoesFluxo> = None;
    loop {
        if posicao + 4 > dados.len() {
            return Err("FLAC truncado nos blocos de metadados".to_string());
        }
        let ultimo = dados[posicao] & 0x80 != 0;
        let tipo = dados[posicao] & 0x7F;
        let comprimento = ((dados[posicao + 1] as usize) << 16)
            | ((dados[posicao + 2] as usize) << 8)
            | dados[posicao + 3] as usize;
        posicao += 4;
        if posicao + comprimento > dados.len() {
            return Err("bloco de metadados FLAC passa do fim dos dados".to_string());
        }
        let bloco = &dados[posicao..posicao + comprimento];
        match (informacoes.is_none(), tipo) {
            (true, 0) => informacoes = Some(ler_informacoes_fluxo(bloco)?),
            (true, _) => {
                return Err("primeiro bloco de metadados FLAC não é o STREAMINFO".to_string())
            }
            (false, 127) => return Err("tipo de metadados FLAC inválido (127)".to_string()),
            // STREAMINFO repetido e demais blocos (padding, comentários,
            // tabela de busca, imagem etc.) são simplesmente pulados.
            _ => {}
        }
        posicao += comprimento;
        if ultimo {
            break;
        }
    }
    let informacoes = informacoes.ok_or("FLAC sem STREAMINFO")?;
    // Teto de duração (2 horas): quadros constantes repetidos
    // expandem muito além do tamanho do arquivo.
    if informacoes.total_amostras > informacoes.taxa as u64 * 7200 {
        return Err("FLAC longo demais (mais de 2 horas)".to_string());
    }
    let mut saida: Vec<i16> = Vec::new();
    if informacoes.total_amostras > 0 {
        let capacidade = (informacoes.total_amostras as usize)
            .checked_mul(informacoes.canais as usize)
            .ok_or("STREAMINFO declara amostras demais")?;
        saida.reserve(capacidade.min(1 << 20));
    }
    let mut decodificadas: u64 = 0;
    while posicao < dados.len() {
        let quadro = decodificar_quadro(&dados[posicao..], informacoes.taxa, informacoes.bits)
            .map_err(|erro| format!("quadro FLAC no byte {posicao}: {erro}"))?;
        if quadro.canais != informacoes.canais {
            return Err(format!(
                "quadro FLAC tem {} canais, STREAMINFO diz {}",
                quadro.canais, informacoes.canais
            ));
        }
        if quadro.taxa != 0 && quadro.taxa != informacoes.taxa {
            return Err(format!(
                "quadro FLAC declara {} Hz, STREAMINFO diz {} Hz",
                quadro.taxa, informacoes.taxa
            ));
        }
        if quadro.bits != informacoes.bits {
            return Err(format!(
                "quadro FLAC declara {} bits, STREAMINFO diz {}",
                quadro.bits, informacoes.bits
            ));
        }
        decodificadas += quadro.amostras_por_canal() as u64;
        if decodificadas > informacoes.taxa as u64 * 7200 {
            return Err("FLAC longo demais (mais de 2 horas)".to_string());
        }
        let total = quadro.amostras_por_canal();
        quadro.intercalar(&mut saida, total);
        posicao += quadro.consumidos;
    }
    if informacoes.total_amostras > 0 && decodificadas != informacoes.total_amostras {
        return Err(format!(
            "FLAC declara {} amostras por canal no STREAMINFO, mas os quadros têm {decodificadas}",
            informacoes.total_amostras
        ));
    }
    Ok((informacoes.taxa, informacoes.canais, saida))
}

/// Quadros crus até o fim dos dados (sem STREAMINFO).
fn decodificar_quadros_soltos(dados: &[u8]) -> Result<(u32, u16, Vec<i16>), String> {
    let mut saida: Vec<i16> = Vec::new();
    let mut posicao = 0usize;
    let mut taxa = 0u32;
    let mut canais_esperados: Option<u16> = None;
    while posicao < dados.len() {
        let quadro = decodificar_quadro(&dados[posicao..], 0, 16)
            .map_err(|erro| format!("quadro FLAC cru no byte {posicao}: {erro}"))?;
        match canais_esperados {
            None => {
                canais_esperados = Some(quadro.canais);
                taxa = quadro.taxa;
            }
            Some(canais) if canais != quadro.canais => {
                return Err(format!(
                    "quadro FLAC cru muda os canais de {canais} para {}",
                    quadro.canais
                ));
            }
            _ => {}
        }
        if quadro.taxa != 0 {
            if taxa != 0 && taxa != quadro.taxa {
                return Err(format!(
                    "quadro FLAC cru muda a taxa de {taxa} Hz para {} Hz",
                    quadro.taxa
                ));
            }
            taxa = quadro.taxa;
        }
        let total = quadro.amostras_por_canal();
        // Teto de duração (taxa desconhecida: referência 44,1 kHz).
        let referencia = if taxa == 0 { 44_100 } else { taxa } as usize;
        if saida.len() / quadro.canais as usize + total > referencia * 7200 {
            return Err("FLAC longo demais (mais de 2 horas)".to_string());
        }
        quadro.intercalar(&mut saida, total);
        posicao += quadro.consumidos;
    }
    let canais = canais_esperados.ok_or("nenhum quadro FLAC nos dados")?;
    Ok((taxa, canais, saida))
}

struct InformacoesFluxo {
    taxa: u32,
    canais: u16,
    bits: u32,
    total_amostras: u64, // 0 = desconhecido
}

fn ler_informacoes_fluxo(bloco: &[u8]) -> Result<InformacoesFluxo, String> {
    if bloco.len() != 34 {
        return Err(format!(
            "STREAMINFO com {} bytes, o formato manda 34",
            bloco.len()
        ));
    }
    // 2+2 de tamanhos de bloco, 3+3 de tamanhos de quadro, depois:
    // 20 bits de taxa, 3 de canais-1, 5 de bits-1, 36 de total, MD5.
    let taxa = ((bloco[10] as u32) << 12) | ((bloco[11] as u32) << 4) | (bloco[12] as u32 >> 4);
    let canais = (((bloco[12] >> 1) & 0x07) + 1) as u16;
    let bits = (((bloco[12] & 0x01) << 4) | (bloco[13] >> 4)) as u32 + 1;
    let total_amostras = (((bloco[13] & 0x0F) as u64) << 32)
        | ((bloco[14] as u64) << 24)
        | ((bloco[15] as u64) << 16)
        | ((bloco[16] as u64) << 8)
        | bloco[17] as u64;
    if taxa == 0 {
        return Err("STREAMINFO com taxa de amostragem zero".to_string());
    }
    if bits > 16 {
        return Err(format!(
            "FLAC de {bits} bits não cabe na API i16 (o cdfl é 16 bits)"
        ));
    }
    Ok(InformacoesFluxo {
        taxa,
        canais,
        bits,
        total_amostras,
    })
}

/// Etiqueta ID3v2 antes do `fLaC`, que alguns gravadores colocam.
fn pular_id3(dados: &[u8]) -> usize {
    if dados.len() >= 10 && &dados[..3] == b"ID3" {
        let tamanho = ((dados[6] as usize & 0x7F) << 21)
            | ((dados[7] as usize & 0x7F) << 14)
            | ((dados[8] as usize & 0x7F) << 7)
            | (dados[9] as usize & 0x7F);
        let rodape = if dados[5] & 0x10 != 0 { 10 } else { 0 };
        let fim = 10 + tamanho + rodape;
        if fim <= dados.len() && dados[fim..].starts_with(b"fLaC") {
            return fim;
        }
    }
    0
}

fn comeca_com_quadro(dados: &[u8]) -> bool {
    dados.len() >= 2 && dados[0] == 0xFF && (dados[1] & 0xFE) == 0xF8
}

/// Um quadro já decodificado e descorrelacionado.
struct Quadro {
    taxa: u32, // 0 = não declarada no quadro nem herdada
    canais: u16,
    bits: u32,
    por_canal: Vec<Vec<i32>>,
    consumidos: usize,
}

impl Quadro {
    fn amostras_por_canal(&self) -> usize {
        self.por_canal.first().map_or(0, |canal| canal.len())
    }

    fn intercalar(&self, saida: &mut Vec<i16>, quantas: usize) {
        for indice in 0..quantas {
            for canal in &self.por_canal {
                // A faixa já foi conferida na decodificação do subquadro
                // e na descorrelação; o clamp é só uma trava final.
                saida.push(canal[indice].clamp(i16::MIN as i32, i16::MAX as i32) as i16);
            }
        }
    }
}

/// Decodifica um quadro no início de `dados`. `taxa_herdada` e
/// `bits_herdados` valem quando o cabeçalho usa o código 0
/// ("vem do STREAMINFO"); nos quadros crus do `cdfl` o chamador passa
/// taxa 0 (desconhecida) e 16 bits.
fn decodificar_quadro(
    dados: &[u8],
    taxa_herdada: u32,
    bits_herdados: u32,
) -> Result<Quadro, String> {
    let mut leitor = LeitorBits::novo(dados);
    let sincronismo = leitor.ler(14)?;
    if sincronismo != 0b11_1111_1111_1110 {
        return Err("sincronismo de quadro FLAC não encontrado".to_string());
    }
    let _reservado = leitor.ler(1)?;
    let _estrategia = leitor.ler(1)?; // 0 = tamanho fixo, 1 = variável
    let codigo_bloco = leitor.ler(4)? as u32;
    let codigo_taxa = leitor.ler(4)? as u32;
    let atribuicao_canais = leitor.ler(4)? as u32;
    let codigo_bits = leitor.ler(3)? as u32;
    let _reservado2 = leitor.ler(1)?;
    ler_numero_utf8(&mut leitor)?; // número do quadro/amostra, não usado

    let tamanho_bloco = match codigo_bloco {
        0 => return Err("código de tamanho de bloco 0 é reservado no FLAC".to_string()),
        1 => 192,
        2..=5 => 576usize << (codigo_bloco - 2),
        6 => leitor.ler(8)? as usize + 1,
        7 => leitor.ler(16)? as usize + 1,
        8..=15 => 256usize << (codigo_bloco - 8),
        _ => unreachable!(),
    };
    let taxa = match codigo_taxa {
        0 => taxa_herdada,
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8_000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12 => leitor.ler(8)? as u32 * 1_000,
        13 => leitor.ler(16)? as u32,
        14 => leitor.ler(16)? as u32 * 10,
        _ => return Err("código de taxa de amostragem 15 é inválido no FLAC".to_string()),
    };
    let bits = match codigo_bits {
        0 => bits_herdados,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        _ => {
            return Err(format!(
                "código de bits por amostra {codigo_bits} é reservado"
            ))
        }
    };
    if bits == 0 || bits > 16 {
        return Err(format!(
            "quadro FLAC de {bits} bits não cabe na API i16 (o cdfl é 16 bits)"
        ));
    }
    // Atribuição: 0–7 canais independentes; 8 left/side, 9 right/side,
    // 10 mid/side (o canal lateral tem um bit a mais).
    let (canais, bits_por_subquadro): (u16, Vec<u32>) = match atribuicao_canais {
        0..=7 => {
            let canais = (atribuicao_canais + 1) as u16;
            (canais, vec![bits; canais as usize])
        }
        8 => (2, vec![bits, bits + 1]),
        9 => (2, vec![bits + 1, bits]),
        10 => (2, vec![bits, bits + 1]),
        _ => {
            return Err(format!(
                "atribuição de canais {atribuicao_canais} é reservada no FLAC"
            ))
        }
    };

    // CRC-8 sobre todos os bytes do cabeçalho antes dele.
    let byte_crc8 = leitor.posicao_bytes();
    let crc8_lido = leitor.ler(8)? as u8;
    if leitor.posicao_bytes() != byte_crc8 + 1 {
        return Err("cabeçalho de quadro FLAC desalinhado".to_string());
    }
    if crc8(&dados[..byte_crc8]) != crc8_lido {
        return Err("CRC-8 do cabeçalho do quadro FLAC não confere".to_string());
    }

    let mut subquadros: Vec<Vec<i32>> = Vec::with_capacity(canais as usize);
    for &bits_canal in &bits_por_subquadro {
        subquadros.push(decodificar_subquadro(
            &mut leitor,
            tamanho_bloco,
            bits_canal,
        )?);
    }

    leitor.alinhar_byte()?;
    let byte_crc16 = leitor.posicao_bytes();
    if byte_crc16 + 2 > dados.len() {
        return Err("quadro FLAC truncado antes do CRC-16".to_string());
    }
    let crc16_lido = u16::from_be_bytes([dados[byte_crc16], dados[byte_crc16 + 1]]);
    if crc16(&dados[..byte_crc16]) != crc16_lido {
        return Err("CRC-16 do quadro FLAC não confere".to_string());
    }
    let consumidos = byte_crc16 + 2;

    let por_canal = descorrelacionar(subquadros, atribuicao_canais, bits)?;
    Ok(Quadro {
        taxa,
        canais,
        bits,
        por_canal,
        consumidos,
    })
}

fn descorrelacionar(
    mut subquadros: Vec<Vec<i32>>,
    atribuicao: u32,
    bits: u32,
) -> Result<Vec<Vec<i32>>, String> {
    let resultado = match atribuicao {
        8 => {
            // left/side: direito = esquerdo − lateral
            let (esquerdo, lateral) = subquadros.split_at_mut(1);
            for (esq, lat) in esquerdo[0].iter().zip(lateral[0].iter_mut()) {
                *lat = esq - *lat;
            }
            subquadros
        }
        9 => {
            // right/side: esquerdo = lateral + direito
            let (lateral, direito) = subquadros.split_at_mut(1);
            for (lat, dir) in lateral[0].iter_mut().zip(direito[0].iter()) {
                *lat += dir;
            }
            subquadros
        }
        10 => {
            // mid/side: mid guardado é (esq+dir)>>1; o bit perdido é o
            // bit baixo do lateral. Desfaz antes de somar/subtrair.
            let (meio, lateral) = subquadros.split_at_mut(1);
            for (mei, lat) in meio[0].iter_mut().zip(lateral[0].iter_mut()) {
                let meio_inteiro = (*mei << 1) | (*lat & 1);
                let esquerdo = (meio_inteiro + *lat) / 2;
                let direito = (meio_inteiro - *lat) / 2;
                *mei = esquerdo;
                *lat = direito;
            }
            subquadros
        }
        _ => subquadros,
    };
    // Quadro forjado (CRC válido) pode descorrelacionar para fora da
    // faixa de `bits`: isso é corrupção, não amostra para saturar
    // em silêncio no intercalar.
    if matches!(atribuicao, 8..=10) {
        let minimo = -(1i32 << (bits - 1));
        let maximo = (1i32 << (bits - 1)) - 1;
        for canal in &resultado {
            if canal.iter().any(|&v| v < minimo || v > maximo) {
                return Err(format!(
                    "amostra FLAC descorrelacionada fora da faixa de {bits} bits"
                ));
            }
        }
    }
    Ok(resultado)
}

/// Número codificado em "UTF-8 estendido" do cabeçalho (número do quadro
/// ou da primeira amostra). Só precisamos pular os bytes conferindo o
/// formato das continuações.
fn ler_numero_utf8(leitor: &mut LeitorBits) -> Result<(), String> {
    let primeiro = leitor.ler(8)? as u32;
    let continuacoes = if primeiro & 0x80 == 0 {
        0
    } else if primeiro & 0xE0 == 0xC0 {
        1
    } else if primeiro & 0xF0 == 0xE0 {
        2
    } else if primeiro & 0xF8 == 0xF0 {
        3
    } else if primeiro & 0xFC == 0xF8 {
        4
    } else if primeiro & 0xFE == 0xFC {
        5
    } else if primeiro == 0xFE {
        6
    } else {
        return Err("número codificado do quadro FLAC inválido".to_string());
    };
    for _ in 0..continuacoes {
        let byte = leitor.ler(8)? as u32;
        if byte & 0xC0 != 0x80 {
            return Err("continuação inválida no número do quadro FLAC".to_string());
        }
    }
    Ok(())
}

fn decodificar_subquadro(
    leitor: &mut LeitorBits,
    tamanho_bloco: usize,
    bits_canal: u32,
) -> Result<Vec<i32>, String> {
    if leitor.ler(1)? != 0 {
        return Err("bit de preenchimento do subquadro FLAC não é zero".to_string());
    }
    let tipo = leitor.ler(6)? as u32;
    let desperdicados = if leitor.ler(1)? == 1 {
        // Unário: zeros até o primeiro 1; o total é zeros + 1.
        let mut contagem = 1u32;
        while leitor.ler(1)? == 0 {
            contagem += 1;
            if contagem > 32 {
                return Err("bits desperdiçados demais no subquadro FLAC".to_string());
            }
        }
        contagem
    } else {
        0
    };
    if desperdicados >= bits_canal {
        return Err("bits desperdiçados alcançam a profundidade do canal".to_string());
    }
    let bits_efetivos = bits_canal - desperdicados;

    let mut amostras: Vec<i32> = Vec::with_capacity(tamanho_bloco);
    match tipo {
        0b000000 => {
            // Constante: uma amostra repetida pelo bloco inteiro.
            let valor = leitor.ler_sinal(bits_efetivos)? as i32;
            amostras.resize(tamanho_bloco, valor << desperdicados);
        }
        0b000001 => {
            // Verbatim: amostras cruas, sem predição.
            for _ in 0..tamanho_bloco {
                let valor = leitor.ler_sinal(bits_efetivos)? as i32;
                amostras.push(valor << desperdicados);
            }
        }
        0b001000..=0b001100 => {
            let ordem = (tipo - 0b001000) as usize;
            restaurar_fixo(leitor, tamanho_bloco, bits_efetivos, ordem, &mut amostras)?;
            deslocar(&mut amostras, desperdicados);
        }
        0b100000..=0b111111 => {
            let ordem = (tipo - 0b100000 + 1) as usize;
            restaurar_lpc(leitor, tamanho_bloco, bits_efetivos, ordem, &mut amostras)?;
            deslocar(&mut amostras, desperdicados);
        }
        _ => return Err(format!("tipo de subquadro FLAC {tipo:06b} é reservado")),
    }
    Ok(amostras)
}

fn deslocar(amostras: &mut [i32], desperdicados: u32) {
    if desperdicados > 0 {
        for amostra in amostras.iter_mut() {
            *amostra <<= desperdicados;
        }
    }
}

/// Confere que a amostra restaurada cabe na profundidade efetiva; fora
/// disso o quadro está corrompido (e o CRC-16 também reprovaria, mas
/// aqui evitamos estourar o `i32` no meio da restauração).
fn conferir_faixa(valor: i64, bits_efetivos: u32) -> Result<i32, String> {
    let minimo = -(1i64 << (bits_efetivos - 1));
    let maximo = (1i64 << (bits_efetivos - 1)) - 1;
    if valor < minimo || valor > maximo {
        return Err("amostra restaurada fora da faixa do canal (quadro corrompido)".to_string());
    }
    Ok(valor as i32)
}

fn restaurar_fixo(
    leitor: &mut LeitorBits,
    tamanho_bloco: usize,
    bits_efetivos: u32,
    ordem: usize,
    amostras: &mut Vec<i32>,
) -> Result<(), String> {
    if ordem > tamanho_bloco {
        return Err("preditor fixo com ordem maior que o bloco".to_string());
    }
    for _ in 0..ordem {
        amostras.push(leitor.ler_sinal(bits_efetivos)? as i32);
    }
    let residuo = decodificar_residuo(leitor, tamanho_bloco, ordem)?;
    for erro in residuo {
        let n = amostras.len();
        let previsto: i64 = match ordem {
            0 => 0,
            1 => amostras[n - 1] as i64,
            2 => 2 * amostras[n - 1] as i64 - amostras[n - 2] as i64,
            3 => 3 * amostras[n - 1] as i64 - 3 * amostras[n - 2] as i64 + amostras[n - 3] as i64,
            _ => {
                4 * amostras[n - 1] as i64 - 6 * amostras[n - 2] as i64 + 4 * amostras[n - 3] as i64
                    - amostras[n - 4] as i64
            }
        };
        amostras.push(conferir_faixa(previsto + erro as i64, bits_efetivos)?);
    }
    Ok(())
}

fn restaurar_lpc(
    leitor: &mut LeitorBits,
    tamanho_bloco: usize,
    bits_efetivos: u32,
    ordem: usize,
    amostras: &mut Vec<i32>,
) -> Result<(), String> {
    if ordem > tamanho_bloco {
        return Err("LPC com ordem maior que o bloco".to_string());
    }
    for _ in 0..ordem {
        amostras.push(leitor.ler_sinal(bits_efetivos)? as i32);
    }
    let precisao = leitor.ler(4)? as u32 + 1;
    if precisao == 16 {
        return Err("precisão de coeficientes LPC inválida (1111)".to_string());
    }
    let deslocamento = leitor.ler_sinal(5)? as i32;
    let mut coeficientes: Vec<i64> = Vec::with_capacity(ordem);
    for _ in 0..ordem {
        coeficientes.push(leitor.ler_sinal(precisao)?);
    }
    let residuo = decodificar_residuo(leitor, tamanho_bloco, ordem)?;
    for erro in residuo {
        let n = amostras.len();
        let mut soma: i64 = 0;
        for (i, coeficiente) in coeficientes.iter().enumerate() {
            soma += coeficiente * amostras[n - 1 - i] as i64;
        }
        let previsto = if deslocamento >= 0 {
            soma >> deslocamento
        } else {
            soma << (-deslocamento)
        };
        amostras.push(conferir_faixa(previsto + erro as i64, bits_efetivos)?);
    }
    Ok(())
}

/// Resíduo Rice particionado: método 0 = parâmetro de 4 bits,
/// método 1 = parâmetro de 5 bits; parâmetro todo em 1 é o escape para
/// amostras cruas com largura declarada em 5 bits.
fn decodificar_residuo(
    leitor: &mut LeitorBits,
    tamanho_bloco: usize,
    ordem_preditor: usize,
) -> Result<Vec<i32>, String> {
    let metodo = leitor.ler(2)? as u32;
    let bits_parametro = match metodo {
        0 => 4,
        1 => 5,
        _ => return Err(format!("método de resíduo FLAC {metodo} é reservado")),
    };
    let ordem_particao = leitor.ler(4)? as u32;
    let particoes = 1usize << ordem_particao;
    if tamanho_bloco % particoes != 0 {
        return Err("bloco FLAC não divide pelas partições do resíduo".to_string());
    }
    let por_particao = tamanho_bloco / particoes;
    if por_particao < ordem_preditor {
        return Err("primeira partição do resíduo menor que a ordem do preditor".to_string());
    }
    let escape = (1u32 << bits_parametro) - 1;
    let mut residuo: Vec<i32> = Vec::with_capacity(tamanho_bloco - ordem_preditor);
    for particao in 0..particoes {
        let quantas = if particao == 0 {
            por_particao - ordem_preditor
        } else {
            por_particao
        };
        let parametro = leitor.ler(bits_parametro)? as u32;
        if parametro == escape {
            let bits_crus = leitor.ler(5)? as u32;
            for _ in 0..quantas {
                let valor = leitor.ler_sinal(bits_crus)?;
                if valor < i32::MIN as i64 || valor > i32::MAX as i64 {
                    return Err("resíduo cru fora da faixa (quadro corrompido)".to_string());
                }
                residuo.push(valor as i32);
            }
        } else {
            for _ in 0..quantas {
                residuo.push(ler_rice(leitor, parametro)?);
            }
        }
    }
    Ok(residuo)
}

/// Um valor Rice: quociente em unário (zeros até o 1), resto em
/// `parametro` bits; o inteiro sem sinal resultante é desdobrado
/// (par → positivo, ímpar → negativo).
fn ler_rice(leitor: &mut LeitorBits, parametro: u32) -> Result<i32, String> {
    let mut quociente: u64 = 0;
    while leitor.ler(1)? == 0 {
        quociente += 1;
        // Um resíduo legítimo de canal de até 17 bits, mesmo com
        // parâmetro 0, fica muito abaixo disto; acima é corrupção.
        if quociente > (1 << 22) {
            return Err("quociente Rice grande demais (quadro corrompido)".to_string());
        }
    }
    let resto = if parametro > 0 {
        leitor.ler(parametro)?
    } else {
        0
    };
    if parametro > 0 && quociente > (1u64 << 31) >> parametro {
        return Err("resíduo Rice grande demais (quadro corrompido)".to_string());
    }
    let dobrado = (quociente << parametro) | resto;
    let valor = if dobrado % 2 == 0 {
        (dobrado / 2) as i64
    } else {
        -((dobrado.div_ceil(2)) as i64)
    };
    if valor < i32::MIN as i64 || valor > i32::MAX as i64 {
        return Err("resíduo Rice fora da faixa (quadro corrompido)".to_string());
    }
    Ok(valor as i32)
}

/// CRC-8 do cabeçalho do quadro: polinômio x^8+x^2+x+1, início 0.
fn crc8(dados: &[u8]) -> u8 {
    let mut crc: u8 = 0;
    for &byte in dados {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// CRC-16 do quadro inteiro: polinômio x^16+x^15+x^2+1, início 0.
fn crc16(dados: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in dados {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Leitor de bits big-endian (o FLAC grava do bit mais significativo
/// para o menos), com acumulador para não ler bit a bit do vetor.
struct LeitorBits<'a> {
    dados: &'a [u8],
    proximo_byte: usize,
    acumulador: u64,
    disponiveis: u32,
    bits_lidos: usize,
}

impl<'a> LeitorBits<'a> {
    fn novo(dados: &'a [u8]) -> Self {
        LeitorBits {
            dados,
            proximo_byte: 0,
            acumulador: 0,
            disponiveis: 0,
            bits_lidos: 0,
        }
    }

    fn ler(&mut self, quantos: u32) -> Result<u64, String> {
        if quantos == 0 {
            return Ok(0);
        }
        while self.disponiveis <= 56 && self.proximo_byte < self.dados.len() {
            self.acumulador = (self.acumulador << 8) | self.dados[self.proximo_byte] as u64;
            self.disponiveis += 8;
            self.proximo_byte += 1;
        }
        if self.disponiveis < quantos {
            return Err("quadro FLAC truncado".to_string());
        }
        let deslocamento = self.disponiveis - quantos;
        let mascara = if quantos >= 64 {
            u64::MAX
        } else {
            (1u64 << quantos) - 1
        };
        let valor = (self.acumulador >> deslocamento) & mascara;
        self.disponiveis -= quantos;
        if self.disponiveis == 0 {
            self.acumulador = 0;
        } else {
            self.acumulador &= (1u64 << self.disponiveis) - 1;
        }
        self.bits_lidos += quantos as usize;
        Ok(valor)
    }

    /// Valor com sinal em complemento de dois com `quantos` bits
    /// (0 bits = zero, usado no escape do resíduo).
    fn ler_sinal(&mut self, quantos: u32) -> Result<i64, String> {
        if quantos == 0 {
            return Ok(0);
        }
        let bruto = self.ler(quantos)?;
        let sinal = 1u64 << (quantos - 1);
        if bruto & sinal != 0 {
            Ok(bruto as i64 - (1i64 << quantos))
        } else {
            Ok(bruto as i64)
        }
    }

    fn alinhar_byte(&mut self) -> Result<(), String> {
        let resto = self.bits_lidos % 8;
        if resto != 0 {
            self.ler((8 - resto) as u32)?;
        }
        Ok(())
    }

    fn posicao_bytes(&self) -> usize {
        self.bits_lidos / 8
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn crcs_conhecidos() {
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
    }

    #[test]
    fn recusa_lixo() {
        assert!(decodificar_flac(b"").is_err());
        assert!(decodificar_flac(b"RIFF....").is_err());
        assert!(decodificar_quadros_crus(&[0xFF, 0xF8, 0x00], 588).is_err());
        assert_eq!(decodificar_quadros_crus(&[], 0).unwrap(), (Vec::new(), 0));
    }
}
