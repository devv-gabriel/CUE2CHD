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

use crate::conversao::{self, Formato};
use crate::plataforma;
use crate::{icone, NOME, VERSAO};
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};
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
const XA_STRING: Atom = 31;
const CURRENT_TIME: c_ulong = 0;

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
    fn XCreateGC(display: *mut Display, drawable: Window, mascara: c_ulong, valores: *mut c_void) -> Gc;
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
    fn XSetWMProtocols(display: *mut Display, janela: Window, protocolos: *mut Atom, n: c_int) -> c_int;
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
        x >= self.x && x < self.x + self.largura && y >= self.y && y < self.y + self.altura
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
    caminho: String,
    formato: Formato,
    sem_compressao: bool,
    convertendo: bool,
    porcento: u64,
    registro: Vec<String>,
    tela: Tela,
    pasta: PathBuf,
    entradas: Vec<(String, bool)>,
    rolagem: usize,
    largura: i32,
    altura: i32,
    receptor: Option<Receiver<Mensagem>>,
}

struct Atomo {
    wm_delete: Atom,
    xdnd_aware: Atom,
    xdnd_enter: Atom,
    xdnd_position: Atom,
    xdnd_status: Atom,
    xdnd_drop: Atom,
    xdnd_finished: Atom,
    xdnd_selection: Atom,
    xdnd_action_copy: Atom,
    uri_list: Atom,
    utf8: Atom,
    clipboard: Atom,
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
    CString::new(texto).unwrap_or_else(|_| CString::new("").unwrap())
}

/// Texto para XDrawString: Latin-1 (acentos do português cabem), resto '?'.
fn latin1(texto: &str) -> Vec<u8> {
    texto
        .chars()
        .map(|c| match c {
            '—' | '–' => b'-',
            '…' => b'.',
            '“' | '”' => b'"',
            '‘' | '’' => b'\'',
            c if (c as u32) < 256 => c as u8,
            _ => b'?',
        })
        .collect()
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
        let ok = unsafe {
            XAllocColor(
                self.display,
                XDefaultColormap(self.display, tela),
                &mut cor,
            )
        };
        if ok != 0 {
            cor.pixel
        } else {
            self.preto
        }
    }

    fn largura_texto(&self, texto: &str) -> i32 {
        let bytes = latin1(texto);
        if self.fonte.is_null() {
            return bytes.len() as i32 * 7;
        }
        unsafe {
            XTextWidth(
                self.fonte,
                bytes.as_ptr() as *const c_char,
                bytes.len() as c_int,
            )
        }
    }

    fn texto(&self, x: i32, y: i32, texto: &str, cor: c_ulong) {
        let bytes = latin1(texto);
        unsafe {
            XSetForeground(self.display, self.gc, cor);
            XDrawString(
                self.display,
                self.janela,
                self.gc,
                x,
                y,
                bytes.as_ptr() as *const c_char,
                bytes.len() as c_int,
            );
        }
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
    converter: Retangulo,
    sobre: Retangulo,
    progresso: Retangulo,
    registro: Retangulo,
}

fn geometria(largura: i32, altura: i32) -> Geometria {
    let margem = 16;
    let util = largura - margem * 2;
    Geometria {
        campo: Retangulo { x: margem, y: 40, largura: util - 126, altura: 28 },
        selecionar: Retangulo { x: margem + util - 116, y: 40, largura: 116, altura: 28 },
        radio_chd: Retangulo { x: margem + 8, y: 104, largura: 300, altura: 22 },
        radio_iso: Retangulo { x: margem + 320, y: 104, largura: 320, altura: 22 },
        radio_ambos: Retangulo { x: margem + 8, y: 128, largura: 110, altura: 22 },
        caixa_sem: Retangulo { x: margem + 320, y: 128, largura: 220, altura: 22 },
        converter: Retangulo { x: margem, y: 166, largura: 150, altura: 36 },
        sobre: Retangulo { x: margem + 162, y: 166, largura: 90, altura: 36 },
        progresso: Retangulo { x: margem + 264, y: 172, largura: util - 264, altura: 24 },
        registro: Retangulo {
            x: margem,
            y: 300,
            largura: util,
            altura: (altura - 300 - 44).max(60),
        },
    }
}

