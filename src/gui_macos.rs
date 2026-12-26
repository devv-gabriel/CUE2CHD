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

//! GUI nativa do macOS: janela Cocoa/AppKit escrita à mão sobre a API do
//! sistema (FFI Objective-C direto, sem biblioteca gráfica externa).
//! Versão-sistema: macOS — GUI nativa Cocoa/AppKit (executável único cue2chd) + CLI
//! completa (cue2chd).
//!
//! Como funciona, sem nenhuma crate externa:
//! - Toda chamada Objective-C passa por `objc_msgSend` convertido (cast)
//!   para a assinatura exata da chamada. Isso é obrigatório no ABI arm64,
//!   onde chamar `objc_msgSend` como função variádica quebra argumentos
//!   de ponto flutuante e estruturas passadas por valor (NSRect etc.).
//! - As classes de controle (target-action dos botões, delegado da
//!   janela/aplicativo e destino de arrastar-e-soltar) são criadas em
//!   tempo de execução com `objc_allocateClassPair` + `class_addMethod`,
//!   apontando para funções Rust `extern "C"` deste arquivo.
//! - A conversão roda em thread separada; ela nunca toca o AppKit. Ela
//!   enfileira eventos (linha de registro, progresso, fim) e avisa a
//!   thread principal com `performSelectorOnMainThread:...`, que drena a
//!   fila e atualiza a interface.
//! - Gerenciamento de memória é manual (MRC), como no Objective-C
//!   clássico: os controles são retidos pela hierarquia de vistas e a
//!   referência do `alloc` é mantida de propósito (vida útil = processo).
//!   Objetos temporários (`NSString` etc.) são autoreleased e vivem no
//!   pool que o AppKit mantém por evento; a thread de conversão cria o
//!   próprio pool ao avisar a thread principal.

use crate::conversao::{self, Formato, OpcoesConversao};
use crate::disco::ModoSubcanal;
use crate::iso::TamanhoSetorIso;
use crate::plataforma;
use crate::{icone, NOME, VERSAO};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

// ---------------------------------------------------------------------
// Tipos Objective-C / AppKit (macOS de 64 bits: arm64 e x86_64)
// ---------------------------------------------------------------------

/// `id` — ponteiro para qualquer objeto Objective-C (ou classe).
type Id = *mut c_void;
/// `SEL` — seletor de método.
type Sel = *mut c_void;
/// `BOOL` — no macOS moderno é um `signed char`.
type Bool = i8;
/// `CGFloat` — `double` nos alvos de 64 bits.
type CGFloat = f64;

const SIM: Bool = 1;
const NAO: Bool = 0;
const NULO: Id = std::ptr::null_mut();

// NSWindowStyleMask
const ESTILO_TITULO: usize = 1 << 0;
const ESTILO_FECHAR: usize = 1 << 1;
const ESTILO_MINIMIZAR: usize = 1 << 2;
const ESTILO_REDIMENSIONAR: usize = 1 << 3;
// NSBackingStoreType
const FUNDO_BUFFERIZADO: usize = 2;
// NSApplicationActivationPolicy
const POLITICA_REGULAR: isize = 0;
// NSButtonType
const BOTAO_MARCAR: isize = 3; // NSButtonTypeSwitch (caixa de marcar)
const BOTAO_RADIO: isize = 4; // NSButtonTypeRadio
                              // NSBezelStyle
const MOLDURA_ARREDONDADA: isize = 1; // NSBezelStyleRounded
                                      // NSControlStateValue
const ESTADO_LIGADO: isize = 1;
const ESTADO_DESLIGADO: isize = 0;
// NSProgressIndicatorStyle
const PROGRESSO_BARRA: isize = 0;
// NSBorderType
const BORDA_AFUNDADA: isize = 2; // NSBezelBorder
                                 // NSTitlePosition
const TITULO_NO_TOPO: isize = 2; // NSAtTop
                                 // NSLineBreakMode
const QUEBRA_POR_PALAVRA: isize = 0;
// NSAutoresizingMaskOptions
const REDIM_MARGEM_ESQUERDA: usize = 1 << 0;
const REDIM_LARGURA: usize = 1 << 1;
const REDIM_ALTURA: usize = 1 << 4;
const REDIM_MARGEM_INFERIOR: usize = 1 << 3;
// NSDragOperation
const ARRASTAR_COPIAR: usize = 1;
// NSModalResponse
const RESPOSTA_OK: isize = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Ponto {
    x: CGFloat,
    y: CGFloat,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Tamanho {
    largura: CGFloat,
    altura: CGFloat,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Retangulo {
    origem: Ponto,
    tamanho: Tamanho,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Faixa {
    localizacao: usize,
    comprimento: usize,
}

fn retangulo(x: CGFloat, y: CGFloat, largura: CGFloat, altura: CGFloat) -> Retangulo {
    Retangulo {
        origem: Ponto { x, y },
        tamanho: Tamanho { largura, altura },
    }
}

// ---------------------------------------------------------------------
// Runtime Objective-C
// ---------------------------------------------------------------------

// O framework Cocoa (Foundation + AppKit) precisa estar ligado para as
// classes existirem em tempo de execução; nenhum símbolo dele é chamado
// diretamente, tudo passa pelo runtime.
#[link(name = "Cocoa", kind = "framework")]
extern "C" {}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(nome: *const c_char) -> Id;
    fn sel_registerName(nome: *const c_char) -> Sel;
    fn objc_allocateClassPair(superclasse: Id, nome: *const c_char, bytes_extras: usize) -> Id;
    fn objc_registerClassPair(classe: Id);
    fn class_addMethod(
        classe: Id,
        metodo: Sel,
        implementacao: *const c_void,
        tipos: *const c_char,
    ) -> Bool;
    /// Declarado sem assinatura de propósito: nunca é chamado assim.
    /// Cada chamada converte este ponteiro para a assinatura exata do
    /// método (ver `enviar`, `enviar1`, ...), como exige o ABI arm64.
    fn objc_msgSend();
}

/// Envia mensagem sem argumentos: `[objeto metodo]`.
unsafe fn enviar<R>(objeto: Id, metodo: Sel) -> R {
    let funcao: extern "C" fn(Id, Sel) -> R = std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo)
}

/// Envia mensagem com um argumento: `[objeto metodo:a]`.
unsafe fn enviar1<A, R>(objeto: Id, metodo: Sel, a: A) -> R {
    let funcao: extern "C" fn(Id, Sel, A) -> R = std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo, a)
}

/// Envia mensagem com dois argumentos.
unsafe fn enviar2<A, B, R>(objeto: Id, metodo: Sel, a: A, b: B) -> R {
    let funcao: extern "C" fn(Id, Sel, A, B) -> R = std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo, a, b)
}

/// Envia mensagem com três argumentos.
unsafe fn enviar3<A, B, C, R>(objeto: Id, metodo: Sel, a: A, b: B, c: C) -> R {
    let funcao: extern "C" fn(Id, Sel, A, B, C) -> R =
        std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo, a, b, c)
}

/// Envia mensagem com quatro argumentos.
unsafe fn enviar4<A, B, C, D, R>(objeto: Id, metodo: Sel, a: A, b: B, c: C, d: D) -> R {
    let funcao: extern "C" fn(Id, Sel, A, B, C, D) -> R =
        std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo, a, b, c, d)
}

fn classe(nome: &str) -> Id {
    // Nome inválido (não acontece nos literais daqui) vira classe
    // nula: mensagem para nulo é inofensiva no Objective-C, pânico
    // dentro de um retorno de chamada do AppKit não seria.
    match CString::new(nome) {
        Ok(nome_c) => unsafe { objc_getClass(nome_c.as_ptr()) },
        Err(_) => NULO,
    }
}

