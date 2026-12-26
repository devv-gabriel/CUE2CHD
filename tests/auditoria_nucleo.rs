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
#![allow(clippy::manual_is_multiple_of)] // compatibilidade com Rust mais antigo

//! Regressões da auditoria do núcleo de formatos (26/12/2026):
//! CUE quebrado, BIN truncado, CHD corrompido e DEFLATE malformado
//! têm de virar erro claro — nunca panic, loop infinito, alocação
//! gigante ou saída parcial com cara de pronta.

use conversor_cue_bin::chd::{self, Compressao};
use conversor_cue_bin::conversao::{self, Formato};
use conversor_cue_bin::deflate;
use conversor_cue_bin::disco::{self, Disco, TipoTrilha, Trilha};
use conversor_cue_bin::hash::{crc16_ccitt, crc16_ccitt_parcial, hex, sha1, Md5, Sha1};
use conversor_cue_bin::iso;
use std::path::{Path, PathBuf};

fn pasta_teste(nome: &str) -> PathBuf {
    let pasta =
        std::env::temp_dir().join(format!("cue2chd-auditoria-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pasta);
    std::fs::create_dir_all(&pasta).unwrap();
    pasta
}

/// BIN de 300 quadros + CUE válido de 2 trilhas; devolve a pasta.
fn disco_valido(nome: &str) -> PathBuf {
    let pasta = pasta_teste(nome);
    let bin: Vec<u8> = (0..2352 * 300).map(|i| ((i * 7) % 251) as u8).collect();
    std::fs::write(pasta.join("jogo.bin"), &bin).unwrap();
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"jogo.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:02:50\n    INDEX 01 00:03:50\n",
    )
    .unwrap();
    pasta
}

fn chd_valido(nome: &str) -> (PathBuf, Vec<u8>) {
    let pasta = disco_valido(nome);
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    let destino = pasta.join("jogo.chd");
    chd::escrever_chd(&disco, &destino, Compressao::Cdzl, &mut |_, _| {}).unwrap();
    let bytes = std::fs::read(&destino).unwrap();
    (pasta, bytes)
}

fn erro_cue(nome: &str, cue: &[u8], bin: Option<&[u8]>) -> String {
    let pasta = pasta_teste(nome);
    if let Some(bin) = bin {
        std::fs::write(pasta.join("jogo.bin"), bin).unwrap();
    }
    std::fs::write(pasta.join("jogo.cue"), cue).unwrap();
    disco::ler_cue(&pasta.join("jogo.cue")).unwrap_err()
}

#[test]
fn cue_quebrado_vira_erro_nao_panic() {
    let bin = vec![0u8; 2352 * 300];
    let casos: Vec<(&str, Vec<u8>)> = vec![
        ("vazio", Vec::new()),
        ("lixo", (0..=255u8).cycle().take(10240).collect()),
        ("so-file", b"FILE \"jogo.bin\" BINARY\n".to_vec()),
        (
            "tempo-overflow",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 99999999999999999:00:00\n"
                .to_vec(),
        ),
        (
            "pregap-overflow",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  PREGAP 99999999999999999:00:00\n  INDEX 01 00:00:00\n"
                .to_vec(),
        ),
        (
            "track-zero",
            b"FILE \"jogo.bin\" BINARY\n TRACK 00 MODE1/2352\n  INDEX 01 00:00:00\n".to_vec(),
        ),
        (
            "track-999",
            b"FILE \"jogo.bin\" BINARY\n TRACK 999 MODE1/2352\n  INDEX 01 00:00:00\n".to_vec(),
        ),
        (
            "track-duplicada",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n TRACK 01 AUDIO\n  INDEX 01 00:02:00\n"
                .to_vec(),
        ),
        (
            "pregap-sem-trilha",
            b"FILE \"jogo.bin\" BINARY\n PREGAP 00:02:00\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n"
                .to_vec(),
        ),
        (
            "index-duplicado",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n  INDEX 01 00:02:00\n"
                .to_vec(),
        ),
        (
            "aspas-abertas",
            b"FILE \"jogo.bin BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n".to_vec(),
        ),
        (
            // Setores diferentes no mesmo BIN desalinhavam as posições.
            "setor-misto",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2048\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  INDEX 01 00:02:00\n"
                .to_vec(),
        ),
        (
            // INDEX 01 além do fim: pregap físico maior que a trilha
            // (antes passava e o ISO dava underflow).
            "index01-alem-do-bin",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 99:59:74\n".to_vec(),
        ),
        (
            "pregap-maior-que-trilha",
            b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 00 00:10:00\n  INDEX 01 00:12:00\n TRACK 02 AUDIO\n  INDEX 01 00:11:00\n"
                .to_vec(),
        ),
    ];
    for (nome, cue) in casos {
        let erro = erro_cue(nome, &cue, Some(&bin));
        assert!(!erro.is_empty(), "{nome}");
    }
    // BIN vazio / de 1 byte.
    let cue = b"FILE \"jogo.bin\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n";
    assert!(erro_cue("bin-vazio", cue, Some(&[])).contains("vazio"));
    assert!(!erro_cue("bin-1byte", cue, Some(b"X")).is_empty());
    // FILE apontando para uma pasta.
    let pasta = pasta_teste("file-pasta");
    std::fs::create_dir_all(pasta.join("sub")).unwrap();
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"sub\" BINARY\n TRACK 01 MODE1/2352\n  INDEX 01 00:00:00\n",
    )
    .unwrap();
    assert!(disco::ler_cue(&pasta.join("jogo.cue")).is_err());
    // CUE gigante (esparso): recusado pelo tamanho, sem ler tudo.
    let pasta = pasta_teste("cue-gigante");
    let arquivo = std::fs::File::create(pasta.join("jogo.cue")).unwrap();
    arquivo.set_len(17 * 1024 * 1024).unwrap();
    drop(arquivo);
    let erro = disco::ler_cue(&pasta.join("jogo.cue")).unwrap_err();
    assert!(erro.contains("grande demais"), "{erro}");
}

