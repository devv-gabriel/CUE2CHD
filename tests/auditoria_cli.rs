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

//! Auditoria da CLI: argumentos malformados, códigos de saída, saída
//! que não sobrescreve a entrada e destino preservado em erro (sem
//! arquivo parcial). Cada teste usa pasta temporária própria e única,
//! para rodar em paralelo sem colidir com outros testes/processos.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn pasta_teste(nome: &str) -> PathBuf {
    let numero = CONTADOR.fetch_add(1, Ordering::Relaxed);
    let pasta = std::env::temp_dir().join(format!(
        "cue2chd-auditoria-cli-{nome}-{}-{numero}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&pasta);
    std::fs::create_dir_all(&pasta).unwrap();
    pasta
}

/// Disco mínimo só de dados (300 setores MODE1/2048) e um só de áudio.
fn criar_discos(pasta: &Path) {
    std::fs::write(pasta.join("jogo.bin"), vec![0u8; 300 * 2048]).unwrap();
    std::fs::write(
        pasta.join("jogo.cue"),
        "FILE \"jogo.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    std::fs::write(pasta.join("audio.bin"), vec![0u8; 150 * 2352]).unwrap();
    std::fs::write(
        pasta.join("audio.cue"),
        "FILE \"audio.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
}

fn rodar(pasta: &Path, argumentos: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cue2chd"))
        .args(argumentos)
        .current_dir(pasta)
        .output()
        .unwrap()
}

fn codigo(saida: &Output) -> i32 {
    saida.status.code().unwrap_or(-1)
}

fn texto(saida: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&saida.stdout),
        String::from_utf8_lossy(&saida.stderr)
    )
}

fn temporarios(pasta: &Path) -> Vec<String> {
    std::fs::read_dir(pasta)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("cue2chd-tmp"))
        .collect()
}

#[test]
fn ajuda_versao_e_tabela_de_plataformas() {
    let pasta = pasta_teste("ajuda");
    let ajuda = rodar(&pasta, &[OsStr::new("ajuda")]);
    assert_eq!(codigo(&ajuda), 0, "{}", texto(&ajuda));
    for trecho in [".exe", ".elf", ".dmg", "versão CLI", "GUI nativa Win32"] {
        assert!(texto(&ajuda).contains(trecho), "ajuda sem: {trecho}");
    }
    for comando in ["versao", "--versao", "--version", "-V"] {
        let saida = rodar(&pasta, &[OsStr::new(comando)]);
        assert_eq!(codigo(&saida), 0, "{comando}: {}", texto(&saida));
        assert!(texto(&saida).contains("CUE2CHD"), "{comando}");
    }
}

#[test]
fn malformado_e_erro_de_uso_codigo_2() {
    let pasta = pasta_teste("malformado");
    criar_discos(&pasta);
    let casos: Vec<Vec<&str>> = vec![
        vec!["desconhecido"],
        vec![""],
        vec!["info"],
        vec!["info", "jogo.cue", "extra"],
        vec!["versao", "extra"],
        vec!["gui", "extra"],
        vec!["chd", "jogo.cue", "--desconhecido"],
        vec!["iso", "jogo.cue", "saida.iso", "--sem-compressao"],
        vec!["verificar"],
        vec!["extrair", "jogo.chd", "a.cue", "b.cue"],
        vec!["ambos", "jogo.cue", "pasta", "extra"],
    ];
    for caso in casos {
        let argumentos: Vec<&OsStr> = caso.iter().map(OsStr::new).collect();
        let saida = rodar(&pasta, &argumentos);
        assert_eq!(codigo(&saida), 2, "{caso:?}: {}", texto(&saida));
        assert!(
            String::from_utf8_lossy(&saida.stderr).contains("erro:"),
            "{caso:?} sem erro no stderr: {}",
            texto(&saida)
        );
    }
    // Nada foi gerado pelos comandos recusados.
    assert!(!pasta.join("jogo.chd").exists());
    assert!(!pasta.join("saida.iso").exists());
}

#[test]
fn opcao_sem_compressao_em_qualquer_posicao() {
    let pasta = pasta_teste("opcao");
    criar_discos(&pasta);
    // Antes da saída: a saída pedida tem de ser respeitada (antes era
    // ignorada em silêncio e o CHD nascia com o nome padrão).
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("chd"),
            OsStr::new("jogo.cue"),
            OsStr::new("--sem-compressao"),
            OsStr::new("pedido.chd"),
        ],
    );
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    assert!(pasta.join("pedido.chd").exists());
    assert!(!pasta.join("jogo.chd").exists());
    let verificar = rodar(&pasta, &[OsStr::new("verificar"), OsStr::new("pedido.chd")]);
    assert_eq!(codigo(&verificar), 0, "{}", texto(&verificar));
}

