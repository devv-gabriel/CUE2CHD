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
// Compatibilidade com Rust estável mais antigo: as sugestões do clippy
// abaixo usam APIs recentes (is_multiple_of, as_chunks, is_none_or).
#![allow(clippy::manual_is_multiple_of)]
#![allow(clippy::chunks_exact_to_as_chunks)]
#![allow(clippy::unnecessary_map_or)]
#![allow(clippy::assertions_on_constants)]

//! Embute o ícone oficial no executável do Windows como recurso
//! (RT_ICON + RT_GROUP_ICON), gerando o arquivo `.res` à mão a partir de
//! `icones/cue2chd.ico` — sem crate externa e sem compilador de recursos
//! (rc.exe/windres). Nos outros sistemas, não faz nada.
//!
//! O `.ico` é conferido por inteiro antes de gerar o recurso: entrada
//! truncada, deslocamento fora do arquivo, tipo diferente de ícone ou
//! imagem que não é PNG/DIB abortam a compilação com mensagem clara,
//! em vez de gerar um `.res` inválido ou estourar com pânico de índice.
//! O `.res` é ligado pelo linker do alvo Windows: conferido ligando
//! nos alvos Windows-GNU/MinGW (llvm-mingw, `x86_64` e `aarch64`
//! `-pc-windows-gnullvm`: RT_ICON em 7 tamanhos + RT_GROUP_ICON no
//! executável, só DLLs do Windows) e no `cargo check` dos alvos MSVC
//! x86-64/ARM64. Abrir o `.exe` num Windows de verdade continua sendo
//! a confirmação final (ícone no Explorer, janela, diálogo).

use std::path::PathBuf;

fn main() {
    let alvo = std::env::var("TARGET").unwrap_or_default();
    if !alvo.contains("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=icones/cue2chd.ico");
    let ico = std::fs::read("icones/cue2chd.ico").unwrap_or_else(|e| {
        panic!("não consegui ler icones/cue2chd.ico (ícone oficial do .exe): {e}")
    });
    let res = gerar_res(&ico).unwrap_or_else(|e| panic!("icones/cue2chd.ico inválido: {e}"));
    let pasta = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR definido pelo cargo"));
    let caminho = pasta.join("cue2chd-icone.res");
    std::fs::write(&caminho, res)
        .unwrap_or_else(|e| panic!("não consegui gravar o .res do ícone: {e}"));
    // Só no binário cue2chd: sem o sufixo, o recurso também entraria
    // nos executáveis de teste/benchmark do cargo.
    println!("cargo:rustc-link-arg-bin=cue2chd={}", caminho.display());
}

/// Uma entrada de recurso no formato `.res` (RESOURCEHEADER + dados,
/// alinhado em DWORD).
fn recurso(tipo: u16, nome: u16, dados: &[u8], saida: &mut Vec<u8>) {
    while saida.len() % 4 != 0 {
        saida.push(0);
    }
    let tamanho_cabecalho: u32 = 32;
    let tamanho_dados = u32::try_from(dados.len()).expect("imagem do ícone maior que 4 GiB");
    saida.extend_from_slice(&tamanho_dados.to_le_bytes());
    saida.extend_from_slice(&tamanho_cabecalho.to_le_bytes());
    saida.extend_from_slice(&0xffffu16.to_le_bytes());
    saida.extend_from_slice(&tipo.to_le_bytes());
    saida.extend_from_slice(&0xffffu16.to_le_bytes());
    saida.extend_from_slice(&nome.to_le_bytes());
    saida.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    saida.extend_from_slice(&0x0030u16.to_le_bytes()); // MOVEABLE | PURE
    saida.extend_from_slice(&0x0416u16.to_le_bytes()); // LanguageId pt-BR
    saida.extend_from_slice(&0u32.to_le_bytes()); // Version
    saida.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    saida.extend_from_slice(dados);
}

fn ler_u16(dados: &[u8], posicao: usize) -> Result<u16, String> {
    dados
        .get(posicao..posicao + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "arquivo truncado".to_string())
}

fn ler_u32(dados: &[u8], posicao: usize) -> Result<u32, String> {
    dados
        .get(posicao..posicao + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "arquivo truncado".to_string())
}

