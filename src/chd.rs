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

//! CHD versão 5 (formato do MAME/chdman) para imagens de CD:
//! cabeçalho de 124 bytes, hunks de 8 quadros (19584 bytes), codec `cdzl`
//! (DEFLATE próprio) ou sem compressão, metadados CHT2 por trilha,
//! mapa comprimido com Huffman e SHA-1 bruto/combinado.
//! Também lê de volta (verificar/extrair) o que este formato guarda.

use crate::deflate;
use crate::disco::{
    concluir_parcial, criar_parcial, mesmo_arquivo, recusar_saida_sobre_entrada, texto_seguro,
    validar_disco, Disco, LeitorQuadros, ModoSubcanal, Resultado, Trilha, BYTES_QUADRO,
    BYTES_SETOR, MAXIMO_QUADROS_DISCO,
};
use crate::hash::{crc16_ccitt, crc16_ccitt_parcial, hex, sha1, Md5, Sha1};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const QUADROS_POR_HUNK: usize = 8;
pub const BYTES_HUNK: usize = QUADROS_POR_HUNK * BYTES_QUADRO; // 19584
const TAMANHO_CABECALHO: u64 = 124;
/// Tetos de sanidade na leitura: um CD tem ~56 mil hunks de 19584
/// bytes. Acima destes limites é cabeçalho corrompido tentando fazer
/// o programa alocar memória ou trabalhar para sempre, não um CD.
const MAXIMO_HUNKS: u64 = 2_000_000;
const MAXIMO_BYTES_HUNK: u32 = 16 * 1024 * 1024;
const MAXIMO_METADADOS: usize = 10_000;
/// Teto do total de bytes de metadados guardados: a cadeia pode
/// apontar para dentro dos próprios dados (metadados sobrepostos),
/// e um arquivo de 2 MB com 10 mil metadados de ~2 MB cada fazia o
/// programa tentar guardar ~20 GB e abortar por falta de memória.
/// Metadado de CD tem dezenas de bytes; 32 MiB é folga de sobra.
const MAXIMO_BYTES_METADADOS: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Compressao {
    Cdzl,
    Nenhuma,
}

pub struct RelatorioChd {
    pub bytes_saida: u64,
    pub quadros: u64,
    pub hunks: u64,
    pub sha1_bruto: String,
    pub sha1_combinado: String,
    pub md5_bruto: String,
}

fn metadado_trilha_modo(trilha: &Trilha, modo: ModoSubcanal) -> Vec<u8> {
    let subtipo = match modo {
        ModoSubcanal::Gerar => "RW_RAW",
        ModoSubcanal::Descartar => "NONE",
        ModoSubcanal::Preservar => {
            if trilha.tem_subcanal() {
                "RW_RAW"
            } else {
                "NONE"
            }
        }
    };
    // PGTYPE com V = pregap físico gravado; sem V = pregap virtual.
    // Igual ao chdman: pregap virtual fica PGTYPE:MODE1 (sem o V, é ignorado).
    let tipo_pregap = if trilha.pregap_fisico && trilha.pregap > 0 {
        format!("V{}", trilha.tipo.nome_chd())
    } else {
        "MODE1".to_string()
    };
    let texto = format!(
        "TRACK:{} TYPE:{} SUBTYPE:{} FRAMES:{} PREGAP:{} PGTYPE:{} PGSUB:NONE POSTGAP:{}",
        trilha.numero,
        trilha.tipo.nome_chd(),
        subtipo,
        trilha.quadros,
        trilha.pregap,
        tipo_pregap,
        trilha.postgap
    );
    let mut dados = texto.into_bytes();
    dados.push(0); // metadado de texto do CHD termina em NUL
    dados
}

fn sha1_combinado(bruto: &[u8; 20], metadados: &[([u8; 4], &[u8])]) -> [u8; 20] {
    // sha1 = SHA1(rawsha1 || registros ordenados de (tag || SHA1(metadado))),
    // só dos metadados com a flag de "entra no hash" (quem chama filtra).
    let mut registros: Vec<Vec<u8>> = metadados
        .iter()
        .map(|(tag, dados)| {
            let mut registro = tag.to_vec();
            registro.extend_from_slice(&sha1(dados));
            registro
        })
        .collect();
    registros.sort();
    let mut h = Sha1::novo();
    h.atualizar(bruto);
    for registro in &registros {
        h.atualizar(registro);
    }
    h.finalizar()
}

struct EscritorBitsMapa {
    bytes: Vec<u8>,
    acumulador: u32,
    bits: u32,
}

impl EscritorBitsMapa {
    fn novo() -> Self {
        EscritorBitsMapa {
            bytes: Vec::new(),
            acumulador: 0,
            bits: 0,
        }
    }
    /// Bits do mais significativo para o menos, como no mapa do CHD v5.
    fn escrever(&mut self, valor: u32, quantidade: u32) {
        if quantidade > 32 {
            return;
        }
        for i in (0..quantidade).rev() {
            self.acumulador = (self.acumulador << 1) | ((valor >> i) & 1);
            self.bits += 1;
            if self.bits == 8 {
                self.bytes.push(self.acumulador as u8);
                self.acumulador = 0;
                self.bits = 0;
            }
        }
    }
    fn terminar(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.bytes.push((self.acumulador << (8 - self.bits)) as u8);
        }
        self.bytes
    }
}

struct EntradaMapa {
    tipo: u8, // 0 = cdzl, 4 = gravado sem compressão
    comprimento: u32,
    deslocamento: u64,
    crc: u16,
}

