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

//! Executável único do CUE2CHD: GUI + CLI no mesmo binário.
//! Sem argumentos (ou `cue2chd gui`) abre a GUI nativa no Windows, Linux
//! e macOS; com comandos, é a CLI completa. Nos demais sistemas é a
//! versão CLI e avisa isso ao iniciar (ver `plataforma`).

use conversor_cue_bin::chd::{self, Compressao};
use conversor_cue_bin::gui;
use conversor_cue_bin::disco::{self, Disco};
use conversor_cue_bin::iso;
use conversor_cue_bin::plataforma;
use conversor_cue_bin::{DESENVOLVEDOR, EMAIL, LICENCA, NOME, VERSAO};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn uso() {
    println!("{NOME} {VERSAO} — conversor CUE/BIN para CHD e ISO");
    println!("Desenvolvedor: {DESENVOLVEDOR} <{EMAIL}> · Licença: {LICENCA}");
    println!("{}", plataforma::linha_versao_sistema());
    println!();
    println!("{}", plataforma::TABELA_PLATAFORMAS);
    println!();
    println!("Uso (executável único: sem argumentos abre a GUI onde há GUI):");
    println!("  cue2chd gui");
    println!("  cue2chd info <jogo.cue>");
    println!("  cue2chd chd <jogo.cue> [saida.chd] [--sem-compressao]");
    println!("  cue2chd iso <jogo.cue> [saida.iso]");
    println!("  cue2chd ambos <jogo.cue> [pasta-de-saida]");
    println!("  cue2chd verificar <jogo.chd>");
    println!("  cue2chd info-chd <jogo.chd>");
    println!("  cue2chd extrair <jogo.chd> [saida.cue]");
    println!();
    println!("Sobre o ISO: guarda só a trilha de dados (2048/setor) e funciona em");
    println!("qualquer emulador. É completo quando o jogo é só dados ou tem a música");
    println!("dentro dos dados, mas perde trilhas de áudio separadas (comum em PS1,");
    println!("Sega CD, Saturn e PC Engine CD). Nesses casos, o CHD guarda o disco inteiro.");
}

fn mostrar_disco(disco: &Disco) {
    for aviso in &disco.avisos {
        println!("aviso: {aviso}");
    }
    for trilha in &disco.trilhas {
        println!(
            "trilha {:02}: {} setor={} quadros={} pregap={}{} postgap={} arquivo={}",
            trilha.numero,
            trilha.tipo.nome_chd(),
            trilha.tamanho_setor,
            trilha.quadros,
            trilha.pregap,
            if trilha.pregap_fisico { " (físico)" } else { "" },
            trilha.postgap,
            trilha.arquivo.display()
        );
    }
    println!("total: {} quadros (com alinhamento CHD)", disco.total_quadros());
}

fn progresso(rotulo: &str) -> impl FnMut(u64, u64) + '_ {
    let mut ultimo = u64::MAX;
    move |feito, total| {
        let porcento = if total == 0 { 100 } else { feito * 100 / total };
        if porcento != ultimo {
            ultimo = porcento;
            print!("\r{rotulo}: {porcento}% ({feito}/{total})");
            use std::io::Write;
            let _ = std::io::stdout().flush();
            if feito == total {
                println!();
            }
        }
    }
}

fn converter_chd(cue: &Path, saida: &Path, compressao: Compressao) -> Result<(), String> {
    let disco = disco::ler_cue(cue)?;
    mostrar_disco(&disco);
    let mut mostrar = progresso("CHD");
    let relatorio = chd::escrever_chd(&disco, saida, compressao, &mut mostrar)?;
    println!(
        "CHD pronto: {} ({} bytes, {} hunks)",
        saida.display(),
        relatorio.bytes_saida,
        relatorio.hunks
    );
    println!("SHA-1 dos dados: {}", relatorio.sha1_bruto);
    println!("SHA-1 combinado: {}", relatorio.sha1_combinado);
    println!("MD5 dos dados:   {}", relatorio.md5_bruto);
    // Verificação imediata do que foi gravado.
    let mut mostrar = progresso("verificando");
    let verificacao = chd::verificar(saida, &mut mostrar)?;
    println!("verificação: {}", verificacao.observacao);
    if !verificacao.hashes_conferem {
        return Err("o CHD gravado não passou na verificação".into());
    }
    Ok(())
}

fn converter_iso(cue: &Path, saida: &Path) -> Result<(), String> {
    let disco = disco::ler_cue(cue)?;
    mostrar_disco(&disco);
    if disco.tem_audio() {
        println!("ATENÇÃO: este .cue tem trilha(s) de áudio e o ISO NÃO as carrega:");
        println!("o ISO guarda só a trilha de dados. Para o disco completo, converta para CHD.");
    }
    let mut mostrar = progresso("ISO");
    let relatorio = iso::escrever_iso(&disco, saida, &mut mostrar)?;
    for aviso in &relatorio.avisos {
        println!("aviso: {aviso}");
    }
    println!(
        "ISO pronto: {} ({} bytes, {} setores de 2048, trilha {})",
        saida.display(),
        relatorio.bytes_saida,
        relatorio.setores,
        relatorio.trilha
    );
    println!("SHA-1: {}", relatorio.sha1);
    println!("MD5:   {}", relatorio.md5);
    for linha in &relatorio.estrutura {
        println!("estrutura: {linha}");
    }
    Ok(())
}