#[test]
fn cue_com_bom_crlf_e_utf16() {
    let bin = vec![0u8; 2352 * 300];
    let texto = "FILE \"jogo.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n";
    for (nome, conteudo) in [
        ("bom", {
            let mut v = vec![0xef, 0xbb, 0xbf];
            v.extend_from_slice(texto.as_bytes());
            v
        }),
        ("utf16", {
            let mut v = vec![0xff, 0xfe];
            for unidade in texto.encode_utf16() {
                v.extend_from_slice(&unidade.to_le_bytes());
            }
            v
        }),
    ] {
        let pasta = pasta_teste(nome);
        std::fs::write(pasta.join("jogo.bin"), &bin).unwrap();
        std::fs::write(pasta.join("jogo.cue"), &conteudo).unwrap();
        let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
        assert_eq!(disco.trilhas.len(), 1, "{nome}");
        assert_eq!(disco.trilhas[0].quadros, 300, "{nome}");
    }
}

#[test]
fn cue_avisos_limitados() {
    let pasta = pasta_teste("avisos");
    std::fs::write(pasta.join("jogo.bin"), vec![0u8; 2352 * 10]).unwrap();
    let mut cue = String::from("FILE \"jogo.bin\" BINARY\n");
    for i in 0..500 {
        cue.push_str(&format!("COMANDO_ESTRANHO_{i} algo\n"));
    }
    cue.push_str("  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n");
    std::fs::write(pasta.join("jogo.cue"), cue).unwrap();
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    assert!(disco.avisos.len() <= 51, "{}", disco.avisos.len());
}

#[test]
fn bin_esparso_grande_so_leitura() {
    // BIN esparso de 2 milhões de quadros: ler o CUE é barato e não
    // pode alocar proporcional ao tamanho declarado.
    let pasta = pasta_teste("esparso");
    let arquivo = std::fs::File::create(pasta.join("jogo.bin")).unwrap();
    arquivo.set_len(2352 * 2_000_000).unwrap();
    drop(arquivo);
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"jogo.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    assert_eq!(disco.trilhas[0].quadros, 2_000_000);
}

