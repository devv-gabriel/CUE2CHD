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
//! Regressão da auditoria profunda das alternativas experimentais:
//! bombas de expansão (WAVE/MP3/FLAC/CHD), subcanal gerado, seções
//! FILE repetidas, cdfl estrito, gapless do MP3, downmix/RF64/G.711
//! do WAVE, extração CHD com SHA conferido e sync/ECC removido.

use conversor_cue_bin::audio::{decodificar_wave, para_cd};
use conversor_cue_bin::chd;
use conversor_cue_bin::disco::{
    gerar_subcanal, ler_cue_com_opcoes, Disco, LeitorQuadros, ModoSubcanal, OrigemTrilha,
    TipoTrilha, Trilha,
};
use conversor_cue_bin::flac::decodificar_quadros_crus;
use conversor_cue_bin::mp3::decodificar_mp3;
use std::path::PathBuf;

fn pasta_teste(nome: &str) -> PathBuf {
    let pasta = std::env::temp_dir().join(format!("cue2chd-aud2-{nome}"));
    let _ = std::fs::remove_dir_all(&pasta);
    std::fs::create_dir_all(&pasta).unwrap();
    pasta
}

fn wave(tipo: u16, canais: u16, taxa: u32, bits: u16, dados: &[u8]) -> Vec<u8> {
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + dados.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&tipo.to_le_bytes());
    wav.extend_from_slice(&canais.to_le_bytes());
    wav.extend_from_slice(&taxa.to_le_bytes());
    wav.extend_from_slice(&(taxa * canais as u32 * (bits as u32 / 8)).to_le_bytes());
    wav.extend_from_slice(&(canais * (bits / 8)).to_le_bytes());
    wav.extend_from_slice(&bits.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(dados.len() as u32).to_le_bytes());
    wav.extend_from_slice(dados);
    wav
}

#[test]
fn wave_taxa_baixa_nao_expande_sem_teto() {
    // 441000 amostras mono a 10 Hz: 882 KB que viravam ~7,8 GB de
    // saída e abortavam o processo por falta de memória.
    let dados = vec![0u8; 441_000 * 2];
    let erro = decodificar_wave(&wave(1, 1, 10, 16, &dados), "lento.wav").unwrap_err();
    assert!(erro.contains("2 horas"), "{erro}");
    let erro = para_cd(&vec![0i16; 100_000], 1, 10).unwrap_err();
    assert!(erro.contains("2 horas"), "{erro}");
}

#[test]
fn wave_rf64_streaming_g711_e_downmix() {
    let pcm: Vec<u8> = [1000i16, -1000, 2000, -2000]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let esperado = vec![1000, -1000, 2000, -2000];

    // Streaming: tamanhos 0xFFFFFFFF valem até o fim do arquivo.
    let mut streaming = wave(1, 2, 44100, 16, &pcm);
    streaming[4..8].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    streaming[40..44].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    assert_eq!(decodificar_wave(&streaming, "s.wav").unwrap(), esperado);

    // RF64 com ds64 declarando o tamanho real do data.
    let mut rf64 = Vec::new();
    rf64.extend_from_slice(b"RF64");
    rf64.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    rf64.extend_from_slice(b"WAVE");
    rf64.extend_from_slice(b"ds64");
    rf64.extend_from_slice(&28u32.to_le_bytes());
    rf64.extend_from_slice(&0u64.to_le_bytes()); // riffSize
    rf64.extend_from_slice(&(pcm.len() as u64).to_le_bytes()); // dataSize
    rf64.extend_from_slice(&2u64.to_le_bytes()); // sampleCount
    rf64.extend_from_slice(&0u32.to_le_bytes()); // tabela vazia
    let base = wave(1, 2, 44100, 16, &pcm);
    rf64.extend_from_slice(&base[12..36]); // fmt
    rf64.extend_from_slice(b"data");
    rf64.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    rf64.extend_from_slice(&pcm);
    assert_eq!(decodificar_wave(&rf64, "r.wav").unwrap(), esperado);

    // G.711: A-law 0xD5 = +8; mu-law 0xFF = 0, 0x00 = -32124
    // (valores conferidos contra o ffmpeg).
    assert_eq!(
        decodificar_wave(&wave(6, 2, 44100, 8, &[0xd5, 0xd5]), "a.wav").unwrap(),
        vec![8, 8]
    );
    assert_eq!(
        decodificar_wave(&wave(7, 2, 44100, 8, &[0xff, 0x00]), "m.wav").unwrap(),
        vec![0, -32124]
    );

    // Downmix 3.0: só o centro com 20000 entra nos dois lados com
    // 0,707 normalizado pela soma 1,707 => ~8284 (antes o centro
    // era descartado em silêncio).
    let mut dados = Vec::new();
    for v in [0i16, 0, 20000] {
        dados.extend_from_slice(&v.to_le_bytes());
    }
    let saida = decodificar_wave(&wave(1, 3, 44100, 16, &dados), "c.wav").unwrap();
    assert_eq!(saida.len(), 2);
    assert!((saida[0] as i32 - 8284).abs() <= 1, "{saida:?}");
    assert_eq!(saida[0], saida[1]);
}