fn seletor(nome: &str) -> Sel {
    let nome_c = CString::new(nome).unwrap_or_default();
    unsafe { sel_registerName(nome_c.as_ptr()) }
}

/// `NSString` autoreleased a partir de texto Rust (UTF-8).
fn texto_ns(texto: &str) -> Id {
    // NUL no meio do texto (ex.: linha de registro) é removido, em vez
    // de transformar o texto inteiro em vazio.
    let limpo;
    let texto = if texto.contains('\0') {
        limpo = texto.replace('\0', "");
        &limpo
    } else {
        texto
    };
    let texto_c = CString::new(texto).unwrap_or_default();
    unsafe {
        enviar1::<*const c_char, Id>(
            classe("NSString"),
            seletor("stringWithUTF8String:"),
            texto_c.as_ptr(),
        )
    }
}

/// Texto Rust a partir de um `NSString` (nulo vira texto vazio).
fn texto_de_ns(texto: Id) -> String {
    if texto.is_null() {
        return String::new();
    }
    unsafe {
        let utf8: *const c_char = enviar(texto, seletor("UTF8String"));
        if utf8.is_null() {
            String::new()
        } else {
            CStr::from_ptr(utf8).to_string_lossy().into_owned()
        }
    }
}

/// `[[classe alloc] init]`
fn novo(nome_classe: &str) -> Id {
    unsafe {
        let objeto: Id = enviar(classe(nome_classe), seletor("alloc"));
        enviar(objeto, seletor("init"))
    }
}

/// `[[classe alloc] initWithFrame:quadro]`
fn novo_com_quadro(nome_classe: &str, quadro: Retangulo) -> Id {
    unsafe {
        let objeto: Id = enviar(classe(nome_classe), seletor("alloc"));
        enviar1::<Retangulo, Id>(objeto, seletor("initWithFrame:"), quadro)
    }
}

// ---------------------------------------------------------------------
// Estado compartilhado entre a interface e a thread de conversão
// ---------------------------------------------------------------------

/// Ponteiros dos controles (como `usize`, para poderem ficar num
/// `static`) e o texto acumulado do registro.
struct Estado {
    controle: usize,
    campo_cue: usize,
    radio_chd: usize,
    radio_iso: usize,
    radio_ambos: usize,
    sem_compressao: usize,
    audio_experimental: usize,
    subcanal_preservar: usize,
    subcanal_gerar: usize,
    subcanal_descartar: usize,
    setor_2048: usize,
    setor_2324: usize,
    setor_2336: usize,
    botao_converter: usize,
    botao_selecionar: usize,
    progresso: usize,
    registro: usize,
    texto_registro: String,
    convertendo: bool,
}

static ESTADO: Mutex<Estado> = Mutex::new(Estado {
    controle: 0,
    campo_cue: 0,
    radio_chd: 0,
    radio_iso: 0,
    radio_ambos: 0,
    sem_compressao: 0,
    audio_experimental: 0,
    subcanal_preservar: 0,
    subcanal_gerar: 0,
    subcanal_descartar: 0,
    setor_2048: 0,
    setor_2324: 0,
    setor_2336: 0,
    botao_converter: 0,
    botao_selecionar: 0,
    progresso: 0,
    registro: 0,
    texto_registro: String::new(),
    convertendo: false,
});

/// Evento da thread de conversão para a thread principal.
enum Evento {
    Linha(String),
    Progresso(f64),
    Fim,
}

static FILA: Mutex<Vec<Evento>> = Mutex::new(Vec::new());

/// Trava um mutex sem entrar em pânico se ele estiver envenenado.
fn travar<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex
        .lock()
        .unwrap_or_else(|envenenado| envenenado.into_inner())
}

/// Executa um retorno de chamada do AppKit sem deixar pânico atravessar
/// a fronteira para o código Objective-C (isso abortaria o processo).
fn proteger<R>(acao: impl FnOnce() -> R) -> Option<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(acao)).ok()
}

/// Já há um aviso `atualizarInterface:` a caminho da thread principal?
/// Sem isto, cada linha de registro enfileirava um aviso (a maioria
/// drenando fila vazia) e inundava o laço de eventos.
static AVISO_PENDENTE: AtomicBool = AtomicBool::new(false);

/// Enfileira um evento e acorda a thread principal. Chamado só pela
/// thread de conversão, que não pode tocar o AppKit diretamente — a
/// única chamada Objective-C aqui é o aviso, que é seguro entre threads.
fn enfileirar(evento: Evento) {
    {
        let mut fila = travar(&FILA);
        fila.push(evento);
        // Teto para a fila não crescer sem limite se a thread
        // principal ficar bloqueada (ex.: diálogo modal) durante a
        // conversão. O evento Fim é o último e nunca é descartado
        // por este corte, que tira do começo.
        if fila.len() > 10_000 {
            let excesso = fila.len() - 10_000;
            fila.drain(..excesso);
        }
    }
    if AVISO_PENDENTE.swap(true, Ordering::SeqCst) {
        return; // já há aviso a caminho; ele drena a fila inteira
    }
    let controle = travar(&ESTADO).controle;
    if controle == 0 {
        AVISO_PENDENTE.store(false, Ordering::SeqCst);
        return;
    }
    unsafe {
        // Pool próprio: esta thread não tem o pool do laço de eventos.
        let pool = novo("NSAutoreleasePool");
        // NSRunLoopCommonModes: atualiza mesmo com menu/modal aberto.
        let modos: Id = enviar1::<Id, Id>(
            classe("NSArray"),
            seletor("arrayWithObject:"),
            texto_ns("kCFRunLoopCommonModes"),
        );
        enviar4::<Sel, Id, Bool, Id, ()>(
            controle as Id,
            seletor("performSelectorOnMainThread:withObject:waitUntilDone:modes:"),
            seletor("atualizarInterface:"),
            NULO,
            NAO,
            modos,
        );
        enviar::<()>(pool, seletor("drain"));
    }
}

/// Inicia a thread de conversão; devolve `false` se ela não pôde ser
/// criada (quem chama desfaz o estado "convertendo").
fn converter_em_segundo_plano(
    cue: PathBuf,
    formato: Formato,
    sem_compressao: bool,
    opcoes: OpcoesConversao,
) -> bool {
    let criada = std::thread::Builder::new()
        .name("conversao".to_string())
        .spawn(move || {
            let mut ultimo_porcento: i64 = -1;
            let mut progresso = |feito: u64, total: u64| {
                // u128: feito * 100 não estoura; teto de 100%.
                let porcento = if total == 0 {
                    100
                } else {
                    ((feito as u128 * 100) / total as u128).min(100) as i64
                };
                // Só avisa quando o porcento muda, para não inundar a fila.
                if porcento != ultimo_porcento {
                    ultimo_porcento = porcento;
                    enfileirar(Evento::Progresso(porcento as f64));
                }
            };
            let mut registrar = |linha: String| enfileirar(Evento::Linha(linha));
            // Pânico na conversão não pode deixar o botão Converter
            // desligado e a janela impossível de fechar para sempre.
            let desfecho = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                conversao::converter_com_opcoes(
                    &cue,
                    formato,
                    sem_compressao,
                    opcoes,
                    &mut registrar,
                    &mut progresso,
                )
            }));
            match desfecho {
                Ok(Ok(())) => {}
                Ok(Err(erro)) => enfileirar(Evento::Linha(format!("ERRO: {erro}"))),
                Err(_) => enfileirar(Evento::Linha(
                    "ERRO: falha interna inesperada durante a conversão.".to_string(),
                )),
            }
            enfileirar(Evento::Fim);
        });
    criada.is_ok()
}

// ---------------------------------------------------------------------
// Ajudantes de interface (sempre na thread principal)
// ---------------------------------------------------------------------