fn verificar_bytes(pasta: &Path, nome: &str, bytes: &[u8]) -> Result<bool, String> {
    let caminho = pasta.join(nome);
    std::fs::write(&caminho, bytes).unwrap();
    chd::verificar(&caminho, &mut |_, _| {}).map(|r| r.hashes_conferem)
}

#[test]
fn chd_cabecalho_corrompido_vira_erro_nao_panic() {
    let (pasta, valido) = chd_valido("chd-corrompido");
    let metaoff = u64::from_be_bytes(valido[48..56].try_into().unwrap()) as usize;
    let mapoff = u64::from_be_bytes(valido[40..48].try_into().unwrap()) as usize;

    let mut casos: Vec<(&str, Vec<u8>)> = Vec::new();
    let mut mutar = |nome: &'static str, f: &dyn Fn(&mut Vec<u8>)| {
        let mut dados = valido.clone();
        f(&mut dados);
        casos.push((nome, dados));
    };
    // bytes_hunk = 0 era divisão por zero.
    mutar("hunk-zero", &|d| {
        d[56..60].copy_from_slice(&0u32.to_be_bytes())
    });
    mutar("hunk-gigante", &|d| {
        d[56..60].copy_from_slice(&u32::MAX.to_be_bytes())
    });
    mutar("unidade-zero", &|d| {
        d[60..64].copy_from_slice(&0u32.to_be_bytes())
    });
    // bytes_logicos absurdo era alocação de centenas de TB.
    mutar("logico-gigante", &|d| {
        d[32..40].copy_from_slice(&(1u64 << 62).to_be_bytes())
    });
    mutar("cabecalho-len-zero", &|d| {
        d[8..12].copy_from_slice(&0u32.to_be_bytes())
    });
    mutar("versao-4", &|d| {
        d[12..16].copy_from_slice(&4u32.to_be_bytes())
    });
    // Ciclo na cadeia de metadados era loop infinito.
    mutar("meta-ciclo", &|d| {
        let destino = d[48..56].to_vec();
        d[metaoff + 8..metaoff + 16].copy_from_slice(&destino);
    });
    mutar("meta-alem", &|d| {
        d[48..56].copy_from_slice(&1_000_000_000_000u64.to_be_bytes())
    });
    mutar("mapa-alem", &|d| {
        d[40..48].copy_from_slice(&1_000_000_000_000u64.to_be_bytes())
    });
    // Comprimento do mapa absurdo era alocação de até 4 GiB.
    mutar("mapa-len-gigante", &|d| {
        d[mapoff..mapoff + 4].copy_from_slice(&u32::MAX.to_be_bytes())
    });
    // Codec deslocado de posição: hunk tipo 0 com a posição 0 vazia.
    mutar("codec-deslocado", &|d| {
        d[16..20].copy_from_slice(&[0, 0, 0, 0]);
        d[20..24].copy_from_slice(b"cdzl");
    });
    for (nome, dados) in &casos {
        let resultado = verificar_bytes(&pasta, &format!("{nome}.chd"), dados);
        assert!(resultado.is_err(), "{nome} devia dar erro: {resultado:?}");
    }
    // Hash zerado num CHD comprimido NÃO confere (antes passava).
    let mut dados = valido.clone();
    dados[64..104].copy_from_slice(&[0u8; 40]);
    assert!(!verificar_bytes(&pasta, "hash-zero.chd", &dados).unwrap());
    // Flag do metadado desligada: ele sai do SHA-1 combinado.
    let mut dados = valido.clone();
    dados[metaoff + 4] = 0;
    assert!(!verificar_bytes(&pasta, "meta-flags0.chd", &dados).unwrap());
    // Truncamentos em vários pontos.
    for n in [
        0usize,
        1,
        8,
        50,
        123,
        124,
        500,
        valido.len() / 2,
        valido.len() - 1,
    ] {
        assert!(
            verificar_bytes(&pasta, "truncado.chd", &valido[..n]).is_err(),
            "truncado em {n}"
        );
    }
}

