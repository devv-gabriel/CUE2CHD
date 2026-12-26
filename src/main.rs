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

//! Executável único do CUE2CHD: GUI + CLI no mesmo binário.
//! Sem argumentos (ou `cue2chd gui`) abre a GUI nativa no Windows, Linux
//! e macOS; com comandos, é a CLI completa. Nos demais sistemas é a
//! versão CLI e avisa isso ao iniciar (ver `plataforma`).
//!
//! Códigos de saída da CLI: 0 = sucesso, 1 = erro de execução (arquivo,
//! conversão, verificação), 2 = erro de uso (comando/opção/argumento
//! malformado). Saída de conversão nunca sobrescreve arquivo de entrada
//! e é gravada primeiro num temporário ao lado do destino: em erro, o
//! destino anterior fica intacto e não sobra arquivo parcial.

use conversor_cue_bin::chd::{self, Compressao};
use conversor_cue_bin::disco::{self, mesmo_arquivo, Disco, ModoSubcanal};
use conversor_cue_bin::gui;
use conversor_cue_bin::iso::{self, TamanhoSetorIso};
use conversor_cue_bin::plataforma;
use conversor_cue_bin::{DESENVOLVEDOR, EMAIL, LICENCA, NOME, VERSAO};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

/// Erro da CLI com código de saída próprio (1 execução, 2 uso).
struct ErroCli {
    mensagem: String,
    codigo: u8,
}

impl ErroCli {
    fn execucao(mensagem: impl Into<String>) -> Self {
        ErroCli {
            mensagem: mensagem.into(),
            codigo: 1,
        }
    }
    fn uso(mensagem: impl Into<String>) -> Self {
        ErroCli {
            mensagem: mensagem.into(),
            codigo: 2,
        }
    }
}

impl From<String> for ErroCli {
    fn from(mensagem: String) -> Self {
        ErroCli::execucao(mensagem)
    }
}

type ResultadoCli<T> = Result<T, ErroCli>;

/// Texto pronto para o terminal: caracteres de controle (menos a
/// quebra de linha das mensagens de uso) viram `?`. Nome de arquivo,
/// comando e opção vêm de fora e um ESC neles injetava sequência
/// ANSI no terminal; a biblioteca já sanitiza o que vem de CUE/CHD,
/// aqui é a última linha de defesa para caminhos e argumentos.
fn texto_terminal_seguro(texto: &str) -> String {
    texto
        .chars()
        .map(|c| if c.is_control() && c != '\n' { '?' } else { c })
        .collect()
}

/// Escreve uma linha no stdout sem entrar em pânico se o cano fechar
/// (`cue2chd ajuda | head`): `println!` abortaria com código 101.
macro_rules! dizer {
    () => {{
        let _ = writeln!(std::io::stdout().lock());
    }};
    ($($parte:tt)*) => {{
        let _ = writeln!(
            std::io::stdout().lock(),
            "{}",
            texto_terminal_seguro(&format!($($parte)*))
        );
    }};
}