/// Converte o disco para CHD v5. `progresso` recebe (hunks feitos, total).
pub fn escrever_chd(
    disco: &Disco,
    destino: &Path,
    compressao: Compressao,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioChd> {
    escrever_chd_com_opcoes(
        disco,
        destino,
        compressao,
        ModoSubcanal::Preservar,
        progresso,
    )
}

/// Escrita com modo de subcanal explícito. `Preservar` é o estável;
/// `Gerar`/`Descartar` são experimentais e só entram por aqui.
pub fn escrever_chd_com_opcoes(
    disco: &Disco,
    destino: &Path,
    compressao: Compressao,
    modo_subcanal: ModoSubcanal,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioChd> {
    validar_disco(disco)?;
    recusar_saida_sobre_entrada(disco, destino)?;
    // Grava em arquivo parcial e só renomeia no fim: erro no meio não
    // deixa CHD parcial com cara de pronto nem destrói o que já havia
    // (antes, o destino era truncado antes mesmo de abrir o BIN).
    let (parcial, arquivo_parcial) = criar_parcial(destino)?;
    match escrever_chd_para(disco, arquivo_parcial, compressao, modo_subcanal, progresso) {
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

fn escrever_chd_para(
    disco: &Disco,
    mut arquivo: File,
    compressao: Compressao,
    modo_subcanal: ModoSubcanal,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioChd> {
    let total_quadros = disco.total_quadros();
    let total_hunks = total_quadros.div_ceil(QUADROS_POR_HUNK as u64);
    if total_hunks > MAXIMO_HUNKS {
        return Err(format!(
            "disco com {total_quadros} quadros ({total_hunks} hunks): grande demais para um CD; o BIN é mesmo uma imagem de CD?"
        ));
    }
    let bytes_logicos = total_quadros
        .checked_mul(BYTES_QUADRO as u64)
        .ok_or("disco grande demais")?;
    let metadados: Vec<Vec<u8>> = disco
        .trilhas
        .iter()
        .map(|t| metadado_trilha_modo(t, modo_subcanal))
        .collect();

    // Abre os BINs antes de gravar: se a fonte sumiu ou truncou, o
    // parcial vazio é apagado por quem chama e o destino fica intacto.
    let mut leitor = LeitorQuadros::novo_com_subcanal(disco.clone(), modo_subcanal)?;
    arquivo
        .write_all(&[0u8; TAMANHO_CABECALHO as usize])
        .map_err(|e| format!("erro de escrita no CHD: {e}"))?;

    let mut sha_bruto = Sha1::novo();
    let mut md5_bruto = Md5::novo();
    let mut entradas: Vec<EntradaMapa> = Vec::new();
    let mut posicao = TAMANHO_CABECALHO;

    // Sem compressão, os hunks precisam cair em múltiplos do tamanho do hunk
    // (o mapa guarda deslocamento/tamanho_do_hunk). Reserva o mapa antes.
    let deslocamento_mapa_sem_compressao = if compressao == Compressao::Nenhuma {
        let fim_mapa = TAMANHO_CABECALHO + total_hunks * 4;
        let primeiro = fim_mapa.div_ceil(BYTES_HUNK as u64) * BYTES_HUNK as u64;
        arquivo
            .seek(SeekFrom::Start(primeiro))
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        posicao = primeiro;
        TAMANHO_CABECALHO
    } else {
        0
    };

    for indice_hunk in 0..total_hunks {
        let mut hunk = vec![0u8; BYTES_HUNK];
        for q in 0..QUADROS_POR_HUNK {
            match leitor.proximo()? {
                Some(quadro) => {
                    hunk[q * BYTES_QUADRO..(q + 1) * BYTES_QUADRO].copy_from_slice(&quadro)
                }
                None => break,
            }
        }
        // O último hunk pode passar do tamanho lógico: o hash bruto é só
        // sobre os bytes lógicos; o hunk gravado vai completo (zeros).
        let restantes = bytes_logicos.saturating_sub(indice_hunk * BYTES_HUNK as u64);
        let validos = (restantes.min(BYTES_HUNK as u64)) as usize;
        sha_bruto.atualizar(&hunk[..validos]);
        md5_bruto.atualizar(&hunk[..validos]);
        let crc = crc16_ccitt(&hunk);

        let (tipo, bloco) = match compressao {
            Compressao::Cdzl => {
                let bloco = comprimir_hunk_cd(&hunk);
                if bloco.len() < BYTES_HUNK {
                    (0u8, bloco)
                } else {
                    (4u8, hunk.clone())
                }
            }
            Compressao::Nenhuma => (4u8, hunk.clone()),
        };
        arquivo
            .write_all(&bloco)
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        entradas.push(EntradaMapa {
            tipo,
            comprimento: bloco.len() as u32,
            deslocamento: posicao,
            crc,
        });
        posicao = posicao
            .checked_add(bloco.len() as u64)
            .ok_or("CHD grande demais")?;
        progresso(indice_hunk + 1, total_hunks);
    }

    // Metadados CHT2 encadeados.
    let deslocamento_metadados = posicao;
    for (i, metadado) in metadados.iter().enumerate() {
        let proximo = if i + 1 < metadados.len() {
            posicao + 16 + metadado.len() as u64
        } else {
            0
        };
        let mut cabecalho = Vec::with_capacity(16);
        cabecalho.extend_from_slice(b"CHT2");
        cabecalho.push(1); // flags: entra no SHA-1 combinado
        cabecalho.extend_from_slice(&(metadado.len() as u32).to_be_bytes()[1..]);
        cabecalho.extend_from_slice(&proximo.to_be_bytes());
        arquivo
            .write_all(&cabecalho)
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        arquivo
            .write_all(metadado)
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        posicao = posicao
            .checked_add(16 + metadado.len() as u64)
            .ok_or("CHD grande demais")?;
    }

    let bruto = sha_bruto.finalizar();
    let registros: Vec<([u8; 4], &[u8])> =
        metadados.iter().map(|m| (*b"CHT2", m.as_slice())).collect();
    let combinado = sha1_combinado(&bruto, &registros);
    let md5 = md5_bruto.finalizar();

    let deslocamento_mapa = if compressao == Compressao::Nenhuma {
        // Mapa simples: um u32 por hunk (deslocamento / tamanho do hunk).
        arquivo
            .seek(SeekFrom::Start(deslocamento_mapa_sem_compressao))
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        for entrada in &entradas {
            let valor = u32::try_from(entrada.deslocamento / BYTES_HUNK as u64)
                .map_err(|_| "CHD grande demais para o mapa sem compressão".to_string())?;
            arquivo
                .write_all(&valor.to_be_bytes())
                .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        }
        deslocamento_mapa_sem_compressao
    } else {
        // Mapa comprimido no fim do arquivo.
        let mapa = codificar_mapa(&entradas);
        arquivo
            .seek(SeekFrom::Start(posicao))
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        arquivo
            .write_all(&mapa)
            .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
        let deslocamento = posicao;
        posicao = posicao
            .checked_add(mapa.len() as u64)
            .ok_or("CHD grande demais")?;
        deslocamento
    };

    // Cabeçalho v5.
    let mut cabecalho = Vec::with_capacity(TAMANHO_CABECALHO as usize);
    cabecalho.extend_from_slice(b"MComprHD");
    cabecalho.extend_from_slice(&(TAMANHO_CABECALHO as u32).to_be_bytes());
    cabecalho.extend_from_slice(&5u32.to_be_bytes());
    if compressao == Compressao::Cdzl {
        cabecalho.extend_from_slice(b"cdzl");
    } else {
        cabecalho.extend_from_slice(&0u32.to_be_bytes());
    }
    cabecalho.extend_from_slice(&[0u8; 12]); // demais codecs
    cabecalho.extend_from_slice(&bytes_logicos.to_be_bytes());
    cabecalho.extend_from_slice(&deslocamento_mapa.to_be_bytes());
    cabecalho.extend_from_slice(&deslocamento_metadados.to_be_bytes());
    cabecalho.extend_from_slice(&(BYTES_HUNK as u32).to_be_bytes());
    cabecalho.extend_from_slice(&(BYTES_QUADRO as u32).to_be_bytes());
    if compressao == Compressao::Cdzl {
        cabecalho.extend_from_slice(&bruto);
        cabecalho.extend_from_slice(&combinado);
    } else {
        // Como o chdman -c none: sem hashes no cabeçalho.
        cabecalho.extend_from_slice(&[0u8; 40]);
    }
    cabecalho.extend_from_slice(&[0u8; 20]); // sem pai
    debug_assert_eq!(cabecalho.len(), TAMANHO_CABECALHO as usize);
    arquivo
        .seek(SeekFrom::Start(0))
        .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
    arquivo
        .write_all(&cabecalho)
        .map_err(|e| format!("erro de escrita no CHD: {e}"))?;
    arquivo
        .flush()
        .map_err(|e| format!("erro de escrita no CHD: {e}"))?;

    Ok(RelatorioChd {
        bytes_saida: posicao,
        quadros: total_quadros,
        hunks: total_hunks,
        sha1_bruto: hex(&bruto),
        sha1_combinado: hex(&combinado),
        md5_bruto: hex(&md5),
    })
}

/// Hunk CD no codec cdzl: mapa de bits ECC (zerado: nada removido),
/// comprimento do fluxo de setores, setores comprimidos, subcanal comprimido.
fn comprimir_hunk_cd(hunk: &[u8]) -> Vec<u8> {
    let quadros = hunk.len() / BYTES_QUADRO;
    let mut setores = Vec::with_capacity(quadros * BYTES_SETOR);
    let mut subcanal = Vec::with_capacity(quadros * 96);
    for q in 0..quadros {
        let quadro = &hunk[q * BYTES_QUADRO..(q + 1) * BYTES_QUADRO];
        setores.extend_from_slice(&quadro[..BYTES_SETOR]);
        subcanal.extend_from_slice(&quadro[BYTES_SETOR..]);
    }
    let setores_comp = deflate::comprimir(&setores);
    let subcanal_comp = deflate::comprimir(&subcanal);
    if setores_comp.len() > u16::MAX as usize {
        // Não cabe no campo de 16 bits: devolve bloco maior que o hunk
        // para o chamador gravar o hunk sem compressão em vez de
        // truncar o comprimento em silêncio.
        return vec![0u8; hunk.len() + 1];
    }
    let mut bloco = Vec::with_capacity(1 + 2 + setores_comp.len() + subcanal_comp.len());
    bloco.push(0); // nenhum quadro teve sync/ECC removido
    bloco.extend_from_slice(&(setores_comp.len() as u16).to_be_bytes());
    bloco.extend_from_slice(&setores_comp);
    bloco.extend_from_slice(&subcanal_comp);
    bloco
}

/// Reconstrói sync + ECC de um setor MODE1/MODE2 forma 1 cujos
/// bytes foram zerados por outra ferramenta (bitmap ECC do hunk).
/// Paridade P/Q de Reed-Solomon do ECMA-130 sobre GF(2^8)/0x11d;
/// no MODE2 o cabeçalho entra zerado no cálculo e é restaurado.
fn reconstruir_sync_ecc(setor: &mut [u8]) {
    if setor.len() < BYTES_SETOR {
        return;
    }
    setor[0] = 0;
    for b in &mut setor[1..11] {
        *b = 0xff;
    }
    setor[11] = 0;
    // Tabelas GF(2^8) com polinômio primitivo 0x11d.
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut valor: u16 = 1;
    for (i, entrada) in exp.iter_mut().take(255).enumerate() {
        *entrada = valor as u8;
        log[valor as usize] = i as u8;
        valor <<= 1;
        if valor & 0x100 != 0 {
            valor ^= 0x11d;
        }
    }
    for i in 255..512 {
        exp[i] = exp[i - 255];
    }
    let modo2 = setor[15] == 2;
    let mut cabecalho = [0u8; 4];
    cabecalho.copy_from_slice(&setor[12..16]);
    if modo2 {
        setor[12..16].copy_from_slice(&[0, 0, 0, 0]);
    }
    // Paridade Reed-Solomon de duas síndromes (raízes 1 e alfa):
    // p ^ q = XOR dos dados; alfa*p ^ q = soma ponderada. Validado
    // contra o chdman 0.264 regenerando setores com bitmap ECC.
    let multiplicar = |x: u8, y: u8| -> u8 {
        if x == 0 || y == 0 {
            0
        } else {
            exp[log[x as usize] as usize + log[y as usize] as usize]
        }
    };
    for (majors, minors, mult_major, inc_minor, destino) in [
        (86usize, 24usize, 2usize, 86usize, 0x81cusize),
        (52, 43, 86, 88, 0x8c8),
    ] {
        let tamanho = majors * minors;
        for i in 0..majors {
            let mut indice = (i >> 1) * mult_major + (i & 1);
            let mut soma: u8 = 0;
            let mut ponderada: u8 = 0;
            for j in 0..minors {
                let temp = setor[12 + indice];
                indice += inc_minor;
                if indice >= tamanho {
                    indice -= tamanho;
                }
                soma ^= temp;
                // Peso alfa^(minors+1-j) da segunda síndrome.
                ponderada ^= multiplicar(exp[minors + 1 - j], temp);
            }
            // p = (soma ^ ponderada) / (alfa ^ 1); q = soma ^ p.
            let numerador = soma ^ ponderada;
            let p = if numerador == 0 {
                0
            } else {
                exp[(log[numerador as usize] as usize + 255 - log[(exp[1] ^ 1) as usize] as usize)
                    % 255]
            };
            setor[destino + i] = p;
            setor[destino + i + majors] = soma ^ p;
        }
    }
    if modo2 {
        setor[12..16].copy_from_slice(&cabecalho);
    }
}

fn montar_hunk(setores: &[u8], subcanal: &[u8], quadros: usize) -> Vec<u8> {
    let mut hunk = vec![0u8; quadros * BYTES_QUADRO];
    for q in 0..quadros {
        hunk[q * BYTES_QUADRO..q * BYTES_QUADRO + BYTES_SETOR]
            .copy_from_slice(&setores[q * BYTES_SETOR..(q + 1) * BYTES_SETOR]);
        hunk[q * BYTES_QUADRO + BYTES_SETOR..(q + 1) * BYTES_QUADRO]
            .copy_from_slice(&subcanal[q * 96..(q + 1) * 96]);
    }
    hunk
}

/// Hunk CD comprimido. `cdzl` (estável): bitmap ECC + comprimento +
/// DEFLATE(setores) + DEFLATE(subcanal). `cdlz`/`cdfl` e bitmap ECC
/// com sync/ECC removido são leitura experimental e exigem
/// `experimental` ligado — sem ele, recusa com motivo.
fn descomprimir_hunk_cd(
    bloco: &[u8],
    quadros: usize,
    codec: &str,
    experimental: bool,
) -> Resultado<Vec<u8>> {
    if codec == "cdfl" {
        if !experimental {
            return Err(
                "CHD cdfl (CD FLAC): leitura experimental desligada (ligue a opção experimental de leitura de CHD)"
                    .to_string(),
            );
        }
        // Sem bitmap nem comprimento: frames FLAC crus e depois o
        // subcanal em DEFLATE cru. Amostras FLAC são o setor com os
        // bytes de cada amostra trocados.
        let amostras_por_canal = quadros * crate::audio::AMOSTRAS_POR_QUADRO;
        let (amostras, consumidos) =
            crate::flac::decodificar_quadros_crus(bloco, amostras_por_canal)?;
        if amostras.len() != amostras_por_canal * 2 {
            return Err(format!(
                "hunk cdfl produziu {} amostras, esperado {}",
                amostras.len(),
                amostras_por_canal * 2
            ));
        }
        let mut setores = vec![0u8; quadros * BYTES_SETOR];
        for (i, amostra) in amostras.iter().enumerate() {
            setores[i * 2..i * 2 + 2].copy_from_slice(&amostra.to_be_bytes());
        }
        let subcanal = deflate::descomprimir(&bloco[consumidos..], Some(quadros * 96))?;
        return Ok(montar_hunk(&setores, &subcanal, quadros));
    }
    let bytes_mapa = quadros.div_ceil(8);
    if bloco.len() < bytes_mapa + 2 {
        return Err(format!("hunk {codec} curto demais"));
    }
    let bitmap = &bloco[..bytes_mapa];
    let tem_removido = bitmap.iter().any(|&b| b != 0);
    if tem_removido && !experimental {
        return Err(
            "hunk com sync/ECC removido (gerado por outra ferramenta): reconstrução experimental desligada (ligue a opção experimental de leitura de CHD)"
                .to_string(),
        );
    }
    let comprimento_setores =
        u16::from_be_bytes([bloco[bytes_mapa], bloco[bytes_mapa + 1]]) as usize;
    let inicio = bytes_mapa + 2;
    if inicio + comprimento_setores > bloco.len() {
        return Err(format!("hunk {codec} com comprimento de setores inválido"));
    }
    let fluxo_setores = &bloco[inicio..inicio + comprimento_setores];
    let mut setores = match codec {
        "cdzl" => deflate::descomprimir(fluxo_setores, Some(quadros * BYTES_SETOR))?,
        "cdlz" => {
            if !experimental {
                return Err(
                    "CHD cdlz (CD LZMA): leitura experimental desligada (ligue a opção experimental de leitura de CHD)"
                        .to_string(),
                );
            }
            crate::lzma::descomprimir_lzma_parametros(
                fluxo_setores,
                3,
                0,
                2,
                1 << 26,
                quadros * BYTES_SETOR,
            )?
        }
        outro => {
            return Err(format!(
                "codec CD '{outro}' não suportado para leitura aqui"
            ))
        }
    };
    if tem_removido {
        for q in 0..quadros {
            if bitmap[q / 8] & (1 << (q % 8)) != 0 {
                reconstruir_sync_ecc(&mut setores[q * BYTES_SETOR..(q + 1) * BYTES_SETOR]);
            }
        }
    }
    let subcanal =
        deflate::descomprimir(&bloco[inicio + comprimento_setores..], Some(quadros * 96))?;
    Ok(montar_hunk(&setores, &subcanal, quadros))
}

fn codificar_mapa(entradas: &[EntradaMapa]) -> Vec<u8> {
    // Árvore de Huffman de comprimentos iguais (4 bits p/ 16 símbolos):
    // códigos = valor do símbolo; serialização RLE: escape, 4, 13 (=16 códigos).
    let mut escritor = EscritorBitsMapa::novo();
    escritor.escrever(1, 4);
    escritor.escrever(4, 4);
    escritor.escrever(13, 4);
    // Passagem 1: tipo de cada hunk.
    for entrada in entradas {
        escritor.escrever(entrada.tipo as u32, 4);
    }
    // Passagem 2: comprimento (15 bits) + CRC-16, ou só CRC-16 se gravado.
    for entrada in entradas {
        if entrada.tipo != 4 {
            escritor.escrever(entrada.comprimento, 15);
        }
        escritor.escrever(entrada.crc as u32, 16);
    }
    let fluxo = escritor.terminar();

    // CRC-16 sobre o mapa expandido (12 bytes por entrada), calculado
    // em pedaços para não montar o mapa expandido inteiro na memória.
    let mut crc_mapa: u16 = 0xffff;
    for entrada in entradas {
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &[entrada.tipo]);
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &entrada.comprimento.to_be_bytes()[1..]);
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &entrada.deslocamento.to_be_bytes()[2..]);
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &entrada.crc.to_be_bytes());
    }

    let mut mapa = Vec::with_capacity(16 + fluxo.len());
    mapa.extend_from_slice(&(fluxo.len() as u32).to_be_bytes());
    mapa.extend_from_slice(&TAMANHO_CABECALHO.to_be_bytes()[2..]); // primeiro hunk
    mapa.extend_from_slice(&crc_mapa.to_be_bytes());
    mapa.push(15); // bits de comprimento
    mapa.push(0); // bits de autorreferência (não usadas)
    mapa.push(0); // bits de referência ao pai (sem pai)
    mapa.push(0); // reservado
    mapa.extend_from_slice(&fluxo);
    mapa
}

// ---------- Leitura / verificação ----------

pub struct InfoChd {
    pub versao: u32,
    pub codecs: Vec<String>,
    pub bytes_logicos: u64,
    pub bytes_hunk: u32,
    pub bytes_unidade: u32,
    pub sha1_bruto: String,
    pub sha1_combinado: String,
    pub metadados: Vec<String>,
}

struct Metadado {
    tag: [u8; 4],
    flags: u8,
    dados: Vec<u8>,
}

struct ChdLido {
    info: InfoChd,
    entradas: Vec<EntradaMapa>,
    metadados: Vec<Metadado>,
    /// Codec de cada posição 0..3 do cabeçalho ("" = posição vazia).
    /// A posição importa: o tipo do hunk é o índice nesta tabela, e
    /// pular posições vazias deslocava os codecs em silêncio.
    codecs_posicao: [String; 4],
    sem_compressao: bool,
    tamanho_arquivo: u64,
    bruto_cabecalho: [u8; 20],
    combinado_cabecalho: [u8; 20],
}

fn ler_u32(dados: &[u8], posicao: usize) -> u32 {
    u32::from_be_bytes([
        dados[posicao],
        dados[posicao + 1],
        dados[posicao + 2],
        dados[posicao + 3],
    ])
}
fn ler_u64(dados: &[u8], posicao: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&dados[posicao..posicao + 8]);
    u64::from_be_bytes(bytes)
}

