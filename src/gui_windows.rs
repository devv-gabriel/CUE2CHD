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

//! GUI nativa do Windows: janela Win32 escrita à mão sobre a API do sistema
//! (FFI direto, sem biblioteca gráfica externa). Versão-sistema: Windows —
//! GUI nativa Win32 (executável único cue2chd: GUI sem argumentos, CLI com comandos).

use crate::conversao::{self, Formato};
use crate::plataforma;
use crate::{NOME, VERSAO};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Mutex;

type Handle = *mut core::ffi::c_void;
type Resultado = isize;

const WS_OVERLAPPEDWINDOW: u32 = 0x00cf0000;
const WS_VISIBLE: u32 = 0x10000000;
const WS_CHILD: u32 = 0x40000000;
const WS_BORDER: u32 = 0x00800000;
const WS_TABSTOP: u32 = 0x00010000;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_MULTILINE: u32 = 0x0004;
const ES_READONLY: u32 = 0x0800;
const ES_AUTOVSCROLL: u32 = 0x0040;
const WS_VSCROLL: u32 = 0x00200000;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_AUTORADIOBUTTON: u32 = 0x0009;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BS_GROUPBOX: u32 = 0x0007;
const WM_DESTROY: u32 = 0x0002;
const WM_SETICON: u32 = 0x0080;
const WM_COMMAND: u32 = 0x0111;
const WM_DROPFILES: u32 = 0x0233;
const WM_SETFONT: u32 = 0x0030;
const WM_APP: u32 = 0x8000;
const BM_SETCHECK: u32 = 0x00f1;
const BM_GETCHECK: u32 = 0x00f0;
const PBM_SETPOS: u32 = 0x0402;
const SW_SHOW: i32 = 5;
const CW_USEDEFAULT: i32 = i32::MIN;

const ID_CAMPO_CUE: usize = 101;
const ID_SELECIONAR: usize = 102;
const ID_RADIO_CHD: usize = 103;
const ID_RADIO_ISO: usize = 104;
const ID_RADIO_AMBOS: usize = 105;
const ID_SEM_COMPRESSAO: usize = 106;
const ID_CONVERTER: usize = 107;
const ID_SOBRE: usize = 108;
const ID_PROGRESSO: usize = 109;
const ID_REGISTRO: usize = 110;

static FILA_MENSAGENS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static JANELA_PRINCIPAL: Mutex<usize> = Mutex::new(0);

#[repr(C)]
struct WndClassW {
    estilo: u32,
    procedimento: Option<extern "system" fn(Handle, u32, usize, isize) -> Resultado>,
    extra_classe: i32,
    extra_janela: i32,
    instancia: Handle,
    icone: Handle,
    cursor: Handle,
    fundo: Handle,
    menu: *const u16,
    nome_classe: *const u16,
}

#[repr(C)]
struct Msg {
    janela: Handle,
    mensagem: u32,
    wparam: usize,
    lparam: isize,
    tempo: u32,
    ponto_x: i32,
    ponto_y: i32,
}