fn texto_uso() -> String {
    format!(
        "{NOME} {VERSAO} — conversor CUE/BIN para CHD e ISO\n\
         Desenvolvedor: {DESENVOLVEDOR} <{EMAIL}> · Licença: {LICENCA}\n\
         {}\n\
         \n\
         {}\n\
         \n\
         Uso (executável único: sem argumentos abre a GUI onde há GUI):\n\
         \x20 cue2chd gui [jogo.cue]\n\
         \x20 cue2chd info <jogo.cue>\n\
         \x20 cue2chd chd <jogo.cue> [saida.chd] [--sem-compressao] [opções experimentais]\n\
         \x20 cue2chd iso <jogo.cue> [saida.iso] [opções experimentais]\n\
         \x20 cue2chd ambos <jogo.cue> [pasta-de-saida] [opções experimentais]\n\
         \x20 cue2chd verificar <jogo.chd> [--experimental-leitura-chd]\n\
         \x20 cue2chd info-chd <jogo.chd>\n\
         \x20 cue2chd extrair <jogo.chd> [saida.cue] [--experimental-leitura-chd]\n\
         \x20 cue2chd ajuda | versao\n\
         \n\
         Opções EXPERIMENTAIS (desligadas por padrão; o estável não muda):\n\
         \x20 --experimental-audio      aceita FILE WAVE/MP3 no CUE (decodifica p/ CD)\n\
         \x20 --subcanal=preservar|gerar|descartar  (padrão preservar; gerar cria Q/P\n\
         \x20                           sintético, não é o original; descartar zera)\n\
         \x20 --iso-setor=2048|2324|2336  (padrão 2048; 2324 = MODE2 forma 2 completo,\n\
         \x20                           2336 = MODE2 sem sync/cabeçalho; muitos\n\
         \x20                           emuladores não leem 2324/2336 como ISO)\n\
         \x20 --experimental-leitura-chd  verificar/extrair cdlz/cdfl/lzma e sync/ECC\n\
         A opção --sem-compressao pode vir antes ou depois da saída. Nome de\n\
         arquivo começando com \"-\" pede \"--\" antes dele (ex.: info -- -jogo.cue).\n\
         A saída sobrescreve arquivo existente, mas nunca a entrada (.cue/.bin/.chd\n\
         de origem); em erro, o destino anterior fica intacto, sem arquivo parcial.\n\
         Códigos de saída: 0 sucesso, 1 erro de execução, 2 erro de uso.\n\
         \n\
         Sobre o ISO: guarda só a trilha de dados (2048/setor) e funciona em\n\
         qualquer emulador. É completo quando o jogo é só dados ou tem a música\n\
         dentro dos dados, mas perde trilhas de áudio separadas (comum em PS1,\n\
         Sega CD, Saturn e PC Engine CD). Nesses casos, o CHD guarda o disco inteiro.\n",
        plataforma::linha_versao_sistema(),
        plataforma::TABELA_PLATAFORMAS
    )
}

fn mostrar_disco(disco: &Disco) {
    for aviso in &disco.avisos {
        dizer!("aviso: {aviso}");
    }
    for trilha in &disco.trilhas {
        dizer!(
            "trilha {:02}: {} setor={} quadros={} pregap={}{} postgap={} arquivo={}",
            trilha.numero,
            trilha.tipo.nome_chd(),
            trilha.tamanho_setor,
            trilha.quadros,
            trilha.pregap,
            if trilha.pregap_fisico {
                " (físico)"
            } else {
                ""
            },
            trilha.postgap,
            trilha.arquivo.display()
        );
    }
    dizer!(
        "total: {} quadros (com alinhamento CHD)",
        disco.total_quadros()
    );
}

fn progresso(rotulo: &str) -> impl FnMut(u64, u64) + '_ {
    progresso_fase(rotulo, 0, 100)
}

/// Progresso dentro de uma faixa do total: a barra não volta para trás
/// quando a conversão passa da escrita para a verificação.
fn progresso_fase(rotulo: &str, inicio: u64, fim: u64) -> impl FnMut(u64, u64) + '_ {
    let mut ultimo = u64::MAX;
    let mut terminou = false;
    move |feito, total| {
        // u128 evita overflow de feito*100; o teto evita passar de 100%.
        let fracao = if total == 0 {
            100
        } else {
            ((feito as u128 * 100) / total as u128).min(100) as u64
        };
        let porcento = inicio + (fim - inicio) * fracao / 100;
        if porcento != ultimo {
            ultimo = porcento;
            let mut saida = std::io::stdout().lock();
            let _ = write!(saida, "\r{rotulo}: {porcento}% ({feito}/{total})");
            let _ = saida.flush();
        }
        if feito >= total && !terminou {
            terminou = true;
            dizer!();
        }
    }
}

/// Confere o destino antes de gravar: nome válido, pasta existente e
/// nenhuma colisão com os arquivos de entrada.
fn validar_saida(saida: &Path, entradas: &[&Path]) -> ResultadoCli<()> {
    if saida.as_os_str().is_empty() || saida.file_name().is_none() {
        return Err(ErroCli::uso(format!(
            "nome de arquivo de saída inválido: '{}'",
            saida.display()
        )));
    }
    if saida.is_dir() {
        return Err(ErroCli::execucao(format!(
            "a saída '{}' é uma pasta existente, não um arquivo",
            saida.display()
        )));
    }
    if let Some(pasta) = saida.parent() {
        if !pasta.as_os_str().is_empty() && !pasta.is_dir() {
            return Err(ErroCli::execucao(format!(
                "a pasta de saída '{}' não existe (crie a pasta antes de converter)",
                pasta.display()
            )));
        }
    }
    for entrada in entradas {
        if mesmo_arquivo(saida, entrada) {
            return Err(ErroCli::execucao(format!(
                "a saída '{}' é o mesmo arquivo da entrada '{}': \
                 recusando sobrescrever a entrada",
                saida.display(),
                entrada.display()
            )));
        }
    }
    Ok(())
}