fn alerta(titulo: &str, mensagem: &str) {
    unsafe {
        let alerta = novo("NSAlert");
        enviar1::<Id, ()>(alerta, seletor("setMessageText:"), texto_ns(titulo));
        enviar1::<Id, ()>(alerta, seletor("setInformativeText:"), texto_ns(mensagem));
        enviar1::<Id, Id>(alerta, seletor("addButtonWithTitle:"), texto_ns("OK"));
        enviar::<isize>(alerta, seletor("runModal"));
        enviar::<()>(alerta, seletor("release"));
    }
}

fn definir_campo(caminho: &str) {
    let campo = travar(&ESTADO).campo_cue;
    if campo != 0 {
        unsafe {
            enviar1::<Id, ()>(campo as Id, seletor("setStringValue:"), texto_ns(caminho));
        }
    }
}

/// Trava/destrava os controles durante a conversão (menos Sobre):
/// mudar formato/opções/caminho no meio não afeta a conversão em
/// curso e só confunde o que está saindo.
fn travar_controles(bloquear: bool) {
    let controles = {
        let estado = travar(&ESTADO);
        [
            estado.campo_cue,
            estado.radio_chd,
            estado.radio_iso,
            estado.radio_ambos,
            estado.sem_compressao,
            estado.audio_experimental,
            estado.subcanal_preservar,
            estado.subcanal_gerar,
            estado.subcanal_descartar,
            estado.setor_2048,
            estado.setor_2324,
            estado.setor_2336,
            estado.botao_converter,
            estado.botao_selecionar,
        ]
    };
    for controle in controles {
        if controle != 0 {
            unsafe {
                enviar1::<Bool, ()>(
                    controle as Id,
                    seletor("setEnabled:"),
                    if bloquear { NAO } else { SIM },
                );
            }
        }
    }
}

fn marcado(controle: usize) -> bool {
    controle != 0 && unsafe { enviar::<isize>(controle as Id, seletor("state")) } == ESTADO_LIGADO
}

// ---------------------------------------------------------------------
// Métodos da classe de controle (target-action e delegados)
// ---------------------------------------------------------------------

extern "C" fn acao_selecionar(_eu: Id, _metodo: Sel, _remetente: Id) {
    let _ = proteger(|| acao_selecionar_interno(_eu, _metodo, _remetente));
}

fn acao_selecionar_interno(_eu: Id, _metodo: Sel, _remetente: Id) {
    unsafe {
        let painel: Id = enviar(classe("NSOpenPanel"), seletor("openPanel"));
        if painel.is_null() {
            return;
        }
        enviar1::<Id, ()>(
            painel,
            seletor("setTitle:"),
            texto_ns("Selecionar a folha CUE"),
        );
        enviar1::<Bool, ()>(painel, seletor("setCanChooseFiles:"), SIM);
        enviar1::<Bool, ()>(painel, seletor("setCanChooseDirectories:"), NAO);
        enviar1::<Bool, ()>(painel, seletor("setAllowsMultipleSelection:"), NAO);
        // `setAllowedFileTypes:` está obsoleto desde o macOS 12 (o novo é
        // `allowedContentTypes:` com UTType), mas continua funcionando;
        // se um dia for ignorado, o painel só deixa escolher qualquer
        // arquivo e a conversão avisa o erro. Sem dependência nova.
        let tipos = novo("NSMutableArray");
        if !tipos.is_null() {
            // addObject: com objeto nulo levanta exceção no AppKit;
            // texto_ns só devolve nulo se a classe NSString sumir.
            for extensao in ["cue", "CUE"] {
                let texto = texto_ns(extensao);
                if !texto.is_null() {
                    enviar1::<Id, ()>(tipos, seletor("addObject:"), texto);
                }
            }
            enviar1::<Id, ()>(painel, seletor("setAllowedFileTypes:"), tipos);
            enviar::<()>(tipos, seletor("release"));
        }

        if enviar::<isize>(painel, seletor("runModal")) == RESPOSTA_OK {
            let url: Id = enviar(painel, seletor("URL"));
            if !url.is_null() && enviar::<Bool>(url, seletor("isFileURL")) == SIM {
                let caminho: Id = enviar(url, seletor("path"));
                definir_campo(&texto_de_ns(caminho));
            }
        }
    }
}

extern "C" fn acao_sobre(_eu: Id, _metodo: Sel, _remetente: Id) {
    let _ = proteger(|| acao_sobre_interno(_eu, _metodo, _remetente));
}

fn acao_sobre_interno(_eu: Id, _metodo: Sel, _remetente: Id) {
    alerta(&format!("Sobre o {NOME}"), &plataforma::texto_sobre());
}

/// Radios: a exclusividade é feita à mão pela etiqueta do remetente,
/// sem depender do agrupamento automático do AppKit.
extern "C" fn acao_formato(_eu: Id, _metodo: Sel, remetente: Id) {
    let _ = proteger(|| acao_formato_interno(_eu, _metodo, remetente));
}

fn acao_formato_interno(_eu: Id, _metodo: Sel, remetente: Id) {
    if remetente.is_null() {
        return;
    }
    let etiqueta = unsafe { enviar::<isize>(remetente, seletor("tag")) };
    if !(1..=3).contains(&etiqueta) {
        return;
    }
    let (chd, iso, ambos) = {
        let estado = travar(&ESTADO);
        (estado.radio_chd, estado.radio_iso, estado.radio_ambos)
    };
    marcar_radio_grupo(etiqueta, [(chd, 1), (iso, 2), (ambos, 3)]);
}

/// Liga só o radio da etiqueta clicada e desliga os outros do grupo.
fn marcar_radio_grupo(etiqueta: isize, radios: [(usize, isize); 3]) {
    for (radio, valor) in radios {
        if radio != 0 {
            unsafe {
                enviar1::<isize, ()>(
                    radio as Id,
                    seletor("setState:"),
                    if valor == etiqueta {
                        ESTADO_LIGADO
                    } else {
                        ESTADO_DESLIGADO
                    },
                );
            }
        }
    }
}

extern "C" fn acao_subcanal(_eu: Id, _metodo: Sel, remetente: Id) {
    let _ = proteger(|| acao_subcanal_interno(_eu, _metodo, remetente));
}

fn acao_subcanal_interno(_eu: Id, _metodo: Sel, remetente: Id) {
    if remetente.is_null() {
        return;
    }
    let etiqueta = unsafe { enviar::<isize>(remetente, seletor("tag")) };
    if !(11..=13).contains(&etiqueta) {
        return;
    }
    let (preservar, gerar, descartar) = {
        let estado = travar(&ESTADO);
        (
            estado.subcanal_preservar,
            estado.subcanal_gerar,
            estado.subcanal_descartar,
        )
    };
    marcar_radio_grupo(etiqueta, [(preservar, 11), (gerar, 12), (descartar, 13)]);
}

extern "C" fn acao_setor_iso(_eu: Id, _metodo: Sel, remetente: Id) {
    let _ = proteger(|| acao_setor_iso_interno(_eu, _metodo, remetente));
}

fn acao_setor_iso_interno(_eu: Id, _metodo: Sel, remetente: Id) {
    if remetente.is_null() {
        return;
    }
    let etiqueta = unsafe { enviar::<isize>(remetente, seletor("tag")) };
    if !(21..=23).contains(&etiqueta) {
        return;
    }
    let (setor_2048, setor_2324, setor_2336) = {
        let estado = travar(&ESTADO);
        (estado.setor_2048, estado.setor_2324, estado.setor_2336)
    };
    marcar_radio_grupo(
        etiqueta,
        [(setor_2048, 21), (setor_2324, 22), (setor_2336, 23)],
    );
}

extern "C" fn acao_converter(_eu: Id, _metodo: Sel, _remetente: Id) {
    let _ = proteger(|| acao_converter_interno(_eu, _metodo, _remetente));
}

