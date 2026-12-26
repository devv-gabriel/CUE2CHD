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

use crate::conversao::{self, Formato};
use crate::plataforma;
use crate::{icone, NOME, VERSAO};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::Mutex;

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
    fn class_addMethod(classe: Id, metodo: Sel, implementacao: *const c_void, tipos: *const c_char) -> Bool;
    /// Declarado sem assinatura de propósito: nunca é chamado assim.
    /// Cada chamada converte este ponteiro para a assinatura exata do
    /// método (ver `enviar`, `enviar1`, ...), como exige o ABI arm64.
    fn objc_msgSend();
}

/// Envia mensagem sem argumentos: `[objeto metodo]`.
unsafe fn enviar<R>(objeto: Id, metodo: Sel) -> R {
    let funcao: extern "C" fn(Id, Sel) -> R =
        std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo)
}

/// Envia mensagem com um argumento: `[objeto metodo:a]`.
unsafe fn enviar1<A, R>(objeto: Id, metodo: Sel, a: A) -> R {
    let funcao: extern "C" fn(Id, Sel, A) -> R =
        std::mem::transmute(objc_msgSend as *const ());
    funcao(objeto, metodo, a)
}

/// Envia mensagem com dois argumentos.
unsafe fn enviar2<A, B, R>(objeto: Id, metodo: Sel, a: A, b: B) -> R {
    let funcao: extern "C" fn(Id, Sel, A, B) -> R =
        std::mem::transmute(objc_msgSend as *const ());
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
    let nome_c = CString::new(nome).unwrap();
    unsafe { objc_getClass(nome_c.as_ptr()) }
}

fn seletor(nome: &str) -> Sel {
    let nome_c = CString::new(nome).unwrap();
    unsafe { sel_registerName(nome_c.as_ptr()) }
}