#[test]
fn saida_nunca_sobrescreve_entrada() {
    let pasta = pasta_teste("entrada");
    criar_discos(&pasta);
    let cue_original = std::fs::read(pasta.join("jogo.cue")).unwrap();
    let bin_original = std::fs::read(pasta.join("jogo.bin")).unwrap();
    for destino in ["jogo.cue", "./jogo.cue", "jogo.bin"] {
        let saida = rodar(
            &pasta,
            &[
                OsStr::new("chd"),
                OsStr::new("jogo.cue"),
                OsStr::new(destino),
            ],
        );
        assert_eq!(codigo(&saida), 1, "{destino}: {}", texto(&saida));
        assert!(
            texto(&saida).contains("recusando sobrescrever a entrada"),
            "{destino}"
        );
    }
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("iso"),
            OsStr::new("jogo.cue"),
            OsStr::new("jogo.bin"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert_eq!(std::fs::read(pasta.join("jogo.cue")).unwrap(), cue_original);
    assert_eq!(std::fs::read(pasta.join("jogo.bin")).unwrap(), bin_original);
    assert!(temporarios(&pasta).is_empty(), "{:?}", temporarios(&pasta));
}

#[test]
fn erro_preserva_destino_e_nao_deixa_parcial() {
    let pasta = pasta_teste("parcial");
    criar_discos(&pasta);
    // ISO de disco só de áudio falha: destino anterior intacto.
    std::fs::write(pasta.join("existente.iso"), b"sentinela").unwrap();
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("iso"),
            OsStr::new("audio.cue"),
            OsStr::new("existente.iso"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert_eq!(
        std::fs::read(pasta.join("existente.iso")).unwrap(),
        b"sentinela"
    );
    // Pasta de saída inexistente: erro claro, nada criado.
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("chd"),
            OsStr::new("jogo.cue"),
            OsStr::new("nao-existe/jogo.chd"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert!(
        texto(&saida).contains("pasta de saída"),
        "{}",
        texto(&saida)
    );
    assert!(!pasta.join("nao-existe").exists());
    // Saída vazia e saída-pasta são recusadas sem tocar em nada.
    let saida = rodar(
        &pasta,
        &[OsStr::new("chd"), OsStr::new("jogo.cue"), OsStr::new("")],
    );
    assert_eq!(codigo(&saida), 2, "{}", texto(&saida));
    std::fs::create_dir(pasta.join("pasta.chd")).unwrap();
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("chd"),
            OsStr::new("jogo.cue"),
            OsStr::new("pasta.chd"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert!(pasta.join("pasta.chd").is_dir());
    assert!(temporarios(&pasta).is_empty(), "{:?}", temporarios(&pasta));
}

#[test]
fn ambos_confere_antes_de_gravar() {
    let pasta = pasta_teste("ambos");
    criar_discos(&pasta);
    // Disco só de áudio: nem o CHD pode nascer.
    let saida = rodar(&pasta, &[OsStr::new("ambos"), OsStr::new("audio.cue")]);
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert!(!pasta.join("audio.chd").exists());
    assert!(!pasta.join("audio.iso").exists());
    // Pasta inexistente: erro claro antes de converter.
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("ambos"),
            OsStr::new("jogo.cue"),
            OsStr::new("sumiu"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert!(!pasta.join("jogo.chd").exists());
    // Caminho feliz continua gerando os dois.
    let saida = rodar(&pasta, &[OsStr::new("ambos"), OsStr::new("jogo.cue")]);
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    assert!(pasta.join("jogo.chd").exists());
    assert!(pasta.join("jogo.iso").exists());
    assert!(temporarios(&pasta).is_empty(), "{:?}", temporarios(&pasta));
}

#[test]
fn extrair_protege_bin_e_o_proprio_chd() {
    let pasta = pasta_teste("extrair");
    criar_discos(&pasta);
    let saida = rodar(&pasta, &[OsStr::new("chd"), OsStr::new("jogo.cue")]);
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    let chd_original = std::fs::read(pasta.join("jogo.chd")).unwrap();
    // Saída .bin faria o .cue sobrescrever o .bin extraído.
    std::fs::write(pasta.join("volta.bin"), b"sentinela").unwrap();
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("extrair"),
            OsStr::new("jogo.chd"),
            OsStr::new("volta.bin"),
        ],
    );
    assert_eq!(codigo(&saida), 2, "{}", texto(&saida));
    assert_eq!(
        std::fs::read(pasta.join("volta.bin")).unwrap(),
        b"sentinela"
    );
    // Extrair por cima do próprio CHD é recusado.
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("extrair"),
            OsStr::new("jogo.chd"),
            OsStr::new("jogo.chd"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert_eq!(std::fs::read(pasta.join("jogo.chd")).unwrap(), chd_original);
    // Extração normal gera o par .cue + .bin.
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("extrair"),
            OsStr::new("jogo.chd"),
            OsStr::new("volta.cue"),
        ],
    );
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    assert!(pasta.join("volta.cue").exists());
    assert_eq!(
        std::fs::read(pasta.join("volta.bin")).unwrap(),
        std::fs::read(pasta.join("jogo.bin")).unwrap()
    );
    assert!(temporarios(&pasta).is_empty(), "{:?}", temporarios(&pasta));
}

#[test]
fn nome_comecando_com_traco_com_dois_tracos() {
    let pasta = pasta_teste("traco");
    criar_discos(&pasta);
    std::fs::copy(pasta.join("jogo.cue"), pasta.join("-jogo.cue")).unwrap();
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("info"),
            OsStr::new("--"),
            OsStr::new("-jogo.cue"),
        ],
    );
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    // Sem o "--", é opção desconhecida (erro de uso, não arquivo).
    let saida = rodar(&pasta, &[OsStr::new("info"), OsStr::new("-jogo.cue")]);
    assert_eq!(codigo(&saida), 2, "{}", texto(&saida));
}

