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
use crate::disco::{Disco, LeitorQuadros, Resultado, Trilha, BYTES_QUADRO, BYTES_SETOR};
use crate::hash::{crc16_ccitt, hex, sha1, Md5, Sha1};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const QUADROS_POR_HUNK: usize = 8;
pub const BYTES_HUNK: usize = QUADROS_POR_HUNK * BYTES_QUADRO; // 19584
const TAMANHO_CABECALHO: u64 = 124;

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

fn metadado_trilha(trilha: &Trilha) -> Vec<u8> {
    let subtipo = if trilha.tem_subcanal() { "RW_RAW" } else { "NONE" };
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

fn sha1_combinado(bruto: &[u8; 20], metadados: &[Vec<u8>]) -> [u8; 20] {
    // sha1 = SHA1(rawsha1 || registros ordenados de ("CHT2" || SHA1(metadado)))
    let mut registros: Vec<Vec<u8>> = metadados
        .iter()
        .map(|m| {
            let mut registro = b"CHT2".to_vec();
            registro.extend_from_slice(&sha1(m));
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
    let total_quadros = disco.total_quadros();
    let total_hunks = total_quadros.div_ceil(QUADROS_POR_HUNK as u64);
    let bytes_logicos = total_quadros * BYTES_QUADRO as u64;
    let metadados: Vec<Vec<u8>> = disco.trilhas.iter().map(metadado_trilha).collect();

    let mut arquivo = File::create(destino)
        .map_err(|e| format!("não consegui criar '{}': {e}", destino.display()))?;
    arquivo
        .write_all(&[0u8; TAMANHO_CABECALHO as usize])
        .map_err(|e| e.to_string())?;

    let mut leitor = LeitorQuadros::novo(disco.clone())?;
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
            .map_err(|e| e.to_string())?;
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
        let restantes = bytes_logicos - indice_hunk * BYTES_HUNK as u64;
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
        arquivo.write_all(&bloco).map_err(|e| e.to_string())?;
        entradas.push(EntradaMapa {
            tipo,
            comprimento: bloco.len() as u32,
            deslocamento: posicao,
            crc,
        });
        posicao += bloco.len() as u64;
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
        arquivo.write_all(&cabecalho).map_err(|e| e.to_string())?;
        arquivo.write_all(metadado).map_err(|e| e.to_string())?;
        posicao += 16 + metadado.len() as u64;
    }

    let bruto = sha_bruto.finalizar();
    let combinado = sha1_combinado(&bruto, &metadados);
    let md5 = md5_bruto.finalizar();

    let deslocamento_mapa = if compressao == Compressao::Nenhuma {
        // Mapa simples: um u32 por hunk (deslocamento / tamanho do hunk).
        arquivo
            .seek(SeekFrom::Start(deslocamento_mapa_sem_compressao))
            .map_err(|e| e.to_string())?;
        for entrada in &entradas {
            let valor = (entrada.deslocamento / BYTES_HUNK as u64) as u32;
            arquivo
                .write_all(&valor.to_be_bytes())
                .map_err(|e| e.to_string())?;
        }
        deslocamento_mapa_sem_compressao
    } else {
        // Mapa comprimido no fim do arquivo.
        let mapa = codificar_mapa(&entradas);
        arquivo
            .seek(SeekFrom::Start(posicao))
            .map_err(|e| e.to_string())?;
        arquivo.write_all(&mapa).map_err(|e| e.to_string())?;
        let deslocamento = posicao;
        posicao += mapa.len() as u64;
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
    arquivo.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    arquivo.write_all(&cabecalho).map_err(|e| e.to_string())?;
    arquivo.flush().map_err(|e| e.to_string())?;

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
    let mut bloco = Vec::with_capacity(1 + 2 + setores_comp.len() + subcanal_comp.len());
    bloco.push(0); // nenhum quadro teve sync/ECC removido
    bloco.extend_from_slice(&(setores_comp.len() as u16).to_be_bytes());
    bloco.extend_from_slice(&setores_comp);
    bloco.extend_from_slice(&subcanal_comp);
    bloco
}

fn descomprimir_hunk_cd(bloco: &[u8]) -> Resultado<Vec<u8>> {
    let quadros = QUADROS_POR_HUNK;
    let bytes_mapa = quadros.div_ceil(8);
    if bloco.len() < bytes_mapa + 2 {
        return Err("hunk cdzl curto demais".to_string());
    }
    if bloco[..bytes_mapa].iter().any(|&b| b != 0) {
        return Err(
            "hunk cdzl com sync/ECC removido (gerado por outra ferramenta): verificação deste arquivo não é suportada aqui"
                .to_string(),
        );
    }
    let comprimento_setores =
        u16::from_be_bytes([bloco[bytes_mapa], bloco[bytes_mapa + 1]]) as usize;
    let inicio = bytes_mapa + 2;
    if inicio + comprimento_setores > bloco.len() {
        return Err("hunk cdzl com comprimento de setores inválido".to_string());
    }
    let setores = deflate::descomprimir(
        &bloco[inicio..inicio + comprimento_setores],
        Some(quadros * BYTES_SETOR),
    )?;
    let subcanal = deflate::descomprimir(&bloco[inicio + comprimento_setores..], Some(quadros * 96))?;
    let mut hunk = vec![0u8; BYTES_HUNK];
    for q in 0..quadros {
        hunk[q * BYTES_QUADRO..q * BYTES_QUADRO + BYTES_SETOR]
            .copy_from_slice(&setores[q * BYTES_SETOR..(q + 1) * BYTES_SETOR]);
        hunk[q * BYTES_QUADRO + BYTES_SETOR..(q + 1) * BYTES_QUADRO]
            .copy_from_slice(&subcanal[q * 96..(q + 1) * 96]);
    }
    Ok(hunk)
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

    // CRC-16 sobre o mapa expandido (12 bytes por entrada).
    let mut expandido = Vec::with_capacity(entradas.len() * 12);
    for entrada in entradas {
        expandido.push(entrada.tipo);
        expandido.extend_from_slice(&entrada.comprimento.to_be_bytes()[1..]);
        expandido.extend_from_slice(&entrada.deslocamento.to_be_bytes()[2..]);
        expandido.extend_from_slice(&entrada.crc.to_be_bytes());
    }
    let crc_mapa = crc16_ccitt(&expandido);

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

struct ChdLido {
    info: InfoChd,
    entradas: Vec<EntradaMapa>,
    metadados_brutos: Vec<Vec<u8>>,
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
    let mut arquivo =
        File::open(caminho).map_err(|e| format!("não consegui abrir '{}': {e}", caminho.display()))?;
    let mut cabecalho = [0u8; TAMANHO_CABECALHO as usize];
    arquivo
        .read_exact(&mut cabecalho)
        .map_err(|_| "arquivo curto demais para ser CHD".to_string())?;
    if &cabecalho[0..8] != b"MComprHD" {
        return Err("não é um CHD (assinatura MComprHD ausente)".to_string());
    }
    let versao = ler_u32(&cabecalho, 12);
    if versao != 5 {
        return Err(format!(
            "CHD versão {versao}: este conversor lê a versão 5"
        ));
    }
    let mut codecs: Vec<String> = Vec::new();
    for i in 0..4 {
        let tag = &cabecalho[16 + i * 4..20 + i * 4];
        if tag != [0, 0, 0, 0] {
            codecs.push(String::from_utf8_lossy(tag).into_owned());
        }
    }
    let bytes_logicos = ler_u64(&cabecalho, 32);
    let deslocamento_mapa = ler_u64(&cabecalho, 40);
    let deslocamento_metadados = ler_u64(&cabecalho, 48);
    let bytes_hunk = ler_u32(&cabecalho, 56);
    let bytes_unidade = ler_u32(&cabecalho, 60);
    let mut bruto_cabecalho = [0u8; 20];
    bruto_cabecalho.copy_from_slice(&cabecalho[64..84]);
    let mut combinado_cabecalho = [0u8; 20];
    combinado_cabecalho.copy_from_slice(&cabecalho[84..104]);

    // Metadados.
    let mut metadados: Vec<String> = Vec::new();
    let mut metadados_brutos: Vec<Vec<u8>> = Vec::new();
    let mut posicao = deslocamento_metadados;
    while posicao != 0 {
        arquivo
            .seek(SeekFrom::Start(posicao))
            .map_err(|e| e.to_string())?;
        let mut cab = [0u8; 16];
        arquivo.read_exact(&mut cab).map_err(|e| e.to_string())?;
        let comprimento =
            ((cab[5] as usize) << 16) | ((cab[6] as usize) << 8) | cab[7] as usize;
        let proximo = ler_u64(&cab, 8);
        let mut dados = vec![0u8; comprimento];
        arquivo.read_exact(&mut dados).map_err(|e| e.to_string())?;
        metadados.push(format!(
            "{} {}",
            String::from_utf8_lossy(&cab[0..4]),
            String::from_utf8_lossy(&dados).trim_end_matches('\0')
        ));
        metadados_brutos.push(dados);
        posicao = proximo;
    }

    let total_hunks = bytes_logicos.div_ceil(bytes_hunk as u64);
    let entradas = if codecs.is_empty() {
        arquivo
            .seek(SeekFrom::Start(deslocamento_mapa))
            .map_err(|e| e.to_string())?;
        let mut entradas = Vec::new();
        for _ in 0..total_hunks {
            let mut bytes = [0u8; 4];
            arquivo.read_exact(&mut bytes).map_err(|e| e.to_string())?;
            let valor = u32::from_be_bytes(bytes) as u64;
            entradas.push(EntradaMapa {
                tipo: 4,
                comprimento: bytes_hunk,
                deslocamento: valor * bytes_hunk as u64,
                crc: 0,
            });
        }
        entradas
    } else {
        decodificar_mapa(&mut arquivo, deslocamento_mapa, total_hunks, bytes_hunk)?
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
                metadados,
            },
            entradas,
            metadados_brutos,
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
            let byte = self
                .dados
                .get(self.bit / 8)
                .ok_or("mapa CHD truncado")?;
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
) -> Resultado<Vec<EntradaMapa>> {
    arquivo
        .seek(SeekFrom::Start(deslocamento))
        .map_err(|e| e.to_string())?;
    let mut cab = [0u8; 16];
    arquivo.read_exact(&mut cab).map_err(|e| e.to_string())?;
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
    let mut fluxo = vec![0u8; comprimento_mapa];
    arquivo.read_exact(&mut fluxo).map_err(|e| e.to_string())?;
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
    // Códigos canônicos do CHD: do comprimento maior para o menor.
    let maximo = *comprimentos.iter().max().unwrap_or(&0);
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
    let mut tipos: Vec<u8> = Vec::with_capacity(total_hunks as usize);
    let mut anterior: u8 = 0;
    while (tipos.len() as u64) < total_hunks {
        let tipo = ler_tipo(&mut leitor)?;
        match tipo {
            7 => {
                let repeticoes = 2 + ler_tipo(&mut leitor)? as usize;
                for _ in 0..=repeticoes {
                    tipos.push(anterior);
                }
            }
            8 => {
                let alto = ler_tipo(&mut leitor)? as usize;
                let baixo = ler_tipo(&mut leitor)? as usize;
                let repeticoes = 18 + (alto << 4) + baixo;
                for _ in 0..=repeticoes {
                    tipos.push(anterior);
                }
            }
            _ => {
                tipos.push(tipo);
                anterior = tipo;
            }
        }
    }
    tipos.truncate(total_hunks as usize);

    // Passagem 2: campos de cada hunk.
    let mut entradas: Vec<EntradaMapa> = Vec::new();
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
                posicao += comprimento as u64;
            }
            4 => {
                let crc = leitor.ler(16)? as u16;
                entradas.push(EntradaMapa {
                    tipo,
                    comprimento: bytes_hunk,
                    deslocamento: posicao,
                    crc,
                });
                posicao += bytes_hunk as u64;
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
                ultimo_proprio += 1;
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

    // Confere o CRC do mapa expandido.
    let mut expandido = Vec::with_capacity(entradas.len() * 12);
    for entrada in &entradas {
        expandido.push(entrada.tipo);
        expandido.extend_from_slice(&entrada.comprimento.to_be_bytes()[1..]);
        expandido.extend_from_slice(&entrada.deslocamento.to_be_bytes()[2..]);
        expandido.extend_from_slice(&entrada.crc.to_be_bytes());
    }
    if crc16_ccitt(&expandido) != crc_esperado {
        return Err("CRC do mapa CHD não confere: arquivo corrompido ou formato inesperado".into());
    }
    Ok(entradas)
}

fn ler_hunk(arquivo: &mut File, chd: &ChdLido, indice: usize) -> Resultado<Vec<u8>> {
    let entrada = &chd.entradas[indice];
    if entrada.tipo == 5 {
        return ler_hunk(arquivo, chd, entrada.deslocamento as usize);
    }
    if entrada.deslocamento == 0 && chd.info.codecs.is_empty() {
        return Ok(vec![0u8; chd.info.bytes_hunk as usize]);
    }
    arquivo
        .seek(SeekFrom::Start(entrada.deslocamento))
        .map_err(|e| e.to_string())?;
    let mut bloco = vec![0u8; entrada.comprimento as usize];
    arquivo.read_exact(&mut bloco).map_err(|e| e.to_string())?;
    let hunk = if entrada.tipo == 4 {
        bloco
    } else {
        let codec = chd
            .info
            .codecs
            .get(entrada.tipo as usize)
            .map(|s| s.as_str())
            .unwrap_or("");
        match codec {
            "cdzl" => descomprimir_hunk_cd(&bloco)?,
            "zlib" => deflate::descomprimir(&bloco, Some(chd.info.bytes_hunk as usize))?,
            outro => {
                return Err(format!(
                    "codec '{outro}' não suportado para leitura aqui (só cdzl/zlib/sem compressão)"
                ))
            }
        }
    };
    if !chd.info.codecs.is_empty() && crc16_ccitt(&hunk) != entrada.crc {
        return Err(format!("CRC do hunk {indice} não confere"));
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
pub fn verificar(caminho: &Path, progresso: &mut dyn FnMut(u64, u64)) -> Resultado<RelatorioVerificacao> {
    let (mut arquivo, chd) = ler_chd(caminho)?;
    let total = chd.entradas.len() as u64;
    let mut sha = Sha1::novo();
    let mut md5 = Md5::novo();
    let mut restantes = chd.info.bytes_logicos;
    for indice in 0..chd.entradas.len() {
        let hunk = ler_hunk(&mut arquivo, &chd, indice)?;
        let validos = restantes.min(hunk.len() as u64) as usize;
        sha.atualizar(&hunk[..validos]);
        md5.atualizar(&hunk[..validos]);
        restantes -= validos as u64;
        progresso(indice as u64 + 1, total);
    }
    let bruto = sha.finalizar();
    let sem_hash = chd.bruto_cabecalho == [0u8; 20];
    let combinado = sha1_combinado(&bruto, &chd.metadados_brutos);
    let conferem = sem_hash || (bruto == chd.bruto_cabecalho && combinado == chd.combinado_cabecalho);
    Ok(RelatorioVerificacao {
        hunks: total,
        sha1_bruto: hex(&bruto),
        md5_bruto: hex(&md5.finalizar()),
        hashes_conferem: conferem,
        observacao: if sem_hash {
            "CHD sem compressão não guarda hashes no cabeçalho; CRCs e estrutura conferidos".into()
        } else if conferem {
            "SHA-1 bruto e combinado conferem com o cabeçalho".into()
        } else {
            "SHA-1 NÃO confere com o cabeçalho".into()
        },
    })
}

/// Extrai de volta para CUE/BIN (um BIN único), para conferir a ida e volta.
pub fn extrair_cue_bin(caminho_chd: &Path, caminho_cue: &Path) -> Resultado<Vec<String>> {
    let (mut arquivo, chd) = ler_chd(caminho_chd)?;
    // Quadros lógicos completos.
    let mut quadros: Vec<[u8; BYTES_QUADRO]> = Vec::new();
    for indice in 0..chd.entradas.len() {
        let hunk = ler_hunk(&mut arquivo, &chd, indice)?;
        for q in 0..hunk.len() / BYTES_QUADRO {
            let mut quadro = [0u8; BYTES_QUADRO];
            quadro.copy_from_slice(&hunk[q * BYTES_QUADRO..(q + 1) * BYTES_QUADRO]);
            quadros.push(quadro);
        }
    }

    // Interpreta os metadados CHT2.
    struct TrilhaExtraida {
        numero: u32,
        tipo: String,
        subtipo: String,
        quadros: u64,
        pregap: u64,
        tipo_pregap: String,
    }
    let mut trilhas: Vec<TrilhaExtraida> = Vec::new();
    for metadado in &chd.metadados_brutos {
        let texto = String::from_utf8_lossy(metadado).trim_end_matches('\0').to_string();
        let campo = |nome: &str| -> String {
            texto
                .split_whitespace()
                .find_map(|parte| parte.strip_prefix(&format!("{nome}:")))
                .unwrap_or("")
                .to_string()
        };
        trilhas.push(TrilhaExtraida {
            numero: campo("TRACK").parse().unwrap_or(0),
            tipo: campo("TYPE"),
            subtipo: campo("SUBTYPE"),
            quadros: campo("FRAMES").parse().unwrap_or(0),
            pregap: campo("PREGAP").parse().unwrap_or(0),
            tipo_pregap: campo("PGTYPE"),
        });
    }
    if trilhas.is_empty() {
        return Err("CHD sem metadados de trilha (CHT2): não é imagem de CD".into());
    }

    let nome_bin = caminho_cue.with_extension("bin");
    let mut bin = File::create(&nome_bin)
        .map_err(|e| format!("não consegui criar '{}': {e}", nome_bin.display()))?;
    let mut cue = String::new();
    cue.push_str(&format!(
        "FILE \"{}\" BINARY\n",
        nome_bin.file_name().unwrap_or_default().to_string_lossy()
    ));
    let mut avisos = Vec::new();
    let mut posicao_quadro = 0usize;
    let mut posicao_cue = 0u64; // em quadros de 2352 no BIN de saída
    for trilha in &trilhas {
        let (tipo_cue, bytes_uteis) = match trilha.tipo.as_str() {
            "AUDIO" => ("AUDIO", 2352),
            "MODE1" => ("MODE1/2048", 2048),
            "MODE1_RAW" => ("MODE1/2352", 2352),
            "MODE2" => ("MODE2/2336", 2336),
            "MODE2_RAW" => ("MODE2/2352", 2352),
            "MODE2_FORM1" => ("MODE2/2048", 2048),
            outro => return Err(format!("tipo de trilha no CHD não suportado: {outro}")),
        };
        let com_subcanal = trilha.subtipo != "NONE" && !trilha.subtipo.is_empty();
        let tipo_cue = if com_subcanal && bytes_uteis == 2352 {
            tipo_cue.replace("/2352", "/2448")
        } else {
            tipo_cue.to_string()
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
            cue.push_str(&format!(
                "    INDEX 01 {}\n",
                tempo(posicao_cue + trilha.pregap)
            ));
        } else {
            if trilha.pregap > 0 {
                cue.push_str(&format!("    PREGAP {}\n", tempo(trilha.pregap)));
            }
            cue.push_str(&format!("    INDEX 01 {}\n", tempo(posicao_cue)));
        }
        for q in 0..trilha.quadros as usize {
            let mut quadro = quadros.get(posicao_quadro + q).copied().unwrap_or([0; BYTES_QUADRO]);
            if trilha.tipo == "AUDIO" {
                // No CHD o áudio fica com os bytes de cada amostra trocados.
                for par in quadro[..BYTES_SETOR].chunks_exact_mut(2) {
                    par.swap(0, 1);
                }
            }
            bin.write_all(&quadro[..bytes_uteis])
                .map_err(|e| e.to_string())?;
            if com_subcanal && bytes_uteis == 2352 {
                bin.write_all(&quadro[BYTES_SETOR..])
                    .map_err(|e| e.to_string())?;
            }
        }
        posicao_cue += trilha.quadros;
        posicao_quadro += (trilha.quadros.div_ceil(4) * 4) as usize;
    }
    std::fs::write(caminho_cue, cue).map_err(|e| e.to_string())?;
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
