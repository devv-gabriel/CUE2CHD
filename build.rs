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

//! Embute o ícone oficial no executável do Windows como recurso
//! (RT_ICON + RT_GROUP_ICON), gerando o arquivo `.res` à mão a partir de
//! `icones/cue2chd.ico` — sem crate externa e sem compilador de recursos
//! (rc.exe/windres). Nos outros sistemas, não faz nada.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=icones/cue2chd.ico");
    let alvo = std::env::var("TARGET").unwrap_or_default();
    if !alvo.contains("windows") {
        return;
    }
    let ico = std::fs::read("icones/cue2chd.ico").expect("icones/cue2chd.ico");
    let res = gerar_res(&ico);
    let pasta = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let caminho = pasta.join("cue2chd-icone.res");
    std::fs::write(&caminho, res).expect("gravar .res do ícone");
    println!("cargo:rustc-link-arg={}", caminho.display());
}

/// Uma entrada de recurso no formato `.res` (RESOURCEHEADER + dados,
/// alinhado em DWORD).
fn recurso(tipo: u16, nome: u16, dados: &[u8], saida: &mut Vec<u8>) {
    while saida.len() % 4 != 0 {
        saida.push(0);
    }
    let tamanho_cabecalho: u32 = 32;
    saida.extend_from_slice(&(dados.len() as u32).to_le_bytes());
    saida.extend_from_slice(&tamanho_cabecalho.to_le_bytes());
    saida.extend_from_slice(&0xffffu16.to_le_bytes());
    saida.extend_from_slice(&tipo.to_le_bytes());
    saida.extend_from_slice(&0xffffu16.to_le_bytes());
    saida.extend_from_slice(&nome.to_le_bytes());
    saida.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    saida.extend_from_slice(&0x0030u16.to_le_bytes()); // MOVEABLE | PURE
    saida.extend_from_slice(&0x0409u16.to_le_bytes()); // LanguageId en-US
    saida.extend_from_slice(&0u32.to_le_bytes()); // Version
    saida.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    saida.extend_from_slice(dados);
}

/// Lê o `.ico` (entradas PNG) e gera o `.res` com um RT_ICON por tamanho
/// (ids 1..n) e o RT_GROUP_ICON id 1 que o Explorer usa como ícone do .exe.
fn gerar_res(ico: &[u8]) -> Vec<u8> {
    assert!(ico.len() >= 6, "ico curto demais");
    let quantidade = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut res = Vec::new();
    // Primeiro recurso obrigatório do .res: cabeçalho vazio de 32 bytes.
    recurso(0, 0, &[], &mut res);
    let mut grupo: Vec<u8> = Vec::new();
    grupo.extend_from_slice(&0u16.to_le_bytes()); // reservado
    grupo.extend_from_slice(&1u16.to_le_bytes()); // tipo ícone
    grupo.extend_from_slice(&(quantidade as u16).to_le_bytes());
    for i in 0..quantidade {
        let base = 6 + i * 16;
        let largura = ico[base];
        let altura = ico[base + 1];
        let cores = ico[base + 2];
        let planos = u16::from_le_bytes([ico[base + 4], ico[base + 5]]);
        let bits = u16::from_le_bytes([ico[base + 6], ico[base + 7]]);
        let tamanho =
            u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]])
                as usize;
        let deslocamento =
            u32::from_le_bytes([ico[base + 12], ico[base + 13], ico[base + 14], ico[base + 15]])
                as usize;
        let imagem = &ico[deslocamento..deslocamento + tamanho];
        let id = (i + 1) as u16;
        recurso(3, id, imagem, &mut res); // RT_ICON = 3
        grupo.push(largura);
        grupo.push(altura);
        grupo.push(cores);
        grupo.push(0);
        grupo.extend_from_slice(&planos.to_le_bytes());
        grupo.extend_from_slice(&bits.to_le_bytes());
        grupo.extend_from_slice(&(tamanho as u32).to_le_bytes());
        grupo.extend_from_slice(&id.to_le_bytes());
    }
    recurso(14, 1, &grupo, &mut res); // RT_GROUP_ICON = 14
    res
}