#[cfg(unix)]
#[test]
fn argumento_nao_utf8_nao_entra_em_panico() {
    use std::os::unix::ffi::OsStrExt;
    let pasta = pasta_teste("nao-utf8");
    let saida = rodar(
        &pasta,
        &[OsStr::new("info"), OsStr::from_bytes(b"\xff\xfe.cue")],
    );
    // Arquivo inexistente é erro de execução (1), nunca pânico (101).
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
}

#[test]
fn opcao_de_outro_comando_e_contraditoria() {
    // Frente 1: opção de outro comando era aceita e ignorada em
    // silêncio; valores contraditórios eram resolvidos por
    // precedência interna. Ambos são erro de uso (2).
    let pasta = pasta_teste("flags");
    criar_discos(&pasta);
    for argumentos in [
        vec!["chd", "jogo.cue", "x.chd", "--iso-setor=2324"],
        vec!["iso", "jogo.cue", "x.iso", "--subcanal=gerar"],
        vec!["ambos", "jogo.cue", "--sem-compressao"],
        vec![
            "chd",
            "jogo.cue",
            "x.chd",
            "--subcanal=gerar",
            "--subcanal=descartar",
        ],
        vec![
            "iso",
            "jogo.cue",
            "x.iso",
            "--iso-setor=2324",
            "--iso-setor=2336",
        ],
    ] {
        let args: Vec<&OsStr> = argumentos.iter().map(OsStr::new).collect();
        let saida = rodar(&pasta, &args);
        assert_eq!(codigo(&saida), 2, "{argumentos:?}: {}", texto(&saida));
    }
    assert!(!pasta.join("x.chd").exists());
    assert!(!pasta.join("x.iso").exists());
    // Repetir o mesmo valor continua aceito.
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("chd"),
            OsStr::new("jogo.cue"),
            OsStr::new("ok.chd"),
            OsStr::new("--sem-compressao"),
            OsStr::new("--sem-compressao"),
        ],
    );
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
}

#[test]
fn escape_ansi_nao_vaza_para_o_terminal() {
    let pasta = pasta_teste("ansi-cli");
    criar_discos(&pasta);
    std::fs::write(
        pasta.join("esc.cue"),
        b"\x1b[31mEVIL resto\nFILE \"jogo.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let saida = rodar(&pasta, &[OsStr::new("info"), OsStr::new("esc.cue")]);
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    assert!(
        !saida.stdout.contains(&0x1b) && !saida.stderr.contains(&0x1b),
        "ESC vazou: {}",
        texto(&saida)
    );
    // Comando desconhecido com ESC também não injeta.
    let saida = rodar(&pasta, &[OsStr::new("\u{1b}[31mEVIL")]);
    assert_eq!(codigo(&saida), 2, "{}", texto(&saida));
    assert!(
        !saida.stdout.contains(&0x1b) && !saida.stderr.contains(&0x1b),
        "ESC vazou: {}",
        texto(&saida)
    );
}

#[test]
fn nome_de_saida_longo() {
    // Destino com nome perto do limite do sistema de arquivos:
    // o temporário estourava o limite e a conversão falhava.
    let pasta = pasta_teste("nome-longo-cli");
    criar_discos(&pasta);
    let nome = format!("{}.chd", "a".repeat(250));
    let saida = rodar(
        &pasta,
        &[OsStr::new("chd"), OsStr::new("jogo.cue"), OsStr::new(&nome)],
    );
    assert_eq!(codigo(&saida), 0, "{}", texto(&saida));
    assert!(pasta.join(&nome).exists());
    assert!(temporarios(&pasta).is_empty(), "{:?}", temporarios(&pasta));
}

#[cfg(unix)]
#[test]
fn saida_hardlink_da_entrada_recusada_cli() {
    let pasta = pasta_teste("hardlink-cli");
    criar_discos(&pasta);
    std::fs::hard_link(pasta.join("jogo.bin"), pasta.join("saida.chd")).unwrap();
    let antes = std::fs::read(pasta.join("jogo.bin")).unwrap();
    let saida = rodar(
        &pasta,
        &[
            OsStr::new("chd"),
            OsStr::new("jogo.cue"),
            OsStr::new("saida.chd"),
        ],
    );
    assert_eq!(codigo(&saida), 1, "{}", texto(&saida));
    assert_eq!(std::fs::read(pasta.join("jogo.bin")).unwrap(), antes);
    assert_eq!(std::fs::read(pasta.join("saida.chd")).unwrap(), antes);
}