/// Lê o `.ico` (entradas PNG) e gera o `.res` com um RT_ICON por tamanho
/// (ids 1..n) e o RT_GROUP_ICON id 1 que o Explorer usa como ícone do .exe.
fn gerar_res(ico: &[u8]) -> Result<Vec<u8>, String> {
    if ico.len() < 6 {
        return Err(format!("curto demais ({} bytes, mínimo 6)", ico.len()));
    }
    if ler_u16(ico, 0)? != 0 {
        return Err("campo reservado do cabeçalho diferente de zero".into());
    }
    if ler_u16(ico, 2)? != 1 {
        return Err("tipo diferente de 1 (não é .ico; .cur não serve)".into());
    }
    let quantidade = ler_u16(ico, 4)? as usize;
    if quantidade == 0 {
        return Err("nenhuma imagem no ícone".into());
    }
    // IDs de recurso são u16 a partir de 1: quantidade absurda
    // transbordaria o id (e nenhum ícone real passa de dezenas).
    if quantidade > 256 {
        return Err(format!("quantidade absurda de imagens: {quantidade}"));
    }
    let fim_diretorio = 6usize
        .checked_add(
            quantidade
                .checked_mul(16)
                .ok_or("quantidade absurda de imagens")?,
        )
        .ok_or("quantidade absurda de imagens")?;
    if fim_diretorio > ico.len() {
        return Err(format!(
            "diretório de {quantidade} imagens passa do fim do arquivo ({} bytes)",
            ico.len()
        ));
    }

    // Confere todas as entradas antes de gerar qualquer recurso.
    struct Entrada {
        largura: u8,
        altura: u8,
        cores: u8,
        planos: u16,
        bits: u16,
        inicio: usize,
        fim: usize,
    }
    let mut entradas: Vec<Entrada> = Vec::with_capacity(quantidade);
    for i in 0..quantidade {
        let base = 6 + i * 16;
        if ico[base + 3] != 0 {
            return Err(format!(
                "imagem {}: byte reservado diferente de zero",
                i + 1
            ));
        }
        let tamanho = ler_u32(ico, base + 8)? as usize;
        let deslocamento = ler_u32(ico, base + 12)? as usize;
        let fim = deslocamento
            .checked_add(tamanho)
            .ok_or_else(|| format!("imagem {}: deslocamento+tamanho estoura", i + 1))?;
        if tamanho == 0 || deslocamento < fim_diretorio || fim > ico.len() {
            return Err(format!(
                "imagem {} fora do arquivo (deslocamento {deslocamento}, tamanho {tamanho}, arquivo de {} bytes)",
                i + 1,
                ico.len()
            ));
        }
        let imagem = &ico[deslocamento..fim];
        let eh_png = imagem.starts_with(b"\x89PNG\r\n\x1a\n");
        if eh_png {
            // O PNG precisa ter o tamanho que o diretório anuncia
            // (byte 0 = 256): divergência gera ícone quebrado no
            // Explorer sem erro de compilação.
            let largura_png = ler_u32(imagem, 16).map(u32::from_be)?;
            let altura_png = ler_u32(imagem, 20).map(u32::from_be)?;
            let largura_esperada = if ico[base] == 0 {
                256
            } else {
                ico[base] as u32
            };
            let altura_esperada = if ico[base + 1] == 0 {
                256
            } else {
                ico[base + 1] as u32
            };
            if largura_png != largura_esperada || altura_png != altura_esperada {
                return Err(format!(
                    "imagem {}: PNG de {largura_png}x{altura_png} mas o diretório anuncia {largura_esperada}x{altura_esperada}",
                    i + 1
                ));
            }
        }
        // DIB (BMP sem cabeçalho de arquivo): primeiro u32 é o tamanho
        // do BITMAPINFOHEADER (40, 108 ou 124 nas variantes usuais).
        let eh_dib = matches!(ler_u32(imagem, 0), Ok(40 | 108 | 124));
        if !eh_png && !eh_dib {
            return Err(format!("imagem {} não é PNG nem DIB", i + 1));
        }
        entradas.push(Entrada {
            largura: ico[base],
            altura: ico[base + 1],
            cores: ico[base + 2],
            planos: ler_u16(ico, base + 4)?,
            bits: ler_u16(ico, base + 6)?,
            inicio: deslocamento,
            fim,
        });
    }
    let mut intervalos: Vec<(usize, usize)> = entradas.iter().map(|e| (e.inicio, e.fim)).collect();
    intervalos.sort_unstable();
    if intervalos.windows(2).any(|par| par[1].0 < par[0].1) {
        return Err("imagens do ícone se sobrepõem no arquivo".into());
    }

    let mut res = Vec::new();
    // Primeiro recurso obrigatório do .res: cabeçalho vazio de 32 bytes.
    recurso(0, 0, &[], &mut res);
    let mut grupo: Vec<u8> = Vec::new();
    grupo.extend_from_slice(&0u16.to_le_bytes()); // reservado
    grupo.extend_from_slice(&1u16.to_le_bytes()); // tipo ícone
    grupo.extend_from_slice(&(quantidade as u16).to_le_bytes());
    for (i, entrada) in entradas.iter().enumerate() {
        let imagem = &ico[entrada.inicio..entrada.fim];
        let id = (i + 1) as u16;
        recurso(3, id, imagem, &mut res); // RT_ICON = 3
        grupo.push(entrada.largura);
        grupo.push(entrada.altura);
        grupo.push(entrada.cores);
        grupo.push(0);
        grupo.extend_from_slice(&entrada.planos.to_le_bytes());
        grupo.extend_from_slice(&entrada.bits.to_le_bytes());
        grupo.extend_from_slice(&((entrada.fim - entrada.inicio) as u32).to_le_bytes());
        grupo.extend_from_slice(&id.to_le_bytes());
    }
    recurso(14, 1, &grupo, &mut res); // RT_GROUP_ICON = 14
    Ok(res)
}