static CONTADOR_TEMPORARIO: AtomicU64 = AtomicU64::new(0);

/// Nome temporário único ao lado do destino (mesma pasta = mesmo
/// sistema de arquivos, para a renomeação final ser atômica).
fn caminho_temporario(saida: &Path) -> PathBuf {
    let pasta = saida
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    // Truncado como no parcial da biblioteca: destino com nome perto
    // do limite do sistema de arquivos estourava o nome temporário.
    let nome: String = saida
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(80)
        .collect();
    loop {
        let numero = CONTADOR_TEMPORARIO.fetch_add(1, Ordering::Relaxed);
        let candidato = pasta.join(format!(
            ".{nome}.cue2chd-tmp-{}-{numero}",
            std::process::id()
        ));
        // symlink_metadata (e não exists): link quebrado plantado no
        // nome previsível também conta como ocupado.
        if std::fs::symlink_metadata(&candidato).is_err() {
            return candidato;
        }
    }
}

/// Grava via arquivo temporário ao lado do destino e só renomeia por
/// cima no sucesso completo (inclusive verificação). Em erro, apaga o
/// temporário: o destino anterior fica intacto e não sobra parcial.
fn gravar_atomico<T>(
    saida: &Path,
    entradas: &[&Path],
    operacao: impl FnOnce(&Path) -> Result<T, String>,
) -> ResultadoCli<T> {
    validar_saida(saida, entradas)?;
    let temporario = caminho_temporario(saida);
    match operacao(&temporario) {
        Ok(valor) => {
            // Preserva as permissões do arquivo substituído, se havia
            // um (link simbólico é substituído como link: as
            // permissões do alvo não se aplicam).
            if let Ok(meta) = std::fs::symlink_metadata(saida) {
                if !meta.file_type().is_symlink() {
                    let _ = std::fs::set_permissions(&temporario, meta.permissions());
                }
            }
            std::fs::rename(&temporario, saida).map_err(|e| {
                let _ = std::fs::remove_file(&temporario);
                ErroCli::execucao(format!(
                    "não consegui mover o arquivo pronto para '{}': {e} \
                     (o destino anterior foi preservado)",
                    saida.display()
                ))
            })?;
            Ok(valor)
        }
        Err(erro) => {
            let _ = std::fs::remove_file(&temporario);
            Err(ErroCli::execucao(erro))
        }
    }
}

/// Entradas que a saída jamais pode sobrescrever: o .cue e cada .bin.
fn entradas_do_disco<'a>(cue: &'a Path, disco: &'a Disco) -> Vec<&'a Path> {
    let mut entradas: Vec<&Path> = vec![cue];
    for trilha in &disco.trilhas {
        if !entradas.contains(&trilha.arquivo.as_path()) {
            entradas.push(&trilha.arquivo);
        }
    }
    entradas
}

const OPCOES_EXPERIMENTAIS: &[&str] = &[
    "--experimental-audio",
    "--subcanal=preservar",
    "--subcanal=gerar",
    "--subcanal=descartar",
    "--iso-setor=2048",
    "--iso-setor=2324",
    "--iso-setor=2336",
];

/// Opções de cada comando: opção de outro comando era aceita e
/// ignorada em silêncio (`chd --iso-setor=2324` convertia como se
/// nada, ainda anunciando "opções experimentais ligadas").
const OPCOES_CHD: &[&str] = &[
    "--sem-compressao",
    "--experimental-audio",
    "--subcanal=preservar",
    "--subcanal=gerar",
    "--subcanal=descartar",
];
const OPCOES_ISO: &[&str] = &[
    "--experimental-audio",
    "--iso-setor=2048",
    "--iso-setor=2324",
    "--iso-setor=2336",
];
const OPCOES_AMBOS: &[&str] = OPCOES_EXPERIMENTAIS;

