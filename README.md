# CUE2CHD

Conversor de imagens **CUE/BIN** para **CHD v5** e **ISO 9660**, em Rust puro.

- **Zero dependências externas** — só a biblioteca padrão do Rust. DEFLATE,
  SHA-1, MD5 e CRC são implementados neste projeto.
- **Qualquer sistema operacional** — mesmo código em todo sistema que o
  Rust compilar.
- **Binário único, sem DLL e sem runtime** — a GUI de cada sistema usa só
  a API gráfica do próprio sistema (Win32 no Windows, X11 no Linux,
  Cocoa/AppKit no macOS), via FFI direto, sem biblioteca externa.

## Plataformas e interfaces

| Sistema | Interface |
|---|---|
| **Windows** | GUI nativa Win32 (`cue2chd-gui.exe`) + CLI completa (`cue2chd.exe`) |
| **Linux** | GUI nativa X11 (`cue2chd-gui`; em sessão Wayland, via XWayland) + CLI completa |
| **macOS** | GUI nativa Cocoa/AppKit (`cue2chd-gui`) + CLI completa |
| **Outros sistemas** | **versão CLI**: só a linha de comando completa (`cue2chd`), que avisa isso ao iniciar. Sem GUI nesses sistemas |

Isso está dito explicitamente em cada versão-sistema: na ajuda da CLI
(`cue2chd ajuda`), na tela **Sobre** das três GUIs, no rodapé da GUI do
Linux e na mensagem de início da CLI dos sistemas sem GUI. Limites por
plataforma: no Linux a GUI é X11 (Wayland puro sem XWayland não abre a
janela — a ferramenta avisa e aponta para a CLI); a GUI do macOS é
Cocoa/AppKit e não é um `.app` assinado/notarizado; nos demais sistemas
não há janela, só CLI.
- Desenvolvedor: **Gabriel Santos** <dev.os@outlook.com>
- Licença: **GNU GPL v3** (`GPL-3.0-only`), texto completo em `LICENSE`.

## CHD ou ISO?

- **CHD** guarda o **disco completo**: todas as trilhas, inclusive áudio,
  pregaps e subcanal quando presente. É o formato do MAME/chdman, lido
  pelos emuladores que suportam CHD.
- **ISO** guarda **só a trilha de dados** (setores de 2048) e funciona em
  **qualquer emulador**. É completo quando o jogo é só dados ou tem a música
  dentro dos dados, mas **perde trilhas de áudio separadas** (comum em PS1,
  Sega CD, Saturn e PC Engine CD). Nesses casos, converta para CHD.
  A ferramenta avisa especificamente quando o `.cue` tem trilha de áudio e
  você pede ISO.

## O que converte

Entrada `.cue` + `.bin` (um ou vários arquivos BIN):

- Trilhas `MODE1/2048`, `MODE1/2352`, `MODE2/2336`, `MODE2/2352`,
  `MODE2/2048`, `AUDIO` e variantes `/2448` com subcanal.
- `INDEX 00`/`INDEX 01` (pregap físico), comando `PREGAP` (virtual) e
  `POSTGAP`.
- Nomes de arquivo com espaços, barras do Windows e maiúsculas diferentes.

Saída CHD v5: cabeçalho de 124 bytes, hunks de 8 quadros (19584 bytes),
codec `cdzl` (DEFLATE próprio) ou sem compressão (`--sem-compressao`),
metadados `CHT2` por trilha, mapa comprimido, SHA-1 bruto e combinado,
MD5 reportado. Depois de gravar, a ferramenta **verifica** o CHD
(descomprime tudo e confere CRCs e SHA-1).

Saída ISO: trilha de dados extraída para setores de 2048, com validação da
estrutura ISO 9660 (descritor primário, suplementar/Joliet, terminador e
tamanho múltiplo de 2048).

## Como compilar

Requisito: Rust estável (https://rustup.rs). Nada mais — sem crates para
baixar, a compilação funciona até sem internet.

Windows (PowerShell), na pasta do projeto:

```powershell
powershell -ExecutionPolicy Bypass -File .\ferramentas\compilar.ps1
.\target\release\cue2chd-gui.exe
```

Linux (GUI nativa X11 + CLI):

```bash
./ferramentas/compilar.sh
./target/release/cue2chd-gui
./target/release/cue2chd ajuda
```

macOS (GUI nativa Cocoa/AppKit + CLI):

```bash
./ferramentas/compilar.sh
./target/release/cue2chd-gui
./target/release/cue2chd ajuda
```

Outros sistemas (versão CLI, sem GUI):

```bash
cargo build --release
./target/release/cue2chd ajuda
```

## Como usar (CLI)

```text
cue2chd info <jogo.cue>
cue2chd chd <jogo.cue> [saida.chd] [--sem-compressao]
cue2chd iso <jogo.cue> [saida.iso]
cue2chd ambos <jogo.cue> [pasta-de-saida]
cue2chd verificar <jogo.chd>
cue2chd info-chd <jogo.chd>
cue2chd extrair <jogo.chd> [saida.cue]
```

Nas GUIs do Windows, Linux e macOS: arraste o `.cue` para a janela ou
clique em **Selecionar...**, escolha CHD, ISO ou os dois e clique em
**Converter**. O botão **Sobre** mostra nome, versão, licença,
desenvolvedor e a tabela de plataformas. Nos outros sistemas, a mesma
conversão é feita pela CLI (`cue2chd ambos jogo.cue`).

## Limites honestos

- Arquivos de áudio `WAVE`/`MP3` no CUE não são aceitos (converta para BIN).
- Subcanal só é preservado se o BIN já vier em setores de 2448.
- A leitura de CHD (`verificar`/`extrair`) cobre os codecs `cdzl`, `zlib` e
  sem compressão; CHD de outras ferramentas com `cdlz`/`cdfl` e remoção de
  sync/ECC não é lido aqui (a escrita é o foco).
- ISO de trilha MODE2 forma 2 guarda os primeiros 2048 bytes de cada setor.

## Validação

`ferramentas/validar_chd.py` é um validador independente (Python + zlib)
que confere cabeçalho, metadados, mapa, CRCs, DEFLATE e SHA-1 dos CHDs
gerados:

```bash
python3 ferramentas/validar_chd.py jogo.chd
```