fn ler_chd(caminho: &Path) -> Resultado<(File, ChdLido)> {
    // Arquivo comum conferido ANTES de abrir: `verificar` num FIFO
    // travava o processo esperando quem escrevesse nele.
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
    let tamanho_arquivo = meta.len();
    let mut cabecalho = [0u8; TAMANHO_CABECALHO as usize];
    arquivo.read_exact(&mut cabecalho).map_err(|_| {
        format!(
            "arquivo curto demais para ser CHD ({} bytes; o cabeçalho v5 tem {TAMANHO_CABECALHO})",
            tamanho_arquivo
        )
    })?;
    if &cabecalho[0..8] != b"MComprHD" {
        return Err("não é um CHD (assinatura MComprHD ausente)".to_string());
    }
    let tamanho_cabecalho = ler_u32(&cabecalho, 8);
    if tamanho_cabecalho as u64 != TAMANHO_CABECALHO {
        return Err(format!(
            "cabeçalho CHD com tamanho {tamanho_cabecalho}, esperado {TAMANHO_CABECALHO} (v5): arquivo corrompido"
        ));
    }
    let versao = ler_u32(&cabecalho, 12);
    if versao != 5 {
        return Err(format!("CHD versão {versao}: este conversor lê a versão 5"));
    }
    let mut codecs_posicao: [String; 4] = Default::default();
    for i in 0..4 {
        let tag = &cabecalho[16 + i * 4..20 + i * 4];
        if tag != [0, 0, 0, 0] {
            // Sanitizado: codec com ESC no cabeçalho injetava ANSI no
            // terminal via info-chd e mensagens de erro.
            codecs_posicao[i] = texto_seguro(&String::from_utf8_lossy(tag));
        }
    }
    let sem_compressao = codecs_posicao.iter().all(|c| c.is_empty());
    let codecs: Vec<String> = codecs_posicao
        .iter()
        .filter(|c| !c.is_empty())
        .cloned()
        .collect();
    let bytes_logicos = ler_u64(&cabecalho, 32);
    let deslocamento_mapa = ler_u64(&cabecalho, 40);
    let deslocamento_metadados = ler_u64(&cabecalho, 48);
    let bytes_hunk = ler_u32(&cabecalho, 56);
    let bytes_unidade = ler_u32(&cabecalho, 60);
    let mut bruto_cabecalho = [0u8; 20];
    bruto_cabecalho.copy_from_slice(&cabecalho[64..84]);
    let mut combinado_cabecalho = [0u8; 20];
    combinado_cabecalho.copy_from_slice(&cabecalho[84..104]);
    if cabecalho[104..124] != [0u8; 20] {
        return Err(
            "CHD delta (com arquivo pai): não suportado aqui; gere um CHD completo".to_string(),
        );
    }
    // Validações de sanidade antes de qualquer conta ou alocação:
    // bytes_hunk 0 era divisão por zero; bytes_logicos absurdo era
    // tentativa de alocar centenas de terabytes para a tabela de hunks.
    if bytes_hunk == 0 || bytes_hunk > MAXIMO_BYTES_HUNK {
        return Err(format!(
            "tamanho de hunk inválido no cabeçalho CHD: {bytes_hunk} bytes (arquivo corrompido)"
        ));
    }
    if bytes_unidade == 0 || bytes_hunk % bytes_unidade != 0 {
        return Err(format!(
            "unidade de {bytes_unidade} bytes não divide o hunk de {bytes_hunk} bytes no cabeçalho CHD (arquivo corrompido)"
        ));
    }
    if codecs_posicao
        .iter()
        .any(|c| matches!(c.as_str(), "cdzl" | "cdlz" | "cdfl"))
        && bytes_unidade as usize != BYTES_QUADRO
    {
        return Err(format!(
            "CHD de CD com unidade de {bytes_unidade} bytes, esperado {BYTES_QUADRO} (quadro de CD)"
        ));
    }
    if bytes_logicos == 0 {
        // CHD sem compressão com lógico zerado "verificava" com
        // sucesso (0 hunks, sem hashes para conferir).
        return Err("CHD com tamanho lógico zerado no cabeçalho: arquivo corrompido".to_string());
    }
    let total_hunks = bytes_logicos.div_ceil(bytes_hunk as u64);
    if total_hunks > MAXIMO_HUNKS {
        return Err(format!(
            "CHD declara {bytes_logicos} bytes lógicos ({total_hunks} hunks): grande demais para um CD, cabeçalho corrompido"
        ));
    }
    if deslocamento_mapa > tamanho_arquivo {
        return Err(format!(
            "mapa do CHD aponta para o byte {deslocamento_mapa}, além do fim do arquivo ({tamanho_arquivo} bytes): arquivo truncado ou corrompido"
        ));
    }

    // Metadados encadeados, com proteção contra ciclo (um `proximo`
    // apontando para trás fazia a leitura girar para sempre) e contra
    // comprimento além do arquivo (alocação antes da leitura).
    let mut metadados_texto: Vec<String> = Vec::new();
    let mut metadados: Vec<Metadado> = Vec::new();
    let mut bytes_metadados: usize = 0;
    let mut visitados: HashSet<u64> = HashSet::new();
    let mut posicao = deslocamento_metadados;
    while posicao != 0 {
        if !visitados.insert(posicao) {
            return Err("cadeia de metadados do CHD tem um ciclo: arquivo corrompido".to_string());
        }
        if metadados.len() >= MAXIMO_METADADOS {
            return Err(format!(
                "CHD com mais de {MAXIMO_METADADOS} metadados: arquivo corrompido"
            ));
        }
        if posicao
            .checked_add(16)
            .map_or(true, |fim| fim > tamanho_arquivo)
        {
            return Err(format!(
                "metadado do CHD no byte {posicao}, além do fim do arquivo ({tamanho_arquivo} bytes): arquivo truncado ou corrompido"
            ));
        }
        arquivo
            .seek(SeekFrom::Start(posicao))
            .map_err(|e| format!("erro de leitura no CHD: {e}"))?;
        let mut cab = [0u8; 16];
        arquivo
            .read_exact(&mut cab)
            .map_err(|e| format!("erro de leitura nos metadados do CHD: {e}"))?;
        let comprimento = ((cab[5] as usize) << 16) | ((cab[6] as usize) << 8) | cab[7] as usize;
        let proximo = ler_u64(&cab, 8);
        if (comprimento as u64) > tamanho_arquivo.saturating_sub(posicao + 16) {
            return Err(format!(
                "metadado do CHD declara {comprimento} bytes no byte {posicao}, além do fim do arquivo ({tamanho_arquivo} bytes): arquivo truncado ou corrompido"
            ));
        }
        // Teto do total guardado, conferido antes de alocar: a cadeia
        // pode sobrepor metadados e multiplicar a memória (ver
        // MAXIMO_BYTES_METADADOS).
        bytes_metadados = bytes_metadados
            .checked_add(comprimento)
            .ok_or_else(|| "metadados do CHD grandes demais: arquivo corrompido".to_string())?;
        if bytes_metadados > MAXIMO_BYTES_METADADOS {
            return Err(format!(
                "metadados do CHD somam mais de {MAXIMO_BYTES_METADADOS} bytes: arquivo corrompido"
            ));
        }
        let mut dados = vec![0u8; comprimento];
        arquivo
            .read_exact(&mut dados)
            .map_err(|e| format!("erro de leitura nos metadados do CHD: {e}"))?;
        // Texto para exibição sem caracteres de controle e truncado:
        // metadado malformado com ESC injetava sequência ANSI no
        // terminal de quem roda info-chd (a tag também), e metadado
        // gigante inundava a tela. Os dados crus seguem intactos.
        let mut texto_exibicao: String = String::from_utf8_lossy(&dados)
            .trim_end_matches('\0')
            .chars()
            .take(512)
            .map(|c| if c.is_control() { '?' } else { c })
            .collect();
        if dados.len() > 512 {
            texto_exibicao.push_str(&format!("… ({} bytes)", dados.len()));
        }
        metadados_texto.push(format!(
            "{} {}",
            texto_seguro(&String::from_utf8_lossy(&cab[0..4])),
            texto_exibicao
        ));
        metadados.push(Metadado {
            tag: [cab[0], cab[1], cab[2], cab[3]],
            flags: cab[4],
            dados,
        });
        posicao = proximo;
    }

    let entradas = if sem_compressao {
        // Mapa simples: um u32 por hunk, gravado no arquivo.
        let bytes_mapa = total_hunks
            .checked_mul(4)
            .ok_or("mapa do CHD grande demais")?;
        if deslocamento_mapa
            .checked_add(bytes_mapa)
            .map_or(true, |fim| fim > tamanho_arquivo)
        {
            return Err(format!(
                "mapa do CHD ({total_hunks} hunks) passa do fim do arquivo ({tamanho_arquivo} bytes): arquivo truncado ou corrompido"
            ));
        }
        arquivo
            .seek(SeekFrom::Start(deslocamento_mapa))
            .map_err(|e| format!("erro de leitura no CHD: {e}"))?;
        let mut entradas = Vec::with_capacity(total_hunks.min(65_536) as usize);
        for _ in 0..total_hunks {
            let mut bytes = [0u8; 4];
            arquivo
                .read_exact(&mut bytes)
                .map_err(|e| format!("erro de leitura no mapa do CHD: {e}"))?;
            let valor = u32::from_be_bytes(bytes) as u64;
            let deslocamento = valor
                .checked_mul(bytes_hunk as u64)
                .ok_or("deslocamento de hunk grande demais no mapa do CHD")?;
            entradas.push(EntradaMapa {
                tipo: 4,
                comprimento: bytes_hunk,
                deslocamento,
                crc: 0,
            });
        }
        entradas
    } else {
        decodificar_mapa(
            &mut arquivo,
            deslocamento_mapa,
            total_hunks,
            bytes_hunk,
            tamanho_arquivo,
        )?
    };

    Ok((
        arquivo,
        ChdLido {
            info: InfoChd {
                versao,
                codecs,
                bytes_logicos,
                bytes_hunk,
                bytes_unidade,
                sha1_bruto: hex(&bruto_cabecalho),
                sha1_combinado: hex(&combinado_cabecalho),
                metadados: metadados_texto,
            },
            entradas,
            metadados,
            codecs_posicao,
            sem_compressao,
            tamanho_arquivo,
            bruto_cabecalho,
            combinado_cabecalho,
        },
    ))
}