/// Valores contraditórios da mesma opção (`--subcanal=gerar
/// --subcanal=descartar`) eram resolvidos por precedência silenciosa
/// interna; agora são erro de uso. Repetir o mesmo valor é aceito.
fn validar_contraditorias(opcoes: &[String], sintaxe: &str) -> ResultadoCli<()> {
    for prefixo in ["--subcanal=", "--iso-setor="] {
        let mut valores: Vec<&str> = opcoes
            .iter()
            .map(|o| o.as_str())
            .filter(|o| o.starts_with(prefixo))
            .collect();
        valores.sort_unstable();
        valores.dedup();
        if valores.len() > 1 {
            return Err(ErroCli::uso(format!(
                "opções contraditórias: {}\nuso: {sintaxe}",
                valores.join(" e ")
            )));
        }
    }
    Ok(())
}

fn opcoes_das_flags(flags: &[String]) -> (bool, ModoSubcanal, TamanhoSetorIso) {
    let audio = flags.iter().any(|f| f == "--experimental-audio");
    let subcanal = if flags.iter().any(|f| f == "--subcanal=gerar") {
        ModoSubcanal::Gerar
    } else if flags.iter().any(|f| f == "--subcanal=descartar") {
        ModoSubcanal::Descartar
    } else {
        ModoSubcanal::Preservar
    };
    let setor = if flags.iter().any(|f| f == "--iso-setor=2324") {
        TamanhoSetorIso::Experimental2324
    } else if flags.iter().any(|f| f == "--iso-setor=2336") {
        TamanhoSetorIso::Experimental2336
    } else {
        TamanhoSetorIso::Padrao2048
    };
    (audio, subcanal, setor)
}

fn avisar_experimentais(flags: &[String]) {
    if flags.iter().any(|f| {
        OPCOES_EXPERIMENTAIS.contains(&f.as_str())
            && f != "--subcanal=preservar"
            && f != "--iso-setor=2048"
    }) {
        dizer!("opções experimentais ligadas por escolha sua; o caminho estável continua sendo o padrão");
    }
}

fn converter_chd(
    cue: &Path,
    saida: &Path,
    compressao: Compressao,
    audio_experimental: bool,
    subcanal: ModoSubcanal,
) -> ResultadoCli<()> {
    let disco = disco::ler_cue_com_opcoes(cue, audio_experimental)?;
    mostrar_disco(&disco);
    let entradas = entradas_do_disco(cue, &disco);
    let (relatorio, verificacao) = gravar_atomico(saida, &entradas, |temporario| {
        let mut mostrar = progresso_fase("CHD", 0, 70);
        let relatorio =
            chd::escrever_chd_com_opcoes(&disco, temporario, compressao, subcanal, &mut mostrar)?;
        // Verificação imediata do que foi gravado, ainda no temporário:
        // CHD que não confere não chega a virar o destino.
        let mut mostrar = progresso_fase("verificando", 70, 100);
        let verificacao = chd::verificar(temporario, &mut mostrar)?;
        if !verificacao.hashes_conferem {
            return Err("o CHD gravado não passou na verificação".into());
        }
        Ok((relatorio, verificacao))
    })?;
    dizer!(
        "CHD pronto: {} ({} bytes, {} hunks)",
        saida.display(),
        relatorio.bytes_saida,
        relatorio.hunks
    );
    dizer!("SHA-1 dos dados: {}", relatorio.sha1_bruto);
    dizer!("SHA-1 combinado: {}", relatorio.sha1_combinado);
    dizer!("MD5 dos dados:   {}", relatorio.md5_bruto);
    dizer!("verificação: {}", verificacao.observacao);
    Ok(())
}