fn executar() -> Result<(), String> {
    if !plataforma::TEM_GUI {
        // Versão-sistema sem GUI: dizer isso explicitamente ao iniciar.
        eprintln!(
            "{NOME} {VERSAO} — {}",
            plataforma::linha_versao_sistema()
        );
    }
    let argumentos: Vec<String> = std::env::args().skip(1).collect();
    if argumentos.is_empty() {
        if plataforma::TEM_GUI {
            gui::executar();
        } else {
            uso();
        }
        return Ok(());
    }
    if argumentos[0] == "gui" {
        gui::executar();
        return Ok(());
    }
    let comando = argumentos[0].as_str();
    let resto = &argumentos[1..];
    let posicional = |i: usize| resto.get(i).map(PathBuf::from);
    match comando {
        "info" => {
            let cue = posicional(0).ok_or("informe o arquivo .cue")?;
            let disco = disco::ler_cue(&cue)?;
            mostrar_disco(&disco);
            if disco.tem_audio() {
                println!("aviso: disco com áudio — ISO não carrega as trilhas de áudio; CHD guarda o disco completo");
            }
        }
        "chd" => {
            let cue = posicional(0).ok_or("informe o arquivo .cue")?;
            let sem_compressao = resto.iter().any(|a| a == "--sem-compressao");
            let saida = resto
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .map(PathBuf::from)
                .unwrap_or_else(|| cue.with_extension("chd"));
            converter_chd(
                &cue,
                &saida,
                if sem_compressao {
                    Compressao::Nenhuma
                } else {
                    Compressao::Cdzl
                },
            )?;
        }
        "iso" => {
            let cue = posicional(0).ok_or("informe o arquivo .cue")?;
            let saida = posicional(1).unwrap_or_else(|| cue.with_extension("iso"));
            converter_iso(&cue, &saida)?;
        }
        "ambos" => {
            let cue = posicional(0).ok_or("informe o arquivo .cue")?;
            let base = cue.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let pasta = posicional(1).unwrap_or_else(|| {
                cue.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
            });
            converter_chd(&cue, &pasta.join(format!("{base}.chd")), Compressao::Cdzl)?;
            converter_iso(&cue, &pasta.join(format!("{base}.iso")))?;
        }
        "verificar" => {
            let chd_caminho = posicional(0).ok_or("informe o arquivo .chd")?;
            let mut mostrar = progresso("verificando");
            let relatorio = chd::verificar(&chd_caminho, &mut mostrar)?;
            println!("hunks verificados: {}", relatorio.hunks);
            println!("SHA-1 dos dados: {}", relatorio.sha1_bruto);
            println!("MD5 dos dados:   {}", relatorio.md5_bruto);
            println!("{}", relatorio.observacao);
            if !relatorio.hashes_conferem {
                return Err("verificação falhou".into());
            }
        }
        "info-chd" => {
            let chd_caminho = posicional(0).ok_or("informe o arquivo .chd")?;
            let info = chd::informacoes(&chd_caminho)?;
            println!("versão CHD: {}", info.versao);
            println!(
                "codecs: {}",
                if info.codecs.is_empty() {
                    "nenhum (sem compressão)".to_string()
                } else {
                    info.codecs.join(", ")
                }
            );
            println!("bytes lógicos: {}", info.bytes_logicos);
            println!("hunk: {} bytes · unidade: {} bytes", info.bytes_hunk, info.bytes_unidade);
            println!("SHA-1 dos dados: {}", info.sha1_bruto);
            println!("SHA-1 combinado: {}", info.sha1_combinado);
            for metadado in &info.metadados {
                println!("metadado: {metadado}");
            }
        }
        "extrair" => {
            let chd_caminho = posicional(0).ok_or("informe o arquivo .chd")?;
            let saida = posicional(1).unwrap_or_else(|| chd_caminho.with_extension("cue"));
            for aviso in chd::extrair_cue_bin(&chd_caminho, &saida)? {
                println!("{aviso}");
            }
        }
        "ajuda" | "--ajuda" | "-h" | "--help" => uso(),
        "versao" | "--versao" | "-V" => println!("{NOME} {VERSAO}"),
        outro => {
            uso();
            return Err(format!("comando desconhecido: {outro}"));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match executar() {
        Ok(()) => ExitCode::SUCCESS,
        Err(erro) => {
            eprintln!("erro: {erro}");
            ExitCode::FAILURE
        }
    }
}
