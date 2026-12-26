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

use crate::conversao::{self, Formato, OpcoesConversao};
use crate::disco::ModoSubcanal;
use crate::iso::TamanhoSetorIso;
use crate::plataforma;
use crate::{NOME, VERSAO};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

type Handle = *mut core::ffi::c_void;
type Resultado = isize;

const WS_OVERLAPPEDWINDOW: u32 = 0x00cf0000;
const WS_VISIBLE: u32 = 0x10000000;
const WS_CHILD: u32 = 0x40000000;
const WS_BORDER: u32 = 0x00800000;
const WS_TABSTOP: u32 = 0x00010000;
const WS_GROUP: u32 = 0x00020000;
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
const WM_CLOSE: u32 = 0x0010;
const EM_LIMITTEXT: u32 = 0x00c5;
const EM_SETSEL: u32 = 0x00b1;
const EM_SCROLLCARET: u32 = 0x00b7;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_SIZE: u32 = 0x0005;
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
const ID_AUDIO_EXPERIMENTAL: usize = 111;
const ID_SUBCANAL_PRESERVAR: usize = 112;
const ID_SUBCANAL_GERAR: usize = 113;
const ID_SUBCANAL_DESCARTAR: usize = 114;
const ID_SETOR_2048: usize = 115;
const ID_SETOR_2324: usize = 116;
const ID_SETOR_2336: usize = 117;

static FILA_MENSAGENS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static JANELA_PRINCIPAL: Mutex<usize> = Mutex::new(0);
/// Verdadeiro enquanto a thread de conversão roda: impede fechar a
/// janela (o processo terminaria no meio da escrita do CHD/ISO) e
/// iniciar uma segunda conversão.
static EM_CONVERSAO: AtomicBool = AtomicBool::new(false);

/// Trava um mutex sem entrar em pânico se ele estiver envenenado (um
/// pânico anterior segurando a trava não pode derrubar a GUI inteira,
/// ainda mais dentro do procedimento de janela chamado pelo sistema).
fn travar<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex
        .lock()
        .unwrap_or_else(|envenenado| envenenado.into_inner())
}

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
    // `lPrivate` do MSG real (desde o Windows Vista): sem este campo a
    // estrutura ficava 8 bytes menor que a do sistema e o
    // GetMessageW escrevia além do fim da variável na pilha.
    privado: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PontoWin {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MinMaxInfo {
    reservado: PontoWin,
    tamanho_maximo: PontoWin,
    posicao_maxima: PontoWin,
    rastreio_minimo: PontoWin,
    rastreio_maximo: PontoWin,
}

#[repr(C)]
#[derive(Default)]
struct RetanguloWin {
    esquerda: i32,
    topo: i32,
    direita: i32,
    fundo: i32,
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

// Tamanhos das estruturas conferidos em tempo de compilação contra os
// do Win32 (64 e 32 bits): divergência aqui é corrupção de memória.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<Msg>() == 48);
    assert!(std::mem::size_of::<WndClassW>() == 72);
    assert!(std::mem::size_of::<OpenFileNameW>() == 152);
};
#[cfg(target_pointer_width = "32")]
const _: () = {
    assert!(std::mem::size_of::<Msg>() == 32);
    assert!(std::mem::size_of::<WndClassW>() == 40);
    assert!(std::mem::size_of::<OpenFileNameW>() == 88);
};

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
    fn IsDialogMessageW(janela: Handle, msg: *mut Msg) -> i32;
    fn GetClientRect(janela: Handle, retangulo: *mut RetanguloWin) -> i32;
    fn MoveWindow(
        janela: Handle,
        x: i32,
        y: i32,
        largura: i32,
        altura: i32,
        redesenhar: i32,
    ) -> i32;
    fn LoadCursorW(instancia: Handle, nome: *const u16) -> Handle;
    fn LoadIconW(instancia: Handle, nome: *const u16) -> Handle;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(nome: *const u16) -> Handle;
    fn GetLastError() -> u32;
    // FreeConsole é do kernel32 (não do comctl32): declarar na DLL
    // errada faz o carregador recusar o executável ao abrir.
    fn FreeConsole() -> i32;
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
}