fn converter_iso(
    cue: &Path,
    saida: &Path,
    audio_experimental: bool,
    setor_iso: TamanhoSetorIso,
) -> ResultadoCli<()> {
    let disco = disco::ler_cue_com_opcoes(cue, audio_experimental)?;
    mostrar_disco(&disco);
    if disco.tem_audio() {
        dizer!("{}", plataforma::AVISO_AUDIO_ISO);
    }
    let entradas = entradas_do_disco(cue, &disco);
    let relatorio = gravar_atomico(saida, &entradas, |temporario| {
        let mut mostrar = progresso("ISO");
        iso::escrever_iso_com_opcoes(&disco, temporario, setor_iso, &mut mostrar)
    })?;
    for aviso in &relatorio.avisos {
        dizer!("aviso: {aviso}");
    }
    dizer!(
        "ISO pronto: {} ({} bytes, {} setores de {}, trilha {})",
        saida.display(),
        relatorio.bytes_saida,
        relatorio.setores,
        relatorio.tamanho_setor,
        relatorio.trilha
    );
    dizer!("SHA-1: {}", relatorio.sha1);
    dizer!("MD5:   {}", relatorio.md5);
    for linha in &relatorio.estrutura {
        dizer!("estrutura: {linha}");
    }
    Ok(())
}

/// Extrai .cue + .bin protegendo o que já existia: os destinos atuais
/// são afastados para cópia de segurança e só descartados no sucesso;
/// em erro, o parcial é apagado e o anterior volta ao lugar.
fn extrair_protegido(
    chd_caminho: &Path,
    saida_cue: &Path,
    experimental: bool,
) -> ResultadoCli<Vec<String>> {
    if saida_cue
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bin"))
    {
        return Err(ErroCli::uso(format!(
            "a saída do extrair é o arquivo .cue (o .bin nasce ao lado, com o mesmo nome): \
             '{}' faria o .cue sobrescrever o próprio .bin",
            saida_cue.display()
        )));
    }
    let saida_bin = saida_cue.with_extension("bin");
    validar_saida(saida_cue, &[chd_caminho, &saida_bin])?;
    validar_saida(&saida_bin, &[chd_caminho, saida_cue])?;

    let mut copias: Vec<(PathBuf, PathBuf)> = Vec::new(); // (original, cópia)
    for destino in [saida_cue, &saida_bin] {
        if destino.exists() {
            let copia = caminho_temporario(destino);
            if let Err(e) = std::fs::rename(destino, &copia) {
                for (original, copia) in &copias {
                    let _ = std::fs::rename(copia, original);
                }
                return Err(ErroCli::execucao(format!(
                    "não consegui afastar '{}' para extrair com segurança: {e}",
                    destino.display()
                )));
            }
            copias.push((destino.to_path_buf(), copia));
        }
    }
    match chd::extrair_cue_bin_com_opcoes(chd_caminho, saida_cue, experimental) {
        Ok(avisos) => {
            // Permissões do arquivo substituído, como no gravar_atomico.
            for (original, copia) in &copias {
                if let Ok(meta) = std::fs::symlink_metadata(copia) {
                    if !meta.file_type().is_symlink() {
                        let _ = std::fs::set_permissions(original, meta.permissions());
                    }
                }
                let _ = std::fs::remove_file(copia);
            }
            Ok(avisos)
        }
        Err(erro) => {
            let _ = std::fs::remove_file(saida_cue);
            let _ = std::fs::remove_file(&saida_bin);
            for (original, copia) in &copias {
                let _ = std::fs::rename(copia, original);
            }
            Err(ErroCli::execucao(erro))
        }
    }
}

/// Separa posicionais das opções conhecidas. Opção desconhecida ou
/// argumento a mais é erro de uso (nada é ignorado em silêncio).
fn separar_argumentos(
    resto: &[OsString],
    opcoes_permitidas: &[&str],
    sintaxe: &str,
) -> ResultadoCli<(Vec<PathBuf>, Vec<String>)> {
    let mut posicionais: Vec<PathBuf> = Vec::new();
    let mut opcoes: Vec<String> = Vec::new();
    let mut so_posicionais = false;
    for argumento in resto {
        let texto = argumento.to_string_lossy();
        if so_posicionais {
            posicionais.push(PathBuf::from(argumento));
        } else if texto == "--" {
            so_posicionais = true;
        } else if opcoes_permitidas.contains(&texto.as_ref()) {
            opcoes.push(texto.into_owned());
        } else if texto.starts_with('-') && texto.len() > 1 {
            return Err(ErroCli::uso(format!(
                "opção desconhecida: {texto}\nuso: {sintaxe}\n\
                 (nome de arquivo começando com \"-\" pede \"--\" antes dele)"
            )));
        } else {
            posicionais.push(PathBuf::from(argumento));
        }
    }
    Ok((posicionais, opcoes))
}

