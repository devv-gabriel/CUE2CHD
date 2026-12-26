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

//! GUI nativa do Linux: janela X11 escrita à mão sobre a libX11 do sistema
//! (FFI direto, sem biblioteca gráfica externa, sem crate).
//! Versão-sistema: Linux — GUI nativa X11 (executável único cue2chd) + CLI completa
//! (cue2chd). Em sessão Wayland ela roda via XWayland; sem servidor X
//! (Wayland puro sem XWayland, ou sem tela), avisa e aponta para a CLI.

use crate::conversao::{self, Formato, OpcoesConversao};
use crate::disco::ModoSubcanal;
use crate::iso::TamanhoSetorIso;
use crate::plataforma;
use crate::{icone, NOME, VERSAO};
use std::ffi::{CString, OsStr, OsString};
use std::os::raw::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

type Display = c_void;
type Window = c_ulong;
type Atom = c_ulong;
type Gc = *mut c_void;
type Fonte = *mut c_void;

const EXPOSURE_MASK: c_long = 1 << 15;
const KEY_PRESS_MASK: c_long = 1 << 0;
const BUTTON_PRESS_MASK: c_long = 1 << 2;
const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
const PROPERTY_CHANGE_MASK: c_long = 1 << 22;

const EV_KEY_PRESS: c_int = 2;
const EV_BUTTON_PRESS: c_int = 4;
const EV_EXPOSE: c_int = 12;
const EV_CONFIGURE: c_int = 22;
const EV_CLIENT_MESSAGE: c_int = 33;
const EV_SELECTION_NOTIFY: c_int = 31;

const PROP_MODE_REPLACE: c_int = 0;
const XA_ATOM: Atom = 4;
const XA_CARDINAL: Atom = 6;
const XA_STRING: Atom = 31;
const CURRENT_TIME: c_ulong = 0;
/// Teto do caminho guardado (bytes): caminho válido no Linux tem no
/// máximo 4096 bytes; acima disso é colagem/arrasto malformado e só
/// serviria para travar o desenho da janela.
const TETO_CAMINHO: usize = 16_384;
/// Teto de linhas do registro mantidas (só o fim é visível).
const TETO_REGISTRO: usize = 500;
/// Rodapé da tela principal: cabe na largura mínima da janela.
const RODAPE: &str = "Versão-sistema: Linux — GUI nativa X11 (Wayland via XWayland) + CLI completa";

#[repr(C)]
#[derive(Clone, Copy)]
struct XColor {
    pixel: c_ulong,
    red: u16,
    green: u16,
    blue: u16,
    flags: c_char,
    pad: c_char,
}

/// Começo do `XFontStruct`: só interessam os dois primeiros campos.
/// O deslocamento do `fid` depende do tamanho do ponteiro (8 em
/// 64 bits, 4 em 32 bits) — declarar a estrutura evita ler o campo
/// errado em sistemas de 32 bits.
#[repr(C)]
struct EstruturaFonte {
    _extensoes: *mut c_void,
    id: c_ulong,
}

#[repr(C)]
struct DicasTamanho {
    flags: c_long,
    x: c_int,
    y: c_int,
    largura: c_int,
    altura: c_int,
    largura_min: c_int,
    altura_min: c_int,
    largura_max: c_int,
    altura_max: c_int,
    passo_largura: c_int,
    passo_altura: c_int,
    aspecto_min_x: c_int,
    aspecto_min_y: c_int,
    aspecto_max_x: c_int,
    aspecto_max_y: c_int,
    largura_base: c_int,
    altura_base: c_int,
    gravidade: c_int,
}