struct LeitorBitsMapa<'a> {
    dados: &'a [u8],
    bit: usize,
}

impl<'a> LeitorBitsMapa<'a> {
    fn ler(&mut self, quantidade: u32) -> Resultado<u32> {
        let mut valor = 0u32;
        for _ in 0..quantidade {
            let byte = self.dados.get(self.bit / 8).ok_or("mapa CHD truncado")?;
            valor = (valor << 1) | ((byte >> (7 - (self.bit % 8))) & 1) as u32;
            self.bit += 1;
        }
        Ok(valor)
    }
}

fn decodificar_mapa(
    arquivo: &mut File,
    deslocamento: u64,
    total_hunks: u64,
    bytes_hunk: u32,
    tamanho_arquivo: u64,
) -> Resultado<Vec<EntradaMapa>> {
    if deslocamento
        .checked_add(16)
        .map_or(true, |fim| fim > tamanho_arquivo)
    {
        return Err(format!(
            "mapa do CHD no byte {deslocamento}, além do fim do arquivo ({tamanho_arquivo} bytes): arquivo truncado ou corrompido"
        ));
    }
    arquivo
        .seek(SeekFrom::Start(deslocamento))
        .map_err(|e| format!("erro de leitura no CHD: {e}"))?;
    let mut cab = [0u8; 16];
    arquivo
        .read_exact(&mut cab)
        .map_err(|e| format!("erro de leitura no mapa do CHD: {e}"))?;
    let comprimento_mapa = ler_u32(&cab, 0) as usize;
    let inicio_dados = ((cab[4] as u64) << 40)
        | ((cab[5] as u64) << 32)
        | ((cab[6] as u64) << 24)
        | ((cab[7] as u64) << 16)
        | ((cab[8] as u64) << 8)
        | cab[9] as u64;
    let crc_esperado = u16::from_be_bytes([cab[10], cab[11]]);
    let bits_comprimento = cab[12] as u32;
    let bits_proprio = cab[13] as u32;
    let bits_pai = cab[14] as u32;
    if bits_comprimento > 32 || bits_proprio > 32 || bits_pai > 32 {
        return Err(format!(
            "mapa do CHD com larguras de bits absurdas ({bits_comprimento}/{bits_proprio}/{bits_pai}): arquivo corrompido"
        ));
    }
    // O comprimento declarado é conferido contra o arquivo antes de
    // alocar: antes, um u32 corrompido virava alocação de até 4 GiB.
    if (comprimento_mapa as u64) > tamanho_arquivo.saturating_sub(deslocamento + 16) {
        return Err(format!(
            "mapa do CHD declara {comprimento_mapa} bytes no byte {deslocamento}, além do fim do arquivo ({tamanho_arquivo} bytes): arquivo truncado ou corrompido"
        ));
    }
    let mut fluxo = vec![0u8; comprimento_mapa];
    arquivo
        .read_exact(&mut fluxo)
        .map_err(|e| format!("erro de leitura no mapa do CHD: {e}"))?;
    let mut leitor = LeitorBitsMapa {
        dados: &fluxo,
        bit: 0,
    };

    // Árvore de Huffman dos tipos (16 símbolos, comprimentos RLE de 4 bits).
    let mut comprimentos = [0u8; 16];
    let mut indice = 0usize;
    while indice < 16 {
        let valor = leitor.ler(4)? as u8;
        if valor == 1 {
            let seguinte = leitor.ler(4)? as u8;
            if seguinte == 1 {
                comprimentos[indice] = 1;
                indice += 1;
            } else {
                let repeticoes = leitor.ler(4)? as usize + 3;
                for _ in 0..repeticoes {
                    if indice < 16 {
                        comprimentos[indice] = seguinte;
                        indice += 1;
                    }
                }
            }
        } else {
            comprimentos[indice] = valor;
            indice += 1;
        }
    }
    // Comprimentos sobrescritos (Kraft > 1) nunca são válidos: os
    // códigos canônicos colidiriam e o tipo lido sairia errado em
    // silêncio (o CRC do mapa só confere no fim, sobre o já lido).
    let maximo = *comprimentos.iter().max().unwrap_or(&0);
    if maximo > 0 {
        let soma: u64 = comprimentos
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| 1u64 << (maximo - c))
            .sum();
        if soma > (1u64 << maximo) {
            return Err(
                "comprimentos de Huffman sobrescritos no mapa do CHD: arquivo corrompido"
                    .to_string(),
            );
        }
    }
    // Códigos canônicos do CHD: do comprimento maior para o menor.
    let mut codigos = [0u32; 16];
    let mut codigo_atual = 0u32;
    for comprimento in (1..=maximo).rev() {
        for simbolo in 0..16 {
            if comprimentos[simbolo] == comprimento {
                codigos[simbolo] = codigo_atual;
                codigo_atual += 1;
            }
        }
        codigo_atual >>= 1;
    }
    let ler_tipo = |leitor: &mut LeitorBitsMapa| -> Resultado<u8> {
        let mut codigo = 0u32;
        for comprimento in 1..=maximo {
            codigo = (codigo << 1) | leitor.ler(1)?;
            for simbolo in 0..16 {
                if comprimentos[simbolo] == comprimento && codigos[simbolo] == codigo {
                    return Ok(simbolo as u8);
                }
            }
        }
        Err("tipo inválido no mapa CHD".to_string())
    };

    // Passagem 1: tipos, com repetições. O tipo anterior começa em 0
    // (codec 0): o chdman abre o mapa com repetição longa do tipo 0
    // quando os primeiros hunks usam o codec principal.
    // Pré-alocação limitada e repetições cortadas no total declarado:
    // o vetor nunca passa de total_hunks (já limitado na leitura do
    // cabeçalho), por mais que o fluxo tente expandir.
    let mut tipos: Vec<u8> = Vec::with_capacity(total_hunks.min(65_536) as usize);
    let mut anterior: u8 = 0;
    while (tipos.len() as u64) < total_hunks {
        let tipo = ler_tipo(&mut leitor)?;
        let repeticoes = match tipo {
            7 => 3 + ler_tipo(&mut leitor)? as usize,
            8 => {
                let alto = ler_tipo(&mut leitor)? as usize;
                let baixo = ler_tipo(&mut leitor)? as usize;
                19 + (alto << 4) + baixo
            }
            _ => {
                tipos.push(tipo);
                anterior = tipo;
                continue;
            }
        };
        let faltam = (total_hunks - tipos.len() as u64) as usize;
        for _ in 0..repeticoes.min(faltam) {
            tipos.push(anterior);
        }
    }

    // Passagem 2: campos de cada hunk.
    let mut entradas: Vec<EntradaMapa> = Vec::with_capacity(tipos.len().min(65_536));
    let mut posicao = inicio_dados;
    let mut ultimo_proprio = 0u64;
    for &tipo in &tipos {
        match tipo {
            0..=3 => {
                let comprimento = leitor.ler(bits_comprimento)?;
                let crc = leitor.ler(16)? as u16;
                entradas.push(EntradaMapa {
                    tipo,
                    comprimento,
                    deslocamento: posicao,
                    crc,
                });
                posicao = posicao
                    .checked_add(comprimento as u64)
                    .ok_or("deslocamentos do mapa do CHD grandes demais")?;
            }
            4 => {
                let crc = leitor.ler(16)? as u16;
                entradas.push(EntradaMapa {
                    tipo,
                    comprimento: bytes_hunk,
                    deslocamento: posicao,
                    crc,
                });
                posicao = posicao
                    .checked_add(bytes_hunk as u64)
                    .ok_or("deslocamentos do mapa do CHD grandes demais")?;
            }
            5 => {
                ultimo_proprio = leitor.ler(bits_proprio)? as u64;
                entradas.push(EntradaMapa {
                    tipo,
                    comprimento: 0,
                    deslocamento: ultimo_proprio,
                    crc: 0,
                });
            }
            9 => entradas.push(EntradaMapa {
                tipo: 5,
                comprimento: 0,
                deslocamento: ultimo_proprio,
                crc: 0,
            }),
            10 => {
                ultimo_proprio = ultimo_proprio.saturating_add(1);
                entradas.push(EntradaMapa {
                    tipo: 5,
                    comprimento: 0,
                    deslocamento: ultimo_proprio,
                    crc: 0,
                });
            }
            6 | 11 | 12 | 13 => {
                if tipo == 6 {
                    let _ = leitor.ler(bits_pai)?;
                }
                return Err("CHD com pai (delta): não suportado aqui".to_string());
            }
            _ => return Err(format!("tipo de hunk desconhecido no mapa: {tipo}")),
        }
    }

    // Confere o CRC do mapa expandido, em pedaços (sem montar o
    // mapa expandido inteiro na memória).
    let mut crc_mapa: u16 = 0xffff;
    for entrada in &entradas {
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &[entrada.tipo]);
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &entrada.comprimento.to_be_bytes()[1..]);
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &entrada.deslocamento.to_be_bytes()[2..]);
        crc_mapa = crc16_ccitt_parcial(crc_mapa, &entrada.crc.to_be_bytes());
    }
    if crc_mapa != crc_esperado {
        return Err("CRC do mapa CHD não confere: arquivo corrompido ou formato inesperado".into());
    }
    Ok(entradas)
}