/// Monta um CHD mínimo de 1 hunk cujo mapa é uma autorreferência.
fn chd_autorreferencia(tipo: u8, referencia: u32) -> Vec<u8> {
    // Escritor de bits do mapa (MSB primeiro).
    let mut bits: Vec<u8> = Vec::new();
    let mut escrever = |valor: u32, quantidade: u32| {
        for i in (0..quantidade).rev() {
            bits.push(((valor >> i) & 1) as u8);
        }
    };
    escrever(1, 4);
    escrever(4, 4);
    escrever(13, 4); // comprimentos de Huffman todos 4
    escrever(tipo as u32, 4);
    if tipo == 5 {
        escrever(referencia, 4); // bits_proprio = 4
    }
    while bits.len() % 8 != 0 {
        bits.push(0);
    }
    let fluxo: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |acc, &b| (acc << 1) | b))
        .collect();
    // CRC do mapa expandido: tipo 5, comprimento 0, deslocamento = referência.
    let mut expandido = vec![5u8];
    expandido.extend_from_slice(&0u32.to_be_bytes()[1..]);
    expandido.extend_from_slice(&(referencia as u64).to_be_bytes()[2..]);
    expandido.extend_from_slice(&0u16.to_be_bytes());
    let mut mapa = Vec::new();
    mapa.extend_from_slice(&(fluxo.len() as u32).to_be_bytes());
    mapa.extend_from_slice(&124u64.to_be_bytes()[2..]);
    mapa.extend_from_slice(&crc16_ccitt(&expandido).to_be_bytes());
    mapa.extend_from_slice(&[15, 4, 0, 0]);
    mapa.extend_from_slice(&fluxo);
    let mut cabecalho = vec![0u8; 124];
    cabecalho[0..8].copy_from_slice(b"MComprHD");
    cabecalho[8..12].copy_from_slice(&124u32.to_be_bytes());
    cabecalho[12..16].copy_from_slice(&5u32.to_be_bytes());
    cabecalho[16..20].copy_from_slice(b"cdzl");
    cabecalho[32..40].copy_from_slice(&19584u64.to_be_bytes());
    cabecalho[40..48].copy_from_slice(&124u64.to_be_bytes());
    cabecalho[56..60].copy_from_slice(&19584u32.to_be_bytes());
    cabecalho[60..64].copy_from_slice(&2448u32.to_be_bytes());
    cabecalho.extend_from_slice(&mapa);
    cabecalho
}

#[test]
fn chd_autorreferencia_em_ciclo_ou_fora_do_vetor() {
    let pasta = pasta_teste("autorreferencia");
    // Ciclo (hunk 0 -> hunk 0) estourava a pilha por recursão.
    assert!(verificar_bytes(&pasta, "ciclo.chd", &chd_autorreferencia(5, 0)).is_err());
    // Tipo 9 (repete a autorreferência anterior, que começa em 0).
    assert!(verificar_bytes(&pasta, "tipo9.chd", &chd_autorreferencia(9, 0)).is_err());
    // Referência fora do vetor era panic de índice.
    assert!(verificar_bytes(&pasta, "fora.chd", &chd_autorreferencia(5, 7)).is_err());
}