fn largo(texto: &str) -> Vec<u16> {
    OsStr::new(texto)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn registrar(linha: String) {
    {
        let mut fila = travar(&FILA_MENSAGENS);
        fila.push_back(linha);
        // Teto para a fila não crescer sem limite se a interface ficar
        // bloqueada (ex.: caixa de diálogo aberta) durante a conversão.
        while fila.len() > 10_000 {
            fila.pop_front();
        }
    }
    let janela = *travar(&JANELA_PRINCIPAL);
    if janela != 0 {
        unsafe { PostMessageW(janela as Handle, WM_APP + 2, 0, 0) };
    }
}

/// Conteúdo do campo em UTF-16 exato, como o Windows guarda. Manter as
/// unidades originais preserva caminhos com surrogates solitários
/// (nomes válidos no NTFS) que uma conversão para `String` destruiria.
fn largo_do_campo(janela: Handle, id: usize) -> Vec<u16> {
    unsafe {
        let campo = GetDlgItem(janela, id as i32);
        if campo.is_null() {
            return Vec::new();
        }
        let tamanho = GetWindowTextLengthW(campo);
        if tamanho <= 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u16; tamanho as usize + 1];
        // Usa o retorno (caracteres realmente copiados, sem o NUL): o
        // texto pode ter mudado entre medir e copiar.
        let copiados = GetWindowTextW(campo, buffer.as_mut_ptr(), tamanho + 1);
        buffer.truncate(copiados.clamp(0, tamanho) as usize);
        buffer
    }
}

fn texto_do_campo(janela: Handle, id: usize) -> String {
    String::from_utf16_lossy(&largo_do_campo(janela, id))
}

/// Caminho do campo, com espaços das bordas removidos (digitação
/// manual), sem perder nenhuma unidade UTF-16 do meio.
fn caminho_do_campo(janela: Handle, id: usize) -> OsString {
    let largo = largo_do_campo(janela, id);
    let eh_espaco = |c: &u16| matches!(c, 0x20 | 0x09 | 0x0d | 0x0a);
    let inicio = largo
        .iter()
        .position(|c| !eh_espaco(c))
        .unwrap_or(largo.len());
    let fim = largo
        .iter()
        .rposition(|c| !eh_espaco(c))
        .map(|i| i + 1)
        .unwrap_or(inicio);
    let fatia = &largo[inicio..fim];
    // Copiar caminho do Explorer/terminal traz aspas envolventes.
    let fatia = if fatia.len() >= 2 && fatia[0] == 0x22 && fatia[fatia.len() - 1] == 0x22 {
        &fatia[1..fatia.len() - 1]
    } else {
        fatia
    };
    OsString::from_wide(fatia)
}

/// Escreve UTF-16 exato no campo do .cue (arrastar-e-soltar e diálogo
/// de seleção não passam por `String`, para não corromper o caminho).
fn definir_campo_cue(janela: Handle, caminho: &[u16]) {
    let fim = caminho
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(caminho.len());
    let mut com_nul: Vec<u16> = caminho[..fim].to_vec();
    com_nul.push(0);
    unsafe {
        let campo = GetDlgItem(janela, ID_CAMPO_CUE as i32);
        if !campo.is_null() {
            SetWindowTextW(campo, com_nul.as_ptr());
        }
    }
}