/// `NSString` autoreleased a partir de texto Rust (UTF-8).
fn texto_ns(texto: &str) -> Id {
    let texto_c = CString::new(texto).unwrap_or_else(|_| CString::new("").unwrap());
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
    botao_converter: usize,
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
    botao_converter: 0,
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

/// Enfileira um evento e acorda a thread principal. Chamado só pela
/// thread de conversão, que não pode tocar o AppKit diretamente — a
/// única chamada Objective-C aqui é o aviso, que é seguro entre threads.
fn enfileirar(evento: Evento) {
    FILA.lock().unwrap().push(evento);
    let controle = ESTADO.lock().unwrap().controle;
    if controle == 0 {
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

fn converter_em_segundo_plano(cue: PathBuf, formato: Formato, sem_compressao: bool) {
    std::thread::spawn(move || {
        let mut ultimo_porcento: i64 = -1;
        let mut progresso = |feito: u64, total: u64| {
            let porcento = if total == 0 {
                100
            } else {
                (feito * 100 / total) as i64
            };
            // Só avisa quando o porcento muda, para não inundar a fila.
            if porcento != ultimo_porcento {
                ultimo_porcento = porcento;
                enfileirar(Evento::Progresso(porcento as f64));
            }
        };
        let mut registrar = |linha: String| enfileirar(Evento::Linha(linha));
        if let Err(erro) = conversao::converter(
            &cue,
            formato,
            sem_compressao,
            &mut registrar,
            &mut progresso,
        ) {
            enfileirar(Evento::Linha(format!("ERRO: {erro}")));
        }
        enfileirar(Evento::Fim);
    });
}

// ---------------------------------------------------------------------
// Ajudantes de interface (sempre na thread principal)
// ---------------------------------------------------------------------

fn alerta(titulo: &str, mensagem: &str) {
    unsafe {
        let alerta = novo("NSAlert");
        enviar1::<Id, ()>(alerta, seletor("setMessageText:"), texto_ns(titulo));
        enviar1::<Id, ()>(
            alerta,
            seletor("setInformativeText:"),
            texto_ns(mensagem),
        );
        enviar1::<Id, Id>(alerta, seletor("addButtonWithTitle:"), texto_ns("OK"));
        enviar::<isize>(alerta, seletor("runModal"));
        enviar::<()>(alerta, seletor("release"));
    }
}

fn definir_campo(caminho: &str) {
    let campo = ESTADO.lock().unwrap().campo_cue;
    if campo != 0 {
        unsafe {
            enviar1::<Id, ()>(campo as Id, seletor("setStringValue:"), texto_ns(caminho));
        }
    }
}

fn marcado(controle: usize) -> bool {
    controle != 0
        && unsafe { enviar::<isize>(controle as Id, seletor("state")) } == ESTADO_LIGADO
}

// ---------------------------------------------------------------------
// Métodos da classe de controle (target-action e delegados)
// ---------------------------------------------------------------------

extern "C" fn acao_selecionar(_eu: Id, _metodo: Sel, _remetente: Id) {
    unsafe {
        let painel: Id = enviar(classe("NSOpenPanel"), seletor("openPanel"));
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
        enviar1::<Id, ()>(tipos, seletor("addObject:"), texto_ns("cue"));
        enviar1::<Id, ()>(tipos, seletor("addObject:"), texto_ns("CUE"));
        enviar1::<Id, ()>(painel, seletor("setAllowedFileTypes:"), tipos);
        enviar::<()>(tipos, seletor("release"));

        if enviar::<isize>(painel, seletor("runModal")) == RESPOSTA_OK {
            let url: Id = enviar(painel, seletor("URL"));
            if !url.is_null() {
                let caminho: Id = enviar(url, seletor("path"));
                definir_campo(&texto_de_ns(caminho));
            }
        }
    }
}

extern "C" fn acao_sobre(_eu: Id, _metodo: Sel, _remetente: Id) {
    alerta(
        &format!("Sobre o {NOME}"),
        &plataforma::texto_sobre(),
    );
}

/// Radios: a exclusividade é feita à mão pela etiqueta do remetente,
/// sem depender do agrupamento automático do AppKit.
extern "C" fn acao_formato(_eu: Id, _metodo: Sel, remetente: Id) {
    let etiqueta = unsafe { enviar::<isize>(remetente, seletor("tag")) };
    let (chd, iso, ambos) = {
        let estado = ESTADO.lock().unwrap();
        (estado.radio_chd, estado.radio_iso, estado.radio_ambos)
    };
    for (radio, valor) in [(chd, 1), (iso, 2), (ambos, 3)] {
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

extern "C" fn acao_converter(_eu: Id, _metodo: Sel, _remetente: Id) {
    let (campo, radio_iso, radio_ambos, sem_compressao_caixa, botao, progresso) = {
        let mut estado = ESTADO.lock().unwrap();
        if estado.convertendo {
            return;
        }
        estado.convertendo = true;
        (
            estado.campo_cue,
            estado.radio_iso,
            estado.radio_ambos,
            estado.sem_compressao,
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
    if caminho.trim().is_empty() {
        ESTADO.lock().unwrap().convertendo = false;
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
    unsafe {
        if botao != 0 {
            enviar1::<Bool, ()>(botao as Id, seletor("setEnabled:"), NAO);
        }
        if progresso != 0 {
            enviar1::<f64, ()>(progresso as Id, seletor("setDoubleValue:"), 0.0);
        }
    }
    converter_em_segundo_plano(
        PathBuf::from(caminho.trim()),
        formato,
        sem_compressao,
    );
}

/// Drena a fila de eventos da conversão. Roda na thread principal,
/// chamada via `performSelectorOnMainThread:...`.
extern "C" fn atualizar_interface(_eu: Id, _metodo: Sel, _objeto: Id) {
    let eventos: Vec<Evento> = FILA.lock().unwrap().drain(..).collect();
    if eventos.is_empty() {
        return;
    }
    let (progresso, registro, botao) = {
        let estado = ESTADO.lock().unwrap();
        (
            estado.progresso,
            estado.registro,
            estado.botao_converter,
        )
    };
    let mut registro_mudou = false;
    for evento in eventos {
        match evento {
            Evento::Linha(linha) => {
                let mut estado = ESTADO.lock().unwrap();
                estado.texto_registro.push_str(&linha);
                estado.texto_registro.push('\n');
                registro_mudou = true;
            }
            Evento::Progresso(porcento) => {
                if progresso != 0 {
                    unsafe {
                        enviar1::<f64, ()>(
                            progresso as Id,
                            seletor("setDoubleValue:"),
                            porcento,
                        );
                    }
                }
            }
            Evento::Fim => {
                ESTADO.lock().unwrap().convertendo = false;
                if botao != 0 {
                    unsafe {
                        enviar1::<Bool, ()>(botao as Id, seletor("setEnabled:"), SIM);
                    }
                }
            }
        }
    }
    if registro_mudou && registro != 0 {
        let texto = ESTADO.lock().unwrap().texto_registro.clone();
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
    SIM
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
        !tipos.is_null()
            && enviar1::<Id, Bool>(
                tipos,
                seletor("containsObject:"),
                texto_ns("public.file-url"),
            ) == SIM
    }
}

extern "C" fn arrastar_entrou(_eu: Id, _metodo: Sel, remetente: Id) -> usize {
    if arrastar_tem_arquivo(remetente) {
        ARRASTAR_COPIAR
    } else {
        0 // NSDragOperationNone
    }
}

extern "C" fn arrastar_preparar(_eu: Id, _metodo: Sel, remetente: Id) -> Bool {
    if arrastar_tem_arquivo(remetente) {
        SIM
    } else {
        NAO
    }
}

extern "C" fn arrastar_soltou(_eu: Id, _metodo: Sel, remetente: Id) -> Bool {
    unsafe {
        let area: Id = enviar(remetente, seletor("draggingPasteboard"));
        if area.is_null() {
            return NAO;
        }
        // Caminho moderno: ler objetos NSURL da área de transferência.
        let classes: Id = enviar1::<Id, Id>(
            classe("NSArray"),
            seletor("arrayWithObject:"),
            classe("NSURL"),
        );
        let urls: Id = enviar2::<Id, Id, Id>(
            area,
            seletor("readObjectsForClasses:options:"),
            classes,
            NULO,
        );
        if !urls.is_null() && enviar::<usize>(urls, seletor("count")) > 0 {
            let url: Id = enviar1::<usize, Id>(urls, seletor("objectAtIndex:"), 0);
            let caminho: Id = enviar(url, seletor("path"));
            let caminho = texto_de_ns(caminho);
            if !caminho.is_empty() {
                definir_campo(&caminho);
                return SIM;
            }
        }
        // Reserva: a URL do arquivo como texto ("public.file-url").
        let texto_url: Id = enviar1::<Id, Id>(
            area,
            seletor("stringForType:"),
            texto_ns("public.file-url"),
        );
        if !texto_url.is_null() {
            let url: Id = enviar1::<Id, Id>(
                classe("NSURL"),
                seletor("URLWithString:"),
                texto_url,
            );
            if !url.is_null() {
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
fn criar_classe(
    nome: &str,
    superclasse: &str,
    metodos: &[(&str, usize, &str)],
) -> Id {
    unsafe {
        let nome_c = CString::new(nome).unwrap();
        let mut classe_nova = objc_allocateClassPair(
            classe(superclasse),
            nome_c.as_ptr(),
            0,
        );
        if classe_nova.is_null() {
            // Já existe (não deve acontecer num processo novo).
            classe_nova = objc_getClass(nome_c.as_ptr());
            return classe_nova;
        }
        for (nome_metodo, funcao, tipos) in metodos {
            let tipos_c = CString::new(*tipos).unwrap();
            class_addMethod(
                classe_nova,
                seletor(nome_metodo),
                *funcao as *const c_void,
                tipos_c.as_ptr(),
            );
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
    unsafe {
        if mascara != 0 {
            enviar1::<usize, ()>(filho, seletor("setAutoresizingMask:"), mascara);
        }
        enviar1::<Id, ()>(pai, seletor("addSubview:"), filho);
    }
}

/// Rótulo de texto (`NSTextField` não editável, sem moldura).
fn rotulo(pai: Id, texto: &str, quadro: Retangulo, tamanho_fonte: f64, negrito: bool, quebrar: bool) {
    unsafe {
        let campo: Id = enviar1::<Id, Id>(
            classe("NSTextField"),
            seletor("labelWithString:"),
            texto_ns(texto),
        );
        enviar1::<Retangulo, ()>(campo, seletor("setFrame:"), quadro);
        enviar1::<Id, ()>(campo, seletor("setFont:"), fonte(tamanho_fonte, negrito));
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
        enviar1::<Id, ()>(botao, seletor("setTitle:"), texto_ns(titulo));
        enviar1::<Id, ()>(botao, seletor("setFont:"), fonte(13.0, false));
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
                enviar1::<Id, ()>(menu, seletor("addItem:"), *item);
            }
            menu
        };
        let separador: Id = enviar(classe("NSMenuItem"), seletor("separatorItem"));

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
                separador,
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

pub fn executar() {
    unsafe {
        let pool = novo("NSAutoreleasePool");

        let aplicativo: Id = enviar(classe("NSApplication"), seletor("sharedApplication"));
        enviar1::<isize, Bool>(
            aplicativo,
            seletor("setActivationPolicy:"),
            POLITICA_REGULAR,
        );

        // Classes criadas em tempo de execução: controle (target-action
        // e delegados), vista de conteúdo e janela (arrastar-e-soltar).
        let metodos_arrastar: [(&str, usize, &str); 3] = [
            ("draggingEntered:", arrastar_entrou as *const () as usize, "Q@:@"),
            ("prepareForDragOperation:", arrastar_preparar as *const () as usize, "B@:@"),
            ("performDragOperation:", arrastar_soltou as *const () as usize, "B@:@"),
        ];
        let classe_controle = criar_classe(
            "Cue2ChdControle",
            "NSObject",
            &[
                ("selecionar:", acao_selecionar as *const () as usize, "v@:@"),
                ("sobre:", acao_sobre as *const () as usize, "v@:@"),
                ("formatoMudou:", acao_formato as *const () as usize, "v@:@"),
                ("converter:", acao_converter as *const () as usize, "v@:@"),
                ("atualizarInterface:", atualizar_interface as *const () as usize, "v@:@"),
                (
                    "applicationShouldTerminateAfterLastWindowClosed:",
                    encerrar_sem_janelas as *const () as usize,
                    "B@:@",
                ),
            ],
        );
        let classe_vista = criar_classe("Cue2ChdVista", "NSView", &metodos_arrastar);
        let classe_janela = criar_classe("Cue2ChdJanela", "NSWindow", &metodos_arrastar);

        let controle: Id = enviar(classe_controle, seletor("alloc"));
        let controle: Id = enviar(controle, seletor("init"));
        ESTADO.lock().unwrap().controle = controle as usize;
        enviar1::<Id, ()>(aplicativo, seletor("setDelegate:"), controle);
        // Ícone oficial (PNG embutido) no Dock e na janela.
        {
            let dados: Id = enviar2::<*const u8, usize, Id>(
                classe("NSData"),
                seletor("dataWithBytes:length:"),
                icone::ICONE_256_PNG.as_ptr(),
                icone::ICONE_256_PNG.len(),
            );
            let imagem: Id = enviar(classe("NSImage"), seletor("alloc"));
            let imagem: Id = enviar1::<Id, Id>(imagem, seletor("initWithData:"), dados);
            if !imagem.is_null() {
                enviar1::<Id, ()>(aplicativo, seletor("setApplicationIconImage:"), imagem);
            }
        }
        montar_menu(aplicativo, controle);

        // Janela (origem das coordenadas no canto inferior esquerdo).
        let quadro_janela = retangulo(0.0, 0.0, 660.0, 560.0);
        let janela: Id = enviar(classe_janela, seletor("alloc"));
        let janela: Id = enviar4::<Retangulo, usize, usize, Bool, Id>(
            janela,
            seletor("initWithContentRect:styleMask:backing:defer:"),
            quadro_janela,
            ESTILO_TITULO | ESTILO_FECHAR | ESTILO_MINIMIZAR | ESTILO_REDIMENSIONAR,
            FUNDO_BUFFERIZADO,
            NAO,
        );
        enviar1::<Id, ()>(
            janela,
            seletor("setTitle:"),
            texto_ns(&format!("{NOME} {VERSAO} — CUE/BIN para CHD e ISO")),
        );
        enviar1::<Tamanho, ()>(
            janela,
            seletor("setMinSize:"),
            Tamanho {
                largura: 560.0,
                altura: 480.0,
            },
        );
        enviar1::<Bool, ()>(janela, seletor("setReleasedWhenClosed:"), NAO);
        enviar1::<Id, ()>(janela, seletor("setDelegate:"), controle);

        let vista: Id = enviar(classe_vista, seletor("alloc"));
        let vista: Id = enviar1::<Retangulo, Id>(vista, seletor("initWithFrame:"), quadro_janela);
        enviar1::<Id, ()>(janela, seletor("setContentView:"), vista);

        // Arrastar-e-soltar arquivo na janela: registrado na vista de
        // conteúdo e também na janela.
        let tipos_arrastar = novo("NSMutableArray");
        enviar1::<Id, ()>(
            tipos_arrastar,
            seletor("addObject:"),
            texto_ns("public.file-url"),
        );
        enviar1::<Id, ()>(
            vista,
            seletor("registerForDraggedTypes:"),
            tipos_arrastar,
        );
        enviar1::<Id, ()>(
            janela,
            seletor("registerForDraggedTypes:"),
            tipos_arrastar,
        );
        enviar::<()>(tipos_arrastar, seletor("release"));

        // Campo do .cue + botão Selecionar...
        rotulo(
            vista,
            "Arquivo .cue (arraste para cá ou selecione):",
            retangulo(16.0, 516.0, 500.0, 20.0),
            13.0,
            false,
            false,
        );
        let campo_cue = novo_com_quadro("NSTextField", retangulo(16.0, 484.0, 500.0, 26.0));
        enviar1::<Id, ()>(campo_cue, seletor("setFont:"), fonte(13.0, false));
        enviar1::<Id, ()>(
            campo_cue,
            seletor("setPlaceholderString:"),
            texto_ns("Caminho do arquivo .cue"),
        );
        adicionar(vista, campo_cue, REDIM_LARGURA | REDIM_MARGEM_INFERIOR);
        botao(
            vista,
            controle,
            "Selecionar...",
            retangulo(526.0, 484.0, 118.0, 26.0),
            None,
            Some("selecionar:"),
            0,
        );

        // Formato de saída (caixa de grupo atrás dos radios).
        let caixa = novo_com_quadro("NSBox", retangulo(16.0, 344.0, 628.0, 86.0));
        enviar1::<Id, ()>(
            caixa,
            seletor("setTitle:"),
            texto_ns("Formato de saída"),
        );
        enviar1::<isize, ()>(caixa, seletor("setTitlePosition:"), TITULO_NO_TOPO);
        adicionar(vista, caixa, REDIM_LARGURA | REDIM_MARGEM_INFERIOR);

        let radio_chd = botao(
            vista,
            controle,
            "CHD (disco completo, com áudio)",
            retangulo(32.0, 396.0, 300.0, 22.0),
            Some(BOTAO_RADIO),
            Some("formatoMudou:"),
            1,
        );
        enviar1::<isize, ()>(radio_chd, seletor("setState:"), ESTADO_LIGADO);
        let radio_iso = botao(
            vista,
            controle,
            "ISO (só dados, qualquer emulador)",
            retangulo(344.0, 396.0, 300.0, 22.0),
            Some(BOTAO_RADIO),
            Some("formatoMudou:"),
            2,
        );
        let radio_ambos = botao(
            vista,
            controle,
            "Os dois",
            retangulo(32.0, 366.0, 120.0, 22.0),
            Some(BOTAO_RADIO),
            Some("formatoMudou:"),
            3,
        );
        let sem_compressao = botao(
            vista,
            controle,
            "CHD sem compressão",
            retangulo(344.0, 366.0, 220.0, 22.0),
            Some(BOTAO_MARCAR),
            None,
            0,
        );
        enviar1::<isize, ()>(sem_compressao, seletor("setState:"), ESTADO_DESLIGADO);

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
        let progresso = novo_com_quadro(
            "NSProgressIndicator",
            retangulo(272.0, 307.0, 372.0, 20.0),
        );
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
        let rolagem = novo_com_quadro(
            "NSScrollView",
            retangulo(16.0, 16.0, 628.0, 220.0),
        );
        enviar1::<Bool, ()>(rolagem, seletor("setHasVerticalScroller:"), SIM);
        enviar1::<Bool, ()>(rolagem, seletor("setHasHorizontalScroller:"), NAO);
        enviar1::<isize, ()>(rolagem, seletor("setBorderType:"), BORDA_AFUNDADA);
        let registro = novo_com_quadro(
            "NSTextView",
            retangulo(0.0, 0.0, 628.0, 220.0),
        );
        enviar1::<Bool, ()>(registro, seletor("setEditable:"), NAO);
        enviar1::<Bool, ()>(registro, seletor("setSelectable:"), SIM);
        enviar1::<Bool, ()>(registro, seletor("setRichText:"), NAO);
        let fonte_mono: Id = enviar1::<f64, Id>(
            classe("NSFont"),
            seletor("userFixedPitchFontOfSize:"),
            11.0,
        );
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
            let mut estado = ESTADO.lock().unwrap();
            estado.campo_cue = campo_cue as usize;
            estado.radio_chd = radio_chd as usize;
            estado.radio_iso = radio_iso as usize;
            estado.radio_ambos = radio_ambos as usize;
            estado.sem_compressao = sem_compressao as usize;
            estado.botao_converter = botao_converter as usize;
            estado.progresso = progresso as usize;
            estado.registro = registro as usize;
        }

        enviar::<()>(janela, seletor("center"));
        enviar1::<Id, ()>(janela, seletor("makeKeyAndOrderFront:"), NULO);
        enviar1::<Bool, ()>(aplicativo, seletor("activateIgnoringOtherApps:"), SIM);
        enviar::<()>(aplicativo, seletor("run"));

        enviar::<()>(pool, seletor("drain"));
    }
}