fn desenhar(janela: &Janela, estado: &Estado) {
    unsafe { XClearWindow(janela.display, janela.janela) };
    let largura = estado.largura;
    let margem = 16;
    let util = largura - margem * 2;
    match estado.tela {
        Tela::Sobre => {
            janela.texto(margem, 30, &format!("Sobre o {NOME}"), janela.preto);
            let mut y = 56;
            for linha in janela.quebra(&plataforma::texto_sobre(), util) {
                janela.texto(margem, y, &linha, janela.preto);
                y += 17;
            }
            janela.botao(
                Retangulo { x: margem, y: estado.altura - 56, largura: 110, altura: 34 },
                "Fechar",
                true,
            );
        }
        Tela::Selecionando => {
            janela.texto(margem, 28, "Selecionar a folha .cue", janela.preto);
            let pasta = estado.pasta.display().to_string();
            let pasta_curta: String = if janela.largura_texto(&pasta) > util - 220 {
                format!("...{}", &pasta[pasta.len().saturating_sub(60)..])
            } else {
                pasta
            };
            janela.texto(margem, 50, &pasta_curta, janela.preto);
            janela.botao(
                Retangulo { x: largura - margem - 230, y: 12, largura: 110, altura: 30 },
                "Pasta acima",
                true,
            );
            janela.botao(
                Retangulo { x: largura - margem - 110, y: 12, largura: 110, altura: 30 },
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
                        Retangulo { x: margem, y: y - 15, largura: util, altura: 22 },
                        janela.fundo,
                        true,
                    );
                }
                let rotulo = if *eh_pasta {
                    format!("[pasta] {nome}")
                } else {
                    nome.clone()
                };
                janela.texto(margem + 6, y, &rotulo, janela.preto);
            }
            if estado.entradas.is_empty() {
                janela.texto(margem, topo + 20, "(nenhuma pasta ou arquivo .cue aqui)", janela.preto);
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
            let mut mostrado = estado.caminho.clone();
            while janela.largura_texto(&mostrado) > g.campo.largura - 12 && mostrado.len() > 4 {
                mostrado = format!("...{}", &mostrado[mostrado.char_indices().nth(4).map(|(i, _)| i).unwrap_or(mostrado.len())..]);
            }
            janela.texto(g.campo.x + 6, g.campo.y + 19, &mostrado, janela.preto);
            janela.botao(g.selecionar, "Selecionar...", true);

            janela.retangulo(
                Retangulo { x: margem, y: 80, largura: util, altura: 76 },
                janela.preto,
                false,
            );
            janela.texto(margem + 8, 96, "Formato de saída", janela.preto);
            for (r, rotulo, marcado) in [
                (g.radio_chd, "CHD (disco completo, com áudio)", estado.formato == Formato::Chd),
                (g.radio_iso, "ISO (só dados, qualquer emulador)", estado.formato == Formato::Iso),
                (g.radio_ambos, "Os dois", estado.formato == Formato::Ambos),
            ] {
                janela.retangulo(
                    Retangulo { x: r.x, y: r.y + 3, largura: 14, altura: 14 },
                    janela.branco,
                    true,
                );
                janela.retangulo(
                    Retangulo { x: r.x, y: r.y + 3, largura: 14, altura: 14 },
                    janela.preto,
                    false,
                );
                if marcado {
                    janela.retangulo(
                        Retangulo { x: r.x + 3, y: r.y + 6, largura: 8, altura: 8 },
                        janela.destaque,
                        true,
                    );
                }
                janela.texto(r.x + 22, r.y + 16, rotulo, janela.preto);
            }
            janela.retangulo(
                Retangulo { x: g.caixa_sem.x, y: g.caixa_sem.y + 3, largura: 14, altura: 14 },
                janela.branco,
                true,
            );
            janela.retangulo(
                Retangulo { x: g.caixa_sem.x, y: g.caixa_sem.y + 3, largura: 14, altura: 14 },
                janela.preto,
                false,
            );
            if estado.sem_compressao {
                janela.texto(g.caixa_sem.x + 2, g.caixa_sem.y + 16, "X", janela.destaque);
            }
            janela.texto(g.caixa_sem.x + 22, g.caixa_sem.y + 16, "CHD sem compressão", janela.preto);

            janela.botao(g.converter, "Converter", !estado.convertendo);
            janela.botao(g.sobre, "Sobre", true);
            janela.retangulo(g.progresso, janela.branco, true);
            janela.retangulo(g.progresso, janela.preto, false);
            let cheio = (g.progresso.largura - 2) * estado.porcento as i32 / 100;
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

            let mut y = 226;
            for linha in janela.quebra(plataforma::TEXTO_ISO, util) {
                janela.texto(margem, y, &linha, janela.preto);
                y += 17;
            }

            janela.retangulo(g.registro, janela.branco, true);
            janela.retangulo(g.registro, janela.preto, false);
            let visiveis = ((g.registro.altura - 12) / 17).max(1) as usize;
            let mut quebradas: Vec<String> = Vec::new();
            for linha in &estado.registro {
                quebradas.extend(janela.quebra(linha, g.registro.largura - 12));
            }
            let inicio = quebradas.len().saturating_sub(visiveis);
            let mut y = g.registro.y + 20;
            for linha in &quebradas[inicio..] {
                janela.texto(g.registro.x + 6, y, linha, janela.preto);
                y += 17;
            }

            janela.texto(
                margem,
                estado.altura - 14,
                &plataforma::linha_versao_sistema(),
                janela.preto,
            );
        }
    }
    unsafe { XFlush(janela.display) };
}