fn ler_hunk(
    arquivo: &mut File,
    chd: &ChdLido,
    indice: usize,
    experimental: bool,
) -> Resultado<Vec<u8>> {
    // Autorreferências (tipo 5) resolvidas em laço com limite de
    // passos: a versão recursiva estourava a pilha num ciclo
    // (hunk apontando para si mesmo) e indexava fora do vetor num
    // índice corrompido.
    let mut atual = indice;
    let mut passos = 0usize;
    let entrada = loop {
        let entrada = chd.entradas.get(atual).ok_or_else(|| {
            format!(
                "hunk {indice} referencia o hunk {atual}, mas o CHD só tem {} hunks: arquivo corrompido",
                chd.entradas.len()
            )
        })?;
        if entrada.tipo != 5 {
            break entrada;
        }
        passos += 1;
        if passos > chd.entradas.len() {
            return Err(format!(
                "hunk {indice} tem autorreferência em ciclo: arquivo corrompido"
            ));
        }
        atual = usize::try_from(entrada.deslocamento).map_err(|_| {
            format!("hunk {indice} referencia um hunk grande demais: arquivo corrompido")
        })?;
    };
    if entrada.deslocamento == 0 && chd.sem_compressao {
        // Mapa sem compressão com deslocamento 0 = hunk de zeros.
        return Ok(vec![0u8; chd.info.bytes_hunk as usize]);
    }
    // Teto plausível do bloco antes de alocar: um hunk comprimido
    // nunca passa muito do tamanho descomprimido, e o gravado sem
    // compressão tem exatamente esse tamanho. Sem isto, um mapa
    // forjado declarando 3 GB num arquivo esparso desse tamanho
    // abortava o processo na alocação, sem erro legível.
    let teto_bloco = if entrada.tipo == 4 {
        chd.info.bytes_hunk as u64
    } else {
        chd.info.bytes_hunk as u64 * 2 + 65_536
    };
    if entrada.comprimento as u64 > teto_bloco {
        return Err(format!(
            "hunk {atual} declara bloco de {} bytes para um hunk de {} bytes: arquivo corrompido",
            entrada.comprimento, chd.info.bytes_hunk
        ));
    }
    // Confere o bloco contra o tamanho do arquivo antes de alocar:
    // comprimento corrompido não vira alocação gigante.
    if entrada
        .deslocamento
        .checked_add(entrada.comprimento as u64)
        .map_or(true, |fim| fim > chd.tamanho_arquivo)
    {
        return Err(format!(
            "hunk {atual} está no byte {} com {} bytes, além do fim do arquivo ({} bytes): arquivo truncado ou corrompido",
            entrada.deslocamento, entrada.comprimento, chd.tamanho_arquivo
        ));
    }
    arquivo
        .seek(SeekFrom::Start(entrada.deslocamento))
        .map_err(|e| format!("erro de leitura no hunk {atual}: {e}"))?;
    let mut bloco = vec![0u8; entrada.comprimento as usize];
    arquivo
        .read_exact(&mut bloco)
        .map_err(|e| format!("erro de leitura no hunk {atual}: {e}"))?;
    let hunk = if entrada.tipo == 4 {
        bloco
    } else {
        let codec = chd
            .codecs_posicao
            .get(entrada.tipo as usize)
            .map(|s| s.as_str())
            .unwrap_or("");
        match codec {
            "cdzl" | "cdlz" | "cdfl" => {
                let quadros = chd.info.bytes_hunk as usize / BYTES_QUADRO;
                descomprimir_hunk_cd(&bloco, quadros, codec, experimental)?
            }
            "zlib" => deflate::descomprimir(&bloco, Some(chd.info.bytes_hunk as usize))?,
            "lzma" => {
                if !experimental {
                    return Err(
                        "CHD lzma: leitura experimental desligada (ligue a opção experimental de leitura de CHD)"
                            .to_string(),
                    );
                }
                crate::lzma::descomprimir_lzma_parametros(&bloco, 3, 0, 2, 1 << 26, chd.info.bytes_hunk as usize)?
            }
            "" => {
                return Err(format!(
                    "hunk {atual} usa o codec {}, mas essa posição do cabeçalho está vazia: arquivo corrompido",
                    entrada.tipo
                ))
            }
            outro => {
                return Err(format!(
                    "codec '{outro}' não suportado para leitura aqui (estável: cdzl/zlib/sem compressão; experimental: cdlz/cdfl/lzma)"
                ))
            }
        }
    };
    if hunk.len() != chd.info.bytes_hunk as usize {
        return Err(format!(
            "hunk {atual} produziu {} bytes, esperado {} (tamanho do hunk)",
            hunk.len(),
            chd.info.bytes_hunk
        ));
    }
    if !chd.sem_compressao && crc16_ccitt(&hunk) != entrada.crc {
        return Err(format!("CRC do hunk {atual} não confere"));
    }
    Ok(hunk)
}