/// Reescreve a seção de metadados do CHD válido com um texto novo
/// para o primeiro metadado, ajustando os deslocamentos.
fn chd_com_primeiro_metadado(valido: &[u8], novo_texto: &[u8]) -> Vec<u8> {
    let metaoff = u64::from_be_bytes(valido[48..56].try_into().unwrap()) as usize;
    let mapoff = u64::from_be_bytes(valido[40..48].try_into().unwrap()) as usize;
    let meta = &valido[metaoff..mapoff];
    let comprimento = ((meta[5] as usize) << 16) | ((meta[6] as usize) << 8) | meta[7] as usize;
    let delta = novo_texto.len() as i64 - comprimento as i64;
    let mut nova_meta = Vec::new();
    nova_meta.extend_from_slice(&meta[0..5]);
    nova_meta.extend_from_slice(&(novo_texto.len() as u32).to_be_bytes()[1..]);
    let proximo = u64::from_be_bytes(meta[8..16].try_into().unwrap());
    nova_meta.extend_from_slice(&((proximo as i64 + delta) as u64).to_be_bytes());
    nova_meta.extend_from_slice(novo_texto);
    nova_meta.extend_from_slice(&meta[16 + comprimento..]);
    let mut saida = Vec::new();
    saida.extend_from_slice(&valido[..metaoff]);
    saida.extend_from_slice(&nova_meta);
    saida.extend_from_slice(&valido[mapoff..]);
    let novo_mapoff = (mapoff as i64 + delta) as u64;
    saida[40..48].copy_from_slice(&novo_mapoff.to_be_bytes());
    saida
}

#[test]
fn chd_extrair_metadado_quebrado_nao_enchera_disco() {
    let (pasta, valido) = chd_valido("extrair-quebrado");
    // FRAMES gigante fazia a extração escrever zeros até encher o disco.
    let dados = chd_com_primeiro_metadado(
        &valido,
        b"TRACK:1 TYPE:MODE2_RAW SUBTYPE:NONE FRAMES:999999999 PREGAP:0 PGTYPE:MODE1 PGSUB:NONE POSTGAP:0\0",
    );
    let caminho = pasta.join("frames.chd");
    std::fs::write(&caminho, &dados).unwrap();
    assert!(chd::extrair_cue_bin(&caminho, &pasta.join("frames.cue")).is_err());
    assert!(!pasta.join("frames.bin").exists());
    assert!(!pasta.join("frames.cue").exists());
    // Metadado sem TRACK virava trilha 0 em silêncio.
    let dados = chd_com_primeiro_metadado(
        &valido,
        b"XXXXX:1 TYPE:MODE2_RAW SUBTYPE:NONE FRAMES:200 PREGAP:0 PGTYPE:MODE1 PGSUB:NONE POSTGAP:0\0",
    );
    std::fs::write(&caminho, &dados).unwrap();
    assert!(chd::extrair_cue_bin(&caminho, &pasta.join("semtrack.cue")).is_err());
    assert!(!pasta.join("semtrack.bin").exists());
}

#[test]
fn chd_metadado_extra_nao_vira_trilha_nem_hash() {
    // Metadado estranho (CHGT, sem flag de hash) inserido antes dos
    // CHT2: verificação continua conferindo e a extração ignora.
    let (pasta, valido) = chd_valido("meta-extra");
    let metaoff = u64::from_be_bytes(valido[48..56].try_into().unwrap()) as usize;
    let mapoff = u64::from_be_bytes(valido[40..48].try_into().unwrap()) as usize;
    let texto = b"geometria qualquer\0";
    let mut entrada = Vec::new();
    entrada.extend_from_slice(b"CHGT");
    entrada.push(0); // flags: fora do SHA-1 combinado
    entrada.extend_from_slice(&(texto.len() as u32).to_be_bytes()[1..]);
    entrada.extend_from_slice(&((metaoff + 16 + texto.len()) as u64).to_be_bytes());
    entrada.extend_from_slice(texto);
    let mut dados = Vec::new();
    dados.extend_from_slice(&valido[..metaoff]);
    dados.extend_from_slice(&entrada);
    dados.extend_from_slice(&valido[metaoff..]);
    dados[40..48].copy_from_slice(&((mapoff + entrada.len()) as u64).to_be_bytes());
    // O `proximo` do primeiro CHT2 também anda com a inserção.
    let pos_primeiro = metaoff + entrada.len();
    let proximo = u64::from_be_bytes(
        dados[pos_primeiro + 8..pos_primeiro + 16]
            .try_into()
            .unwrap(),
    );
    if proximo != 0 {
        dados[pos_primeiro + 8..pos_primeiro + 16]
            .copy_from_slice(&(proximo + entrada.len() as u64).to_be_bytes());
    }
    assert!(verificar_bytes(&pasta, "extra.chd", &dados).unwrap());
    let caminho = pasta.join("extra.chd");
    chd::extrair_cue_bin(&caminho, &pasta.join("volta.cue")).unwrap();
    let bin_original = std::fs::read(pasta.join("jogo.bin")).unwrap();
    assert_eq!(
        std::fs::read(pasta.join("volta.bin")).unwrap(),
        bin_original
    );
}