/// Controles travados durante a conversão (tudo menos Sobre):
/// mudar formato/opções/caminho no meio não afeta a conversão em
/// curso e só confunde o que está saindo.
const IDS_TRAVADOS: [usize; 14] = [
    ID_CAMPO_CUE,
    ID_SELECIONAR,
    ID_RADIO_CHD,
    ID_RADIO_ISO,
    ID_RADIO_AMBOS,
    ID_SEM_COMPRESSAO,
    ID_CONVERTER,
    ID_AUDIO_EXPERIMENTAL,
    ID_SUBCANAL_PRESERVAR,
    ID_SUBCANAL_GERAR,
    ID_SUBCANAL_DESCARTAR,
    ID_SETOR_2048,
    ID_SETOR_2324,
    ID_SETOR_2336,
];

unsafe fn travar_controles(janela: Handle, travar: bool) {
    unsafe {
        for id in IDS_TRAVADOS {
            let controle = GetDlgItem(janela, id as i32);
            if !controle.is_null() {
                EnableWindow(controle, if travar { 0 } else { 1 });
            }
        }
    }
}

fn marcado(janela: Handle, id: usize) -> bool {
    unsafe {
        let controle = GetDlgItem(janela, id as i32);
        !controle.is_null() && SendMessageW(controle, BM_GETCHECK, 0, 0) == 1
    }
}

/// Inicia a thread de conversão. Quem chama já marcou `EM_CONVERSAO`;
/// devolve `false` (e desmarca) se a thread não pôde ser criada. A
/// thread só fala com a interface por `PostMessageW` + fila protegida,
/// nunca chamando a API da janela diretamente.
fn converter_em_segundo_plano(
    cue: PathBuf,
    formato: Formato,
    sem_compressao: bool,
    opcoes: OpcoesConversao,
) -> bool {
    let janela = *travar(&JANELA_PRINCIPAL);
    let resultado = std::thread::Builder::new()
        .name("conversao".to_string())
        .spawn(move || {
            let avisar = |mensagem: u32, w: usize| {
                if janela != 0 {
                    unsafe { PostMessageW(janela as Handle, mensagem, w, 0) };
                }
            };
            let mut ultimo_porcento: Option<u128> = None;
            let mut progresso = |feito: u64, total: u64| {
                // u128: feito * 100 não estoura, e o teto é 100%.
                // Só posta quando o porcento muda: o ISO chama por
                // setor e inundava a fila de mensagens da janela
                // (limite do sistema ~10 mil, o resto se perdia e o
                // registro atrasava atrás do progresso).
                let porcento = if total == 0 {
                    100
                } else {
                    ((feito as u128 * 100) / total as u128).min(100)
                };
                if ultimo_porcento != Some(porcento) {
                    ultimo_porcento = Some(porcento);
                    avisar(WM_APP + 1, porcento as usize);
                }
            };
            let mut registrar_linha = |linha: String| registrar(linha);
            // Um pânico na conversão não pode deixar o botão Converter
            // desligado para sempre nem a janela impossível de fechar.
            let desfecho = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                conversao::converter_com_opcoes(
                    &cue,
                    formato,
                    sem_compressao,
                    opcoes,
                    &mut registrar_linha,
                    &mut progresso,
                )
            }));
            match desfecho {
                Ok(Ok(())) => {}
                Ok(Err(erro)) => registrar(format!("ERRO: {erro}")),
                Err(_) => {
                    registrar("ERRO: falha interna inesperada durante a conversão.".to_string())
                }
            }
            EM_CONVERSAO.store(false, Ordering::SeqCst);
            avisar(WM_APP + 3, 0);
        });
    if resultado.is_err() {
        EM_CONVERSAO.store(false, Ordering::SeqCst);
        false
    } else {
        true
    }
}

extern "system" fn procedimento(janela: Handle, mensagem: u32, w: usize, l: isize) -> Resultado {
    // Pânico não pode atravessar a fronteira para o código do sistema
    // que chamou este procedimento (isso abortaria o processo).
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        procedimento_interno(janela, mensagem, w, l)
    }))
    .unwrap_or(0)
}