fn listar_pasta(pasta: &PathBuf) -> Vec<(String, bool)> {
    let mut pastas = Vec::new();
    let mut arquivos = Vec::new();
    if let Ok(leitura) = std::fs::read_dir(pasta) {
        for entrada in leitura.flatten() {
            let nome = entrada.file_name().to_string_lossy().into_owned();
            if nome.starts_with('.') {
                continue;
            }
            let eh_pasta = entrada.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if eh_pasta {
                pastas.push((nome, true));
            } else if nome.to_lowercase().ends_with(".cue") {
                arquivos.push((nome, false));
            }
        }
    }
    pastas.sort();
    arquivos.sort();
    pastas.extend(arquivos);
    pastas
}

fn iniciar_conversao(estado: &mut Estado) {
    let caminho = estado.caminho.trim().to_string();
    if caminho.is_empty() {
        estado
            .registro
            .push("Selecione ou arraste um arquivo .cue primeiro.".to_string());
        return;
    }
    let (emissor, receptor): (Sender<Mensagem>, Receiver<Mensagem>) = channel();
    estado.receptor = Some(receptor);
    estado.convertendo = true;
    estado.porcento = 0;
    let formato = estado.formato;
    let sem_compressao = estado.sem_compressao;
    std::thread::spawn(move || {
        let emissor_linha = emissor.clone();
        let mut registrar = move |linha: String| {
            let _ = emissor_linha.send(Mensagem::Linha(linha));
        };
        let emissor_progresso = emissor.clone();
        let mut progresso = move |feito: u64, total: u64| {
            let _ = emissor_progresso.send(Mensagem::Progresso(feito, total));
        };
        if let Err(erro) = conversao::converter(
            &PathBuf::from(caminho),
            formato,
            sem_compressao,
            &mut registrar,
            &mut progresso,
        ) {
            let _ = emissor.send(Mensagem::Linha(format!("ERRO: {erro}")));
        }
        let _ = emissor.send(Mensagem::Fim);
    });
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
        let tamanho = itens as usize * (formato.max(8) as usize / 8);
        let bytes = std::slice::from_raw_parts(dados, tamanho).to_vec();
        XFree(dados as *mut c_void);
        Some(bytes)
    }
}