fn acao_converter_interno(_eu: Id, _metodo: Sel, _remetente: Id) {
    let (
        campo,
        radio_iso,
        radio_ambos,
        sem_compressao_caixa,
        audio_experimental_caixa,
        subcanal_gerar,
        subcanal_descartar,
        setor_2324,
        setor_2336,
        _botao,
        progresso,
    ) = {
        let mut estado = travar(&ESTADO);
        if estado.convertendo {
            return;
        }
        estado.convertendo = true;
        (
            estado.campo_cue,
            estado.radio_iso,
            estado.radio_ambos,
            estado.sem_compressao,
            estado.audio_experimental,
            estado.subcanal_gerar,
            estado.subcanal_descartar,
            estado.setor_2324,
            estado.setor_2336,
            estado.botao_converter,
            estado.progresso,
        )
    };
    let caminho = if campo == 0 {
        String::new()
    } else {
        let valor: Id = unsafe { enviar(campo as Id, seletor("stringValue")) };
        texto_de_ns(valor)
    };
    // Copiar caminho do Finder/terminal traz aspas envolventes.
    let caminho_limpo = caminho.trim().trim_matches('"').trim();
    if caminho_limpo.is_empty() {
        travar(&ESTADO).convertendo = false;
        alerta(NOME, "Selecione ou arraste um arquivo .cue primeiro.");
        return;
    }
    let formato = if marcado(radio_iso) {
        Formato::Iso
    } else if marcado(radio_ambos) {
        Formato::Ambos
    } else {
        Formato::Chd
    };
    let sem_compressao = marcado(sem_compressao_caixa);
    // Experimentais: padrão estável (caixa desligada, preservar,
    // 2048); só mudam por escolha explícita.
    let opcoes = OpcoesConversao {
        aceitar_audio_experimental: marcado(audio_experimental_caixa),
        subcanal: if marcado(subcanal_gerar) {
            ModoSubcanal::Gerar
        } else if marcado(subcanal_descartar) {
            ModoSubcanal::Descartar
        } else {
            ModoSubcanal::Preservar
        },
        setor_iso: if marcado(setor_2324) {
            TamanhoSetorIso::Experimental2324
        } else if marcado(setor_2336) {
            TamanhoSetorIso::Experimental2336
        } else {
            TamanhoSetorIso::Padrao2048
        },
    };
    travar_controles(true);
    unsafe {
        if progresso != 0 {
            enviar1::<f64, ()>(progresso as Id, seletor("setDoubleValue:"), 0.0);
        }
    }
    if !converter_em_segundo_plano(
        PathBuf::from(caminho_limpo),
        formato,
        sem_compressao,
        opcoes,
    ) {
        travar(&ESTADO).convertendo = false;
        travar_controles(false);
        alerta(
            NOME,
            "Não foi possível iniciar a conversão (falha ao criar a thread de trabalho).",
        );
    }
}

/// Drena a fila de eventos da conversão. Roda na thread principal,
/// chamada via `performSelectorOnMainThread:...`.
extern "C" fn atualizar_interface(_eu: Id, _metodo: Sel, _objeto: Id) {
    let _ = proteger(|| atualizar_interface_interno(_eu, _metodo, _objeto));
}

fn atualizar_interface_interno(_eu: Id, _metodo: Sel, _objeto: Id) {
    // Limpa o aviso ANTES de drenar: evento que chegar durante a
    // drenagem agenda um novo aviso, em vez de ficar preso na fila.
    AVISO_PENDENTE.store(false, Ordering::SeqCst);
    let eventos: Vec<Evento> = travar(&FILA).drain(..).collect();
    if eventos.is_empty() {
        return;
    }
    let (progresso, registro) = {
        let estado = travar(&ESTADO);
        (estado.progresso, estado.registro)
    };
    let mut linhas = String::new();
    for evento in eventos {
        match evento {
            Evento::Linha(linha) => {
                linhas.push_str(&linha);
                linhas.push('\n');
            }
            Evento::Progresso(porcento) => {
                if progresso != 0 {
                    unsafe {
                        enviar1::<f64, ()>(
                            progresso as Id,
                            seletor("setDoubleValue:"),
                            porcento.clamp(0.0, 100.0),
                        );
                    }
                }
            }
            Evento::Fim => {
                travar(&ESTADO).convertendo = false;
                travar_controles(false);
            }
        }
    }
    if !linhas.is_empty() && registro != 0 {
        let texto = {
            let mut estado = travar(&ESTADO);
            estado.texto_registro.push_str(&linhas);
            // Mantém só o fim do registro: sem teto, cada lote
            // recopiaria o texto inteiro para o NSTextView e a
            // memória cresceria com a conversão.
            const TETO: usize = 60_000;
            if estado.texto_registro.len() > TETO {
                let mut corte = estado.texto_registro.len() - TETO;
                while !estado.texto_registro.is_char_boundary(corte) {
                    corte += 1;
                }
                estado.texto_registro.drain(..corte);
            }
            estado.texto_registro.clone()
        };
        unsafe {
            enviar1::<Id, ()>(registro as Id, seletor("setString:"), texto_ns(&texto));
            let atual: Id = enviar(registro as Id, seletor("string"));
            let comprimento: usize = enviar(atual, seletor("length"));
            enviar1::<Faixa, ()>(
                registro as Id,
                seletor("scrollRangeToVisible:"),
                Faixa {
                    localizacao: comprimento,
                    comprimento: 0,
                },
            );
        }
    }
}

/// Fechar a janela encerra o aplicativo (comportamento esperado de um
/// conversor de janela única).
extern "C" fn encerrar_sem_janelas(_eu: Id, _metodo: Sel, _aplicativo: Id) -> Bool {
    proteger(|| encerrar_sem_janelas_interno(_eu, _metodo, _aplicativo)).unwrap_or(SIM)
}

fn encerrar_sem_janelas_interno(_eu: Id, _metodo: Sel, _aplicativo: Id) -> Bool {
    SIM
}

/// Fechar a janela durante a conversão mataria o processo no meio da
/// escrita do arquivo: recusa e avisa (delegado da janela).
extern "C" fn janela_deve_fechar(_eu: Id, _metodo: Sel, _janela: Id) -> Bool {
    if !travar(&ESTADO).convertendo {
        return SIM;
    }
    // Convertendo: recusa mesmo se o alerta entrar em pânico
    // (fail-closed; antes o pânico liberava fechar no meio).
    let _ = proteger(|| {
        alerta(
            NOME,
            "Uma conversão está em andamento. Aguarde ela terminar antes de fechar, \
             para não deixar o arquivo incompleto.",
        );
    });
    NAO
}

/// Cmd+Q / encerrar durante a conversão: idem (delegado do aplicativo).
/// NSApplicationTerminateReply: cancelar = 0, encerrar agora = 1.
extern "C" fn aplicativo_deve_encerrar(_eu: Id, _metodo: Sel, _aplicativo: Id) -> isize {
    if !travar(&ESTADO).convertendo {
        return 1;
    }
    let _ = proteger(|| {
        alerta(
            NOME,
            "Uma conversão está em andamento. Aguarde ela terminar antes de encerrar, \
             para não deixar o arquivo incompleto.",
        );
    });
    0
}

/// Abrir com o CUE2CHD (Finder/Dock/`open -a`): o caminho chega pelo
/// delegado do aplicativo e preenche o campo, como arrastar-e-soltar.
extern "C" fn aplicativo_abrir_arquivo(
    _eu: Id,
    _metodo: Sel,
    _aplicativo: Id,
    caminho: Id,
) -> Bool {
    proteger(|| {
        if travar(&ESTADO).convertendo {
            return NAO;
        }
        let caminho = texto_de_ns(caminho);
        if caminho.is_empty() {
            NAO
        } else {
            definir_campo(&caminho);
            SIM
        }
    })
    .unwrap_or(NAO)
}