unsafe fn procedimento_interno(janela: Handle, mensagem: u32, w: usize, l: isize) -> Resultado {
    unsafe {
        match mensagem {
            WM_CLOSE => {
                if EM_CONVERSAO.load(Ordering::SeqCst) {
                    let texto = largo(
                        "Uma conversão está em andamento. Aguarde ela terminar \
                         antes de fechar, para não deixar o arquivo incompleto.",
                    );
                    let titulo = largo(NOME);
                    MessageBoxW(janela, texto.as_ptr(), titulo.as_ptr(), 0x30);
                    0
                } else {
                    DefWindowProcW(janela, mensagem, w, l)
                }
            }
            WM_GETMINMAXINFO => {
                // Abaixo do tamanho de desenho os controles fixos
                // ficavam cortados sem rolagem.
                if l != 0 {
                    let info = &mut *(l as *mut MinMaxInfo);
                    info.rastreio_minimo = PontoWin { x: 640, y: 652 };
                }
                0
            }
            WM_SIZE => {
                // Campo, progresso e registro acompanham a janela;
                // o resto do desenho é fixo à esquerda/topo.
                let mut cliente = RetanguloWin::default();
                if GetClientRect(janela, &mut cliente) != 0 {
                    let largura = cliente.direita - cliente.esquerda;
                    let altura = cliente.fundo - cliente.topo;
                    let util = (largura - 32).max(0);
                    let mover = |id: usize, x: i32, y: i32, larg: i32, alt: i32| {
                        let controle = GetDlgItem(janela, id as i32);
                        if !controle.is_null() {
                            MoveWindow(controle, x, y, larg.max(0), alt.max(0), 1);
                        }
                    };
                    mover(ID_CAMPO_CUE, 16, 38, (util - 120).max(0), 26);
                    mover(ID_SELECIONAR, 16 + util - 110, 38, 110, 26);
                    mover(ID_PROGRESSO, 266, 290, (util - 250).max(0), 22);
                    mover(ID_REGISTRO, 16, 374, util, (altura - 390).max(60));
                }
                0
            }
            WM_DESTROY => {
                *travar(&JANELA_PRINCIPAL) = 0;
                PostQuitMessage(0);
                0
            }
            WM_DROPFILES => {
                let soltar = w as Handle;
                if EM_CONVERSAO.load(Ordering::SeqCst) {
                    if !soltar.is_null() {
                        DragFinish(soltar);
                    }
                    return 0;
                }
                if !soltar.is_null() {
                    // Primeiro pergunta o tamanho: caminho longo (acima
                    // de 1024 caracteres) não pode ser truncado em
                    // silêncio, virando outro arquivo.
                    let necessario = DragQueryFileW(soltar, 0, std::ptr::null_mut(), 0);
                    if necessario > 0 && necessario <= 1_048_576 {
                        let mut buffer = vec![0u16; necessario as usize + 1];
                        let quantidade =
                            DragQueryFileW(soltar, 0, buffer.as_mut_ptr(), buffer.len() as u32);
                        buffer.truncate((quantidade as usize).min(necessario as usize));
                        if !buffer.is_empty() {
                            definir_campo_cue(janela, &buffer);
                        }
                    }
                    DragFinish(soltar);
                }
                0
            }
            WM_COMMAND => {
                // Só clique de botão (notificação 0 na palavra alta);
                // outras notificações com o mesmo id não disparam ação.
                if w >> 16 != 0 {
                    return 0;
                }
                let id = w & 0xffff;
                match id {
                    ID_SELECIONAR => {
                        // Buffer para caminho longo (o limite clássico
                        // de 1024 fazia o diálogo falhar em pastas
                        // profundas).
                        let mut arquivo = vec![0u16; 32_768];
                        let filtro =
                            largo("Folha CUE (*.cue)\0*.cue\0Todos os arquivos (*.*)\0*.*\0");
                        let titulo = largo("Selecionar a folha CUE");
                        let mut estrutura: OpenFileNameW = std::mem::zeroed();
                        estrutura.tamanho = std::mem::size_of::<OpenFileNameW>() as u32;
                        estrutura.dono = janela;
                        estrutura.filtro = filtro.as_ptr();
                        estrutura.arquivo = arquivo.as_mut_ptr();
                        estrutura.max_arquivo = arquivo.len() as u32;
                        estrutura.titulo = titulo.as_ptr();
                        // FILEMUSTEXIST | PATHMUSTEXIST | NOCHANGEDIR
                        // (não mudar a pasta atual do processo) | EXPLORER
                        estrutura.flags = 0x00001000 | 0x00000800 | 0x00000008 | 0x00080000;
                        if GetOpenFileNameW(&mut estrutura) != 0 {
                            let fim = arquivo
                                .iter()
                                .position(|&c| c == 0)
                                .unwrap_or(arquivo.len());
                            definir_campo_cue(janela, &arquivo[..fim]);
                        }
                    }
                    ID_SOBRE => {
                        let texto = largo(&plataforma::texto_sobre());
                        let titulo = largo(&format!("Sobre o {NOME}"));
                        MessageBoxW(janela, texto.as_ptr(), titulo.as_ptr(), 0x40);
                    }
                    ID_CONVERTER => {
                        let caminho = caminho_do_campo(janela, ID_CAMPO_CUE);
                        if caminho.is_empty() {
                            let texto = largo("Selecione ou arraste um arquivo .cue primeiro.");
                            let titulo = largo(NOME);
                            MessageBoxW(janela, texto.as_ptr(), titulo.as_ptr(), 0x30);
                            return 0;
                        }
                        // Uma conversão por vez, mesmo se um clique
                        // enfileirado chegar com o botão já desligado.
                        if EM_CONVERSAO.swap(true, Ordering::SeqCst) {
                            return 0;
                        }
                        let formato = if marcado(janela, ID_RADIO_ISO) {
                            Formato::Iso
                        } else if marcado(janela, ID_RADIO_AMBOS) {
                            Formato::Ambos
                        } else {
                            Formato::Chd
                        };
                        // Experimentais: padrão estável (caixa desligada,
                        // preservar, 2048); só mudam por escolha explícita.
                        let opcoes = OpcoesConversao {
                            aceitar_audio_experimental: marcado(janela, ID_AUDIO_EXPERIMENTAL),
                            subcanal: if marcado(janela, ID_SUBCANAL_GERAR) {
                                ModoSubcanal::Gerar
                            } else if marcado(janela, ID_SUBCANAL_DESCARTAR) {
                                ModoSubcanal::Descartar
                            } else {
                                ModoSubcanal::Preservar
                            },
                            setor_iso: if marcado(janela, ID_SETOR_2324) {
                                TamanhoSetorIso::Experimental2324
                            } else if marcado(janela, ID_SETOR_2336) {
                                TamanhoSetorIso::Experimental2336
                            } else {
                                TamanhoSetorIso::Padrao2048
                            },
                        };
                        travar_controles(janela, true);
                        let progresso = GetDlgItem(janela, ID_PROGRESSO as i32);
                        if !progresso.is_null() {
                            SendMessageW(progresso, PBM_SETPOS, 0, 0);
                        }
                        let iniciou = converter_em_segundo_plano(
                            PathBuf::from(caminho),
                            formato,
                            marcado(janela, ID_SEM_COMPRESSAO),
                            opcoes,
                        );
                        if !iniciou {
                            travar_controles(janela, false);
                            let texto = largo(
                                "Não foi possível iniciar a conversão \
                                 (falha ao criar a thread de trabalho).",
                            );
                            let titulo = largo(NOME);
                            MessageBoxW(janela, texto.as_ptr(), titulo.as_ptr(), 0x10);
                        }
                    }
                    _ => {}
                }
                0
            }
            m if m == WM_APP + 1 => {
                let progresso = GetDlgItem(janela, ID_PROGRESSO as i32);
                if !progresso.is_null() {
                    SendMessageW(progresso, PBM_SETPOS, w.min(100), 0);
                }
                0
            }
            m if m == WM_APP + 2 => {
                let linhas: Vec<String> = travar(&FILA_MENSAGENS).drain(..).collect();
                if !linhas.is_empty() {
                    let registro = GetDlgItem(janela, ID_REGISTRO as i32);
                    if !registro.is_null() {
                        let atual = texto_do_campo(janela, ID_REGISTRO);
                        let mut novo = format!("{}{}\r\n", atual, linhas.join("\r\n"));
                        // Mantém só o fim do registro: sem teto, cada
                        // linha nova recopiaria o texto inteiro e a
                        // memória cresceria com a conversão.
                        const TETO: usize = 60_000;
                        if novo.len() > TETO {
                            let mut corte = novo.len() - TETO;
                            while !novo.is_char_boundary(corte) {
                                corte += 1;
                            }
                            novo.drain(..corte);
                        }
                        SetWindowTextW(registro, largo(&novo).as_ptr());
                        // SetWindowText volta a seleção/scroll para o
                        // começo: sem isto o registro parecia parado
                        // no início durante a conversão inteira.
                        let fim_texto: usize = novo.chars().map(|c| c.len_utf16()).sum();
                        SendMessageW(registro, EM_SETSEL, fim_texto, fim_texto as isize);
                        SendMessageW(registro, EM_SCROLLCARET, 0, 0);
                    }
                }
                0
            }
            m if m == WM_APP + 3 => {
                travar_controles(janela, false);
                0
            }
            _ => DefWindowProcW(janela, mensagem, w, l),
        }
    }
}