#[test]
fn audio_2448_e_postgap_ida_e_volta() {
    let pasta = pasta_teste("audio2448");
    let bin: Vec<u8> = (0..2448 * 100).map(|i| ((i * 3) % 256) as u8).collect();
    std::fs::write(pasta.join("jogo.bin"), &bin).unwrap();
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"jogo.bin\" BINARY\n  TRACK 01 AUDIO/2448\n    INDEX 01 00:00:00\n    POSTGAP 00:02:00\n",
    )
    .unwrap();
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    chd::escrever_chd(
        &disco,
        &pasta.join("jogo.chd"),
        Compressao::Cdzl,
        &mut |_, _| {},
    )
    .unwrap();
    chd::extrair_cue_bin(&pasta.join("jogo.chd"), &pasta.join("volta.cue")).unwrap();
    let cue = std::fs::read_to_string(pasta.join("volta.cue")).unwrap();
    // Antes saía "AUDIO" com 2448 bytes/quadro no BIN: a releitura
    // desalinhava tudo. POSTGAP era descartado em silêncio.
    assert!(cue.contains("AUDIO/2448"), "{cue}");
    assert!(cue.contains("POSTGAP 00:02:00"), "{cue}");
    assert_eq!(std::fs::read(pasta.join("volta.bin")).unwrap(), bin);
    let volta = disco::ler_cue(&pasta.join("volta.cue")).unwrap();
    assert_eq!(volta.trilhas[0].quadros, 100);
    assert_eq!(volta.trilhas[0].postgap, 150);
}

#[test]
fn saida_sobre_entrada_e_erro_sem_parcial() {
    let pasta = disco_valido("saida-entrada");
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    let bin_antes = std::fs::read(pasta.join("jogo.bin")).unwrap();
    assert!(chd::escrever_chd(
        &disco,
        &pasta.join("jogo.bin"),
        Compressao::Cdzl,
        &mut |_, _| {}
    )
    .is_err());
    assert!(iso::escrever_iso(&disco, &pasta.join("jogo.bin"), &mut |_, _| {}).is_err());
    assert_eq!(std::fs::read(pasta.join("jogo.bin")).unwrap(), bin_antes);

    // Destino existente é preservado se a fonte sumir no meio, e
    // nenhum arquivo parcial sobra na pasta.
    let destino = pasta.join("pronto.chd");
    std::fs::write(&destino, b"CHD BOM ANTERIOR").unwrap();
    std::fs::remove_file(pasta.join("jogo.bin")).unwrap();
    assert!(chd::escrever_chd(&disco, &destino, Compressao::Cdzl, &mut |_, _| {}).is_err());
    assert_eq!(std::fs::read(&destino).unwrap(), b"CHD BOM ANTERIOR");
    for entrada in std::fs::read_dir(&pasta).unwrap() {
        let nome = entrada.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!nome.contains(".parcial-"), "sobrou parcial: {nome}");
    }

    // CUE chamado jogo.chd: a conversão da GUI gravaria sobre a folha.
    let pasta = disco_valido("cue-chd");
    std::fs::rename(pasta.join("jogo.cue"), pasta.join("jogo.chd")).unwrap();
    let resultado = conversao::converter(
        &pasta.join("jogo.chd"),
        Formato::Chd,
        false,
        &mut |_| {},
        &mut |_, _| {},
    );
    assert!(resultado.is_err());
}