extern "C" fn aplicativo_abrir_urls(_eu: Id, _metodo: Sel, _aplicativo: Id, urls: Id) {
    let _ = proteger(|| {
        if travar(&ESTADO).convertendo || urls.is_null() {
            return;
        }
        unsafe {
            if enviar::<usize>(urls, seletor("count")) > 0 {
                let url: Id = enviar1::<usize, Id>(urls, seletor("objectAtIndex:"), 0);
                if !url.is_null() && enviar::<Bool>(url, seletor("isFileURL")) == SIM {
                    let caminho: Id = enviar(url, seletor("path"));
                    let caminho = texto_de_ns(caminho);
                    if !caminho.is_empty() {
                        definir_campo(&caminho);
                    }
                }
            }
        }
    });
}

// ---------------------------------------------------------------------
// Arrastar-e-soltar (métodos da vista de conteúdo e da janela)
// ---------------------------------------------------------------------

/// A área de transferência do arrastar traz arquivo?
fn arrastar_tem_arquivo(remetente: Id) -> bool {
    unsafe {
        let area: Id = enviar(remetente, seletor("draggingPasteboard"));
        if area.is_null() {
            return false;
        }
        let tipos: Id = enviar(area, seletor("types"));
        let tipo_arquivo = texto_ns("public.file-url");
        !tipos.is_null()
            && !tipo_arquivo.is_null()
            && enviar1::<Id, Bool>(tipos, seletor("containsObject:"), tipo_arquivo) == SIM
    }
}

extern "C" fn arrastar_entrou(_eu: Id, _metodo: Sel, remetente: Id) -> usize {
    proteger(|| arrastar_entrou_interno(_eu, _metodo, remetente)).unwrap_or(0)
}

fn arrastar_entrou_interno(_eu: Id, _metodo: Sel, remetente: Id) -> usize {
    if travar(&ESTADO).convertendo || !arrastar_tem_arquivo(remetente) {
        return 0; // NSDragOperationNone
    }
    // Só promete cópia se a origem permite cópia.
    let mascara: usize = unsafe { enviar(remetente, seletor("draggingSourceOperationMask")) };
    if mascara & ARRASTAR_COPIAR != 0 {
        ARRASTAR_COPIAR
    } else {
        0
    }
}

extern "C" fn arrastar_preparar(_eu: Id, _metodo: Sel, remetente: Id) -> Bool {
    proteger(|| arrastar_preparar_interno(_eu, _metodo, remetente)).unwrap_or(NAO)
}

fn arrastar_preparar_interno(_eu: Id, _metodo: Sel, remetente: Id) -> Bool {
    if arrastar_tem_arquivo(remetente) {
        SIM
    } else {
        NAO
    }
}

extern "C" fn arrastar_soltou(_eu: Id, _metodo: Sel, remetente: Id) -> Bool {
    proteger(|| arrastar_soltou_interno(_eu, _metodo, remetente)).unwrap_or(NAO)
}

fn arrastar_soltou_interno(_eu: Id, _metodo: Sel, remetente: Id) -> Bool {
    if travar(&ESTADO).convertendo {
        return NAO;
    }
    unsafe {
        let area: Id = enviar(remetente, seletor("draggingPasteboard"));
        if area.is_null() {
            return NAO;
        }
        // Caminho moderno: ler objetos NSURL da área de transferência.
        let classe_url = classe("NSURL");
        if classe_url.is_null() {
            return NAO;
        }
        let classes: Id =
            enviar1::<Id, Id>(classe("NSArray"), seletor("arrayWithObject:"), classe_url);
        let urls: Id = enviar2::<Id, Id, Id>(
            area,
            seletor("readObjectsForClasses:options:"),
            classes,
            NULO,
        );
        if !urls.is_null() && enviar::<usize>(urls, seletor("count")) > 0 {
            let url: Id = enviar1::<usize, Id>(urls, seletor("objectAtIndex:"), 0);
            // URL que não é de arquivo (http:, texto solto) não vira
            // caminho no campo.
            if url.is_null() || enviar::<Bool>(url, seletor("isFileURL")) != SIM {
                return NAO;
            }
            let caminho: Id = enviar(url, seletor("path"));
            let caminho = texto_de_ns(caminho);
            if !caminho.is_empty() {
                definir_campo(&caminho);
                return SIM;
            }
        }
        // Reserva: a URL do arquivo como texto ("public.file-url").
        let texto_url: Id =
            enviar1::<Id, Id>(area, seletor("stringForType:"), texto_ns("public.file-url"));
        if !texto_url.is_null() {
            let url: Id = enviar1::<Id, Id>(classe("NSURL"), seletor("URLWithString:"), texto_url);
            if !url.is_null() && enviar::<Bool>(url, seletor("isFileURL")) == SIM {
                let caminho: Id = enviar(url, seletor("path"));
                let caminho = texto_de_ns(caminho);
                if !caminho.is_empty() {
                    definir_campo(&caminho);
                    return SIM;
                }
            }
        }
        NAO
    }
}

// ---------------------------------------------------------------------
// Criação das classes em tempo de execução
// ---------------------------------------------------------------------

/// Cria (ou reaproveita) uma subclasse com os métodos dados.
/// Cada método é (seletor, função, codificação de tipos Objective-C).
fn criar_classe(nome: &str, superclasse: &str, metodos: &[(&str, usize, &str)]) -> Id {
    unsafe {
        let nome_c = CString::new(nome).unwrap_or_default();
        let mut classe_nova = objc_allocateClassPair(classe(superclasse), nome_c.as_ptr(), 0);
        if classe_nova.is_null() {
            // Já existe (não deve acontecer num processo novo) ou a
            // superclasse não foi encontrada: devolve o que houver
            // (quem chama confere nulo antes de usar).
            classe_nova = objc_getClass(nome_c.as_ptr());
            return classe_nova;
        }
        for (nome_metodo, funcao, tipos) in metodos {
            let tipos_c = CString::new(*tipos).unwrap_or_default();
            let adicionou = class_addMethod(
                classe_nova,
                seletor(nome_metodo),
                *funcao as *const c_void,
                tipos_c.as_ptr(),
            );
            if adicionou == NAO {
                // Método que não entrou é recurso que não funciona
                // (ex.: fechar durante a conversão): deixar rastro.
                eprintln!("{NOME}: método {nome_metodo} não foi registrado em {nome}");
            }
        }
        objc_registerClassPair(classe_nova);
        classe_nova
    }
}

// ---------------------------------------------------------------------
// Construção dos controles
// ---------------------------------------------------------------------

fn fonte(tamanho: f64, negrito: bool) -> Id {
    unsafe {
        enviar1::<f64, Id>(
            classe("NSFont"),
            seletor(if negrito {
                "boldSystemFontOfSize:"
            } else {
                "systemFontOfSize:"
            }),
            tamanho,
        )
    }
}

fn adicionar(pai: Id, filho: Id, mascara: usize) {
    if pai.is_null() || filho.is_null() {
        return;
    }
    unsafe {
        if mascara != 0 {
            enviar1::<usize, ()>(filho, seletor("setAutoresizingMask:"), mascara);
        }
        enviar1::<Id, ()>(pai, seletor("addSubview:"), filho);
    }
}