#[repr(C)]
struct DicaClasse {
    nome: *mut c_char,
    classe: *mut c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventoBotao {
    tipo: c_int,
    _pad: c_int,
    serial: c_ulong,
    send_event: c_int,
    _pad2: c_int,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventoTecla {
    tipo: c_int,
    _pad: c_int,
    serial: c_ulong,
    send_event: c_int,
    _pad2: c_int,
    display: *mut Display,
    window: Window,
    root: Window,
    subwindow: Window,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    keycode: c_uint,
    same_screen: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventoCliente {
    tipo: c_int,
    _pad: c_int,
    serial: c_ulong,
    send_event: c_int,
    _pad2: c_int,
    display: *mut Display,
    window: Window,
    message_type: Atom,
    format: c_int,
    _pad3: c_int,
    data: [c_long; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventoSelecao {
    tipo: c_int,
    _pad: c_int,
    serial: c_ulong,
    send_event: c_int,
    _pad2: c_int,
    display: *mut Display,
    requestor: Window,
    selection: Atom,
    target: Atom,
    property: Atom,
    time: c_ulong,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventoConfigura {
    tipo: c_int,
    _pad: c_int,
    serial: c_ulong,
    send_event: c_int,
    _pad2: c_int,
    display: *mut Display,
    event: Window,
    window: Window,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    above: Window,
    override_redirect: c_int,
}

#[repr(C)]
union Evento {
    tipo: c_int,
    botao: EventoBotao,
    tecla: EventoTecla,
    cliente: EventoCliente,
    selecao: EventoSelecao,
    configura: EventoConfigura,
    _bytes: [c_long; 24],
}

#[link(name = "X11")]
extern "C" {
    fn XOpenDisplay(nome: *const c_char) -> *mut Display;
    fn XCloseDisplay(display: *mut Display) -> c_int;
    fn XDefaultScreen(display: *mut Display) -> c_int;
    fn XRootWindow(display: *mut Display, tela: c_int) -> Window;
    fn XDefaultColormap(display: *mut Display, tela: c_int) -> c_ulong;
    fn XBlackPixel(display: *mut Display, tela: c_int) -> c_ulong;
    fn XWhitePixel(display: *mut Display, tela: c_int) -> c_ulong;
    fn XCreateSimpleWindow(
        display: *mut Display,
        pai: Window,
        x: c_int,
        y: c_int,
        largura: c_uint,
        altura: c_uint,
        borda: c_uint,
        pixel_borda: c_ulong,
        pixel_fundo: c_ulong,
    ) -> Window;
    fn XSelectInput(display: *mut Display, janela: Window, mascara: c_long) -> c_int;
    fn XMapWindow(display: *mut Display, janela: Window) -> c_int;
    fn XStoreName(display: *mut Display, janela: Window, nome: *const c_char) -> c_int;
    fn XCreateGC(
        display: *mut Display,
        drawable: Window,
        mascara: c_ulong,
        valores: *mut c_void,
    ) -> Gc;
    fn XSetForeground(display: *mut Display, gc: Gc, pixel: c_ulong) -> c_int;
    fn XSetFont(display: *mut Display, gc: Gc, fonte: c_ulong) -> c_int;
    fn XLoadQueryFont(display: *mut Display, nome: *const c_char) -> Fonte;
    fn XTextWidth(fonte: Fonte, texto: *const c_char, tamanho: c_int) -> c_int;
    fn XDrawString(
        display: *mut Display,
        drawable: Window,
        gc: Gc,
        x: c_int,
        y: c_int,
        texto: *const c_char,
        tamanho: c_int,
    ) -> c_int;
    fn XFillRectangle(
        display: *mut Display,
        drawable: Window,
        gc: Gc,
        x: c_int,
        y: c_int,
        largura: c_uint,
        altura: c_uint,
    ) -> c_int;
    fn XDrawRectangle(
        display: *mut Display,
        drawable: Window,
        gc: Gc,
        x: c_int,
        y: c_int,
        largura: c_uint,
        altura: c_uint,
    ) -> c_int;
    fn XClearWindow(display: *mut Display, janela: Window) -> c_int;
    fn XFlush(display: *mut Display) -> c_int;
    fn XPending(display: *mut Display) -> c_int;
    fn XNextEvent(display: *mut Display, evento: *mut Evento) -> c_int;
    fn XInternAtom(display: *mut Display, nome: *const c_char, so_existente: c_int) -> Atom;
    fn XSetWMProtocols(
        display: *mut Display,
        janela: Window,
        protocolos: *mut Atom,
        n: c_int,
    ) -> c_int;
    fn XChangeProperty(
        display: *mut Display,
        janela: Window,
        propriedade: Atom,
        tipo: Atom,
        formato: c_int,
        modo: c_int,
        dados: *const c_uchar,
        quantidade: c_int,
    ) -> c_int;
    fn XGetWindowProperty(
        display: *mut Display,
        janela: Window,
        propriedade: Atom,
        deslocamento: c_long,
        tamanho: c_long,
        apagar: c_int,
        tipo_esperado: Atom,
        tipo_real: *mut Atom,
        formato_real: *mut c_int,
        itens: *mut c_ulong,
        restantes: *mut c_ulong,
        dados: *mut *mut c_uchar,
    ) -> c_int;
    fn XConvertSelection(
        display: *mut Display,
        selecao: Atom,
        alvo: Atom,
        propriedade: Atom,
        solicitante: Window,
        tempo: c_ulong,
    ) -> c_int;
    fn XSendEvent(
        display: *mut Display,
        janela: Window,
        propagar: c_int,
        mascara: c_long,
        evento: *mut Evento,
    ) -> c_int;
    fn XLookupString(
        evento: *mut EventoTecla,
        buffer: *mut c_char,
        tamanho: c_int,
        keysym: *mut c_ulong,
        compor: *mut c_void,
    ) -> c_int;
    fn XAllocColor(display: *mut Display, mapa: c_ulong, cor: *mut XColor) -> c_int;
    fn XFree(dados: *mut c_void) -> c_int;
    fn XSetErrorHandler(
        tratador: Option<extern "C" fn(*mut Display, *mut c_void) -> c_int>,
    ) -> *mut c_void;
    fn XFreeFont(display: *mut Display, fonte: Fonte) -> c_int;
    fn XFreeGC(display: *mut Display, gc: Gc) -> c_int;
    fn XSetWMNormalHints(display: *mut Display, janela: Window, dicas: *mut DicasTamanho);
    fn XSetClassHint(display: *mut Display, janela: Window, dica: *mut DicaClasse);
}

/// Tratador de erros do X: o padrão da libX11 imprime o erro e encerra
/// o processo. Erros como `BadWindow` são esperados aqui (ex.: avisar
/// o fim do arrastar-e-soltar para uma janela de origem que já fechou)
/// e não podem matar a GUI — ainda menos no meio de uma conversão.
extern "C" fn ignorar_erro_x(_display: *mut Display, _erro: *mut c_void) -> c_int {
    0
}

#[derive(Clone, Copy, PartialEq)]
struct Retangulo {
    x: i32,
    y: i32,
    largura: i32,
    altura: i32,
}

impl Retangulo {
    fn contem(&self, x: i32, y: i32) -> bool {
        x >= self.x
            && x < self.x.saturating_add(self.largura)
            && y >= self.y
            && y < self.y.saturating_add(self.altura)
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Tela {
    Principal,
    Selecionando,
    Sobre,
}

enum Mensagem {
    Linha(String),
    Progresso(u64, u64),
    Fim,
}

struct Estado {
    /// Caminho em bytes crus: nomes no Linux podem não ser UTF-8
    /// válido, e guardar como `String` (com perdas) apontaria para
    /// outro arquivo. Para desenhar, usa-se a versão com perdas.
    caminho: Vec<u8>,
    formato: Formato,
    sem_compressao: bool,
    /// Experimentais: nascem desligadas/no padrão estável.
    aceitar_audio_experimental: bool,
    subcanal: ModoSubcanal,
    setor_iso: TamanhoSetorIso,
    convertendo: bool,
    porcento: u64,
    registro: Vec<String>,
    tela: Tela,
    pasta: PathBuf,
    entradas: Vec<(Vec<u8>, bool)>,
    rolagem: usize,
    largura: i32,
    altura: i32,
    receptor: Option<Receiver<Mensagem>>,
    /// Colar já tentou o alvo antigo (XA_STRING) nesta tentativa.
    colar_tentou_string: bool,
}

struct Atomo {
    wm_protocols: Atom,
    wm_delete: Atom,
    net_wm_name: Atom,
    xdnd_aware: Atom,
    xdnd_enter: Atom,
    xdnd_position: Atom,
    xdnd_status: Atom,
    xdnd_leave: Atom,
    xdnd_drop: Atom,
    xdnd_finished: Atom,
    xdnd_selection: Atom,
    xdnd_action_copy: Atom,
    uri_list: Atom,
    utf8: Atom,
    clipboard: Atom,
    incr: Atom,
    propriedade_soltar: Atom,
    propriedade_colar: Atom,
}

struct Janela {
    display: *mut Display,
    janela: Window,
    gc: Gc,
    fonte: Fonte,
    preto: c_ulong,
    branco: c_ulong,
    fundo: c_ulong,
    botao: c_ulong,
    destaque: c_ulong,
    cinza: c_ulong,
    atomos: Atomo,
    origem_arrasto: Window,
}

fn cstr(texto: &str) -> CString {
    // NUL no meio (não acontece nos textos fixos daqui) vira texto
    // vazio, nunca pânico.
    CString::new(texto).unwrap_or_default()
}

/// Texto para XDrawString: Latin-1 (acentos do português cabem), resto '?'.
/// Caracteres de controle (tab, retorno etc. vindos de caminho/registro)
/// também viram '?', para não desenhar glifos de controle da fonte.
fn latin1(texto: &str) -> Vec<u8> {
    texto
        .chars()
        .map(|c| match c {
            '—' | '–' => b'-',
            '…' => b'.',
            '“' | '”' => b'"',
            '‘' | '’' => b'\'',
            c if c.is_control() => b'?',
            c if (c as u32) < 256 => c as u8,
            _ => b'?',
        })
        .collect()
}

/// Caminho em bytes, cortado no teto de segurança.
fn limitar_caminho(mut caminho: Vec<u8>) -> Vec<u8> {
    caminho.truncate(TETO_CAMINHO);
    caminho
}

/// Acrescenta linha ao registro mantendo só o fim (é só o que cabe na
/// tela) e cortando linha absurdamente longa.
fn empurrar_registro(registro: &mut Vec<String>, mut linha: String) {
    const TETO_LINHA: usize = 8_192;
    if linha.len() > TETO_LINHA {
        let mut corte = TETO_LINHA;
        while !linha.is_char_boundary(corte) {
            corte -= 1;
        }
        linha.truncate(corte);
        linha.push_str("...");
    }
    registro.push(linha);
    if registro.len() > TETO_REGISTRO {
        let excesso = registro.len() - TETO_REGISTRO;
        registro.drain(..excesso);
    }
}

impl Janela {
    fn cor(&self, vermelho: u16, verde: u16, azul: u16) -> c_ulong {
        let tela = unsafe { XDefaultScreen(self.display) };
        let mut cor = XColor {
            pixel: 0,
            red: vermelho,
            green: verde,
            blue: azul,
            flags: 7,
            pad: 0,
        };
        let ok =
            unsafe { XAllocColor(self.display, XDefaultColormap(self.display, tela), &mut cor) };
        if ok != 0 {
            cor.pixel
        } else {
            self.preto
        }
    }

    fn largura_texto(&self, texto: &str) -> i32 {
        let bytes = latin1(texto);
        // O tamanho vai para a libX11 como c_int: texto gigante não
        // pode virar tamanho negativo por transbordo da conversão.
        let tamanho = bytes.len().min(100_000) as c_int;
        if self.fonte.is_null() {
            return tamanho.saturating_mul(7);
        }
        unsafe { XTextWidth(self.fonte, bytes.as_ptr() as *const c_char, tamanho) }
    }

    fn texto(&self, x: i32, y: i32, texto: &str, cor: c_ulong) {
        let bytes = latin1(texto);
        let tamanho = bytes.len().min(100_000) as c_int;
        unsafe {
            XSetForeground(self.display, self.gc, cor);
            XDrawString(
                self.display,
                self.janela,
                self.gc,
                x,
                y,
                bytes.as_ptr() as *const c_char,
                tamanho,
            );
        }
    }

    /// Encurta pelo começo ("...fim") até caber na largura, por busca
    /// binária — cortar caractere a caractere remedindo o texto
    /// inteiro travaria a janela com um caminho muito longo.
    fn encurtar_fim(&self, texto: &str, largura_max: i32) -> String {
        if largura_max <= 0 || self.largura_texto(texto) <= largura_max {
            return texto.to_string();
        }
        let caracteres: Vec<char> = texto.chars().collect();
        let (mut pouco, mut muito) = (0usize, caracteres.len());
        while pouco < muito {
            let meio = (pouco + muito).div_ceil(2);
            let candidato: String = std::iter::once('.')
                .chain(std::iter::once('.'))
                .chain(std::iter::once('.'))
                .chain(caracteres[caracteres.len() - meio..].iter().copied())
                .collect();
            if self.largura_texto(&candidato) <= largura_max {
                pouco = meio;
            } else {
                muito = meio - 1;
            }
        }
        let fim: String = caracteres[caracteres.len() - pouco..].iter().collect();
        format!("...{fim}")
    }

    fn retangulo(&self, r: Retangulo, cor: c_ulong, preenchido: bool) {
        unsafe {
            XSetForeground(self.display, self.gc, cor);
            if preenchido {
                XFillRectangle(
                    self.display,
                    self.janela,
                    self.gc,
                    r.x,
                    r.y,
                    r.largura.max(0) as c_uint,
                    r.altura.max(0) as c_uint,
                );
            } else {
                XDrawRectangle(
                    self.display,
                    self.janela,
                    self.gc,
                    r.x,
                    r.y,
                    r.largura.max(0) as c_uint,
                    r.altura.max(0) as c_uint,
                );
            }
        }
    }

    fn botao(&self, r: Retangulo, rotulo: &str, ativo: bool) {
        self.retangulo(r, if ativo { self.botao } else { self.cinza }, true);
        self.retangulo(r, self.preto, false);
        let largura = self.largura_texto(rotulo);
        self.texto(
            r.x + (r.largura - largura) / 2,
            r.y + r.altura / 2 + 5,
            rotulo,
            self.preto,
        );
    }

    fn quebra(&self, texto: &str, largura_max: i32) -> Vec<String> {
        let mut linhas = Vec::new();
        for paragrafo in texto.split('\n') {
            let mut atual = String::new();
            for palavra in paragrafo.split_whitespace() {
                // Palavra sozinha mais larga que a caixa (caminho longo
                // sem espaços): parte em pedaços que cabem, em vez de
                // desenhar por cima da borda.
                if largura_max > 0 && self.largura_texto(palavra) > largura_max {
                    if !atual.is_empty() {
                        linhas.push(std::mem::take(&mut atual));
                    }
                    let mut pedaco = String::new();
                    for c in palavra.chars() {
                        pedaco.push(c);
                        if self.largura_texto(&pedaco) > largura_max && pedaco.chars().count() > 1 {
                            pedaco.pop();
                            linhas.push(std::mem::take(&mut pedaco));
                            pedaco.push(c);
                        }
                    }
                    atual = pedaco;
                    continue;
                }
                let tentativa = if atual.is_empty() {
                    palavra.to_string()
                } else {
                    format!("{atual} {palavra}")
                };
                if self.largura_texto(&tentativa) > largura_max && !atual.is_empty() {
                    linhas.push(std::mem::take(&mut atual));
                    atual = palavra.to_string();
                } else {
                    atual = tentativa;
                }
            }
            linhas.push(atual);
        }
        linhas
    }
}

// Geometria da tela principal, conforme o tamanho atual da janela.
struct Geometria {
    campo: Retangulo,
    selecionar: Retangulo,
    radio_chd: Retangulo,
    radio_iso: Retangulo,
    radio_ambos: Retangulo,
    caixa_sem: Retangulo,
    caixa_audio_experimental: Retangulo,
    subcanal_preservar: Retangulo,
    subcanal_gerar: Retangulo,
    subcanal_descartar: Retangulo,
    setor_2048: Retangulo,
    setor_2324: Retangulo,
    setor_2336: Retangulo,
    converter: Retangulo,
    sobre: Retangulo,
    progresso: Retangulo,
    registro: Retangulo,
}

fn geometria(largura: i32, altura: i32) -> Geometria {
    let margem = 16;
    // Janela menor que o desenho (ou tamanho absurdo vindo de evento
    // sintético) não pode gerar largura negativa nem transbordar.
    let util = largura.saturating_sub(margem * 2).max(0);
    Geometria {
        campo: Retangulo {
            x: margem,
            y: 40,
            largura: (util - 126).max(0),
            altura: 28,
        },
        selecionar: Retangulo {
            x: margem + util - 116,
            y: 40,
            largura: 116,
            altura: 28,
        },
        radio_chd: Retangulo {
            x: margem + 8,
            y: 104,
            largura: 300,
            altura: 22,
        },
        radio_iso: Retangulo {
            x: margem + 320,
            y: 104,
            largura: 320,
            altura: 22,
        },
        radio_ambos: Retangulo {
            x: margem + 8,
            y: 128,
            largura: 110,
            altura: 22,
        },
        caixa_sem: Retangulo {
            x: margem + 320,
            y: 128,
            largura: 220,
            altura: 22,
        },
        // Opções experimentais (caixa em y=164, altura 120, no desenho).
        caixa_audio_experimental: Retangulo {
            x: margem + 8,
            y: 186,
            largura: 430,
            altura: 22,
        },
        subcanal_preservar: Retangulo {
            x: margem + 240,
            y: 210,
            largura: 172,
            altura: 22,
        },
        subcanal_gerar: Retangulo {
            x: margem + 416,
            y: 210,
            largura: 72,
            altura: 22,
        },
        subcanal_descartar: Retangulo {
            x: margem + 492,
            y: 210,
            largura: 108,
            altura: 22,
        },
        setor_2048: Retangulo {
            x: margem + 240,
            y: 254,
            largura: 140,
            altura: 22,
        },
        setor_2324: Retangulo {
            x: margem + 384,
            y: 254,
            largura: 76,
            altura: 22,
        },
        setor_2336: Retangulo {
            x: margem + 464,
            y: 254,
            largura: 76,
            altura: 22,
        },
        converter: Retangulo {
            x: margem,
            y: 298,
            largura: 150,
            altura: 36,
        },
        sobre: Retangulo {
            x: margem + 162,
            y: 298,
            largura: 90,
            altura: 36,
        },
        progresso: Retangulo {
            x: margem + 264,
            y: 304,
            largura: (util - 264).max(0),
            altura: 24,
        },
        registro: Retangulo {
            x: margem,
            y: 432,
            largura: util,
            altura: altura.saturating_sub(432 + 44).max(60),
        },
    }
}

fn desenhar(janela: &Janela, estado: &Estado) {
    unsafe { XClearWindow(janela.display, janela.janela) };
    let largura = estado.largura;
    let margem = 16;
    let util = largura.saturating_sub(margem * 2).max(0);
    match estado.tela {
        Tela::Sobre => {
            janela.texto(margem, 30, &format!("Sobre o {NOME}"), janela.preto);
            let mut y = 56;
            for linha in janela.quebra(&plataforma::texto_sobre(), util) {
                janela.texto(margem, y, &linha, janela.preto);
                y += 17;
            }
            janela.botao(
                Retangulo {
                    x: margem,
                    y: estado.altura - 56,
                    largura: 110,
                    altura: 34,
                },
                "Fechar",
                true,
            );
        }
        Tela::Selecionando => {
            janela.texto(margem, 28, "Selecionar a folha .cue", janela.preto);
            // `encurtar_fim` corta em fronteira de caractere: fatiar
            // por byte aqui entrava em pânico com nome de pasta
            // acentuado (ex.: "Música") no ponto do corte.
            let pasta = estado.pasta.display().to_string();
            let pasta_curta = janela.encurtar_fim(&pasta, (util - 220).max(0));
            janela.texto(margem, 50, &pasta_curta, janela.preto);
            janela.botao(
                Retangulo {
                    x: largura - margem - 230,
                    y: 12,
                    largura: 110,
                    altura: 30,
                },
                "Pasta acima",
                true,
            );
            janela.botao(
                Retangulo {
                    x: largura - margem - 110,
                    y: 12,
                    largura: 110,
                    altura: 30,
                },
                "Cancelar",
                true,
            );
            let topo = 76;
            let visiveis = ((estado.altura - topo - 16) / 22).max(1) as usize;
            for (i, (nome, eh_pasta)) in estado
                .entradas
                .iter()
                .skip(estado.rolagem)
                .take(visiveis)
                .enumerate()
            {
                let y = topo + i as i32 * 22;
                if i % 2 == 0 {
                    janela.retangulo(
                        Retangulo {
                            x: margem,
                            y: y - 15,
                            largura: util,
                            altura: 22,
                        },
                        janela.fundo,
                        true,
                    );
                }
                let nome_texto = String::from_utf8_lossy(nome);
                let rotulo = if *eh_pasta {
                    format!("[pasta] {nome_texto}")
                } else {
                    nome_texto.into_owned()
                };
                let rotulo = janela.encurtar_fim(&rotulo, (util - 12).max(0));
                janela.texto(margem + 6, y, &rotulo, janela.preto);
            }
            if estado.entradas.is_empty() {
                janela.texto(
                    margem,
                    topo + 20,
                    "(nenhuma pasta ou arquivo .cue aqui)",
                    janela.preto,
                );
            }
        }
        Tela::Principal => {
            let g = geometria(estado.largura, estado.altura);
            janela.texto(
                margem,
                26,
                "Arquivo .cue (arraste para cá, selecione ou cole o caminho):",
                janela.preto,
            );
            janela.retangulo(g.campo, janela.branco, true);
            janela.retangulo(g.campo, janela.preto, false);
            // Mostra o fim do caminho quando não cabe.
            let caminho_texto = String::from_utf8_lossy(&estado.caminho);
            let mostrado = janela.encurtar_fim(&caminho_texto, (g.campo.largura - 12).max(0));
            janela.texto(g.campo.x + 6, g.campo.y + 19, &mostrado, janela.preto);
            janela.botao(g.selecionar, "Selecionar...", true);

            janela.retangulo(
                Retangulo {
                    x: margem,
                    y: 80,
                    largura: util,
                    altura: 76,
                },
                janela.preto,
                false,
            );
            janela.texto(margem + 8, 96, "Formato de saída", janela.preto);
            for (r, rotulo, marcado) in [
                (
                    g.radio_chd,
                    "CHD (disco completo, com áudio)",
                    estado.formato == Formato::Chd,
                ),
                (
                    g.radio_iso,
                    "ISO (só dados, qualquer emulador)",
                    estado.formato == Formato::Iso,
                ),
                (g.radio_ambos, "Os dois", estado.formato == Formato::Ambos),
            ] {
                janela.retangulo(
                    Retangulo {
                        x: r.x,
                        y: r.y + 3,
                        largura: 14,
                        altura: 14,
                    },
                    janela.branco,
                    true,
                );
                janela.retangulo(
                    Retangulo {
                        x: r.x,
                        y: r.y + 3,
                        largura: 14,
                        altura: 14,
                    },
                    janela.preto,
                    false,
                );
                if marcado {
                    janela.retangulo(
                        Retangulo {
                            x: r.x + 3,
                            y: r.y + 6,
                            largura: 8,
                            altura: 8,
                        },
                        janela.destaque,
                        true,
                    );
                }
                janela.texto(r.x + 22, r.y + 16, rotulo, janela.preto);
            }
            janela.retangulo(
                Retangulo {
                    x: g.caixa_sem.x,
                    y: g.caixa_sem.y + 3,
                    largura: 14,
                    altura: 14,
                },
                janela.branco,
                true,
            );
            janela.retangulo(
                Retangulo {
                    x: g.caixa_sem.x,
                    y: g.caixa_sem.y + 3,
                    largura: 14,
                    altura: 14,
                },
                janela.preto,
                false,
            );
            if estado.sem_compressao {
                janela.texto(g.caixa_sem.x + 2, g.caixa_sem.y + 16, "X", janela.destaque);
            }
            janela.texto(
                g.caixa_sem.x + 22,
                g.caixa_sem.y + 16,
                "CHD sem compressão",
                janela.preto,
            );

            // Opções experimentais: padrão estável, só por escolha.
            janela.retangulo(
                Retangulo {
                    x: margem,
                    y: 164,
                    largura: util,
                    altura: 120,
                },
                janela.preto,
                false,
            );
            janela.texto(
                margem + 8,
                180,
                "Opções experimentais (padrão: estável)",
                janela.preto,
            );
            janela.retangulo(
                Retangulo {
                    x: g.caixa_audio_experimental.x,
                    y: g.caixa_audio_experimental.y + 3,
                    largura: 14,
                    altura: 14,
                },
                janela.branco,
                true,
            );
            janela.retangulo(
                Retangulo {
                    x: g.caixa_audio_experimental.x,
                    y: g.caixa_audio_experimental.y + 3,
                    largura: 14,
                    altura: 14,
                },
                janela.preto,
                false,
            );
            if estado.aceitar_audio_experimental {
                janela.texto(
                    g.caixa_audio_experimental.x + 2,
                    g.caixa_audio_experimental.y + 16,
                    "X",
                    janela.destaque,
                );
            }
            janela.texto(
                g.caixa_audio_experimental.x + 22,
                g.caixa_audio_experimental.y + 16,
                "Experimental: aceitar WAVE/MP3 no CUE",
                janela.preto,
            );
            janela.texto(margem + 8, 226, "Subcanal (experimental):", janela.preto);
            janela.texto(
                margem + 8,
                250,
                "Aviso: gerar cria subcanal sintético, não é o original do disco.",
                janela.preto,
            );
            janela.texto(margem + 8, 270, "Setor ISO (experimental):", janela.preto);
            for (r, rotulo, marcado) in [
                (
                    g.subcanal_preservar,
                    "Preservar (padrão)",
                    estado.subcanal == ModoSubcanal::Preservar,
                ),
                (
                    g.subcanal_gerar,
                    "Gerar",
                    estado.subcanal == ModoSubcanal::Gerar,
                ),
                (
                    g.subcanal_descartar,
                    "Descartar",
                    estado.subcanal == ModoSubcanal::Descartar,
                ),
                (
                    g.setor_2048,
                    "2048 (padrão)",
                    estado.setor_iso == TamanhoSetorIso::Padrao2048,
                ),
                (
                    g.setor_2324,
                    "2324",
                    estado.setor_iso == TamanhoSetorIso::Experimental2324,
                ),
                (
                    g.setor_2336,
                    "2336",
                    estado.setor_iso == TamanhoSetorIso::Experimental2336,
                ),
            ] {
                janela.retangulo(
                    Retangulo {
                        x: r.x,
                        y: r.y + 3,
                        largura: 14,
                        altura: 14,
                    },
                    janela.branco,
                    true,
                );
                janela.retangulo(
                    Retangulo {
                        x: r.x,
                        y: r.y + 3,
                        largura: 14,
                        altura: 14,
                    },
                    janela.preto,
                    false,
                );
                if marcado {
                    janela.retangulo(
                        Retangulo {
                            x: r.x + 3,
                            y: r.y + 6,
                            largura: 8,
                            altura: 8,
                        },
                        janela.destaque,
                        true,
                    );
                }
                janela.texto(r.x + 22, r.y + 16, rotulo, janela.preto);
            }

            janela.botao(g.converter, "Converter", !estado.convertendo);
            janela.botao(g.sobre, "Sobre", true);
            janela.retangulo(g.progresso, janela.branco, true);
            janela.retangulo(g.progresso, janela.preto, false);
            let cheio = (g.progresso.largura - 2).max(0) * estado.porcento.min(100) as i32 / 100;
            if cheio > 0 {
                janela.retangulo(
                    Retangulo {
                        x: g.progresso.x + 1,
                        y: g.progresso.y + 1,
                        largura: cheio,
                        altura: g.progresso.altura - 2,
                    },
                    janela.destaque,
                    true,
                );
            }
            let rotulo = format!("{}%", estado.porcento);
            janela.texto(
                g.progresso.x + g.progresso.largura / 2 - 14,
                g.progresso.y + 17,
                &rotulo,
                janela.preto,
            );

            let mut y = 358;
            for linha in janela.quebra(plataforma::TEXTO_ISO, util) {
                janela.texto(margem, y, &linha, janela.preto);
                y += 17;
            }

            janela.retangulo(g.registro, janela.branco, true);
            janela.retangulo(g.registro, janela.preto, false);
            let visiveis = ((g.registro.altura - 12) / 17).max(1) as usize;
            // Quebra só as últimas linhas, até encher a caixa:
            // requebrar o registro inteiro a cada redesenho (o
            // progresso redesenha muitas vezes por segundo) travaria
            // a janela numa conversão com muitas linhas.
            let mut grupos: Vec<Vec<String>> = Vec::new();
            let mut total = 0usize;
            for linha in estado.registro.iter().rev() {
                let grupo = janela.quebra(linha, (g.registro.largura - 12).max(0));
                total += grupo.len();
                grupos.push(grupo);
                if total >= visiveis {
                    break;
                }
            }
            let mut quebradas: Vec<String> = Vec::new();
            for grupo in grupos.iter().rev() {
                quebradas.extend(grupo.iter().cloned());
            }
            let inicio = quebradas.len().saturating_sub(visiveis);
            let mut y = g.registro.y + 20;
            for linha in &quebradas[inicio..] {
                janela.texto(g.registro.x + 6, y, linha, janela.preto);
                y += 17;
            }

            // Rodapé curto: a linha completa da versão-sistema não
            // cabe numa linha na largura padrão e era cortada na
            // borda direita (a completa está no registro e no Sobre).
            janela.texto(margem, estado.altura - 14, RODAPE, janela.preto);
        }
    }
    unsafe { XFlush(janela.display) };
}

fn listar_pasta(pasta: &PathBuf) -> Vec<(Vec<u8>, bool)> {
    let mut pastas = Vec::new();
    let mut arquivos = Vec::new();
    if let Ok(leitura) = std::fs::read_dir(pasta) {
        for entrada in leitura.flatten() {
            // Nome em bytes crus: com perdas, selecionar o arquivo
            // apontaria para um nome que não existe.
            let nome = entrada.file_name().into_vec();
            if nome.first() == Some(&b'.') {
                continue;
            }
            // `metadata` segue link simbólico: pasta ligada por link
            // também é navegável (file_type diria só "link").
            let eh_pasta = entrada.metadata().map(|m| m.is_dir()).unwrap_or(false);
            if eh_pasta {
                pastas.push((nome, true));
            } else if nome.len() >= 4 && nome[nome.len() - 4..].eq_ignore_ascii_case(b".cue") {
                arquivos.push((nome, false));
            }
            // Teto de segurança para pasta com centenas de milhares
            // de entradas não travar a janela ao abrir o seletor.
            if pastas.len() + arquivos.len() >= 20_000 {
                break;
            }
        }
    }
    pastas.sort();
    arquivos.sort();
    pastas.extend(arquivos);
    pastas
}

fn iniciar_conversao(estado: &mut Estado) {
    if estado.convertendo {
        return;
    }
    let caminho = normalizar_caminho(&estado.caminho);
    if caminho.is_empty() {
        empurrar_registro(
            &mut estado.registro,
            "Selecione ou arraste um arquivo .cue primeiro.".to_string(),
        );
        return;
    }
    let (emissor, receptor): (Sender<Mensagem>, Receiver<Mensagem>) = channel();
    let formato = estado.formato;
    let sem_compressao = estado.sem_compressao;
    let opcoes = OpcoesConversao {
        aceitar_audio_experimental: estado.aceitar_audio_experimental,
        subcanal: estado.subcanal,
        setor_iso: estado.setor_iso,
    };
    // A thread só fala com a interface pelo canal; nunca chama X11.
    let criada = std::thread::Builder::new()
        .name("conversao".to_string())
        .spawn(move || {
            let emissor_linha = emissor.clone();
            let mut registrar = move |linha: String| {
                let _ = emissor_linha.send(Mensagem::Linha(linha));
            };
            let emissor_progresso = emissor.clone();
            let mut ultimo_porcento: Option<u64> = None;
            let mut progresso = move |feito: u64, total: u64| {
                // Só avisa quando o porcento muda: o ISO chama por
                // setor (centenas de milhares) e inundava o canal.
                let atual = porcento(feito, total);
                if ultimo_porcento != Some(atual) {
                    ultimo_porcento = Some(atual);
                    let _ = emissor_progresso.send(Mensagem::Progresso(feito, total));
                }
            };
            // Pânico na conversão não pode deixar a GUI presa em
            // "convertendo" para sempre: o Fim sai de qualquer jeito.
            let desfecho = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                conversao::converter_com_opcoes(
                    &PathBuf::from(OsString::from_vec(caminho)),
                    formato,
                    sem_compressao,
                    opcoes,
                    &mut registrar,
                    &mut progresso,
                )
            }));
            match desfecho {
                Ok(Ok(())) => {}
                Ok(Err(erro)) => {
                    let _ = emissor.send(Mensagem::Linha(format!("ERRO: {erro}")));
                }
                Err(_) => {
                    let _ = emissor.send(Mensagem::Linha(
                        "ERRO: falha interna inesperada durante a conversão.".to_string(),
                    ));
                }
            }
            let _ = emissor.send(Mensagem::Fim);
        });
    match criada {
        Ok(_) => {
            estado.receptor = Some(receptor);
            estado.convertendo = true;
            estado.porcento = 0;
        }
        Err(_) => {
            empurrar_registro(
                &mut estado.registro,
                "ERRO: não foi possível iniciar a conversão (falha ao criar a thread).".to_string(),
            );
        }
    }
}

fn ler_propriedade(janela: &Janela, propriedade: Atom) -> Option<Vec<u8>> {
    unsafe {
        let mut tipo_real: Atom = 0;
        let mut formato: c_int = 0;
        let mut itens: c_ulong = 0;
        let mut restantes: c_ulong = 0;
        let mut dados: *mut c_uchar = std::ptr::null_mut();
        let resultado = XGetWindowProperty(
            janela.display,
            janela.janela,
            propriedade,
            0,
            1 << 20,
            1,
            0,
            &mut tipo_real,
            &mut formato,
            &mut itens,
            &mut restantes,
            &mut dados,
        );
        if resultado != 0 || dados.is_null() {
            return None;
        }
        // Valida o que o dono da seleção entregou: tipo ausente (0),
        // transferência incremental (INCR — o conteúdo viria em
        // pedaços; aqui o "conteúdo" é só o tamanho) ou formato fora
        // de 8/16/32 não são o caminho/URI esperado. Sem isso, colar
        // algo grande enchia o campo com lixo binário.
        let bytes_por_item = match formato {
            8 => 1usize,
            16 => 2,
            32 => 4,
            _ => 0,
        };
        if tipo_real == 0 || tipo_real == janela.atomos.incr || bytes_por_item == 0 {
            XFree(dados as *mut c_void);
            return None;
        }
        let Some(tamanho) = (itens as usize).checked_mul(bytes_por_item) else {
            XFree(dados as *mut c_void);
            return None;
        };
        let bytes = std::slice::from_raw_parts(dados, tamanho).to_vec();
        XFree(dados as *mut c_void);
        Some(bytes)
    }
}

/// Decodifica uma URI `file://` para o caminho em bytes crus (nome
/// não-UTF-8 continua utilizável). Devolve `None` para URI que não é
/// de arquivo local ou caminho vazio/com NUL.
fn decodificar_uri(uri: &[u8]) -> Option<Vec<u8>> {
    let sem_esquema = if uri.len() >= 7 && uri[..7].eq_ignore_ascii_case(b"file://") {
        &uri[7..]
    } else {
        return None;
    };
    let caminho: &[u8] = if sem_esquema.starts_with(b"/") {
        sem_esquema
    } else if sem_esquema.len() > 9
        && sem_esquema[..9].eq_ignore_ascii_case(b"localhost")
        && sem_esquema[9] == b'/'
    {
        &sem_esquema[9..]
    } else {
        // file://maquina/caminho — fica só o caminho.
        let barra = sem_esquema.iter().position(|&b| b == b'/')?;
        &sem_esquema[barra..]
    };
    let valor_hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut bytes = Vec::with_capacity(caminho.len());
    let mut i = 0;
    while i < caminho.len() {
        // %XX válido decodifica; '%' solto (origem descuidada, nome
        // com % sem codificar) fica literal em vez de recusar tudo.
        let decodificado = if caminho[i] == b'%' && i + 2 < caminho.len() {
            match (valor_hex(caminho[i + 1]), valor_hex(caminho[i + 2])) {
                (Some(alto), Some(baixo)) => Some(alto * 16 + baixo),
                _ => None,
            }
        } else {
            None
        };
        if let Some(byte) = decodificado {
            bytes.push(byte);
            i += 3;
        } else {
            bytes.push(caminho[i]);
            i += 1;
        }
    }
    if bytes.is_empty() || bytes.contains(&0) {
        None
    } else {
        Some(bytes)
    }
}

/// Primeiro caminho de arquivo de uma lista `text/uri-list`
/// (linhas podem vir com CRLF, comentários `#` e linhas vazias).
fn caminho_da_lista_uri(bytes: &[u8]) -> Option<Vec<u8>> {
    for linha in bytes.split(|&b| b == b'\n') {
        let linha = match linha.strip_suffix(b"\r") {
            Some(sem_cr) => sem_cr,
            None => linha,
        };
        let linha = {
            let inicio = linha
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .unwrap_or(linha.len());
            let fim = linha
                .iter()
                .rposition(|b| !b.is_ascii_whitespace())
                .map(|i| i + 1)
                .unwrap_or(inicio);
            &linha[inicio..fim]
        };
        if linha.is_empty() || linha.first() == Some(&b'#') {
            continue;
        }
        if let Some(caminho) = decodificar_uri(linha) {
            return Some(caminho);
        }
    }
    None
}

/// Normaliza caminho colado/digitado: espaços das bordas fora, aspas
/// envolventes fora (copiar caminho do gerenciador/terminal traz
/// aspas) e URI `file://` colada como texto vira o caminho dela.
/// Bytes do meio intactos (nome não-UTF-8 continua utilizável).
fn normalizar_caminho(bytes: &[u8]) -> Vec<u8> {
    let inicio = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let fim = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map(|i| i + 1)
        .unwrap_or(inicio);
    let mut fatia = &bytes[inicio..fim];
    if fatia.len() >= 2
        && ((fatia[0] == b'"' && fatia[fatia.len() - 1] == b'"')
            || (fatia[0] == b'\'' && fatia[fatia.len() - 1] == b'\''))
    {
        fatia = &fatia[1..fatia.len() - 1];
    }
    if let Some(caminho) = caminho_da_lista_uri(fatia) {
        return caminho;
    }
    fatia.to_vec()
}

/// Índice da entrada do seletor sob o clique, ou `None` se o clique
/// caiu fora das linhas visíveis (clicar no vazio abaixo da lista
/// selecionava uma entrada que nem estava desenhada).
fn indice_entrada_clicada(y: i32, rolagem: usize, visiveis: usize, total: usize) -> Option<usize> {
    if y < 61 {
        return None;
    }
    let linha = ((y - 61) / 22) as usize;
    if linha >= visiveis {
        return None;
    }
    let indice = rolagem.checked_add(linha)?;
    if indice < total {
        Some(indice)
    } else {
        None
    }
}

/// Porcento inteiro (0..=100) sem transbordar.
fn porcento(feito: u64, total: u64) -> u64 {
    if total == 0 {
        100
    } else {
        ((feito as u128 * 100) / total as u128).min(100) as u64
    }
}

fn enviar_cliente(janela: &Janela, destino: Window, tipo: Atom, dados: [c_long; 5]) {
    if destino == 0 {
        return;
    }
    unsafe {
        let mut evento: Evento = std::mem::zeroed();
        evento.cliente = EventoCliente {
            tipo: EV_CLIENT_MESSAGE,
            _pad: 0,
            serial: 0,
            send_event: 1,
            _pad2: 0,
            display: janela.display,
            window: destino,
            message_type: tipo,
            format: 32,
            _pad3: 0,
            data: dados,
        };
        XSendEvent(janela.display, destino, 0, 0, &mut evento);
        XFlush(janela.display);
    }
}

pub fn executar_com_caminho(caminho_inicial: Option<PathBuf>) {
    let display = unsafe { XOpenDisplay(std::ptr::null()) };
    if display.is_null() {
        eprintln!("{NOME} {VERSAO} — {}", plataforma::linha_versao_sistema());
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("DISPLAY").is_none() {
            eprintln!("Sessão Wayland sem XWayland: a GUI do Linux é X11 e precisa do XWayland.");
            eprintln!("Ative o XWayland ou use a CLI completa: cue2chd ajuda");
        } else {
            eprintln!("Sem servidor X disponível (DISPLAY não definido ou inacessível).");
            eprintln!("Use a CLI completa: cue2chd ajuda");
        }
        std::process::exit(1);
    }
    unsafe {
        // Erro do X não encerra o processo (ver ignorar_erro_x).
        XSetErrorHandler(Some(ignorar_erro_x));
        let tela = XDefaultScreen(display);
        let raiz = XRootWindow(display, tela);
        let preto = XBlackPixel(display, tela);
        let branco = XWhitePixel(display, tela);
        let janela_id = XCreateSimpleWindow(display, raiz, 0, 0, 760, 752, 1, preto, branco);
        if janela_id == 0 {
            eprintln!("Não foi possível criar a janela X11 do {NOME}.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            XCloseDisplay(display);
            std::process::exit(1);
        }
        let gc = XCreateGC(display, janela_id, 0, std::ptr::null_mut());
        if gc.is_null() {
            eprintln!("Não foi possível criar o contexto gráfico X11 do {NOME}.");
            eprintln!("Use a CLI completa: cue2chd ajuda");
            XCloseDisplay(display);
            std::process::exit(1);
        }
        let atomo = |nome: &str| XInternAtom(display, cstr(nome).as_ptr(), 0);
        let atomos = Atomo {
            wm_protocols: atomo("WM_PROTOCOLS"),
            wm_delete: atomo("WM_DELETE_WINDOW"),
            net_wm_name: atomo("_NET_WM_NAME"),
            xdnd_aware: atomo("XdndAware"),
            xdnd_enter: atomo("XdndEnter"),
            xdnd_position: atomo("XdndPosition"),
            xdnd_status: atomo("XdndStatus"),
            xdnd_leave: atomo("XdndLeave"),
            xdnd_drop: atomo("XdndDrop"),
            xdnd_finished: atomo("XdndFinished"),
            xdnd_selection: atomo("XdndSelection"),
            xdnd_action_copy: atomo("XdndActionCopy"),
            uri_list: atomo("text/uri-list"),
            utf8: atomo("UTF8_STRING"),
            clipboard: atomo("CLIPBOARD"),
            incr: atomo("INCR"),
            propriedade_soltar: atomo("CUE2CHD_DROP"),
            propriedade_colar: atomo("CUE2CHD_COLAR"),
        };
        // Título: WM_NAME é Latin-1 (STRING) e _NET_WM_NAME é UTF-8;
        // mandar UTF-8 no WM_NAME mostrava o travessão quebrado em
        // gerenciadores que seguem o ICCCM à risca.
        let titulo = format!("{NOME} {VERSAO} — CUE/BIN para CHD e ISO");
        let titulo_latin1 = CString::new(latin1(&titulo)).unwrap_or_default();
        XStoreName(display, janela_id, titulo_latin1.as_ptr());
        XChangeProperty(
            display,
            janela_id,
            atomos.net_wm_name,
            atomos.utf8,
            8,
            PROP_MODE_REPLACE,
            titulo.as_ptr(),
            titulo.len() as c_int,
        );
        // Classe da janela: ajuda o gerenciador a casar ícone/entrada
        // na barra de tarefas com o aplicativo.
        let mut nome_classe = b"cue2chd\0".to_vec();
        let mut classe_janela = b"CUE2CHD\0".to_vec();
        let mut dica_classe = DicaClasse {
            nome: nome_classe.as_mut_ptr() as *mut c_char,
            classe: classe_janela.as_mut_ptr() as *mut c_char,
        };
        XSetClassHint(display, janela_id, &mut dica_classe);
        // Tamanho mínimo: abaixo disso o desenho fixo não cabe.
        let mut dicas = DicasTamanho {
            flags: 1 << 4, // PMinSize
            x: 0,
            y: 0,
            largura: 0,
            altura: 0,
            largura_min: 680,
            altura_min: 652,
            largura_max: 0,
            altura_max: 0,
            passo_largura: 0,
            passo_altura: 0,
            aspecto_min_x: 0,
            aspecto_min_y: 0,
            aspecto_max_x: 0,
            aspecto_max_y: 0,
            largura_base: 0,
            altura_base: 0,
            gravidade: 0,
        };
        XSetWMNormalHints(display, janela_id, &mut dicas);
        XSelectInput(
            display,
            janela_id,
            EXPOSURE_MASK
                | KEY_PRESS_MASK
                | BUTTON_PRESS_MASK
                | STRUCTURE_NOTIFY_MASK
                | PROPERTY_CHANGE_MASK,
        );
        let fonte = {
            let mut f = XLoadQueryFont(
                display,
                cstr("-misc-fixed-medium-r-normal--15-*-*-*-*-*-iso8859-1").as_ptr(),
            );
            if f.is_null() {
                f = XLoadQueryFont(display, cstr("fixed").as_ptr());
            }
            if !f.is_null() {
                let id_fonte = (*(f as *const EstruturaFonte)).id;
                XSetFont(display, gc, id_fonte);
            }
            f
        };
        let mut protocolos = [atomos.wm_delete];
        XSetWMProtocols(display, janela_id, protocolos.as_mut_ptr(), 1);
        let versao_xdnd: c_long = 5;
        XChangeProperty(
            display,
            janela_id,
            atomos.xdnd_aware,
            XA_ATOM,
            32,
            PROP_MODE_REPLACE,
            &versao_xdnd as *const c_long as *const c_uchar,
            1,
        );
        // Ícone oficial da janela (_NET_WM_ICON, ARGB de 32 bits):
        // 64x64 e 32x32 embutidos no executável.
        {
            let mut dados: Vec<c_ulong> = Vec::new();
            for (lado, rgba) in [(64usize, icone::ICONE_64_RGBA), (32, icone::ICONE_32_RGBA)] {
                dados.push(lado as c_ulong);
                dados.push(lado as c_ulong);
                for pixel in rgba.chunks_exact(4) {
                    dados.push(
                        ((pixel[3] as c_ulong) << 24)
                            | ((pixel[0] as c_ulong) << 16)
                            | ((pixel[1] as c_ulong) << 8)
                            | pixel[2] as c_ulong,
                    );
                }
            }
            XChangeProperty(
                display,
                janela_id,
                atomo("_NET_WM_ICON"),
                XA_CARDINAL,
                32,
                PROP_MODE_REPLACE,
                dados.as_ptr() as *const c_uchar,
                dados.len() as c_int,
            );
        }
        XMapWindow(display, janela_id);
        XFlush(display);

        let mut janela = Janela {
            display,
            janela: janela_id,
            gc,
            fonte,
            preto,
            branco,
            fundo: 0,
            botao: 0,
            destaque: 0,
            cinza: 0,
            atomos,
            origem_arrasto: 0,
        };
        janela.fundo = janela.cor(0xe8e8, 0xe8e8, 0xe8e8);
        janela.botao = janela.cor(0xd8d8, 0xd8d8, 0xd8d8);
        janela.destaque = janela.cor(0x2e2e, 0x7d7d, 0x3232);
        janela.cinza = janela.cor(0xb0b0, 0xb0b0, 0xb0b0);

        // Caminho inicial (abrir com o CUE2CHD): bytes crus, nome
        // não-UTF-8 intacto.
        let argumento: Vec<u8> = caminho_inicial
            .map(|caminho| limitar_caminho(caminho.into_os_string().into_vec()))
            .unwrap_or_default();
        let pasta_inicial = if argumento.is_empty() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
        } else {
            PathBuf::from(OsStr::from_bytes(&argumento))
                .parent()
                .map(|p| p.to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")))
        };
        let mut estado = Estado {
            caminho: argumento,
            formato: Formato::Chd,
            sem_compressao: false,
            aceitar_audio_experimental: false,
            subcanal: ModoSubcanal::Preservar,
            setor_iso: TamanhoSetorIso::Padrao2048,
            convertendo: false,
            porcento: 0,
            registro: vec![format!(
                "{NOME} {VERSAO} — {}",
                plataforma::linha_versao_sistema()
            )],
            tela: Tela::Principal,
            pasta: pasta_inicial,
            entradas: Vec::new(),
            rolagem: 0,
            largura: 760,
            altura: 752,
            receptor: None,
            colar_tentou_string: false,
        };
        desenhar(&janela, &estado);

        let mut fechar = false;
        while !fechar {
            let mut redesenhar = false;
            while XPending(display) > 0 {
                let mut evento: Evento = std::mem::zeroed();
                XNextEvent(display, &mut evento);
                match evento.tipo {
                    EV_EXPOSE => redesenhar = true,
                    EV_CONFIGURE => {
                        let c = evento.configura;
                        // Tamanho limitado a uma faixa sã: evento
                        // sintético de outro cliente não pode pôr a
                        // geometria em valores absurdos.
                        let largura = c.width.clamp(200, 16_384);
                        let altura = c.height.clamp(200, 16_384);
                        if c.width > 0
                            && c.height > 0
                            && (largura != estado.largura || altura != estado.altura)
                        {
                            estado.largura = largura;
                            estado.altura = altura;
                            redesenhar = true;
                        }
                    }
                    EV_CLIENT_MESSAGE => {
                        let cliente = evento.cliente;
                        // O fechar do gerenciador de janelas chega como
                        // WM_PROTOCOLS com WM_DELETE_WINDOW em data[0]
                        // (não como message_type) — conferir só o
                        // message_type fazia o botão de fechar não
                        // funcionar.
                        if cliente.message_type == janela.atomos.wm_protocols
                            && cliente.data[0] == janela.atomos.wm_delete as c_long
                        {
                            if estado.convertendo {
                                // O aviso mora no registro da tela
                                // principal: sem voltar para ela, fechar
                                // a partir do Sobre/seletor parecia
                                // simplesmente ignorado.
                                estado.tela = Tela::Principal;
                                empurrar_registro(
                                    &mut estado.registro,
                                    "Conversão em andamento: aguarde ela terminar antes de fechar."
                                        .to_string(),
                                );
                                redesenhar = true;
                            } else {
                                fechar = true;
                            }
                        } else if cliente.message_type == janela.atomos.xdnd_enter {
                            janela.origem_arrasto = cliente.data[0] as Window;
                        } else if cliente.message_type == janela.atomos.xdnd_leave {
                            janela.origem_arrasto = 0;
                        } else if cliente.message_type == janela.atomos.xdnd_position {
                            janela.origem_arrasto = cliente.data[0] as Window;
                            enviar_cliente(
                                &janela,
                                janela.origem_arrasto,
                                janela.atomos.xdnd_status,
                                [
                                    janela.janela as c_long,
                                    // Durante a conversão não aceita:
                                    // trocar o caminho no meio confunde
                                    // qual arquivo está convertendo.
                                    if estado.convertendo { 0 } else { 1 },
                                    0,
                                    0,
                                    janela.atomos.xdnd_action_copy as c_long,
                                ],
                            );
                        } else if cliente.message_type == janela.atomos.xdnd_drop {
                            janela.origem_arrasto = cliente.data[0] as Window;
                            XConvertSelection(
                                display,
                                janela.atomos.xdnd_selection,
                                janela.atomos.uri_list,
                                janela.atomos.propriedade_soltar,
                                janela.janela,
                                cliente.data[2] as c_ulong,
                            );
                        }
                    }
                    EV_SELECTION_NOTIFY => {
                        let selecao = evento.selecao;
                        // Confere seleção e alvo, não só a propriedade:
                        // evento sintético de outro cliente não pode
                        // fazer a GUI ler/apagar a propriedade antes da
                        // hora nem aceitar conteúdo de outra seleção.
                        if selecao.selection == janela.atomos.xdnd_selection
                            && selecao.target == janela.atomos.uri_list
                            && (selecao.property == janela.atomos.propriedade_soltar
                                || selecao.property == 0)
                        {
                            // property == None (0) é a recusa do dono
                            // da seleção: mesmo assim o XdndFinished
                            // precisa sair, senão a origem fica
                            // esperando o fim do arrasto.
                            let mut aceitou = false;
                            if selecao.property != 0 {
                                if let Some(bytes) = ler_propriedade(&janela, selecao.property) {
                                    if let Some(caminho) = caminho_da_lista_uri(&bytes) {
                                        if !estado.convertendo {
                                            estado.caminho = limitar_caminho(caminho);
                                            estado.tela = Tela::Principal;
                                            redesenhar = true;
                                            aceitou = true;
                                        }
                                    }
                                }
                            }
                            if janela.origem_arrasto != 0 {
                                enviar_cliente(
                                    &janela,
                                    janela.origem_arrasto,
                                    janela.atomos.xdnd_finished,
                                    [
                                        janela.janela as c_long,
                                        // Sucesso só se um caminho foi
                                        // realmente aceito.
                                        aceitou as c_long,
                                        janela.atomos.xdnd_action_copy as c_long,
                                        0,
                                        0,
                                    ],
                                );
                                janela.origem_arrasto = 0;
                            }
                        } else if selecao.selection == janela.atomos.clipboard
                            && (selecao.property == janela.atomos.propriedade_colar
                                || selecao.property == 0)
                            && (selecao.target == janela.atomos.utf8 || selecao.target == XA_STRING)
                        {
                            // property == None: o dono recusou o alvo
                            // (ex.: sem UTF8_STRING). Sem tratar a
                            // recusa, a reserva XA_STRING nunca era
                            // tentada e colar simplesmente não fazia
                            // nada.
                            let lido = if selecao.property == 0 {
                                None
                            } else {
                                ler_propriedade(&janela, selecao.property)
                                    .filter(|bytes| !bytes.is_empty())
                            };
                            match lido {
                                Some(bytes) => {
                                    // Bytes crus (UTF-8 ou Latin-1 do
                                    // XA_STRING): caminho não-UTF-8
                                    // colado continua apontando certo.
                                    let caminho = normalizar_caminho(&bytes);
                                    if !caminho.is_empty() && !estado.convertendo {
                                        estado.caminho = limitar_caminho(caminho);
                                        redesenhar = true;
                                    }
                                }
                                None if selecao.target == janela.atomos.utf8
                                    && !estado.colar_tentou_string =>
                                {
                                    // Dono da área de transferência sem
                                    // UTF8_STRING: tenta o alvo antigo.
                                    estado.colar_tentou_string = true;
                                    XConvertSelection(
                                        display,
                                        janela.atomos.clipboard,
                                        XA_STRING,
                                        janela.atomos.propriedade_colar,
                                        janela.janela,
                                        CURRENT_TIME,
                                    );
                                }
                                None => {}
                            }
                        }
                    }
                    EV_KEY_PRESS => {
                        let mut tecla = evento.tecla;
                        let mut buffer = [0 as c_char; 32];
                        let mut keysym: c_ulong = 0;
                        let n = XLookupString(
                            &mut tecla,
                            buffer.as_mut_ptr(),
                            buffer.len() as c_int,
                            &mut keysym,
                            std::ptr::null_mut(),
                        );
                        // n pode vir maior que o buffer (mapeamento de
                        // tecla longo): limitar antes de fatiar.
                        let n = n.clamp(0, buffer.len() as c_int) as usize;
                        let controle = tecla.state & 4 != 0;
                        match keysym {
                            0xff08 => {
                                if estado.tela == Tela::Principal {
                                    // Apaga um caractere inteiro (não
                                    // um byte de um acento), ou um byte
                                    // se o caminho não for UTF-8.
                                    match std::str::from_utf8(&estado.caminho) {
                                        Ok(texto) => {
                                            let novo_len = texto
                                                .char_indices()
                                                .last()
                                                .map(|(i, _)| i)
                                                .unwrap_or(0);
                                            estado.caminho.truncate(novo_len);
                                        }
                                        Err(_) => {
                                            estado.caminho.pop();
                                        }
                                    }
                                    redesenhar = true;
                                }
                            }
                            0xff1b => {
                                if estado.tela != Tela::Principal {
                                    estado.tela = Tela::Principal;
                                    redesenhar = true;
                                }
                            }
                            0xff0d | 0xff8d => {
                                if estado.tela == Tela::Principal && !estado.convertendo {
                                    iniciar_conversao(&mut estado);
                                    redesenhar = true;
                                }
                            }
                            _ if controle
                                && (keysym == b'v' as c_ulong || keysym == b'V' as c_ulong) =>
                            {
                                estado.colar_tentou_string = false;
                                XConvertSelection(
                                    display,
                                    janela.atomos.clipboard,
                                    janela.atomos.utf8,
                                    janela.atomos.propriedade_colar,
                                    janela.janela,
                                    CURRENT_TIME,
                                );
                            }
                            // Sem Ctrl/Alt: atalho não vira texto no campo.
                            _ if n > 0
                                && estado.tela == Tela::Principal
                                && tecla.state & 0xc == 0 =>
                            {
                                let bytes: Vec<u8> = buffer[..n].iter().map(|&b| b as u8).collect();
                                if let Ok(texto) = std::str::from_utf8(&bytes) {
                                    if texto.chars().all(|c| !c.is_control())
                                        && estado.caminho.len() + texto.len() <= TETO_CAMINHO
                                    {
                                        estado.caminho.extend_from_slice(texto.as_bytes());
                                        redesenhar = true;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let botao = evento.botao;
                        let (x, y) = (botao.x, botao.y);
                        match estado.tela {
                            Tela::Sobre => {
                                let fechar_r = Retangulo {
                                    x: 16,
                                    y: estado.altura - 56,
                                    largura: 110,
                                    altura: 34,
                                };
                                if fechar_r.contem(x, y) {
                                    estado.tela = Tela::Principal;
                                    redesenhar = true;
                                }
                            }
                            Tela::Selecionando => {
                                if botao.button == 4 {
                                    estado.rolagem = estado.rolagem.saturating_sub(3);
                                    redesenhar = true;
                                } else if botao.button == 5 {
                                    let visiveis = ((estado.altura - 76 - 16) / 22).max(1) as usize;
                                    let maximo = estado.entradas.len().saturating_sub(visiveis);
                                    estado.rolagem = (estado.rolagem + 3).min(maximo);
                                    redesenhar = true;
                                } else if botao.button == 1 {
                                    let acima = Retangulo {
                                        x: estado.largura - 16 - 230,
                                        y: 12,
                                        largura: 110,
                                        altura: 30,
                                    };
                                    let cancelar = Retangulo {
                                        x: estado.largura - 16 - 110,
                                        y: 12,
                                        largura: 110,
                                        altura: 30,
                                    };
                                    if acima.contem(x, y) {
                                        if let Some(pai) = estado.pasta.parent() {
                                            estado.pasta = pai.to_path_buf();
                                            estado.entradas = listar_pasta(&estado.pasta);
                                            estado.rolagem = 0;
                                        }
                                        redesenhar = true;
                                    } else if cancelar.contem(x, y) {
                                        estado.tela = Tela::Principal;
                                        redesenhar = true;
                                    } else {
                                        let visiveis =
                                            ((estado.altura - 76 - 16) / 22).max(1) as usize;
                                        let clicada = indice_entrada_clicada(
                                            y,
                                            estado.rolagem,
                                            visiveis,
                                            estado.entradas.len(),
                                        );
                                        if let Some((nome, eh_pasta)) = clicada
                                            .and_then(|indice| estado.entradas.get(indice).cloned())
                                        {
                                            if eh_pasta {
                                                estado.pasta =
                                                    estado.pasta.join(OsStr::from_bytes(&nome));
                                                estado.entradas = listar_pasta(&estado.pasta);
                                                estado.rolagem = 0;
                                            } else {
                                                estado.caminho = limitar_caminho(
                                                    estado
                                                        .pasta
                                                        .join(OsStr::from_bytes(&nome))
                                                        .into_os_string()
                                                        .into_vec(),
                                                );
                                                estado.tela = Tela::Principal;
                                            }
                                            redesenhar = true;
                                        }
                                    }
                                }
                            }
                            Tela::Principal => {
                                if botao.button == 1 {
                                    let g = geometria(estado.largura, estado.altura);
                                    if estado.convertendo && !g.sobre.contem(x, y) {
                                        // Opções/caminho travados durante
                                        // a conversão: mudar no meio não
                                        // afeta a conversão em curso e só
                                        // confunde o que está saindo.
                                    } else if g.selecionar.contem(x, y) {
                                        estado.entradas = listar_pasta(&estado.pasta);
                                        estado.rolagem = 0;
                                        estado.tela = Tela::Selecionando;
                                    } else if g.radio_chd.contem(x, y) {
                                        estado.formato = Formato::Chd;
                                    } else if g.radio_iso.contem(x, y) {
                                        estado.formato = Formato::Iso;
                                    } else if g.radio_ambos.contem(x, y) {
                                        estado.formato = Formato::Ambos;
                                    } else if g.caixa_sem.contem(x, y) {
                                        estado.sem_compressao = !estado.sem_compressao;
                                    } else if g.caixa_audio_experimental.contem(x, y) {
                                        estado.aceitar_audio_experimental =
                                            !estado.aceitar_audio_experimental;
                                    } else if g.subcanal_preservar.contem(x, y) {
                                        estado.subcanal = ModoSubcanal::Preservar;
                                    } else if g.subcanal_gerar.contem(x, y) {
                                        estado.subcanal = ModoSubcanal::Gerar;
                                    } else if g.subcanal_descartar.contem(x, y) {
                                        estado.subcanal = ModoSubcanal::Descartar;
                                    } else if g.setor_2048.contem(x, y) {
                                        estado.setor_iso = TamanhoSetorIso::Padrao2048;
                                    } else if g.setor_2324.contem(x, y) {
                                        estado.setor_iso = TamanhoSetorIso::Experimental2324;
                                    } else if g.setor_2336.contem(x, y) {
                                        estado.setor_iso = TamanhoSetorIso::Experimental2336;
                                    } else if g.sobre.contem(x, y) {
                                        estado.tela = Tela::Sobre;
                                    } else if g.converter.contem(x, y) && !estado.convertendo {
                                        iniciar_conversao(&mut estado);
                                    }
                                    redesenhar = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let mut terminou = false;
            if let Some(receptor) = &estado.receptor {
                loop {
                    match receptor.try_recv() {
                        Ok(Mensagem::Linha(linha)) => {
                            empurrar_registro(&mut estado.registro, linha);
                            redesenhar = true;
                        }
                        Ok(Mensagem::Progresso(feito, total)) => {
                            // u128: feito * 100 não estoura; teto 100%.
                            estado.porcento = porcento(feito, total);
                            redesenhar = true;
                        }
                        Ok(Mensagem::Fim) => {
                            estado.convertendo = false;
                            terminou = true;
                            redesenhar = true;
                        }
                        Err(_) => break,
                    }
                }
            }
            if terminou {
                estado.receptor = None;
            }
            if redesenhar {
                desenhar(&janela, &estado);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !janela.fonte.is_null() {
            XFreeFont(display, janela.fonte);
        }
        XFreeGC(display, janela.gc);
        XCloseDisplay(display);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn uri_de_arquivo_decodifica_percentual_e_preserva_bytes() {
        assert_eq!(
            decodificar_uri(b"file:///home/gabriel/Jogo%20Certo.cue"),
            Some(b"/home/gabriel/Jogo Certo.cue".to_vec())
        );
        assert_eq!(
            decodificar_uri(b"FILE://localhost/tmp/a%25b.cue"),
            Some(b"/tmp/a%b.cue".to_vec())
        );
        // Nome não-UTF-8 (byte 0xe7 solto) sobrevive à decodificação.
        assert_eq!(
            decodificar_uri(b"file:///tmp/cora%e7ao.cue"),
            Some(b"/tmp/cora\xe7ao.cue".to_vec())
        );
        // '%' sem hex válido fica literal, não recusa o arrasto.
        assert_eq!(
            decodificar_uri(b"file:///tmp/100%.cue"),
            Some(b"/tmp/100%.cue".to_vec())
        );
    }

    #[test]
    fn uri_malformada_e_recusada() {
        assert_eq!(decodificar_uri(b"https://exemplo/jogo.cue"), None);
        assert_eq!(decodificar_uri(b"file://"), None);
        assert_eq!(decodificar_uri(b"file:///tmp/a%00b.cue"), None);
        // "localhostfoo" é nome de máquina, não localhost.
        assert_eq!(
            decodificar_uri(b"file://localhostfoo/tmp/jogo.cue"),
            Some(b"/tmp/jogo.cue".to_vec())
        );
    }

    #[test]
    fn caminho_colado_com_aspas_ou_uri_e_normalizado() {
        assert_eq!(
            normalizar_caminho(b"  \"/tmp/Jogo Certo.cue\"\n"),
            b"/tmp/Jogo Certo.cue".to_vec()
        );
        assert_eq!(
            normalizar_caminho(b"'/tmp/jogo.cue'"),
            b"/tmp/jogo.cue".to_vec()
        );
        assert_eq!(
            normalizar_caminho(b"file:///tmp/Jogo%20Certo.cue"),
            b"/tmp/Jogo Certo.cue".to_vec()
        );
        // Nome não-UTF-8 e aspas no meio sobrevivem.
        assert_eq!(
            normalizar_caminho(b"/tmp/cora\xe7ao \"x\".cue"),
            b"/tmp/cora\xe7ao \"x\".cue".to_vec()
        );
    }

    #[test]
    fn clique_no_seletor_so_nas_linhas_visiveis() {
        assert_eq!(indice_entrada_clicada(61, 0, 10, 30), Some(0));
        assert_eq!(indice_entrada_clicada(61 + 9 * 22, 5, 10, 30), Some(14));
        // Abaixo da última linha desenhada: nada selecionado.
        assert_eq!(indice_entrada_clicada(61 + 10 * 22, 0, 10, 30), None);
        assert_eq!(indice_entrada_clicada(60, 0, 10, 30), None);
        assert_eq!(indice_entrada_clicada(61, 28, 10, 30), Some(28));
        assert_eq!(indice_entrada_clicada(61 + 5 * 22, 28, 10, 30), None);
    }

    #[test]
    fn porcento_sem_transbordo_e_rodape_curto() {
        assert_eq!(porcento(0, 0), 100);
        assert_eq!(porcento(1, 3), 33);
        assert_eq!(porcento(u64::MAX, u64::MAX), 100);
        assert_eq!(porcento(5, 4), 100);
        // O rodapé precisa caber na largura mínima (680) com a fonte
        // fixa de 6 px: margem 16 dos dois lados.
        assert!(RODAPE.chars().count() * 6 <= 680 - 32, "{RODAPE}");
    }

    #[test]
    fn lista_uri_pula_comentarios_e_crlf() {
        let lista = b"# comentario\r\n\r\nfile:///tmp/um.cue\r\nfile:///tmp/dois.cue\r\n";
        assert_eq!(caminho_da_lista_uri(lista), Some(b"/tmp/um.cue".to_vec()));
        assert_eq!(caminho_da_lista_uri(b"# so comentario\n"), None);
    }
}