#[test]
fn disco_manual_invalido_nao_da_panic() {
    let pasta = pasta_teste("manual");
    let base = Trilha {
        numero: 1,
        tipo: TipoTrilha::Modo1Raw,
        tamanho_setor: 2352,
        arquivo: pasta.join("jogo.bin"),
        inicio_no_arquivo: 0,
        quadros: 10,
        pregap: 0,
        pregap_fisico: false,
        postgap: 0,
    };
    std::fs::write(pasta.join("jogo.bin"), vec![0u8; 2352 * 10]).unwrap();
    // Aritmética saturante nos totais públicos.
    let mut absurda = base.clone();
    absurda.quadros = u64::MAX;
    assert!(absurda.quadros_alinhados() > u64::MAX - 8);
    let disco_absurdo = Disco {
        trilhas: vec![absurda],
        avisos: Vec::new(),
    };
    assert_eq!(
        disco_absurdo.total_quadros(),
        disco_absurdo.trilhas[0].quadros_alinhados()
    );

    let variantes: Vec<Trilha> = vec![
        Trilha {
            tamanho_setor: 0,
            ..base.clone()
        },
        Trilha {
            tamanho_setor: 999_999,
            ..base.clone()
        },
        Trilha {
            quadros: 0,
            ..base.clone()
        },
        Trilha {
            numero: 0,
            ..base.clone()
        },
        Trilha {
            pregap: 10,
            pregap_fisico: true,
            ..base.clone()
        },
        Trilha {
            inicio_no_arquivo: u64::MAX,
            ..base.clone()
        },
    ];
    for trilha in variantes {
        let disco = Disco {
            trilhas: vec![trilha],
            avisos: Vec::new(),
        };
        assert!(chd::escrever_chd(
            &disco,
            &pasta.join("x.chd"),
            Compressao::Cdzl,
            &mut |_, _| {}
        )
        .is_err());
        assert!(iso::escrever_iso(&disco, &pasta.join("x.iso"), &mut |_, _| {}).is_err());
    }
    // Disco sem trilha: erro e nenhum destino criado.
    let vazio = Disco {
        trilhas: Vec::new(),
        avisos: Vec::new(),
    };
    assert!(chd::escrever_chd(
        &vazio,
        &pasta.join("vazio.chd"),
        Compressao::Cdzl,
        &mut |_, _| {}
    )
    .is_err());
    assert!(!pasta.join("vazio.chd").exists());
}

#[test]
fn deflate_malformado_nao_expande_nem_da_panic() {
    // Bloco gravado (stored) não-final de 100 bytes + bloco final vazio.
    let mut fluxo = vec![
        0x00u8,
        100,
        0,
        (!100u16 & 0xff) as u8,
        ((!100u16) >> 8) as u8,
    ];
    fluxo.extend_from_slice(&[7u8; 100]);
    fluxo.extend_from_slice(&[0x01, 0, 0, 0xff, 0xff]);
    assert_eq!(
        deflate::descomprimir(&fluxo, Some(100)).unwrap(),
        vec![7u8; 100]
    );
    // Com esperado pequeno, erro sem expandir a saída inteira.
    assert!(deflate::descomprimir(&fluxo, Some(4)).is_err());
    // Esperado absurdo com fluxo pequeno: sem alocação gigante.
    assert!(deflate::descomprimir(&fluxo, Some(usize::MAX / 2)).is_err());
    // Tipo de bloco reservado e fluxo truncado.
    assert!(deflate::descomprimir(&[0b111], None).is_err());
    assert!(deflate::descomprimir(&[], None).is_err());
    let comprimido = deflate::comprimir(b"abcabcabcabcabcabcabcabc");
    for n in 0..comprimido.len() {
        let _ = deflate::descomprimir(&comprimido[..n], Some(24));
    }
    // Mutações determinísticas: nunca panic, resultado ou erro.
    let texto = "O rato roeu a roupa do rei de Roma. ".repeat(50);
    let comprimido = deflate::comprimir(texto.as_bytes());
    let mut estado: u32 = 42;
    for _ in 0..500 {
        estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let mut mutado = comprimido.clone();
        let posicao = (estado as usize) % mutado.len();
        mutado[posicao] = (estado >> 16) as u8;
        let _ = deflate::descomprimir(&mutado, Some(texto.len()));
    }
    // Fronteiras de tamanho na ida e volta.
    for tamanho in [0usize, 1, 2, 3, 258, 259, 32_768, 32_769] {
        let dados: Vec<u8> = (0..tamanho).map(|i| (i % 251) as u8).collect();
        let volta = deflate::descomprimir(&deflate::comprimir(&dados), Some(tamanho)).unwrap();
        assert_eq!(volta, dados, "tamanho {tamanho}");
    }
}

