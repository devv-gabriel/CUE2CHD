// CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
// Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
//
// Este programa é software livre: você pode redistribuí-lo e/ou modificá-lo
// sob os termos da GNU General Public License, versão 3, como publicada
// pela Free Software Foundation.
//
// SPDX-License-Identifier: GPL-3.0-only
//! Regressão das alternativas EXPERIMENTAIS (1.4.0): cada novidade só entra
//! por opção explícita; sem ligar, o comportamento é o estável da 1.3.0.

use conversor_cue_bin::chd;
use conversor_cue_bin::conversao::{converter_com_opcoes, Formato, OpcoesConversao};
use conversor_cue_bin::disco::{ler_cue, ler_cue_com_opcoes, ModoSubcanal};
use conversor_cue_bin::iso::TamanhoSetorIso;
use std::path::PathBuf;

fn pasta_teste(nome: &str) -> PathBuf {
    static CONTADOR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unico = CONTADOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pasta =
        std::env::temp_dir().join(format!("cue2chd-exp-{nome}-{}-{unico}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pasta);
    std::fs::create_dir_all(&pasta).unwrap();
    pasta
}

fn disco_dados(pasta: &std::path::Path, quadros: usize) {
    let mut bin = Vec::new();
    for i in 0..quadros {
        let mut setor = [0u8; 2352];
        setor[1..11].copy_from_slice(&[0xff; 10]);
        setor[15] = 1;
        for j in 0..2048 {
            setor[16 + j] = ((i + j) % 251) as u8;
        }
        bin.extend_from_slice(&setor);
    }
    std::fs::write(pasta.join("dados.bin"), bin).unwrap();
}

fn wave_pcm16(quadros: usize) -> Vec<u8> {
    // WAVE PCM 16 bits estéreo 44100 Hz, seno simples.
    let amostras = quadros * 588;
    let mut dados = Vec::new();
    for n in 0..amostras {
        let v = ((n % 100) as i16 - 50) * 200;
        dados.extend_from_slice(&v.to_le_bytes());
        dados.extend_from_slice(&v.to_le_bytes());
    }
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + dados.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // canais
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(dados.len() as u32).to_le_bytes());
    wav.extend_from_slice(&dados);
    wav
}

#[test]
fn wave_so_com_experimental_ligado() {
    let pasta = pasta_teste("wave");
    disco_dados(&pasta, 150);
    std::fs::write(pasta.join("musica.wav"), wave_pcm16(150)).unwrap();
    let cue = pasta.join("jogo.cue");
    std::fs::write(
        &cue,
        "FILE \"dados.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
         FILE \"musica.wav\" WAVE\n  TRACK 02 AUDIO\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    // Desligado (estável): recusa legível.
    let erro = ler_cue(&cue).unwrap_err();
    assert!(erro.contains("experimental"), "{erro}");
    // Ligado: lê e converte; CHD verifica.
    let disco = ler_cue_com_opcoes(&cue, true).unwrap();
    assert_eq!(disco.trilhas.len(), 2);
    assert_eq!(disco.trilhas[1].quadros, 150);
    let opcoes = OpcoesConversao {
        aceitar_audio_experimental: true,
        ..Default::default()
    };
    let mut linhas = Vec::new();
    converter_com_opcoes(
        &cue,
        Formato::Chd,
        false,
        opcoes,
        &mut |l| linhas.push(l),
        &mut |_, _| {},
    )
    .unwrap();
    assert!(linhas.iter().any(|l| l.contains("experimental")));
    chd::verificar(&pasta.join("jogo.chd"), &mut |_, _| {}).unwrap();
}

#[test]
fn mp3_so_com_experimental_ligado() {
    let pasta = pasta_teste("mp3");
    disco_dados(&pasta, 150);
    let mp3 = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dados/mini.mp3")).unwrap();
    std::fs::write(pasta.join("musica.mp3"), mp3).unwrap();
    let cue = pasta.join("jogo.cue");
    std::fs::write(
        &cue,
        "FILE \"dados.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
         FILE \"musica.mp3\" MP3\n  TRACK 02 AUDIO\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    assert!(ler_cue(&cue).unwrap_err().contains("experimental"));
    let disco = ler_cue_com_opcoes(&cue, true).unwrap();
    // 1 segundo de MP3 ≈ 75 quadros (com preenchimento do codificador).
    assert!(
        (70..=85).contains(&disco.trilhas[1].quadros),
        "{}",
        disco.trilhas[1].quadros
    );
    let opcoes = OpcoesConversao {
        aceitar_audio_experimental: true,
        ..Default::default()
    };
    converter_com_opcoes(
        &cue,
        Formato::Chd,
        false,
        opcoes,
        &mut |_| {},
        &mut |_, _| {},
    )
    .unwrap();
    chd::verificar(&pasta.join("jogo.chd"), &mut |_, _| {}).unwrap();
    // Lixo não é MP3: erro claro, sem panic.
    assert!(conversor_cue_bin::mp3::decodificar_mp3(b"nao e mp3").is_err());
}

#[test]
fn subcanal_gerar_e_descartar_marcam_metadado() {
    let pasta = pasta_teste("subcanal");
    disco_dados(&pasta, 150);
    let cue = pasta.join("jogo.cue");
    std::fs::write(
        &cue,
        "FILE \"dados.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    for (modo, esperado) in [
        (ModoSubcanal::Preservar, "SUBTYPE:NONE"),
        (ModoSubcanal::Gerar, "SUBTYPE:RW_RAW"),
        (ModoSubcanal::Descartar, "SUBTYPE:NONE"),
    ] {
        let opcoes = OpcoesConversao {
            subcanal: modo,
            ..Default::default()
        };
        converter_com_opcoes(
            &cue,
            Formato::Chd,
            false,
            opcoes,
            &mut |_| {},
            &mut |_, _| {},
        )
        .unwrap();
        let bytes = std::fs::read(pasta.join("jogo.chd")).unwrap();
        let texto = String::from_utf8_lossy(&bytes);
        assert!(texto.contains(esperado), "{modo:?} sem {esperado}");
        chd::verificar(&pasta.join("jogo.chd"), &mut |_, _| {}).unwrap();
    }
}

#[test]
fn iso_mode2_forma2_tamanhos_experimentais() {
    let pasta = pasta_teste("iso-mode2");
    let mut bin = Vec::new();
    for i in 0..150usize {
        let mut setor = [0u8; 2352];
        setor[1..11].copy_from_slice(&[0xff; 10]);
        setor[15] = 2;
        setor[18] = 0x20; // subheader: forma 2
        setor[22] = 0x20;
        for j in 0..2324 {
            setor[24 + j] = ((i + j) % 251) as u8;
        }
        bin.extend_from_slice(&setor);
    }
    std::fs::write(pasta.join("mode2.bin"), bin).unwrap();
    let cue = pasta.join("mode2.cue");
    std::fs::write(
        &cue,
        "FILE \"mode2.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    for (tamanho, esperado) in [
        (TamanhoSetorIso::Padrao2048, 150 * 2048),
        (TamanhoSetorIso::Experimental2324, 150 * 2324),
        (TamanhoSetorIso::Experimental2336, 150 * 2336),
    ] {
        let opcoes = OpcoesConversao {
            setor_iso: tamanho,
            ..Default::default()
        };
        converter_com_opcoes(
            &cue,
            Formato::Iso,
            false,
            opcoes,
            &mut |_| {},
            &mut |_, _| {},
        )
        .unwrap();
        let iso = std::fs::read(pasta.join("mode2.iso")).unwrap();
        assert_eq!(iso.len(), esperado, "{tamanho:?}");
        if tamanho == TamanhoSetorIso::Experimental2324 {
            // Forma 2 completa: primeiro byte de dados do setor 0 é 0, o
            // byte 2323 é (2323 % 251); nada foi cortado em 2048.
            assert_eq!(iso[2323], (2323 % 251) as u8);
        }
    }
}

#[test]
fn leitura_cdlz_cdfl_so_com_experimental() {
    // Fixtures geradas pelo chdman 0.264 oficial a partir de disco
    // sintético próprio (75 quadros MODE1/2352 + 75 AUDIO).
    for codec in ["cdlz", "cdfl"] {
        let caminho = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dados"))
            .join(format!("mini-{codec}.chd"));
        // Desligado: recusa legível.
        let erro = match chd::verificar(&caminho, &mut |_, _| {}) {
            Ok(_) => panic!("{codec} deveria recusar sem experimental"),
            Err(e) => e,
        };
        assert!(erro.contains("experimental"), "{codec}: {erro}");
        // Ligado: verifica e extrai o BIN original (SHA-1 conhecido).
        chd::verificar_com_opcoes(&caminho, true, &mut |_, _| {}).unwrap();
        let pasta = pasta_teste(&format!("extrair-{codec}"));
        let cue = pasta.join("mini.cue");
        chd::extrair_cue_bin_com_opcoes(&caminho, &cue, true).unwrap();
        let bin = std::fs::read(pasta.join("mini.bin")).unwrap();
        assert_eq!(bin.len(), 150 * 2352);
        assert_eq!(
            conversor_cue_bin::hash::hex(&conversor_cue_bin::hash::sha1(&bin)),
            "6298f7dd8abc05101ccb13e455e749815462874e"
        );
    }
}