#[test]
fn mp3_bomba_recusada_e_gapless_exato() {
    // Quadros silenciosos MPEG-2.5 8 kbps/8 kHz repetidos: 14 MB
    // expandiam para bilhões de amostras e abortavam alocando.
    let mut quadro = [0u8; 72];
    quadro[..4].copy_from_slice(&[0xff, 0xe3, 0x18, 0xc0]);
    let bomba: Vec<u8> = quadro.repeat(100_001);
    let erro = decodificar_mp3(&bomba).unwrap_err();
    assert!(erro.contains("2 horas"), "{erro}");

    // Gapless: o mini.mp3 é 1 s exato; com delay/padding da tag
    // LAME/Lavc cortados, são 44100 amostras, como no ffmpeg.
    let mini = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dados/mini.mp3")).unwrap();
    let (taxa, canais, amostras) = decodificar_mp3(&mini).unwrap();
    assert_eq!((taxa, canais), (44100, 1));
    assert_eq!(amostras.len(), 44100);

    // Tag gapless com atraso+enchimento maior que o áudio (arquivo
    // truncado logo após o Xing) não pode derrubar o decodificador.
    let truncado = &mini[..1200.min(mini.len())];
    let _ = decodificar_mp3(truncado);
}

fn decodificar_q(subcanal: &[u8]) -> [u8; 12] {
    let mut q = [0u8; 12];
    for i in 0..12 {
        let mut v = 0u8;
        for j in 0..8 {
            v = (v << 1) | ((subcanal[i * 8 + j] >> 6) & 1);
        }
        q[i] = v;
    }
    q
}

fn trilha(numero: u32, tipo: TipoTrilha, quadros: u64, pregap: u64, fisico: bool) -> Trilha {
    Trilha {
        numero,
        tipo,
        tamanho_setor: 2352,
        arquivo: PathBuf::from("disco.bin"),
        inicio_no_arquivo: 0,
        quadros,
        pregap,
        pregap_fisico: fisico,
        postgap: 0,
        origem: OrigemTrilha::Binario,
    }
}