/// Rótulo de texto (`NSTextField` não editável, sem moldura).
fn rotulo(
    pai: Id,
    texto: &str,
    quadro: Retangulo,
    tamanho_fonte: f64,
    negrito: bool,
    quebrar: bool,
) {
    unsafe {
        let campo: Id = enviar1::<Id, Id>(
            classe("NSTextField"),
            seletor("labelWithString:"),
            texto_ns(texto),
        );
        enviar1::<Retangulo, ()>(campo, seletor("setFrame:"), quadro);
        let fonte_rotulo = fonte(tamanho_fonte, negrito);
        if !fonte_rotulo.is_null() {
            enviar1::<Id, ()>(campo, seletor("setFont:"), fonte_rotulo);
        }
        if quebrar {
            enviar1::<isize, ()>(campo, seletor("setLineBreakMode:"), QUEBRA_POR_PALAVRA);
            enviar1::<isize, ()>(campo, seletor("setMaximumNumberOfLines:"), 0);
            let celula: Id = enviar(campo, seletor("cell"));
            if !celula.is_null() {
                enviar1::<Bool, ()>(celula, seletor("setWraps:"), SIM);
            }
        }
        adicionar(pai, campo, REDIM_LARGURA | REDIM_MARGEM_INFERIOR);
    }
}

/// Botão de ação, radio ou caixa de marcar, conforme `tipo`
/// (`None` = botão comum arredondado).
fn botao(
    pai: Id,
    controle: Id,
    titulo: &str,
    quadro: Retangulo,
    tipo: Option<isize>,
    acao: Option<&str>,
    etiqueta: isize,
) -> Id {
    unsafe {
        let botao = novo_com_quadro("NSButton", quadro);
        if let Some(tipo) = tipo {
            enviar1::<isize, ()>(botao, seletor("setButtonType:"), tipo);
        } else {
            enviar1::<isize, ()>(botao, seletor("setBezelStyle:"), MOLDURA_ARREDONDADA);
        }
        let titulo_ns = texto_ns(titulo);
        if !titulo_ns.is_null() {
            enviar1::<Id, ()>(botao, seletor("setTitle:"), titulo_ns);
        }
        let fonte_botao = fonte(13.0, false);
        if !fonte_botao.is_null() {
            enviar1::<Id, ()>(botao, seletor("setFont:"), fonte_botao);
        }
        if etiqueta != 0 {
            enviar1::<isize, ()>(botao, seletor("setTag:"), etiqueta);
        }
        if let Some(acao) = acao {
            enviar1::<Id, ()>(botao, seletor("setTarget:"), controle);
            enviar1::<Sel, ()>(botao, seletor("setAction:"), seletor(acao));
        }
        adicionar(pai, botao, REDIM_MARGEM_INFERIOR);
        botao
    }
}

/// Menu principal mínimo: sem ele, Cmd+Q e copiar/colar no campo de
/// caminho não funcionariam num executável solto (sem pacote .app).
fn montar_menu(aplicativo: Id, controle: Id) {
    unsafe {
        let item = |titulo: &str, acao: Option<&str>, tecla: &str| -> Id {
            let objeto: Id = enviar(classe("NSMenuItem"), seletor("alloc"));
            enviar3::<Id, Sel, Id, Id>(
                objeto,
                seletor("initWithTitle:action:keyEquivalent:"),
                texto_ns(titulo),
                acao.map(seletor).unwrap_or(std::ptr::null_mut()),
                texto_ns(tecla),
            )
        };
        let menu_com = |titulo: &str, itens: &[Id]| -> Id {
            let menu: Id = enviar(classe("NSMenu"), seletor("alloc"));
            let menu: Id = enviar1::<Id, Id>(menu, seletor("initWithTitle:"), texto_ns(titulo));
            for item in itens {
                if !item.is_null() {
                    enviar1::<Id, ()>(menu, seletor("addItem:"), *item);
                }
            }
            menu
        };
        // Um NSMenuItem só pode estar em um menu: reaproveitar o
        // mesmo separador nos dois menus o arrancava do primeiro.
        let separador: Id = enviar(classe("NSMenuItem"), seletor("separatorItem"));
        let separador_editar: Id = enviar(classe("NSMenuItem"), seletor("separatorItem"));

        let sobre = item(&format!("Sobre o {NOME}"), Some("sobre:"), "");
        enviar1::<Id, ()>(sobre, seletor("setTarget:"), controle);
        let menu_aplicativo = menu_com(
            NOME,
            &[
                sobre,
                separador,
                item(&format!("Encerrar {NOME}"), Some("terminate:"), "q"),
            ],
        );
        let item_aplicativo = item(NOME, None, "");
        enviar1::<Id, ()>(item_aplicativo, seletor("setSubmenu:"), menu_aplicativo);

        // Ações de edição sem alvo: vão para o controle com foco.
        let menu_editar = menu_com(
            "Editar",
            &[
                item("Desfazer", Some("undo:"), "z"),
                item("Refazer", Some("redo:"), "Z"),
                separador_editar,
                item("Recortar", Some("cut:"), "x"),
                item("Copiar", Some("copy:"), "c"),
                item("Colar", Some("paste:"), "v"),
                item("Selecionar tudo", Some("selectAll:"), "a"),
            ],
        );
        let item_editar = item("Editar", None, "");
        enviar1::<Id, ()>(item_editar, seletor("setSubmenu:"), menu_editar);

        let menu_principal = menu_com("", &[item_aplicativo, item_editar]);
        enviar1::<Id, ()>(aplicativo, seletor("setMainMenu:"), menu_principal);
    }
}

// ---------------------------------------------------------------------
// Entrada da GUI
// ---------------------------------------------------------------------