// Espelha os parâmetros do CreateWindowExW do Win32; agrupar numa
// struct só para calar o clippy pioraria a leitura das chamadas.
#[allow(clippy::too_many_arguments)]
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
        let classe_larga = largo(classe);
        let texto_largo = largo(texto);
        let janela = CreateWindowExW(
            0,
            classe_larga.as_ptr(),
            texto_largo.as_ptr(),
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
        if !janela.is_null() {
            // Fonte padrão da interface (DEFAULT_GUI_FONT = 17).
            SendMessageW(janela, WM_SETFONT, GetStockObject(17) as usize, 1);
        }
        janela
    }
}

// manual_dangling_ptr: ver MAKEINTRESOURCE no WndClassW abaixo.
#[allow(clippy::manual_dangling_ptr)]
pub fn executar_com_caminho(caminho_inicial: Option<PathBuf>) {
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
            // MAKEINTRESOURCE: o Win32 espera o id do recurso (1) e o
            // do cursor padrão (32512) disfarçados de ponteiro. Não é
            // ponteiro pendurado: ptr::dangling() aqui quebraria o
            // ícone/cursor, por isso o allow em vez da "correção".
            icone: LoadIconW(instancia, 1 as *const u16),
            cursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
            fundo: (5 + 1) as Handle, // COLOR_WINDOW + 1
            menu: std::ptr::null(),
            nome_classe: nome_classe.as_ptr(),
        };
        // 1410 = ERROR_CLASS_ALREADY_EXISTS: reaproveitar é inofensivo;
        // qualquer outra falha de registro impede criar a janela.
        if RegisterClassW(&classe) == 0 && GetLastError() != 1410 {
            let texto = largo("Não foi possível registrar a janela do CUE2CHD.");
            let titulo = largo(NOME);
            MessageBoxW(std::ptr::null_mut(), texto.as_ptr(), titulo.as_ptr(), 0x10);
            return;
        }
        let titulo = largo(&format!("{NOME} {VERSAO} — CUE/BIN para CHD e ISO"));
        let janela = CreateWindowExW(
            0,
            nome_classe.as_ptr(),
            titulo.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            652,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instancia,
            std::ptr::null_mut(),
        );
        if janela.is_null() {
            // Sem janela não há o que mostrar: avisa e sai, em vez de
            // criar controles órfãos e entrar num laço de mensagens
            // que nunca recebe o fechar.
            let texto = largo("Não foi possível criar a janela do CUE2CHD.");
            let titulo = largo(NOME);
            MessageBoxW(std::ptr::null_mut(), texto.as_ptr(), titulo.as_ptr(), 0x10);
            return;
        }
        *travar(&JANELA_PRINCIPAL) = janela as usize;
        let icone = classe.icone;
        if !icone.is_null() {
            SendMessageW(janela, WM_SETICON, 1, icone as isize); // ICON_BIG
            SendMessageW(janela, WM_SETICON, 0, icone as isize); // ICON_SMALL
        }
        DragAcceptFiles(janela, 1);

        controle(
            janela,
            instancia,
            "STATIC",
            "Arquivo .cue (arraste para cá ou selecione):",
            0,
            16,
            14,
            420,
            20,
            0,
        );
        let campo_cue = controle(
            janela,
            instancia,
            "EDIT",
            "",
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
            16,
            38,
            480,
            26,
            ID_CAMPO_CUE,
        );
        if !campo_cue.is_null() {
            // Sem o limite clássico de 32 mil caracteres: caminho
            // longo colado/arrastado não é cortado no meio.
            SendMessageW(campo_cue, EM_LIMITTEXT, 0, 0);
        }
        if let Some(caminho) = &caminho_inicial {
            // Abrir com o CUE2CHD: campo já preenchido, UTF-16 exato.
            let largo_caminho: Vec<u16> = caminho.as_os_str().encode_wide().collect();
            definir_campo_cue(janela, &largo_caminho);
        }
        controle(
            janela,
            instancia,
            "BUTTON",
            "Selecionar...",
            WS_TABSTOP | BS_PUSHBUTTON,
            506,
            38,
            110,
            26,
            ID_SELECIONAR,
        );

        controle(
            janela,
            instancia,
            "BUTTON",
            "Formato de saída",
            BS_GROUPBOX,
            16,
            76,
            600,
            64,
            0,
        );
        let radio_chd = controle(
            janela,
            instancia,
            "BUTTON",
            "CHD (disco completo, com áudio)",
            WS_TABSTOP | WS_GROUP | BS_AUTORADIOBUTTON,
            28,
            98,
            260,
            22,
            ID_RADIO_CHD,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "ISO (só dados, qualquer emulador)",
            WS_TABSTOP | BS_AUTORADIOBUTTON,
            300,
            98,
            260,
            22,
            ID_RADIO_ISO,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "Os dois",
            WS_TABSTOP | BS_AUTORADIOBUTTON,
            28,
            118,
            90,
            22,
            ID_RADIO_AMBOS,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "CHD sem compressão",
            WS_TABSTOP | WS_GROUP | BS_AUTOCHECKBOX,
            300,
            118,
            200,
            22,
            ID_SEM_COMPRESSAO,
        );
        if !radio_chd.is_null() {
            SendMessageW(radio_chd, BM_SETCHECK, 1, 0);
        }

        // Opções experimentais: nascem desligadas/no padrão estável.
        // Cada conjunto de radios abre o próprio grupo (WS_GROUP),
        // para um conjunto não desmarcar o outro.
        controle(
            janela,
            instancia,
            "BUTTON",
            "Opções experimentais (padrão: estável)",
            BS_GROUPBOX,
            16,
            148,
            600,
            128,
            0,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "Experimental: aceitar WAVE/MP3 no CUE",
            WS_TABSTOP | WS_GROUP | BS_AUTOCHECKBOX,
            28,
            170,
            560,
            22,
            ID_AUDIO_EXPERIMENTAL,
        );
        controle(
            janela,
            instancia,
            "STATIC",
            "Subcanal (experimental):",
            0,
            28,
            196,
            180,
            22,
            0,
        );
        let radio_sub_preservar = controle(
            janela,
            instancia,
            "BUTTON",
            "Preservar (padrão)",
            WS_TABSTOP | WS_GROUP | BS_AUTORADIOBUTTON,
            212,
            194,
            140,
            22,
            ID_SUBCANAL_PRESERVAR,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "Gerar",
            WS_TABSTOP | BS_AUTORADIOBUTTON,
            356,
            194,
            72,
            22,
            ID_SUBCANAL_GERAR,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "Descartar",
            WS_TABSTOP | BS_AUTORADIOBUTTON,
            432,
            194,
            104,
            22,
            ID_SUBCANAL_DESCARTAR,
        );
        controle(
            janela,
            instancia,
            "STATIC",
            "Aviso: gerar cria subcanal sintético, não é o original do disco.",
            0,
            28,
            220,
            560,
            22,
            0,
        );
        controle(
            janela,
            instancia,
            "STATIC",
            "Setor ISO (experimental):",
            0,
            28,
            244,
            180,
            22,
            0,
        );
        let radio_setor_2048 = controle(
            janela,
            instancia,
            "BUTTON",
            "2048 (padrão)",
            WS_TABSTOP | WS_GROUP | BS_AUTORADIOBUTTON,
            212,
            242,
            124,
            22,
            ID_SETOR_2048,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "2324",
            WS_TABSTOP | BS_AUTORADIOBUTTON,
            340,
            242,
            72,
            22,
            ID_SETOR_2324,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "2336",
            WS_TABSTOP | BS_AUTORADIOBUTTON,
            416,
            242,
            72,
            22,
            ID_SETOR_2336,
        );
        if !radio_sub_preservar.is_null() {
            SendMessageW(radio_sub_preservar, BM_SETCHECK, 1, 0);
        }
        if !radio_setor_2048.is_null() {
            SendMessageW(radio_setor_2048, BM_SETCHECK, 1, 0);
        }

        controle(
            janela,
            instancia,
            "BUTTON",
            "Converter",
            WS_TABSTOP | WS_GROUP | BS_PUSHBUTTON,
            16,
            284,
            140,
            34,
            ID_CONVERTER,
        );
        controle(
            janela,
            instancia,
            "BUTTON",
            "Sobre",
            WS_TABSTOP | BS_PUSHBUTTON,
            166,
            284,
            90,
            34,
            ID_SOBRE,
        );
        controle(
            janela,
            instancia,
            "msctls_progress32",
            "",
            WS_BORDER,
            266,
            290,
            350,
            22,
            ID_PROGRESSO,
        );

        controle(
            janela,
            instancia,
            "STATIC",
            plataforma::TEXTO_ISO,
            0,
            16,
            326,
            600,
            42,
            0,
        );
        let registro = controle(
            janela,
            instancia,
            "EDIT",
            "",
            WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL,
            16,
            374,
            600,
            226,
            ID_REGISTRO,
        );
        if !registro.is_null() {
            SendMessageW(registro, EM_LIMITTEXT, 0, 0);
        }

        ShowWindow(janela, SW_SHOW);
        UpdateWindow(janela);
        let mut msg: Msg = std::mem::zeroed();
        loop {
            // > 0: mensagem; 0: WM_QUIT; < 0: erro — nos dois últimos
            // casos o laço termina (nunca gira sobre erro repetido).
            let resultado = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if resultado <= 0 {
                break;
            }
            // IsDialogMessage dá Tab/Shift+Tab entre controles e
            // setas nos radios (WS_TABSTOP sozinho não faz isso numa
            // janela comum). Enter/Esc viram IDOK/IDCANCEL, que o
            // procedimento ignora.
            if IsDialogMessageW(janela, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