#[repr(C)]
struct OpenFileNameW {
    tamanho: u32,
    dono: Handle,
    instancia: Handle,
    filtro: *const u16,
    filtro_personalizado: *mut u16,
    max_filtro_personalizado: u32,
    indice_filtro: u32,
    arquivo: *mut u16,
    max_arquivo: u32,
    titulo_arquivo: *mut u16,
    max_titulo: u32,
    pasta_inicial: *const u16,
    titulo: *const u16,
    flags: u32,
    deslocamento_arquivo: u16,
    deslocamento_extensao: u16,
    extensao_padrao: *const u16,
    dados: isize,
    gancho: Option<extern "system" fn(Handle, u32, usize, isize) -> usize>,
    nome_modelo: *const u16,
    reservado: *mut core::ffi::c_void,
    reservado2: u32,
    flags_ex: u32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(classe: *const WndClassW) -> u16;
    fn CreateWindowExW(
        estilo_ex: u32,
        classe: *const u16,
        titulo: *const u16,
        estilo: u32,
        x: i32,
        y: i32,
        largura: i32,
        altura: i32,
        pai: Handle,
        menu: Handle,
        instancia: Handle,
        parametro: *mut core::ffi::c_void,
    ) -> Handle;
    fn DefWindowProcW(janela: Handle, mensagem: u32, w: usize, l: isize) -> Resultado;
    fn ShowWindow(janela: Handle, comando: i32) -> i32;
    fn UpdateWindow(janela: Handle) -> i32;
    fn GetMessageW(msg: *mut Msg, janela: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> Resultado;
    fn PostQuitMessage(codigo: i32);
    fn GetDlgItem(janela: Handle, id: i32) -> Handle;
    fn SendMessageW(janela: Handle, mensagem: u32, w: usize, l: isize) -> Resultado;
    fn PostMessageW(janela: Handle, mensagem: u32, w: usize, l: isize) -> i32;
    fn SetWindowTextW(janela: Handle, texto: *const u16) -> i32;
    fn GetWindowTextW(janela: Handle, texto: *mut u16, max: i32) -> i32;
    fn GetWindowTextLengthW(janela: Handle) -> i32;
    fn MessageBoxW(dono: Handle, texto: *const u16, titulo: *const u16, tipo: u32) -> i32;
    fn EnableWindow(janela: Handle, habilitar: i32) -> i32;
    fn LoadCursorW(instancia: Handle, nome: *const u16) -> Handle;
    fn LoadIconW(instancia: Handle, nome: *const u16) -> Handle;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(nome: *const u16) -> Handle;
}
#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(estrutura: *mut OpenFileNameW) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn DragAcceptFiles(janela: Handle, aceitar: i32);
    fn DragQueryFileW(soltar: Handle, indice: u32, arquivo: *mut u16, max: u32) -> u32;
    fn DragFinish(soltar: Handle);
}
#[link(name = "gdi32")]
extern "system" {
    fn GetStockObject(objeto: i32) -> Handle;
}
#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControls();
    fn FreeConsole() -> i32;
}

fn largo(texto: &str) -> Vec<u16> {
    OsStr::new(texto)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn registrar(linha: String) {
    FILA_MENSAGENS.lock().unwrap().push(linha);
    let janela = *JANELA_PRINCIPAL.lock().unwrap();
    if janela != 0 {
        unsafe { PostMessageW(janela as Handle, WM_APP + 2, 0, 0) };
    }
}

fn texto_do_campo(janela: Handle, id: usize) -> String {
    unsafe {
        let campo = GetDlgItem(janela, id as i32);
        let tamanho = GetWindowTextLengthW(campo);
        if tamanho <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; tamanho as usize + 1];
        GetWindowTextW(campo, buffer.as_mut_ptr(), tamanho + 1);
        String::from_utf16_lossy(&buffer[..tamanho as usize])
    }
}

fn marcado(janela: Handle, id: usize) -> bool {
    unsafe { SendMessageW(GetDlgItem(janela, id as i32), BM_GETCHECK, 0, 0) == 1 }
}

fn converter_em_segundo_plano(cue: PathBuf, formato: Formato, sem_compressao: bool) {
    std::thread::spawn(move || {
        let janela = *JANELA_PRINCIPAL.lock().unwrap() as Handle;
        let mut progresso = |feito: u64, total: u64| {
            let porcento = if total == 0 { 100 } else { feito * 100 / total };
            unsafe { PostMessageW(janela, WM_APP + 1, porcento as usize, 0) };
        };
        let mut registrar_linha = |linha: String| registrar(linha);
        if let Err(erro) = conversao::converter(
            &cue,
            formato,
            sem_compressao,
            &mut registrar_linha,
            &mut progresso,
        ) {
            registrar(format!("ERRO: {erro}"));
        }
        unsafe { PostMessageW(janela, WM_APP + 3, 0, 0) };
    });
}