#[test]
fn subcanal_gerado_controle_e_tempo_absoluto() {
    // Controle/ADR: dados 0x41, áudio 0x01 (antes saía 0x11 nos dois).
    let dados = trilha(1, TipoTrilha::Modo1Raw, 75, 0, false);
    let q = decodificar_q(&gerar_subcanal(&dados, 0, 0));
    assert_eq!(q[0], 0x41);
    assert_eq!(&q[7..10], &[0x00, 0x02, 0x00]); // absoluto 00:02:00
    let audio = trilha(2, TipoTrilha::Audio, 75, 0, false);
    let q = decodificar_q(&gerar_subcanal(&audio, 0, 75));
    assert_eq!(q[0], 0x01);

    // Tempo absoluto com pregap virtual: trilha 1 de 75 quadros +
    // PREGAP virtual de 150 + lead-in 150 => trilha 2 começa em
    // 00:05:00 (antes saía 00:03:01, contando alinhamento do CHD e
    // ignorando o pregap virtual).
    let pasta = pasta_teste("subcanal");
    std::fs::write(pasta.join("disco.bin"), vec![0u8; 150 * 2352]).unwrap();
    let mut t1 = trilha(1, TipoTrilha::Modo1Raw, 75, 0, false);
    t1.arquivo = pasta.join("disco.bin");
    let mut t2 = trilha(2, TipoTrilha::Audio, 75, 150, false);
    t2.arquivo = pasta.join("disco.bin");
    t2.inicio_no_arquivo = 75;
    let disco = Disco {
        trilhas: vec![t1, t2],
        avisos: Vec::new(),
    };
    let mut leitor = LeitorQuadros::novo_com_subcanal(disco, ModoSubcanal::Gerar).unwrap();
    // 75 quadros + 1 de alinhamento da trilha 1; o seguinte é o
    // primeiro quadro real da trilha 2.
    let mut quadro = None;
    for _ in 0..77 {
        quadro = leitor.proximo().unwrap();
    }
    let quadro = quadro.unwrap();
    let q = decodificar_q(&quadro[2352..]);
    assert_eq!(q[0], 0x01);
    assert_eq!(q[1], 0x02);
    assert_eq!(&q[7..10], &[0x00, 0x05, 0x00]);
}