#[test]
fn hash_incremental_confere() {
    let dados: Vec<u8> = (0..10_000).map(|i| (i % 256) as u8).collect();
    let mut sha = Sha1::novo();
    let mut md5 = Md5::novo();
    for pedaco in dados.chunks(37) {
        sha.atualizar(pedaco);
        md5.atualizar(pedaco);
    }
    assert_eq!(sha.finalizar(), sha1(&dados));
    let mut md5_inteiro = Md5::novo();
    md5_inteiro.atualizar(&dados);
    assert_eq!(md5.finalizar(), md5_inteiro.finalizar());
    assert_eq!(
        hex(&sha1(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    let mut crc = 0xffff;
    for pedaco in dados.chunks(13) {
        crc = crc16_ccitt_parcial(crc, pedaco);
    }
    assert_eq!(crc, crc16_ccitt(&dados));
}

#[test]
fn fuzz_chd_bytes_trocados_sem_panic() {
    // Disco pequeno (40 quadros) para o fuzz rodar rápido em debug.
    let pasta = pasta_teste("fuzz-chd");
    std::fs::write(
        pasta.join("jogo.bin"),
        (0..2352 * 40)
            .map(|i| ((i * 7) % 251) as u8)
            .collect::<Vec<u8>>(),
    )
    .unwrap();
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"jogo.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:00:20\n    INDEX 01 00:00:30\n",
    )
    .unwrap();
    let disco = disco::ler_cue(&pasta.join("jogo.cue")).unwrap();
    chd::escrever_chd(
        &disco,
        &pasta.join("jogo.chd"),
        Compressao::Cdzl,
        &mut |_, _| {},
    )
    .unwrap();
    let valido = std::fs::read(pasta.join("jogo.chd")).unwrap();
    let mut estado: u32 = 987_654_321;
    let mut aleatorio = move || {
        estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        estado >> 8
    };
    for rodada in 0..200 {
        let mut dados = valido.clone();
        for _ in 0..1 + (aleatorio() % 4) {
            let posicao = (aleatorio() as usize) % dados.len();
            dados[posicao] = aleatorio() as u8;
        }
        let caminho = pasta.join("fuzz.chd");
        std::fs::write(&caminho, &dados).unwrap();
        let _ = chd::informacoes(&caminho);
        let _ = chd::verificar(&caminho, &mut |_, _| {});
        let _ = chd::extrair_cue_bin(&caminho, &pasta.join("fuzz.cue"));
        // Se extraiu, o BIN é limitado pelo tamanho lógico do CHD.
        if let Ok(meta) = std::fs::metadata(pasta.join("fuzz.bin")) {
            assert!(
                meta.len() <= 2_000_000,
                "rodada {rodada}: BIN de {}",
                meta.len()
            );
        }
        let _ = std::fs::remove_file(pasta.join("fuzz.bin"));
        let _ = std::fs::remove_file(pasta.join("fuzz.cue"));
    }
}

#[test]
fn validar_iso_lixo() {
    let pasta = pasta_teste("validar-iso");
    assert!(iso::validar_iso(&pasta).is_err());
    std::fs::write(pasta.join("pequeno.iso"), vec![0u8; 100]).unwrap();
    let linhas = iso::validar_iso(&pasta.join("pequeno.iso")).unwrap();
    assert!(linhas.iter().any(|l| l.contains("não é múltiplo")));
    assert!(iso::validar_iso(&pasta.join("nao-existe.iso")).is_err());
}