extern "system" fn procedimento(janela: Handle, mensagem: u32, w: usize, l: isize) -> Resultado {
    unsafe {
        match mensagem {
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_DROPFILES => {
                let soltar = w as Handle;
                let mut buffer = vec![0u16; 1024];
                let quantidade = DragQueryFileW(soltar, 0, buffer.as_mut_ptr(), 1024);
                if quantidade > 0 {
                    buffer.truncate(quantidade as usize);
                    let caminho = String::from_utf16_lossy(&buffer);
                    let campo = GetDlgItem(janela, ID_CAMPO_CUE as i32);
                    SetWindowTextW(campo, largo(&caminho).as_ptr());
                }
                DragFinish(soltar);
                0
            }
            WM_COMMAND => {
                let id = w & 0xffff;
                match id {
                    ID_SELECIONAR => {
                        let mut arquivo = vec![0u16; 1024];
                        let filtro = largo("Folha CUE (*.cue)\0*.cue\0Todos os arquivos (*.*)\0*.*\0");
                        let titulo = largo("Selecionar a folha CUE");
                        let mut estrutura: OpenFileNameW = std::mem::zeroed();
                        estrutura.tamanho = std::mem::size_of::<OpenFileNameW>() as u32;
                        estrutura.dono = janela;
                        estrutura.filtro = filtro.as_ptr();
                        estrutura.arquivo = arquivo.as_mut_ptr();
                        estrutura.max_arquivo = 1024;
                        estrutura.titulo = titulo.as_ptr();
                        estrutura.flags = 0x00001000 | 0x00000800; // arquivo precisa existir
                        if GetOpenFileNameW(&mut estrutura) != 0 {
                            let fim = arquivo.iter().position(|&c| c == 0).unwrap_or(0);
                            let caminho = String::from_utf16_lossy(&arquivo[..fim]);
                            let campo = GetDlgItem(janela, ID_CAMPO_CUE as i32);
                            SetWindowTextW(campo, largo(&caminho).as_ptr());
                        }
                    }
                    ID_SOBRE => {
                        let texto = plataforma::texto_sobre();
                        MessageBoxW(
                            janela,
                            largo(&texto).as_ptr(),
                            largo(&format!("Sobre o {NOME}")).as_ptr(),
                            0x40,
                        );
                    }
                    ID_CONVERTER => {
                        let caminho = texto_do_campo(janela, ID_CAMPO_CUE);
                        if caminho.trim().is_empty() {
                            MessageBoxW(
                                janela,
                                largo("Selecione ou arraste um arquivo .cue primeiro.").as_ptr(),
                                largo(NOME).as_ptr(),
                                0x30,
                            );
                            return 0;
                        }
                        let formato = if marcado(janela, ID_RADIO_ISO) {
                            Formato::Iso
                        } else if marcado(janela, ID_RADIO_AMBOS) {
                            Formato::Ambos
                        } else {
                            Formato::Chd
                        };
                        EnableWindow(GetDlgItem(janela, ID_CONVERTER as i32), 0);
                        SendMessageW(GetDlgItem(janela, ID_PROGRESSO as i32), PBM_SETPOS, 0, 0);
                        converter_em_segundo_plano(
                            PathBuf::from(caminho.trim()),
                            formato,
                            marcado(janela, ID_SEM_COMPRESSAO),
                        );
                    }
                    _ => {}
                }
                0
            }
            m if m == WM_APP + 1 => {
                SendMessageW(GetDlgItem(janela, ID_PROGRESSO as i32), PBM_SETPOS, w, 0);
                0
            }
            m if m == WM_APP + 2 => {
                let linhas: Vec<String> = FILA_MENSAGENS.lock().unwrap().drain(..).collect();
                let registro = GetDlgItem(janela, ID_REGISTRO as i32);
                let atual = texto_do_campo(janela, ID_REGISTRO);
                let novo = format!("{}{}\r\n", atual, linhas.join("\r\n"));
                SetWindowTextW(registro, largo(&novo).as_ptr());
                0
            }
            m if m == WM_APP + 3 => {
                EnableWindow(GetDlgItem(janela, ID_CONVERTER as i32), 1);
                0
            }
            _ => DefWindowProcW(janela, mensagem, w, l),
        }
    }
}

fn controle(
    pai: Handle,
    instancia: Handle,
    classe: &str,
    texto: &str,
    estilo: u32,
    x: i32,
    y: i32,
    largura: i32,
    altura: i32,
    id: usize,
) -> Handle {
    unsafe {
        let janela = CreateWindowExW(
            0,
            largo(classe).as_ptr(),
            largo(texto).as_ptr(),
            WS_CHILD | WS_VISIBLE | estilo,
            x,
            y,
            largura,
            altura,
            pai,
            id as Handle,
            instancia,
            std::ptr::null_mut(),
        );
        // Fonte padrão da interface (DEFAULT_GUI_FONT = 17).
        SendMessageW(janela, WM_SETFONT, GetStockObject(17) as usize, 1);
        janela
    }
}