pub fn informacoes(caminho: &Path) -> Resultado<InfoChd> {
    let (_, chd) = ler_chd(caminho)?;
    Ok(chd.info)
}

pub struct RelatorioVerificacao {
    pub hunks: u64,
    pub sha1_bruto: String,
    pub md5_bruto: String,
    pub hashes_conferem: bool,
    pub observacao: String,
}

/// Verifica de verdade: descomprime todos os hunks, confere CRCs e SHA-1.
pub fn verificar(
    caminho: &Path,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioVerificacao> {
    verificar_com_opcoes(caminho, false, progresso)
}

/// `experimental`: aceita cdlz/cdfl/lzma e reconstrução sync/ECC.
pub fn verificar_com_opcoes(
    caminho: &Path,
    experimental: bool,
    progresso: &mut dyn FnMut(u64, u64),
) -> Resultado<RelatorioVerificacao> {
    let (mut arquivo, chd) = ler_chd(caminho)?;
    let total = chd.entradas.len() as u64;
    let mut sha = Sha1::novo();
    let mut md5 = Md5::novo();
    let mut restantes = chd.info.bytes_logicos;
    for indice in 0..chd.entradas.len() {
        let hunk = ler_hunk(&mut arquivo, &chd, indice, experimental)?;
        let validos = restantes.min(hunk.len() as u64) as usize;
        sha.atualizar(&hunk[..validos]);
        md5.atualizar(&hunk[..validos]);
        restantes -= validos as u64;
        progresso(indice as u64 + 1, total);
    }
    let bruto = sha.finalizar();
    // Sem hash no cabeçalho só é o esperado no CHD sem compressão
    // (chdman -c none). Num CHD comprimido, hash zerado é corrupção,
    // não "conferido" — antes qualquer hash zerado passava.
    let sem_hash = chd.sem_compressao
        && chd.bruto_cabecalho == [0u8; 20]
        && chd.combinado_cabecalho == [0u8; 20];
    let registros: Vec<([u8; 4], &[u8])> = chd
        .metadados
        .iter()
        .filter(|m| m.flags & 1 != 0)
        .map(|m| (m.tag, m.dados.as_slice()))
        .collect();
    let combinado = sha1_combinado(&bruto, &registros);
    let completo = restantes == 0;
    let conferem = completo
        && (sem_hash || (bruto == chd.bruto_cabecalho && combinado == chd.combinado_cabecalho));
    Ok(RelatorioVerificacao {
        hunks: total,
        sha1_bruto: hex(&bruto),
        md5_bruto: hex(&md5.finalizar()),
        hashes_conferem: conferem,
        observacao: if !completo {
            format!("CHD incompleto: faltaram {restantes} bytes lógicos depois do último hunk")
        } else if sem_hash {
            "CHD sem compressão não guarda hashes no cabeçalho; estrutura conferida".into()
        } else if conferem {
            "SHA-1 bruto e combinado conferem com o cabeçalho".into()
        } else {
            "SHA-1 NÃO confere com o cabeçalho".into()
        },
    })
}

/// Extrai de volta para CUE/BIN (um BIN único), para conferir a ida e volta.
pub fn extrair_cue_bin(caminho_chd: &Path, caminho_cue: &Path) -> Resultado<Vec<String>> {
    extrair_cue_bin_com_opcoes(caminho_chd, caminho_cue, false)
}

pub fn extrair_cue_bin_com_opcoes(
    caminho_chd: &Path,
    caminho_cue: &Path,
    experimental: bool,
) -> Resultado<Vec<String>> {
    let nome_bin = caminho_cue.with_extension("bin");
    if mesmo_arquivo(caminho_cue, caminho_chd) || mesmo_arquivo(&nome_bin, caminho_chd) {
        return Err(format!(
            "a saída '{}' é o próprio CHD de entrada: escolha outro nome",
            caminho_cue.display()
        ));
    }
    if mesmo_arquivo(caminho_cue, &nome_bin) {
        return Err(format!(
            "caminho de saída inválido: '{}'",
            caminho_cue.display()
        ));
    }
    let nome_arquivo_bin = nome_bin
        .file_name()
        .ok_or_else(|| format!("caminho de saída inválido: '{}'", caminho_cue.display()))?
        .to_string_lossy()
        .into_owned();
    // Aspas/controle quebram a folha (e ESC injetava ANSI quando o
    // CUE gerado era exibido); barra invertida o leitor de CUE troca
    // por "/" e a volta não encontrava o BIN.
    if nome_arquivo_bin.contains('"')
        || nome_arquivo_bin.contains('\\')
        || nome_arquivo_bin.chars().any(|c| c.is_control())
    {
        return Err(format!(
            "nome de arquivo '{}' não cabe numa folha CUE (aspas, barra invertida ou caractere de controle)",
            texto_seguro(&nome_arquivo_bin)
        ));
    }
    let (mut arquivo, chd) = ler_chd(caminho_chd)?;
    if chd.info.bytes_unidade as usize != BYTES_QUADRO {
        return Err(format!(
            "CHD com unidade de {} bytes não é imagem de CD (quadro de {BYTES_QUADRO}): nada a extrair para CUE/BIN",
            chd.info.bytes_unidade
        ));
    }
    let quadros_por_hunk = chd.info.bytes_hunk as usize / BYTES_QUADRO;
    // O limite é o tamanho lógico declarado, não o que os hunks
    // alcançam: lógico de 8 quadros e pouco com metadado de 12
    // fazia a extração escrever quadros além do disco declarado.
    if chd.info.bytes_logicos % BYTES_QUADRO as u64 != 0 {
        return Err(format!(
            "CHD com {} bytes lógicos, que não é múltiplo do quadro de CD ({BYTES_QUADRO}): arquivo corrompido",
            chd.info.bytes_logicos
        ));
    }
    let quadros_disponiveis = chd.info.bytes_logicos / BYTES_QUADRO as u64;

    // Interpreta e valida os metadados de trilha ANTES de criar
    // qualquer saída. Antes, campo ausente virava 0 em silêncio e um
    // FRAMES gigante fazia a extração escrever zeros até encher o
    // disco (quadro ausente era substituído por zeros).
    struct TrilhaExtraida {
        numero: u32,
        tipo: String,
        subtipo: String,
        quadros: u64,
        pregap: u64,
        tipo_pregap: String,
        postgap: u64,
    }
    let mut trilhas: Vec<TrilhaExtraida> = Vec::new();
    for metadado in &chd.metadados {
        if &metadado.tag != b"CHT2" && &metadado.tag != b"CHTR" {
            continue; // outro metadado (ex.: geometria): não é trilha
        }
        let texto = String::from_utf8_lossy(&metadado.dados)
            .trim_end_matches('\0')
            .to_string();
        // Para mensagens: ESC no metadado injetava ANSI no terminal.
        let texto_exibicao = texto_seguro(&texto);
        let campo = |nome: &str| -> Option<String> {
            texto
                .split_whitespace()
                .find_map(|parte| parte.strip_prefix(&format!("{nome}:")))
                .map(|v| v.to_string())
        };
        let numero_texto = campo("TRACK")
            .ok_or_else(|| format!("metadado de trilha sem TRACK: '{texto_exibicao}'"))?;
        let numero: u32 = numero_texto
            .parse()
            .map_err(|_| format!("metadado de trilha com TRACK inválido: '{texto_exibicao}'"))?;
        let tipo = campo("TYPE")
            .filter(|t| !t.is_empty())
            .ok_or_else(|| format!("metadado da trilha {numero} sem TYPE: '{texto_exibicao}'"))?;
        let quadros_texto = campo("FRAMES")
            .ok_or_else(|| format!("metadado da trilha {numero} sem FRAMES: '{texto_exibicao}'"))?;
        let quadros: u64 = quadros_texto.parse().map_err(|_| {
            format!("metadado da trilha {numero} com FRAMES inválido: '{texto_exibicao}'")
        })?;
        let pregap: u64 = match campo("PREGAP") {
            Some(v) => v.parse().map_err(|_| {
                format!("metadado da trilha {numero} com PREGAP inválido: '{texto_exibicao}'")
            })?,
            None => 0,
        };
        let postgap: u64 = match campo("POSTGAP") {
            Some(v) => v.parse().map_err(|_| {
                format!("metadado da trilha {numero} com POSTGAP inválido: '{texto_exibicao}'")
            })?,
            None => 0,
        };
        trilhas.push(TrilhaExtraida {
            numero,
            tipo,
            subtipo: campo("SUBTYPE").unwrap_or_default(),
            quadros,
            pregap,
            tipo_pregap: campo("PGTYPE").unwrap_or_default(),
            postgap,
        });
    }
    if trilhas.is_empty() {
        return Err("CHD sem metadados de trilha (CHT2): não é imagem de CD".into());
    }
    if trilhas.len() > 99 {
        return Err(format!(
            "CHD com {} trilhas nos metadados: um CD tem no máximo 99",
            trilhas.len()
        ));
    }
    let mut avisos = Vec::new();
    let mut total_alinhado: u64 = 0;
    let mut anterior = 0u32;
    for trilha in &trilhas {
        if !(1..=99).contains(&trilha.numero) || trilha.numero <= anterior {
            return Err(format!(
                "metadados com trilha {} fora de ordem, repetida ou fora de 1..=99",
                trilha.numero
            ));
        }
        anterior = trilha.numero;
        if trilha.quadros == 0 {
            return Err(format!(
                "metadado da trilha {} com FRAMES:0 (trilha vazia)",
                trilha.numero
            ));
        }
        if trilha.pregap > MAXIMO_QUADROS_DISCO || trilha.postgap > MAXIMO_QUADROS_DISCO {
            return Err(format!(
                "trilha {}: pregap de {} e postgap de {} quadros nos metadados: grande demais para um CD, arquivo corrompido",
                trilha.numero, trilha.pregap, trilha.postgap
            ));
        }
        let pregap_fisico = trilha.tipo_pregap.starts_with('V') && trilha.pregap > 0;
        if pregap_fisico && trilha.pregap >= trilha.quadros {
            return Err(format!(
                "trilha {}: pregap físico de {} quadros não cabe nos {} quadros da trilha",
                trilha.numero, trilha.pregap, trilha.quadros
            ));
        }
        total_alinhado = total_alinhado
            .checked_add(trilha.quadros.div_ceil(4).saturating_mul(4))
            .ok_or("metadados de trilha grandes demais")?;
    }
    if total_alinhado > quadros_disponiveis {
        return Err(format!(
            "metadados declaram {total_alinhado} quadros de trilha, mas o CHD só tem {quadros_disponiveis} quadros de dados: arquivo corrompido"
        ));
    }
    if total_alinhado != quadros_disponiveis {
        avisos.push(format!(
            "metadados somam {total_alinhado} quadros (com alinhamento), mas o tamanho lógico do CHD é de {quadros_disponiveis} quadros: extraindo só as trilhas declaradas"
        ));
    }

    // Integridade antes de extrair: o CRC-16 por hunk não pega
    // reconstrução sync/ECC errada nem CRC ajustado à mão; o SHA-1
    // do cabeçalho pega. CHD que não confere não vira BIN "bom".
    // (CHD sem compressão e sem hashes segue aceito, como no
    // verificar.) Custo: descomprime duas vezes.
    let relatorio = verificar_com_opcoes(caminho_chd, experimental, &mut |_, _| {})?;
    if !relatorio.hashes_conferem {
        return Err(format!(
            "CHD não confere na verificação ({}): extração recusada para não gerar BIN errado",
            relatorio.observacao
        ));
    }

    // Monta o CUE e a lista de escrita validando os tipos, ainda sem
    // tocar no disco.
    let mut cue = String::new();
    cue.push_str(&format!("FILE \"{nome_arquivo_bin}\" BINARY\n"));
    struct Escrita {
        tipo_audio: bool,
        bytes_uteis: usize,
        com_subcanal: bool,
        quadros: u64,
    }
    let mut escritas: Vec<Escrita> = Vec::new();
    let mut posicao_cue = 0u64; // em quadros no BIN de saída
    for trilha in &trilhas {
        let (tipo_cue_base, bytes_uteis) = match trilha.tipo.as_str() {
            "AUDIO" => ("AUDIO", 2352),
            "MODE1" => ("MODE1/2048", 2048),
            "MODE1_RAW" => ("MODE1/2352", 2352),
            "MODE2" => ("MODE2/2336", 2336),
            "MODE2_RAW" => ("MODE2/2352", 2352),
            "MODE2_FORM1" => ("MODE2/2048", 2048),
            outro => {
                return Err(format!(
                    "tipo de trilha no CHD não suportado: {}",
                    texto_seguro(outro)
                ))
            }
        };
        let tem_subcanal = trilha.subtipo != "NONE" && !trilha.subtipo.is_empty();
        // Subcanal só cabe no BIN junto de setor de 2352 (vira 2448).
        // AUDIO com subcanal vira AUDIO/2448: antes saía "AUDIO" com
        // 2448 bytes por quadro no BIN, e a releitura desalinhava tudo.
        let com_subcanal = tem_subcanal && bytes_uteis == 2352;
        if tem_subcanal && !com_subcanal {
            avisos.push(format!(
                "trilha {}: subcanal ({}) não cabe junto de setor de {bytes_uteis} bytes no CUE/BIN e ficou de fora",
                trilha.numero,
                texto_seguro(&trilha.subtipo)
            ));
        }
        let tipo_cue = if com_subcanal {
            match tipo_cue_base {
                "AUDIO" => "AUDIO/2448".to_string(),
                outro => outro.replace("/2352", "/2448"),
            }
        } else {
            tipo_cue_base.to_string()
        };
        cue.push_str(&format!("  TRACK {:02} {}\n", trilha.numero, tipo_cue));
        let pregap_fisico = trilha.tipo_pregap.starts_with('V') && trilha.pregap > 0;
        let tempo = |quadros: u64| {
            format!(
                "{:02}:{:02}:{:02}",
                quadros / 4500,
                (quadros / 75) % 60,
                quadros % 75
            )
        };
        if pregap_fisico {
            cue.push_str(&format!("    INDEX 00 {}\n", tempo(posicao_cue)));
            let indice01 = posicao_cue
                .checked_add(trilha.pregap)
                .ok_or("posições de trilha grandes demais nos metadados")?;
            cue.push_str(&format!("    INDEX 01 {}\n", tempo(indice01)));
        } else {
            if trilha.pregap > 0 {
                cue.push_str(&format!("    PREGAP {}\n", tempo(trilha.pregap)));
            }
            cue.push_str(&format!("    INDEX 01 {}\n", tempo(posicao_cue)));
        }
        if trilha.postgap > 0 {
            cue.push_str(&format!("    POSTGAP {}\n", tempo(trilha.postgap)));
        }
        posicao_cue = posicao_cue
            .checked_add(trilha.quadros)
            .ok_or("posições de trilha grandes demais nos metadados")?;
        escritas.push(Escrita {
            tipo_audio: trilha.tipo == "AUDIO",
            bytes_uteis,
            com_subcanal,
            quadros: trilha.quadros,
        });
    }

    // Grava BIN e CUE em arquivos parciais, lendo hunk a hunk (antes
    // o disco inteiro era carregado na memória), e só renomeia no fim.
    let (parcial_bin, mut bin) = criar_parcial(&nome_bin)?;
    let (parcial_cue, mut arquivo_cue) = match criar_parcial(caminho_cue) {
        Ok(par) => par,
        Err(erro) => {
            let _ = std::fs::remove_file(&parcial_bin);
            return Err(erro);
        }
    };
    let resultado = (|| -> Resultado<()> {
        let mut hunk_cache: Option<(usize, Vec<u8>)> = None;
        let mut posicao_quadro: u64 = 0;
        for escrita in &escritas {
            for _ in 0..escrita.quadros {
                let indice_hunk = (posicao_quadro / quadros_por_hunk as u64) as usize;
                let dentro = (posicao_quadro % quadros_por_hunk as u64) as usize;
                if hunk_cache.as_ref().map(|(i, _)| *i) != Some(indice_hunk) {
                    hunk_cache = Some((
                        indice_hunk,
                        ler_hunk(&mut arquivo, &chd, indice_hunk, experimental)?,
                    ));
                }
                let hunk = match hunk_cache.as_ref() {
                    Some((_, hunk)) => hunk,
                    None => return Err("erro interno ao extrair: hunk não carregado".into()),
                };
                let mut quadro = [0u8; BYTES_QUADRO];
                quadro.copy_from_slice(&hunk[dentro * BYTES_QUADRO..(dentro + 1) * BYTES_QUADRO]);
                if escrita.tipo_audio {
                    // No CHD o áudio fica com os bytes de cada amostra trocados.
                    for par in quadro[..BYTES_SETOR].chunks_exact_mut(2) {
                        par.swap(0, 1);
                    }
                }
                bin.write_all(&quadro[..escrita.bytes_uteis])
                    .map_err(|e| format!("erro de escrita no BIN extraído: {e}"))?;
                if escrita.com_subcanal {
                    bin.write_all(&quadro[BYTES_SETOR..])
                        .map_err(|e| format!("erro de escrita no BIN extraído: {e}"))?;
                }
                posicao_quadro += 1;
            }
            // Alinhamento da trilha a múltiplo de 4 quadros no CHD.
            posicao_quadro += (4 - escrita.quadros % 4) % 4;
        }
        bin.flush()
            .map_err(|e| format!("erro de escrita no BIN extraído: {e}"))?;
        drop(bin);
        arquivo_cue
            .write_all(cue.as_bytes())
            .map_err(|e| format!("erro de escrita no CUE extraído: {e}"))?;
        arquivo_cue
            .flush()
            .map_err(|e| format!("erro de escrita no CUE extraído: {e}"))?;
        drop(arquivo_cue);
        Ok(())
    })();
    if let Err(erro) = resultado {
        let _ = std::fs::remove_file(&parcial_bin);
        let _ = std::fs::remove_file(&parcial_cue);
        return Err(erro);
    }
    concluir_parcial(&parcial_bin, &nome_bin)?;
    concluir_parcial(&parcial_cue, caminho_cue)?;
    avisos.push(format!(
        "extraído para '{}' + '{}'",
        caminho_cue.display(),
        nome_bin.display()
    ));
    Ok(avisos)
}

pub fn sha1_de(dados: &[u8]) -> String {
    hex(&sha1(dados))
}