pub fn executar_com_caminho(caminho_inicial: Option<PathBuf>) {
    unsafe {
        let pool = novo("NSAutoreleasePool");

        let aplicativo: Id = enviar(classe("NSApplication"), seletor("sharedApplication"));
        if aplicativo.is_null() {
            eprintln!("{NOME} {VERSAO}: não foi possível iniciar o AppKit.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            std::process::exit(1);
        }
        enviar1::<isize, Bool>(
            aplicativo,
            seletor("setActivationPolicy:"),
            POLITICA_REGULAR,
        );

        // Classes criadas em tempo de execução: controle (target-action
        // e delegados), vista de conteúdo e janela (arrastar-e-soltar).
        let metodos_arrastar: [(&str, usize, &str); 3] = [
            (
                "draggingEntered:",
                arrastar_entrou as *const () as usize,
                "Q@:@",
            ),
            (
                "prepareForDragOperation:",
                arrastar_preparar as *const () as usize,
                "B@:@",
            ),
            (
                "performDragOperation:",
                arrastar_soltou as *const () as usize,
                "B@:@",
            ),
        ];
        let classe_controle = criar_classe(
            "Cue2ChdControle",
            "NSObject",
            &[
                ("selecionar:", acao_selecionar as *const () as usize, "v@:@"),
                ("sobre:", acao_sobre as *const () as usize, "v@:@"),
                ("formatoMudou:", acao_formato as *const () as usize, "v@:@"),
                (
                    "subcanalMudou:",
                    acao_subcanal as *const () as usize,
                    "v@:@",
                ),
                (
                    "setorIsoMudou:",
                    acao_setor_iso as *const () as usize,
                    "v@:@",
                ),
                ("converter:", acao_converter as *const () as usize, "v@:@"),
                (
                    "atualizarInterface:",
                    atualizar_interface as *const () as usize,
                    "v@:@",
                ),
                (
                    "applicationShouldTerminateAfterLastWindowClosed:",
                    encerrar_sem_janelas as *const () as usize,
                    "B@:@",
                ),
                (
                    "windowShouldClose:",
                    janela_deve_fechar as *const () as usize,
                    "B@:@",
                ),
                (
                    "applicationShouldTerminate:",
                    aplicativo_deve_encerrar as *const () as usize,
                    "q@:@",
                ),
                (
                    "application:openFile:",
                    aplicativo_abrir_arquivo as *const () as usize,
                    "B@:@@",
                ),
                (
                    "application:openURLs:",
                    aplicativo_abrir_urls as *const () as usize,
                    "v@:@@",
                ),
            ],
        );
        let classe_vista = criar_classe("Cue2ChdVista", "NSView", &metodos_arrastar);
        let classe_janela = criar_classe("Cue2ChdJanela", "NSWindow", &metodos_arrastar);
        if classe_controle.is_null() || classe_vista.is_null() || classe_janela.is_null() {
            eprintln!("{NOME} {VERSAO}: não foi possível criar as classes da GUI.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            std::process::exit(1);
        }

        let controle: Id = enviar(classe_controle, seletor("alloc"));
        let controle: Id = enviar(controle, seletor("init"));
        if controle.is_null() {
            eprintln!("{NOME} {VERSAO}: não foi possível criar o controle da GUI.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            std::process::exit(1);
        }
        travar(&ESTADO).controle = controle as usize;
        enviar1::<Id, ()>(aplicativo, seletor("setDelegate:"), controle);
        // Ícone oficial (PNG embutido) no Dock e na janela.
        {
            let dados: Id = enviar2::<*const u8, usize, Id>(
                classe("NSData"),
                seletor("dataWithBytes:length:"),
                icone::ICONE_256_PNG.as_ptr(),
                icone::ICONE_256_PNG.len(),
            );
            let imagem: Id = if dados.is_null() {
                NULO
            } else {
                let imagem: Id = enviar(classe("NSImage"), seletor("alloc"));
                enviar1::<Id, Id>(imagem, seletor("initWithData:"), dados)
            };
            if !imagem.is_null() {
                enviar1::<Id, ()>(aplicativo, seletor("setApplicationIconImage:"), imagem);
            }
        }
        montar_menu(aplicativo, controle);

        // Janela (origem das coordenadas no canto inferior esquerdo).
        let quadro_janela = retangulo(0.0, 0.0, 660.0, 700.0);
        let janela: Id = enviar(classe_janela, seletor("alloc"));
        let janela: Id = enviar4::<Retangulo, usize, usize, Bool, Id>(
            janela,
            seletor("initWithContentRect:styleMask:backing:defer:"),
            quadro_janela,
            ESTILO_TITULO | ESTILO_FECHAR | ESTILO_MINIMIZAR | ESTILO_REDIMENSIONAR,
            FUNDO_BUFFERIZADO,
            NAO,
        );
        if janela.is_null() {
            eprintln!("{NOME} {VERSAO}: não foi possível criar a janela.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            std::process::exit(1);
        }
        let titulo_janela = texto_ns(&format!("{NOME} {VERSAO} — CUE/BIN para CHD e ISO"));
        if !titulo_janela.is_null() {
            enviar1::<Id, ()>(janela, seletor("setTitle:"), titulo_janela);
        }
        enviar1::<Tamanho, ()>(
            janela,
            seletor("setMinSize:"),
            Tamanho {
                largura: 660.0,
                altura: 620.0,
            },
        );
        enviar1::<Bool, ()>(janela, seletor("setReleasedWhenClosed:"), NAO);
        enviar1::<Id, ()>(janela, seletor("setDelegate:"), controle);

        let vista: Id = enviar(classe_vista, seletor("alloc"));
        let vista: Id = enviar1::<Retangulo, Id>(vista, seletor("initWithFrame:"), quadro_janela);
        if vista.is_null() {
            eprintln!("{NOME} {VERSAO}: não foi possível criar a vista da janela.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            std::process::exit(1);
        }
        enviar1::<Id, ()>(janela, seletor("setContentView:"), vista);

        // Arrastar-e-soltar arquivo na janela: registrado na vista de
        // conteúdo e também na janela.
        let tipos_arrastar = novo("NSMutableArray");
        let tipo_arquivo = texto_ns("public.file-url");
        if !tipos_arrastar.is_null() && !tipo_arquivo.is_null() {
            enviar1::<Id, ()>(tipos_arrastar, seletor("addObject:"), tipo_arquivo);
            enviar1::<Id, ()>(vista, seletor("registerForDraggedTypes:"), tipos_arrastar);
            enviar1::<Id, ()>(janela, seletor("registerForDraggedTypes:"), tipos_arrastar);
        }
        if !tipos_arrastar.is_null() {
            enviar::<()>(tipos_arrastar, seletor("release"));
        }

        // Campo do .cue + botão Selecionar...
        rotulo(
            vista,
            "Arquivo .cue (arraste para cá ou selecione):",
            retangulo(16.0, 656.0, 500.0, 20.0),
            13.0,
            false,
            false,
        );
        let campo_cue = novo_com_quadro("NSTextField", retangulo(16.0, 624.0, 500.0, 26.0));
        let fonte_campo = fonte(13.0, false);
        if !fonte_campo.is_null() {
            enviar1::<Id, ()>(campo_cue, seletor("setFont:"), fonte_campo);
        }
        let dica_campo = texto_ns("Caminho do arquivo .cue");
        if !dica_campo.is_null() {
            enviar1::<Id, ()>(campo_cue, seletor("setPlaceholderString:"), dica_campo);
        }
        adicionar(vista, campo_cue, REDIM_LARGURA | REDIM_MARGEM_INFERIOR);
        let botao_selecionar = botao(
            vista,
            controle,
            "Selecionar...",
            retangulo(526.0, 624.0, 118.0, 26.0),
            None,
            Some("selecionar:"),
            0,
        );
        if !botao_selecionar.is_null() {
            // Ancorado à direita: sem a margem esquerda flexível, o
            // campo (que estica) passava por cima do botão ao
            // alargar a janela.
            enviar1::<usize, ()>(
                botao_selecionar,
                seletor("setAutoresizingMask:"),
                REDIM_MARGEM_ESQUERDA | REDIM_MARGEM_INFERIOR,
            );
        }

        // Formato de saída (caixa de grupo atrás dos radios).
        let caixa = novo_com_quadro("NSBox", retangulo(16.0, 484.0, 628.0, 86.0));
        let titulo_caixa = texto_ns("Formato de saída");
        if !titulo_caixa.is_null() {
            enviar1::<Id, ()>(caixa, seletor("setTitle:"), titulo_caixa);
        }
        enviar1::<isize, ()>(caixa, seletor("setTitlePosition:"), TITULO_NO_TOPO);
        adicionar(vista, caixa, REDIM_LARGURA | REDIM_MARGEM_INFERIOR);

        let radio_chd = botao(
            vista,
            controle,
            "CHD (disco completo, com áudio)",
            retangulo(32.0, 536.0, 300.0, 22.0),
            Some(BOTAO_RADIO),
            Some("formatoMudou:"),
            1,
        );
        enviar1::<isize, ()>(radio_chd, seletor("setState:"), ESTADO_LIGADO);
        let radio_iso = botao(
            vista,
            controle,
            "ISO (só dados, qualquer emulador)",
            retangulo(344.0, 536.0, 300.0, 22.0),
            Some(BOTAO_RADIO),
            Some("formatoMudou:"),
            2,
        );
        let radio_ambos = botao(
            vista,
            controle,
            "Os dois",
            retangulo(32.0, 506.0, 120.0, 22.0),
            Some(BOTAO_RADIO),
            Some("formatoMudou:"),
            3,
        );
        let sem_compressao = botao(
            vista,
            controle,
            "CHD sem compressão",
            retangulo(344.0, 506.0, 220.0, 22.0),
            Some(BOTAO_MARCAR),
            None,
            0,
        );
        enviar1::<isize, ()>(sem_compressao, seletor("setState:"), ESTADO_DESLIGADO);

        // Opções experimentais: nascem desligadas/no padrão estável.
        let caixa_experimental = novo_com_quadro("NSBox", retangulo(16.0, 344.0, 628.0, 128.0));
        let titulo_experimental = texto_ns("Opções experimentais (padrão: estável)");
        if !titulo_experimental.is_null() {
            enviar1::<Id, ()>(
                caixa_experimental,
                seletor("setTitle:"),
                titulo_experimental,
            );
        }
        enviar1::<isize, ()>(
            caixa_experimental,
            seletor("setTitlePosition:"),
            TITULO_NO_TOPO,
        );
        adicionar(
            vista,
            caixa_experimental,
            REDIM_LARGURA | REDIM_MARGEM_INFERIOR,
        );

        let audio_experimental = botao(
            vista,
            controle,
            "Experimental: aceitar WAVE/MP3 no CUE",
            retangulo(32.0, 438.0, 560.0, 22.0),
            Some(BOTAO_MARCAR),
            None,
            0,
        );
        enviar1::<isize, ()>(audio_experimental, seletor("setState:"), ESTADO_DESLIGADO);

        rotulo(
            vista,
            "Subcanal (experimental):",
            retangulo(32.0, 412.0, 180.0, 22.0),
            13.0,
            false,
            false,
        );
        let subcanal_preservar = botao(
            vista,
            controle,
            "Preservar (padrão)",
            retangulo(220.0, 412.0, 150.0, 22.0),
            Some(BOTAO_RADIO),
            Some("subcanalMudou:"),
            11,
        );
        enviar1::<isize, ()>(subcanal_preservar, seletor("setState:"), ESTADO_LIGADO);
        let subcanal_gerar = botao(
            vista,
            controle,
            "Gerar",
            retangulo(374.0, 412.0, 80.0, 22.0),
            Some(BOTAO_RADIO),
            Some("subcanalMudou:"),
            12,
        );
        let subcanal_descartar = botao(
            vista,
            controle,
            "Descartar",
            retangulo(458.0, 412.0, 112.0, 22.0),
            Some(BOTAO_RADIO),
            Some("subcanalMudou:"),
            13,
        );
        rotulo(
            vista,
            "Aviso: gerar cria subcanal sintético, não é o original do disco.",
            retangulo(32.0, 388.0, 596.0, 22.0),
            11.0,
            false,
            false,
        );

        rotulo(
            vista,
            "Setor ISO (experimental):",
            retangulo(32.0, 362.0, 180.0, 22.0),
            13.0,
            false,
            false,
        );
        let setor_2048 = botao(
            vista,
            controle,
            "2048 (padrão)",
            retangulo(220.0, 362.0, 140.0, 22.0),
            Some(BOTAO_RADIO),
            Some("setorIsoMudou:"),
            21,
        );
        enviar1::<isize, ()>(setor_2048, seletor("setState:"), ESTADO_LIGADO);
        let setor_2324 = botao(
            vista,
            controle,
            "2324",
            retangulo(364.0, 362.0, 80.0, 22.0),
            Some(BOTAO_RADIO),
            Some("setorIsoMudou:"),
            22,
        );
        let setor_2336 = botao(
            vista,
            controle,
            "2336",
            retangulo(448.0, 362.0, 80.0, 22.0),
            Some(BOTAO_RADIO),
            Some("setorIsoMudou:"),
            23,
        );

        // Converter, Sobre e barra de progresso.
        let botao_converter = botao(
            vista,
            controle,
            "Converter",
            retangulo(16.0, 300.0, 140.0, 34.0),
            None,
            Some("converter:"),
            0,
        );
        botao(
            vista,
            controle,
            "Sobre",
            retangulo(166.0, 300.0, 90.0, 34.0),
            None,
            Some("sobre:"),
            0,
        );
        let progresso =
            novo_com_quadro("NSProgressIndicator", retangulo(272.0, 307.0, 372.0, 20.0));
        enviar1::<isize, ()>(progresso, seletor("setStyle:"), PROGRESSO_BARRA);
        enviar1::<Bool, ()>(progresso, seletor("setIndeterminate:"), NAO);
        enviar1::<f64, ()>(progresso, seletor("setMinValue:"), 0.0);
        enviar1::<f64, ()>(progresso, seletor("setMaxValue:"), 100.0);
        enviar1::<f64, ()>(progresso, seletor("setDoubleValue:"), 0.0);
        adicionar(vista, progresso, REDIM_LARGURA | REDIM_MARGEM_INFERIOR);

        // Texto explicativo sobre o ISO, sempre visível.
        rotulo(
            vista,
            plataforma::TEXTO_ISO,
            retangulo(16.0, 246.0, 628.0, 44.0),
            11.0,
            false,
            true,
        );

        // Área de registro rolável.
        let rolagem = novo_com_quadro("NSScrollView", retangulo(16.0, 16.0, 628.0, 220.0));
        enviar1::<Bool, ()>(rolagem, seletor("setHasVerticalScroller:"), SIM);
        enviar1::<Bool, ()>(rolagem, seletor("setHasHorizontalScroller:"), NAO);
        enviar1::<isize, ()>(rolagem, seletor("setBorderType:"), BORDA_AFUNDADA);
        let registro = novo_com_quadro("NSTextView", retangulo(0.0, 0.0, 628.0, 220.0));
        enviar1::<Bool, ()>(registro, seletor("setEditable:"), NAO);
        enviar1::<Bool, ()>(registro, seletor("setSelectable:"), SIM);
        enviar1::<Bool, ()>(registro, seletor("setRichText:"), NAO);
        let fonte_mono: Id =
            enviar1::<f64, Id>(classe("NSFont"), seletor("userFixedPitchFontOfSize:"), 11.0);
        if !fonte_mono.is_null() {
            enviar1::<Id, ()>(registro, seletor("setFont:"), fonte_mono);
        }
        enviar1::<Tamanho, ()>(
            registro,
            seletor("setMinSize:"),
            Tamanho {
                largura: 0.0,
                altura: 0.0,
            },
        );
        enviar1::<Tamanho, ()>(
            registro,
            seletor("setMaxSize:"),
            Tamanho {
                largura: 10_000_000.0,
                altura: 10_000_000.0,
            },
        );
        enviar1::<Bool, ()>(registro, seletor("setVerticallyResizable:"), SIM);
        enviar1::<Bool, ()>(registro, seletor("setHorizontallyResizable:"), NAO);
        enviar1::<usize, ()>(
            registro,
            seletor("setAutoresizingMask:"),
            REDIM_LARGURA | REDIM_ALTURA,
        );
        let recipiente: Id = enviar(registro, seletor("textContainer"));
        if !recipiente.is_null() {
            enviar1::<Bool, ()>(recipiente, seletor("setWidthTracksTextView:"), SIM);
        }
        enviar1::<Id, ()>(rolagem, seletor("setDocumentView:"), registro);
        adicionar(vista, rolagem, REDIM_LARGURA | REDIM_ALTURA);

        {
            let mut estado = travar(&ESTADO);
            estado.campo_cue = campo_cue as usize;
            estado.radio_chd = radio_chd as usize;
            estado.radio_iso = radio_iso as usize;
            estado.radio_ambos = radio_ambos as usize;
            estado.sem_compressao = sem_compressao as usize;
            estado.audio_experimental = audio_experimental as usize;
            estado.subcanal_preservar = subcanal_preservar as usize;
            estado.subcanal_gerar = subcanal_gerar as usize;
            estado.subcanal_descartar = subcanal_descartar as usize;
            estado.setor_2048 = setor_2048 as usize;
            estado.setor_2324 = setor_2324 as usize;
            estado.setor_2336 = setor_2336 as usize;
            estado.botao_converter = botao_converter as usize;
            estado.botao_selecionar = botao_selecionar as usize;
            estado.progresso = progresso as usize;
            estado.registro = registro as usize;
        }

        if let Some(caminho) = &caminho_inicial {
            definir_campo(&caminho.to_string_lossy());
        }
        enviar::<()>(janela, seletor("center"));
        enviar1::<Id, ()>(janela, seletor("makeKeyAndOrderFront:"), NULO);
        enviar1::<Bool, ()>(aplicativo, seletor("activateIgnoringOtherApps:"), SIM);
        enviar::<()>(aplicativo, seletor("run"));

        enviar::<()>(pool, seletor("drain"));
    }
}