#[test]
fn mesmo_arquivo_em_secoes_file_separadas() {
    let pasta = pasta_teste("secoes");
    let dados = vec![0u8; 150 * 588 * 4];
    std::fs::write(pasta.join("musica.wav"), wave(1, 2, 44100, 16, &dados)).unwrap();
    let cue = pasta.join("jogo.cue");
    std::fs::write(
        &cue,
        "FILE \"musica.wav\" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n\
         FILE \"musica.wav\" WAVE\n  TRACK 02 AUDIO\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let disco = ler_cue_com_opcoes(&cue, true).unwrap();
    assert_eq!(disco.trilhas.len(), 2);
    assert_eq!(disco.trilhas[0].quadros, 150);
    assert_eq!(disco.trilhas[1].quadros, 150);
}

/// Quadro FLAC constante mínimo, para testar o cdfl estrito.
fn quadro_flac_constante(canais: u32, codigo_taxa: u32, codigo_bits: u32) -> Vec<u8> {
    struct Escritor {
        bytes: Vec<u8>,
        atual: u32,
        bits: u32,
    }
    impl Escritor {
        fn escrever(&mut self, valor: u32, quantos: u32) {
            for i in (0..quantos).rev() {
                self.atual = (self.atual << 1) | ((valor >> i) & 1);
                self.bits += 1;
                if self.bits == 8 {
                    self.bytes.push(self.atual as u8);
                    self.atual = 0;
                    self.bits = 0;
                }
            }
        }
        fn alinhar(&mut self) {
            if self.bits > 0 {
                self.escrever(0, 8 - self.bits);
            }
        }
    }
    let bits_amostra = match codigo_bits {
        1 => 8,
        4 => 16,
        _ => 16,
    };
    let mut w = Escritor {
        bytes: Vec::new(),
        atual: 0,
        bits: 0,
    };
    w.escrever(0b11_1111_1111_1110, 14); // sincronismo
    w.escrever(0, 1); // reservado
    w.escrever(0, 1); // estratégia fixa
    w.escrever(1, 4); // bloco de 192 amostras
    w.escrever(codigo_taxa, 4);
    w.escrever(canais - 1, 4); // canais independentes
    w.escrever(codigo_bits, 3);
    w.escrever(0, 1); // reservado
    w.escrever(0, 8); // número do quadro (UTF-8 de 1 byte)
    w.alinhar();
    // CRC-8 (polinômio 0x07) do cabeçalho.
    let mut crc = 0u8;
    for &b in &w.bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    w.escrever(crc as u32, 8);
    for _ in 0..canais {
        w.escrever(0, 1); // preenchimento
        w.escrever(0, 6); // subquadro constante
        w.escrever(0, 1); // sem bits desperdiçados
        w.escrever(0, bits_amostra); // valor constante zero
    }
    w.alinhar();
    // CRC-16 (polinômio 0x8005) do quadro.
    let mut crc16 = 0u16;
    for &b in &w.bytes {
        crc16 ^= (b as u16) << 8;
        for _ in 0..8 {
            crc16 = if crc16 & 0x8000 != 0 {
                (crc16 << 1) ^ 0x8005
            } else {
                crc16 << 1
            };
        }
    }
    w.escrever(crc16 as u32, 16);
    w.bytes
}

#[test]
fn cdfl_exige_estereo_16_bits_44100() {
    // Válido: estéreo, 44,1 kHz (código 9), 16 bits (código 4).
    let valido = quadro_flac_constante(2, 9, 4);
    let (amostras, _) = decodificar_quadros_crus(&valido, 192).unwrap();
    assert_eq!(amostras.len(), 384);
    // Taxa não declarada (código 0) é o caso normal do cdfl.
    let sem_taxa = quadro_flac_constante(2, 0, 4);
    assert!(decodificar_quadros_crus(&sem_taxa, 192).is_ok());
    // 48 kHz (código 10) não é reinterpretado em silêncio.
    let erro = decodificar_quadros_crus(&quadro_flac_constante(2, 10, 4), 192).unwrap_err();
    assert!(erro.contains("48000"), "{erro}");
    // Mono e 8 bits têm erro próprio, não contagem genérica.
    let erro = decodificar_quadros_crus(&quadro_flac_constante(1, 9, 4), 192).unwrap_err();
    assert!(erro.contains("estéreo"), "{erro}");
    let erro = decodificar_quadros_crus(&quadro_flac_constante(2, 9, 1), 192).unwrap_err();
    assert!(erro.contains("8 bits"), "{erro}");
}

#[test]
fn chd_hunk_com_bloco_absurdo_recusado_sem_alocar() {
    // Mapa artesanal: 1 hunk cdzl declarando bloco de 3 GB. A
    // recusa tem de vir do teto plausível, antes de ler/alocar
    // (o arquivo nem precisa ter esse tamanho).
    struct Bits {
        bytes: Vec<u8>,
        atual: u32,
        quantos: u32,
    }
    impl Bits {
        fn escrever(&mut self, valor: u64, bits: u32) {
            for i in (0..bits).rev() {
                self.atual = (self.atual << 1) | ((valor >> i) & 1) as u32;
                self.quantos += 1;
                if self.quantos == 8 {
                    self.bytes.push(self.atual as u8);
                    self.atual = 0;
                    self.quantos = 0;
                }
            }
        }
    }
    let comprimento = 3_000_000_000u64;
    let mut w = Bits {
        bytes: Vec::new(),
        atual: 0,
        quantos: 0,
    };
    // Comprimentos Huffman dos tipos: só o tipo 0 usado.
    w.escrever(1, 4);
    w.escrever(4, 4);
    w.escrever(13, 4);
    w.escrever(0, 4); // tipo 0
    w.escrever(comprimento, 32);
    w.escrever(0, 16); // CRC do hunk
    if w.quantos > 0 {
        let falta = 8 - w.quantos;
        w.escrever(0, falta);
    }
    let fluxo = w.bytes;
    // CRC do mapa sobre a forma expandida (comprimento em 3 bytes).
    let mut expandido = vec![0u8];
    expandido.extend_from_slice(&((comprimento as u32 & 0xffffff).to_be_bytes()[1..]));
    expandido.extend_from_slice(&124u64.to_be_bytes()[2..]);
    expandido.extend_from_slice(&[0, 0]);
    let crc_mapa = conversor_cue_bin::hash::crc16_ccitt(&expandido);
    let mut mapa = Vec::new();
    mapa.extend_from_slice(&(fluxo.len() as u32).to_be_bytes());
    mapa.extend_from_slice(&124u64.to_be_bytes()[2..]);
    mapa.extend_from_slice(&crc_mapa.to_be_bytes());
    mapa.extend_from_slice(&[32, 0, 0, 0]); // bits: comprimento/proprio/pai
    mapa.extend_from_slice(&fluxo);

    let mut cab = vec![0u8; 124];
    cab[0..8].copy_from_slice(b"MComprHD");
    cab[8..12].copy_from_slice(&124u32.to_be_bytes());
    cab[12..16].copy_from_slice(&5u32.to_be_bytes());
    cab[16..20].copy_from_slice(b"cdzl");
    cab[32..40].copy_from_slice(&19584u64.to_be_bytes()); // bytes lógicos
    cab[40..48].copy_from_slice(&124u64.to_be_bytes()); // deslocamento do mapa
    cab[56..60].copy_from_slice(&19584u32.to_be_bytes()); // bytes do hunk
    cab[60..64].copy_from_slice(&2448u32.to_be_bytes()); // unidade
    let pasta = pasta_teste("hunk-bomba");
    let caminho = pasta.join("bomba.chd");
    let mut arquivo = cab;
    arquivo.extend_from_slice(&mapa);
    std::fs::write(&caminho, arquivo).unwrap();
    let erro = match chd::verificar(&caminho, &mut |_, _| {}) {
        Ok(_) => panic!("hunk bomba deveria ser recusado"),
        Err(e) => e,
    };
    assert!(erro.contains("declara bloco"), "{erro}");
}

#[test]
fn extracao_recusa_chd_com_sha_divergente() {
    let pasta = pasta_teste("extracao-sha");
    std::fs::write(pasta.join("dados.bin"), vec![0u8; 150 * 2352]).unwrap();
    let cue = pasta.join("jogo.cue");
    std::fs::write(
        &cue,
        "FILE \"dados.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let disco = ler_cue_com_opcoes(&cue, false).unwrap();
    let caminho_chd = pasta.join("jogo.chd");
    chd::escrever_chd(&disco, &caminho_chd, chd::Compressao::Cdzl, &mut |_, _| {}).unwrap();
    // Íntegro extrai; com um byte do SHA-1 bruto trocado, recusa
    // antes de gerar BIN errado.
    chd::extrair_cue_bin(&caminho_chd, &pasta.join("ok.cue")).unwrap();
    let mut bytes = std::fs::read(&caminho_chd).unwrap();
    bytes[64] ^= 0xff;
    std::fs::write(&caminho_chd, bytes).unwrap();
    let erro = chd::extrair_cue_bin(&caminho_chd, &pasta.join("ruim.cue")).unwrap_err();
    assert!(erro.contains("não confere"), "{erro}");
    assert!(!pasta.join("ruim.bin").exists());
}

#[test]
fn sync_ecc_removido_so_com_experimental() {
    // Fixture artesanal: hunk cdzl com bitmap sync/ECC ligado,
    // setores MODE1 com sync/ECC zerados no bloco e CRC/SHA do
    // original. Sem experimental recusa; com, reconstrói e o BIN
    // extraído é o original (SHA-1 conferido).
    let caminho = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/dados/mini-sync-ecc.chd"
    ));
    assert!(chd::verificar(&caminho, &mut |_, _| {}).is_err());
    let relatorio = chd::verificar_com_opcoes(&caminho, true, &mut |_, _| {}).unwrap();
    assert!(relatorio.hashes_conferem, "{}", relatorio.observacao);
    let pasta = pasta_teste("sync-ecc");
    chd::extrair_cue_bin_com_opcoes(&caminho, &pasta.join("saida.cue"), true).unwrap();
    let bin = std::fs::read(pasta.join("saida.bin")).unwrap();
    let sha = conversor_cue_bin::hash::sha1(&bin);
    let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "49693f990fa293dbfcf8734fdb7d0c442d91dd27");
}