pub fn executar() {
    unsafe {
        // Executável único de console (para a CLI funcionar): ao abrir a
        // GUI, solta o console para não ficar janela preta atrás.
        FreeConsole();
        InitCommonControls();
        let instancia = GetModuleHandleW(std::ptr::null());
        let nome_classe = largo("CUE2CHDJanela");
        let classe = WndClassW {
            estilo: 0,
            procedimento: Some(procedimento),
            extra_classe: 0,
            extra_janela: 0,
            instancia,
            // Ícone oficial embutido como recurso (RT_GROUP_ICON id 1,
            // gerado pelo build.rs a partir de icones/cue2chd.ico).
            icone: LoadIconW(instancia, 1 as *const u16),
            cursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
            fundo: (5 + 1) as Handle, // COLOR_WINDOW + 1
            menu: std::ptr::null(),
            nome_classe: nome_classe.as_ptr(),
        };
        RegisterClassW(&classe);
        let janela = CreateWindowExW(
            0,
            nome_classe.as_ptr(),
            largo(&format!("{NOME} {VERSAO} — CUE/BIN para CHD e ISO")).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            520,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instancia,
            std::ptr::null_mut(),
        );
        *JANELA_PRINCIPAL.lock().unwrap() = janela as usize;
        let icone = LoadIconW(instancia, 1 as *const u16);
        SendMessageW(janela, WM_SETICON, 1, icone as isize); // ICON_BIG
        SendMessageW(janela, WM_SETICON, 0, icone as isize); // ICON_SMALL
        DragAcceptFiles(janela, 1);

        controle(janela, instancia, "STATIC", "Arquivo .cue (arraste para cá ou selecione):", 0, 16, 14, 420, 20, 0);
        controle(janela, instancia, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, 16, 38, 480, 26, ID_CAMPO_CUE);
        controle(janela, instancia, "BUTTON", "Selecionar...", WS_TABSTOP | BS_PUSHBUTTON, 506, 38, 110, 26, ID_SELECIONAR);

        controle(janela, instancia, "BUTTON", "Formato de saída", BS_GROUPBOX, 16, 76, 600, 64, 0);
        let radio_chd = controle(janela, instancia, "BUTTON", "CHD (disco completo, com áudio)", WS_TABSTOP | BS_AUTORADIOBUTTON, 28, 98, 260, 22, ID_RADIO_CHD);
        controle(janela, instancia, "BUTTON", "ISO (só dados, qualquer emulador)", WS_TABSTOP | BS_AUTORADIOBUTTON, 300, 98, 260, 22, ID_RADIO_ISO);
        controle(janela, instancia, "BUTTON", "Os dois", WS_TABSTOP | BS_AUTORADIOBUTTON, 28, 118, 90, 22, ID_RADIO_AMBOS);
        controle(janela, instancia, "BUTTON", "CHD sem compressão", WS_TABSTOP | BS_AUTOCHECKBOX, 300, 118, 200, 22, ID_SEM_COMPRESSAO);
        SendMessageW(radio_chd, BM_SETCHECK, 1, 0);

        controle(janela, instancia, "BUTTON", "Converter", WS_TABSTOP | BS_PUSHBUTTON, 16, 152, 140, 34, ID_CONVERTER);
        controle(janela, instancia, "BUTTON", "Sobre", WS_TABSTOP | BS_PUSHBUTTON, 166, 152, 90, 34, ID_SOBRE);
        controle(janela, instancia, "msctls_progress32", "", WS_BORDER, 266, 158, 350, 22, ID_PROGRESSO);

        controle(janela, instancia, "STATIC", plataforma::TEXTO_ISO, 0, 16, 194, 600, 42, 0);
        controle(janela, instancia, "EDIT", "", WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL, 16, 242, 600, 226, ID_REGISTRO);

        ShowWindow(janela, SW_SHOW);
        UpdateWindow(janela);
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