fn decodificar_uri(uri: &str) -> Option<String> {
    let sem_esquema = uri.strip_prefix("file://")?;
    let caminho = if let Some(resto) = sem_esquema.strip_prefix("localhost") {
        resto
    } else if sem_esquema.starts_with('/') {
        sem_esquema
    } else {
        // file://maquina/caminho — fica só o caminho.
        &sem_esquema[sem_esquema.find('/')?..]
    };
    let mut bytes = Vec::new();
    let bruto = caminho.as_bytes();
    let mut i = 0;
    while i < bruto.len() {
        if bruto[i] == b'%' && i + 2 < bruto.len() {
            let hex = std::str::from_utf8(&bruto[i + 1..i + 3]).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(bruto[i]);
            i += 1;
        }
    }
    String::from_utf8(bytes).ok()
}

fn enviar_cliente(janela: &Janela, destino: Window, tipo: Atom, dados: [c_long; 5]) {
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

pub fn executar() {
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
        let tela = XDefaultScreen(display);
        let raiz = XRootWindow(display, tela);
        let preto = XBlackPixel(display, tela);
        let branco = XWhitePixel(display, tela);
        let janela_id = XCreateSimpleWindow(display, raiz, 0, 0, 760, 620, 1, preto, branco);
        XStoreName(
            display,
            janela_id,
            cstr(&format!("{NOME} {VERSAO} — CUE/BIN para CHD e ISO")).as_ptr(),
        );
        XSelectInput(
            display,
            janela_id,
            EXPOSURE_MASK | KEY_PRESS_MASK | BUTTON_PRESS_MASK | STRUCTURE_NOTIFY_MASK | PROPERTY_CHANGE_MASK,
        );
        let gc = XCreateGC(display, janela_id, 0, std::ptr::null_mut());
        let fonte = {
            let mut f = XLoadQueryFont(
                display,
                cstr("-misc-fixed-medium-r-normal--15-*-*-*-*-*-iso8859-1").as_ptr(),
            );
            if f.is_null() {
                f = XLoadQueryFont(display, cstr("fixed").as_ptr());
            }
            if !f.is_null() {
                // XFontStruct começa com XExtData* e Font (xid) no deslocamento 8.
                let id_fonte = std::ptr::read_unaligned((f as *const u8).add(8) as *const c_ulong);
                XSetFont(display, gc, id_fonte);
            }
            f
        };
        let atomo = |nome: &str| XInternAtom(display, cstr(nome).as_ptr(), 0);
        let atomos = Atomo {
            wm_delete: atomo("WM_DELETE_WINDOW"),
            xdnd_aware: atomo("XdndAware"),
            xdnd_enter: atomo("XdndEnter"),
            xdnd_position: atomo("XdndPosition"),
            xdnd_status: atomo("XdndStatus"),
            xdnd_drop: atomo("XdndDrop"),
            xdnd_finished: atomo("XdndFinished"),
            xdnd_selection: atomo("XdndSelection"),
            xdnd_action_copy: atomo("XdndActionCopy"),
            uri_list: atomo("text/uri-list"),
            utf8: atomo("UTF8_STRING"),
            clipboard: atomo("CLIPBOARD"),
            propriedade_soltar: atomo("CUE2CHD_DROP"),
            propriedade_colar: atomo("CUE2CHD_COLAR"),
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
                XA_ATOM + 2, // XA_CARDINAL = 6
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

        let argumento = std::env::args().nth(1).unwrap_or_default();
        let pasta_inicial = if argumento.is_empty() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
        } else {
            PathBuf::from(&argumento)
                .parent()
                .map(|p| p.to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")))
        };
        let mut estado = Estado {
            caminho: argumento,
            formato: Formato::Chd,
            sem_compressao: false,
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
            altura: 620,
            receptor: None,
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
                        if c.width > 0 && (c.width != estado.largura || c.height != estado.altura) {
                            estado.largura = c.width;
                            estado.altura = c.height;
                            redesenhar = true;
                        }
                    }
                    EV_CLIENT_MESSAGE => {
                        let cliente = evento.cliente;
                        if cliente.message_type == janela.atomos.wm_delete {
                            fechar = true;
                        } else if cliente.message_type == janela.atomos.xdnd_enter {
                            janela.origem_arrasto = cliente.data[0] as Window;
                        } else if cliente.message_type == janela.atomos.xdnd_position {
                            janela.origem_arrasto = cliente.data[0] as Window;
                            enviar_cliente(
                                &janela,
                                janela.origem_arrasto,
                                janela.atomos.xdnd_status,
                                [
                                    janela.janela as c_long,
                                    1, // aceita soltar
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
                        if selecao.property == janela.atomos.propriedade_soltar {
                            if let Some(bytes) = ler_propriedade(&janela, selecao.property) {
                                let texto = String::from_utf8_lossy(&bytes);
                                if let Some(uri) = texto.lines().next() {
                                    if let Some(caminho) = decodificar_uri(uri.trim()) {
                                        estado.caminho = caminho;
                                        estado.tela = Tela::Principal;
                                        redesenhar = true;
                                    }
                                }
                            }
                            if janela.origem_arrasto != 0 {
                                enviar_cliente(
                                    &janela,
                                    janela.origem_arrasto,
                                    janela.atomos.xdnd_finished,
                                    [janela.janela as c_long, 1, janela.atomos.xdnd_action_copy as c_long, 0, 0],
                                );
                                janela.origem_arrasto = 0;
                            }
                        } else if selecao.property == janela.atomos.propriedade_colar {
                            if let Some(bytes) = ler_propriedade(&janela, selecao.property) {
                                let texto = String::from_utf8_lossy(&bytes);
                                estado.caminho = texto.trim().to_string();
                                redesenhar = true;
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
                        let controle = tecla.state & 4 != 0;
                        match keysym {
                            0xff08 => {
                                estado.caminho.pop();
                                redesenhar = true;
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
                            _ if controle && (keysym == b'v' as c_ulong || keysym == b'V' as c_ulong) => {
                                XConvertSelection(
                                    display,
                                    janela.atomos.clipboard,
                                    janela.atomos.utf8,
                                    janela.atomos.propriedade_colar,
                                    janela.janela,
                                    CURRENT_TIME,
                                );
                            }
                            _ if n > 0 && estado.tela == Tela::Principal => {
                                let bytes: Vec<u8> =
                                    buffer[..n as usize].iter().map(|&b| b as u8).collect();
                                if let Ok(texto) = std::str::from_utf8(&bytes) {
                                    if texto.chars().all(|c| !c.is_control()) {
                                        estado.caminho.push_str(texto);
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
                                    let maximo = estado.entradas.len().saturating_sub(1);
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
                                    } else if y >= 61 {
                                        let indice = estado.rolagem + ((y - 61) / 22) as usize;
                                        if let Some((nome, eh_pasta)) =
                                            estado.entradas.get(indice).cloned()
                                        {
                                            if eh_pasta {
                                                estado.pasta = estado.pasta.join(nome);
                                                estado.entradas = listar_pasta(&estado.pasta);
                                                estado.rolagem = 0;
                                            } else {
                                                estado.caminho =
                                                    estado.pasta.join(nome).display().to_string();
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
                                    if g.selecionar.contem(x, y) {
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
            if let Some(receptor) = &estado.receptor {
                loop {
                    match receptor.try_recv() {
                        Ok(Mensagem::Linha(linha)) => {
                            estado.registro.push(linha);
                            redesenhar = true;
                        }
                        Ok(Mensagem::Progresso(feito, total)) => {
                            estado.porcento =
                                if total == 0 { 100 } else { feito * 100 / total };
                            redesenhar = true;
                        }
                        Ok(Mensagem::Fim) => {
                            estado.convertendo = false;
                            redesenhar = true;
                        }
                        Err(_) => break,
                    }
                }
            }
            if redesenhar {
                desenhar(&janela, &estado);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        XCloseDisplay(display);
    }
}

// XA_STRING é o alvo alternativo de colar em servidores antigos.
const _: Atom = XA_STRING;
