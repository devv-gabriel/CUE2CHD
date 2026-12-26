// CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
// Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
//
// Este programa é software livre: você pode redistribuí-lo e/ou modificá-lo
// sob os termos da GNU General Public License, versão 3, como publicada
// pela Free Software Foundation.
//
// SPDX-License-Identifier: GPL-3.0-only
#![allow(clippy::manual_is_multiple_of)] // compatibilidade com Rust mais antigo

use conversor_cue_bin::chd::{self, Compressao};
use conversor_cue_bin::disco;
use conversor_cue_bin::iso;
use std::path::PathBuf;

fn pasta_teste(nome: &str) -> PathBuf {
    // Única por processo: nome fixo colidia com outra suíte/processo
    // rodando em paralelo e o teste falhava sem defeito no código.
    let pasta = std::env::temp_dir().join(format!("cue2chd-teste-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pasta);
    std::fs::create_dir_all(&pasta).unwrap();
    pasta
}

fn setor_iso(indice: usize) -> [u8; 2048] {
    let mut setor = [0u8; 2048];
    if indice == 16 {
        setor[0] = 1;
        setor[1..6].copy_from_slice(b"CD001");
        setor[40..50].copy_from_slice(b"JOGO_TESTE");
        setor[80..84].copy_from_slice(&300u32.to_le_bytes());
    } else if indice == 17 {
        setor[0] = 255;
        setor[1..6].copy_from_slice(b"CD001");
    } else {
        for (j, byte) in setor.iter_mut().enumerate() {
            *byte = ((indice * 7 + j) % 251) as u8;
        }
    }
    setor
}

#[test]
fn modo2_com_audio_pregap_fisico() {
    let pasta = pasta_teste("misto");
    let mut bin: Vec<u8> = Vec::new();
    for i in 0..400 {
        let mut setor = [0u8; 2352];
        setor[1..11].copy_from_slice(&[0xff; 10]);
        setor[15] = 2;
        setor[24..24 + 2048].copy_from_slice(&setor_iso(i));
        bin.extend_from_slice(&setor);
    }
    bin.extend_from_slice(&vec![0u8; 150 * 2352]); // pregap do áudio
    for i in 0..750usize {
        bin.extend_from_slice(&vec![(i % 256) as u8; 2352]);
    }
    std::fs::write(pasta.join("misto.bin"), &bin).unwrap();
    std::fs::write(
        pasta.join("misto.cue"),
        "FILE \"misto.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:05:25\n    INDEX 01 00:07:25\n",
    )
    .unwrap();

    let disco = disco::ler_cue(&pasta.join("misto.cue")).unwrap();
    assert_eq!(disco.trilhas.len(), 2);
    assert_eq!(disco.trilhas[1].pregap, 150);
    assert!(disco.trilhas[1].pregap_fisico);
    assert!(disco.tem_audio());

    // CHD comprimido e sem compressão verificam.
    for (nome, compressao) in [
        ("misto.chd", Compressao::Cdzl),
        ("sem.chd", Compressao::Nenhuma),
    ] {
        let destino = pasta.join(nome);
        chd::escrever_chd(&disco, &destino, compressao, &mut |_, _| {}).unwrap();
        let verificacao = chd::verificar(&destino, &mut |_, _| {}).unwrap();
        assert!(verificacao.hashes_conferem, "{nome}");
    }

    // Volta para CUE/BIN idêntica ao original.
    chd::extrair_cue_bin(&pasta.join("misto.chd"), &pasta.join("volta.cue")).unwrap();
    assert_eq!(std::fs::read(pasta.join("volta.bin")).unwrap(), bin);

    // ISO só com dados, aviso de áudio e estrutura válida.
    let relatorio = iso::escrever_iso(&disco, &pasta.join("misto.iso"), &mut |_, _| {}).unwrap();
    assert_eq!(relatorio.setores, 400);
    assert!(relatorio
        .avisos
        .iter()
        .any(|a| a.contains("não carrega áudio")));
    assert!(relatorio
        .estrutura
        .iter()
        .any(|l| l.contains("descritor primário")));
    assert!(relatorio.estrutura.iter().any(|l| l.contains("terminador")));
}

#[test]
fn modo1_2048_iso_identico() {
    let pasta = pasta_teste("modo1");
    let mut bin: Vec<u8> = Vec::new();
    for i in 0..300 {
        bin.extend_from_slice(&setor_iso(i));
    }
    std::fs::write(pasta.join("jogo.bin"), &bin).unwrap();
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"jogo.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    iso::escrever_iso(&disco, &pasta.join("jogo.iso"), &mut |_, _| {}).unwrap();
    assert_eq!(std::fs::read(pasta.join("jogo.iso")).unwrap(), bin);
}