fn exigir_posicionais(
    posicionais: &[PathBuf],
    minimo: usize,
    maximo: usize,
    falta: &str,
    sintaxe: &str,
) -> ResultadoCli<()> {
    if posicionais.len() < minimo {
        return Err(ErroCli::uso(format!("{falta}\nuso: {sintaxe}")));
    }
    if posicionais.len() > maximo {
        let extras: Vec<String> = posicionais[maximo..]
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        return Err(ErroCli::uso(format!(
            "argumento(s) a mais: {}\nuso: {sintaxe}",
            extras.join(", ")
        )));
    }
    Ok(())
}

fn avisar_versao_cli() {
    let _ = writeln!(
        std::io::stderr().lock(),
        "{NOME} {VERSAO} — {}",
        plataforma::linha_versao_sistema()
    );
}

fn executar() -> ResultadoCli<()> {
    // args_os: nome de arquivo não-UTF8 não pode derrubar a CLI com
    // pânico (std::env::args aborta nesse caso); o comando é lido de
    // forma tolerante e os caminhos preservam os bytes originais.
    let argumentos: Vec<OsString> = std::env::args_os().skip(1).collect();
    if argumentos.is_empty() {
        if plataforma::TEM_GUI {
            gui::executar();
        } else {
            avisar_versao_cli();
            let _ = write!(std::io::stdout().lock(), "{}", texto_uso());
        }
        return Ok(());
    }
    let comando = argumentos[0].to_string_lossy().into_owned();
    let resto = &argumentos[1..];
    // Versão-sistema sem GUI: dizer isso explicitamente ao iniciar,
    // menos em ajuda/versao, que já mostram a tabela/plataforma.
    if !plataforma::TEM_GUI
        && !matches!(
            comando.as_str(),
            "ajuda"
                | "--ajuda"
                | "-h"
                | "--help"
                | "help"
                | "versao"
                | "--versao"
                | "--version"
                | "-V"
                | "version"
        )
    {
        avisar_versao_cli();
    }
    // `cue2chd jogo.cue` (associação de arquivo/arrastar para o
    // ícone): abre a GUI já com o campo preenchido, onde há GUI.
    if plataforma::TEM_GUI && resto.is_empty() && comando.to_lowercase().ends_with(".cue") {
        gui::executar_com_caminho(Some(PathBuf::from(&argumentos[0])));
        return Ok(());
    }
    match comando.as_str() {
        "gui" => {
            let sintaxe = "cue2chd gui [jogo.cue]";
            let (posicionais, _) = separar_argumentos(resto, &[], sintaxe)?;
            exigir_posicionais(&posicionais, 0, 1, "", sintaxe)?;
            // Abrir com o CUE2CHD passa o .cue como argumento; outro
            // posicional continua erro de uso.
            if let Some(caminho) = posicionais.first() {
                let eh_cue = caminho
                    .extension()
                    .map(|ext| ext.eq_ignore_ascii_case("cue"))
                    .unwrap_or(false);
                if !eh_cue {
                    return Err(ErroCli::uso(format!(
                        "a GUI abre com um arquivo .cue, não '{}'\nuso: {sintaxe}",
                        caminho.display()
                    )));
                }
            }
            gui::executar_com_caminho(posicionais.into_iter().next());
        }
        "info" => {
            let sintaxe = "cue2chd info <jogo.cue> [--experimental-audio]";
            let (posicionais, opcoes) =
                separar_argumentos(resto, &["--experimental-audio"], sintaxe)?;
            exigir_posicionais(&posicionais, 1, 1, "informe o arquivo .cue", sintaxe)?;
            let disco = disco::ler_cue_com_opcoes(
                &posicionais[0],
                opcoes.iter().any(|o| o == "--experimental-audio"),
            )?;
            mostrar_disco(&disco);
            if disco.tem_audio() {
                dizer!("aviso: disco com áudio — ISO não carrega as trilhas de áudio; CHD guarda o disco completo");
            }
        }
        "chd" => {
            let sintaxe = "cue2chd chd <jogo.cue> [saida.chd] [--sem-compressao] [--experimental-audio] [--subcanal=preservar|gerar|descartar]";
            let (posicionais, opcoes) = separar_argumentos(resto, OPCOES_CHD, sintaxe)?;
            exigir_posicionais(&posicionais, 1, 2, "informe o arquivo .cue", sintaxe)?;
            validar_contraditorias(&opcoes, sintaxe)?;
            avisar_experimentais(&opcoes);
            let (audio_exp, subcanal, _) = opcoes_das_flags(&opcoes);
            let cue = &posicionais[0];
            let saida = posicionais
                .get(1)
                .cloned()
                .unwrap_or_else(|| cue.with_extension("chd"));
            converter_chd(
                cue,
                &saida,
                if opcoes.iter().any(|o| o == "--sem-compressao") {
                    Compressao::Nenhuma
                } else {
                    Compressao::Cdzl
                },
                audio_exp,
                subcanal,
            )?;
        }
        "iso" => {
            let sintaxe = "cue2chd iso <jogo.cue> [saida.iso] [--experimental-audio] [--iso-setor=2048|2324|2336]";
            let (posicionais, opcoes) = separar_argumentos(resto, OPCOES_ISO, sintaxe)?;
            exigir_posicionais(&posicionais, 1, 2, "informe o arquivo .cue", sintaxe)?;
            validar_contraditorias(&opcoes, sintaxe)?;
            avisar_experimentais(&opcoes);
            let (audio_exp, _, setor_iso) = opcoes_das_flags(&opcoes);
            let cue = &posicionais[0];
            let saida = posicionais
                .get(1)
                .cloned()
                .unwrap_or_else(|| cue.with_extension("iso"));
            converter_iso(cue, &saida, audio_exp, setor_iso)?;
        }
        "ambos" => {
            let sintaxe = "cue2chd ambos <jogo.cue> [pasta-de-saida] [opções experimentais]";
            let (posicionais, opcoes) = separar_argumentos(resto, OPCOES_AMBOS, sintaxe)?;
            exigir_posicionais(&posicionais, 1, 2, "informe o arquivo .cue", sintaxe)?;
            validar_contraditorias(&opcoes, sintaxe)?;
            avisar_experimentais(&opcoes);
            let (audio_exp, subcanal, setor_iso) = opcoes_das_flags(&opcoes);
            let cue = &posicionais[0];
            let base = cue
                .file_stem()
                .filter(|b| !b.is_empty())
                .ok_or_else(|| {
                    ErroCli::uso(format!(
                        "não consegui tirar o nome-base de '{}'\nuso: {sintaxe}",
                        cue.display()
                    ))
                })?
                .to_string_lossy()
                .into_owned();
            let pasta = posicionais.get(1).cloned().unwrap_or_else(|| {
                cue.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("."))
            });
            if !pasta.is_dir() {
                return Err(ErroCli::execucao(format!(
                    "a pasta de saída '{}' não existe ou não é uma pasta (crie a pasta antes de converter)",
                    pasta.display()
                )));
            }
            // Confere tudo antes de gravar qualquer um dos dois: disco
            // sem trilha de dados não pode deixar o CHD pronto e só
            // então falhar no ISO.
            let disco = disco::ler_cue_com_opcoes(cue, audio_exp)?;
            if disco.primeira_dados().is_none() {
                return Err(ErroCli::execucao(
                    "este disco não tem trilha de dados: o ISO do \"ambos\" não sairia \
                     (use o comando chd para disco só de áudio); nada foi gravado",
                ));
            }
            let entradas = entradas_do_disco(cue, &disco);
            validar_saida(&pasta.join(format!("{base}.chd")), &entradas)?;
            validar_saida(&pasta.join(format!("{base}.iso")), &entradas)?;
            converter_chd(
                cue,
                &pasta.join(format!("{base}.chd")),
                Compressao::Cdzl,
                audio_exp,
                subcanal,
            )?;
            converter_iso(
                cue,
                &pasta.join(format!("{base}.iso")),
                audio_exp,
                setor_iso,
            )?;
        }
        "verificar" => {
            let sintaxe = "cue2chd verificar <jogo.chd> [--experimental-leitura-chd]";
            let (posicionais, opcoes) =
                separar_argumentos(resto, &["--experimental-leitura-chd"], sintaxe)?;
            let experimental = opcoes.iter().any(|o| o == "--experimental-leitura-chd");
            if experimental {
                dizer!(
                    "experimental: leitura de CHD cdlz/cdfl/lzma e reconstrução sync/ECC ligadas"
                );
            }
            exigir_posicionais(&posicionais, 1, 1, "informe o arquivo .chd", sintaxe)?;
            let mut mostrar = progresso("verificando");
            let relatorio = chd::verificar_com_opcoes(&posicionais[0], experimental, &mut mostrar)?;
            dizer!("hunks verificados: {}", relatorio.hunks);
            dizer!("SHA-1 dos dados: {}", relatorio.sha1_bruto);
            dizer!("MD5 dos dados:   {}", relatorio.md5_bruto);
            dizer!("{}", relatorio.observacao);
            if !relatorio.hashes_conferem {
                return Err(ErroCli::execucao("verificação falhou"));
            }
        }
        "info-chd" => {
            let sintaxe = "cue2chd info-chd <jogo.chd>";
            let (posicionais, _) = separar_argumentos(resto, &[], sintaxe)?;
            exigir_posicionais(&posicionais, 1, 1, "informe o arquivo .chd", sintaxe)?;
            let info = chd::informacoes(&posicionais[0])?;
            dizer!("versão CHD: {}", info.versao);
            dizer!(
                "codecs: {}",
                if info.codecs.is_empty() {
                    "nenhum (sem compressão)".to_string()
                } else {
                    info.codecs.join(", ")
                }
            );
            dizer!("bytes lógicos: {}", info.bytes_logicos);
            dizer!(
                "hunk: {} bytes · unidade: {} bytes",
                info.bytes_hunk,
                info.bytes_unidade
            );
            dizer!("SHA-1 dos dados: {}", info.sha1_bruto);
            dizer!("SHA-1 combinado: {}", info.sha1_combinado);
            for metadado in &info.metadados {
                dizer!("metadado: {metadado}");
            }
        }
        "extrair" => {
            let sintaxe = "cue2chd extrair <jogo.chd> [saida.cue] [--experimental-leitura-chd]";
            let (posicionais, opcoes) =
                separar_argumentos(resto, &["--experimental-leitura-chd"], sintaxe)?;
            let experimental = opcoes.iter().any(|o| o == "--experimental-leitura-chd");
            if experimental {
                dizer!(
                    "experimental: leitura de CHD cdlz/cdfl/lzma e reconstrução sync/ECC ligadas"
                );
            }
            exigir_posicionais(&posicionais, 1, 2, "informe o arquivo .chd", sintaxe)?;
            let chd_caminho = &posicionais[0];
            let saida = posicionais
                .get(1)
                .cloned()
                .unwrap_or_else(|| chd_caminho.with_extension("cue"));
            for aviso in extrair_protegido(chd_caminho, &saida, experimental)? {
                dizer!("{aviso}");
            }
        }
        "ajuda" | "--ajuda" | "-h" | "--help" | "help" => {
            let (posicionais, _) = separar_argumentos(resto, &[], "cue2chd ajuda")?;
            exigir_posicionais(&posicionais, 0, 0, "", "cue2chd ajuda")?;
            let _ = write!(std::io::stdout().lock(), "{}", texto_uso());
        }
        "versao" | "--versao" | "--version" | "-V" | "version" => {
            let (posicionais, _) = separar_argumentos(resto, &[], "cue2chd versao")?;
            exigir_posicionais(&posicionais, 0, 0, "", "cue2chd versao")?;
            dizer!("{NOME} {VERSAO}");
        }
        outro => {
            let _ = write!(std::io::stderr().lock(), "{}", texto_uso());
            return Err(ErroCli::uso(if outro.is_empty() {
                "comando vazio (veja a ajuda acima)".to_string()
            } else {
                format!("comando desconhecido: {outro} (veja a ajuda acima)")
            }));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match executar() {
        Ok(()) => ExitCode::SUCCESS,
        Err(erro) => {
            let _ = writeln!(
                std::io::stderr().lock(),
                "erro: {}",
                texto_terminal_seguro(&erro.mensagem)
            );
            ExitCode::from(erro.codigo)
        }
    }
}
