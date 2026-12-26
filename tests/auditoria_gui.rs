// CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
// Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
// SPDX-License-Identifier: GPL-3.0-only

//! Coerência entre GUI, scripts, README e site (frente GUI/FFI/scripts):
//! números, limites e opções experimentais ditos do mesmo jeito em
//! todo lugar, nos três idiomas do site.

use std::collections::BTreeSet;
use std::path::PathBuf;

fn ler(relativo: &str) -> String {
    let caminho = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relativo);
    std::fs::read_to_string(&caminho)
        .unwrap_or_else(|e| panic!("não consegui ler {}: {e}", caminho.display()))
}

/// Chaves `"chave":` de um trecho do dicionário do site.
fn chaves(trecho: &str) -> BTreeSet<String> {
    let mut conjunto = BTreeSet::new();
    for linha in trecho.lines() {
        let linha = linha.trim();
        if let Some(resto) = linha.strip_prefix('"') {
            if let Some((chave, _)) = resto.split_once("\":") {
                // A própria chave do idioma ("pt-BR": {) não é tradução.
                if !matches!(chave, "pt-BR" | "en" | "es") {
                    conjunto.insert(chave.to_string());
                }
            }
        }
    }
    conjunto
}

#[test]
fn site_e_docs_identicos_e_i18n_completo() {
    let site = ler("site/index.html");
    let docs = ler("docs/index.html");
    assert_eq!(site, docs, "docs/index.html divergiu de site/index.html");

    // Dicionários pt-BR/en/es com exatamente as mesmas chaves.
    let inicio = site.find("const textos = {").expect("dicionário do site");
    let fim = site.find("/*I18N-FIM*/").expect("fim do dicionário");
    let dicionario = &site[inicio..fim];
    let pt = dicionario.find("\"pt-BR\": {").expect("pt-BR");
    let en = dicionario.find("\"en\": {").expect("en");
    let es = dicionario.find("\"es\": {").expect("es");
    let chaves_pt = chaves(&dicionario[pt..en]);
    let chaves_en = chaves(&dicionario[en..es]);
    let chaves_es = chaves(&dicionario[es..]);
    assert!(chaves_pt.len() > 100, "dicionário pt pequeno demais");
    assert_eq!(chaves_pt, chaves_en, "chaves en divergem das pt-BR");
    assert_eq!(chaves_pt, chaves_es, "chaves es divergem das pt-BR");

    // Toda chave usada no HTML existe no dicionário.
    for atributo in [
        "data-i18n=\"",
        "data-i18n-html=\"",
        "data-i18n-aria=\"",
        "data-i18n-alt=\"",
    ] {
        let mut resto = site.as_str();
        while let Some(posicao) = resto.find(atributo) {
            resto = &resto[posicao + atributo.len()..];
            let chave = resto.split('"').next().unwrap_or("");
            assert!(
                chaves_pt.contains(chave),
                "chave {chave} usada no HTML e ausente do dicionário"
            );
        }
    }
}

#[test]
fn experimentais_e_limites_coerentes() {
    let site = ler("site/index.html");
    let readme = ler("README.md");
    // As flags experimentais aparecem com o mesmo nome no site e no
    // README (o site antes só dizia "experimental" sem nomear nada).
    for flag in [
        "--experimental-audio",
        "--subcanal=preservar|gerar|descartar",
        "--iso-setor=2048|2324|2336",
        "--experimental-leitura-chd",
    ] {
        assert!(site.contains(flag), "site sem {flag}");
        assert!(readme.contains(flag), "README sem {flag}");
    }
    // Linux ARM64 na tabela de plataformas do site, como no README.
    assert!(site.contains("-linux-arm64.elf"), "site sem Linux ARM64");
    assert!(readme.contains("-linux-arm64.elf"));
    // SHA256SUMS da release dito sem "quando disponível".
    assert!(site.contains("SHA256SUMS"));
    assert!(!site.contains("quando disponível"));
    // Homebrew: mesmo comando no site e no README.
    assert!(site.contains("brew tap devv-gabriel/tap"));
    assert!(readme.contains("brew tap devv-gabriel/tap"));
}

#[test]
fn scripts_identificam_arquitetura_e_respeitam_target_dir() {
    let sh = ler("ferramentas/compilar.sh");
    let ps1 = ler("ferramentas/compilar.ps1");
    for script in [&sh, &ps1] {
        assert!(
            script.contains("CARGO_TARGET_DIR"),
            "script sem CARGO_TARGET_DIR"
        );
        assert!(script.contains("CARGO_BUILD_TARGET"));
        assert!(script.contains("CUE2CHD_SEM_CRUZADO"));
        assert!(script.contains("arm64"), "script sem identificação ARM64");
        assert!(script.contains("x86_64"), "script sem identificação x86_64");
    }
    // O .ps1 é ASCII de propósito (PowerShell 5.1 sem BOM lê ANSI).
    assert!(ps1.is_ascii(), "compilar.ps1 deixou de ser ASCII");
    // O resumo do .sh só lista o que foi gerado na execução.
    assert!(sh.contains("gerados nesta execução"));
}
