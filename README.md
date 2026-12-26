<p align="center">
  <img src="icones/cue2chd-256.png" alt="Ícone do CUE2CHD: disco CUE se convertendo em CHD" width="180">
</p>

<h1 align="center">CUE2CHD</h1>

<p align="center">
  Conversor de <strong>CUE/BIN</strong> para <strong>CHD v5</strong> e <strong>ISO 9660</strong><br>
  Rust puro · zero dependências externas · Windows, Linux e macOS
</p>

<p align="center">
  <a href="LICENSE">GNU GPL v3</a> ·
  <a href="https://devv-gabriel.github.io/CUE2CHD/">Site do projeto</a> ·
  <a href="https://github.com/devv-gabriel/CUE2CHD/releases">Downloads</a>
</p>


Conversor de imagens **CUE/BIN** para **CHD v5** e **ISO 9660**, em Rust puro.

- **Zero dependências externas** — só a biblioteca padrão do Rust. DEFLATE,
  SHA-1, MD5 e CRC são implementados neste projeto.
- **Qualquer sistema operacional** — mesmo código em todo sistema com biblioteca padrão que o
  Rust suportar.
- **Executável único por plataforma, sem DLL do projeto e sem runtime** —
  GUI e CLI moram no mesmo binário `cue2chd`: sem argumentos abre a GUI
  (Windows/Linux/macOS), com comandos é a CLI. A GUI de cada sistema usa
  só a API gráfica do próprio sistema (Win32 no Windows, X11 no Linux,
  Cocoa/AppKit no macOS), via FFI direto, sem biblioteca externa.

## Downloads: executáveis prontos

Não pode ou não quer compilar? O escopo do projeto inclui **arquivos
executáveis distribuíveis**, prontos para baixar e usar, publicados nas
[releases do GitHub](https://github.com/devv-gabriel/CUE2CHD/releases).
É só baixar o arquivo do seu sistema e abrir — sem instalar Rust, sem
compilar nada:

| Arquivo | Para |
|---|---|
| `cue2chd-<versão>-windows-x86_64.exe` | PCs Windows comuns (Intel/AMD 64 bits) |
| `cue2chd-<versão>-windows-arm64.exe` | Windows em ARM64 |
| `cue2chd-<versão>-linux-x86_64.elf` | Linux 64 bits (Intel/AMD) |
| `cue2chd-<versão>-linux-arm64.elf` | Linux em ARM64 |
| `cue2chd-<versão>-codigo-fonte.zip` | código-fonte completo da versão |
| `SHA256SUMS` | hashes SHA-256 para conferir os arquivos baixados |

Executável único com ícone oficial: sem argumentos abre a janela; com
comandos, é a CLI. Sem instalador e sem runtime para instalar. No Linux,
se o sistema pedir, marque o arquivo como executável antes de abrir.
Os pacotes prontos cobrem **Windows e Linux**. No **macOS e no Linux**
também dá para instalar pelo **Homebrew** (tap próprio, seção abaixo),
que compila do código-fonte da release na sua máquina. Nos demais
sistemas, compile a partir do código-fonte (seção abaixo). Confira o
SHA-256 do arquivo baixado com o publicado junto da release.

Site do projeto (português, inglês e espanhol):
https://devv-gabriel.github.io/CUE2CHD/

## Plataformas e interfaces

| Sistema | Interface |
|---|---|
| **Windows** | `dist/cue2chd-<versão>-windows-x86_64.exe` (ou `-windows-arm64.exe`, ver compilação cruzada abaixo) com ícone oficial embutido: GUI nativa Win32 sem argumentos, CLI completa com comandos |
| **Linux** | `dist/cue2chd-<versão>-linux-x86_64.elf` (ou `-linux-arm64.elf`, ver compilação cruzada abaixo) com ícone oficial na janela (+ PNGs em `dist/icones/`): GUI nativa X11 sem argumentos (Wayland via XWayland), CLI completa com comandos |
| **macOS** | `dist/CUE2CHD-<versão>-macos-<arquitetura>.dmg` contendo `CUE2CHD.app` com ícone oficial e o executável único dentro: GUI nativa Cocoa/AppKit, CLI completa. O DMG é gerado no próprio Mac com `hdiutil` |
| **Outros sistemas** | executável único `cue2chd`, **versão CLI**: só a linha de comando completa, que avisa isso ao iniciar. Sem GUI nesses sistemas |

Isso está dito explicitamente em cada versão-sistema: na ajuda da CLI
(`cue2chd ajuda`), na tela **Sobre** das três GUIs, no rodapé da GUI do
Linux e na mensagem de início da CLI dos sistemas sem GUI. Limites por
plataforma: no Linux a GUI é X11 (Wayland puro sem XWayland não abre a
janela — a ferramenta avisa e aponta para a CLI); a GUI do macOS é
Cocoa/AppKit; o `.app`/`.dmg` gerado não é assinado/notarizado e o DMG
final só nasce num Mac (ferramenta `hdiutil` do sistema); nos demais sistemas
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

## Como gerar o executável único de cada plataforma

Requisito: Rust estável (https://rustup.rs). Nada mais — sem crates para
baixar, a compilação funciona até sem internet. O script de cada sistema
compila, copia o binário para `dist/` com nome claro de
plataforma/arquitetura, pronto para distribuir, e mostra as dependências
dinâmicas (só bibliotecas do próprio sistema). O executável contém GUI +
CLI: **sem argumentos abre a janela; com comandos, é a CLI** (`ajuda`
lista os comandos; `gui` força a janela).

Windows (PowerShell), na pasta do projeto — gera
`dist\cue2chd-<versão>-windows-x86_64.exe` (ou `arm64`):

```powershell
powershell -ExecutionPolicy Bypass -File .\ferramentas\compilar.ps1
.\dist\cue2chd-<versão>-windows-x86_64.exe
.\dist\cue2chd-<versão>-windows-x86_64.exe ajuda
```

**Windows ARM64 a partir de um PC x86-64 (compilação cruzada):** instale o
alvo ARM64 do Rust uma vez e rode o mesmo script — ele gera os dois `.exe`
(`-windows-x86_64.exe` e `-windows-arm64.exe`) em `dist\`:

```powershell
rustup target add aarch64-pc-windows-msvc
powershell -ExecutionPolicy Bypass -File .\ferramentas\compilar.ps1
```

Sem o alvo instalado, o script avisa como instalar e gera só o `.exe`
nativo, sem erro. Além do alvo do Rust, a compilação cruzada precisa do
linker ARM64 do Visual Studio (instalador do VS, componente “MSVC v143 -
VS 2022 C++ ARM64 build tools”); se ele faltar, o script avisa que o
ARM64 não saiu e mantém o x86-64 pronto. Para pular a tentativa cruzada:
`$env:CUE2CHD_SEM_CRUZADO=1`. Limite honesto: o `.exe` ARM64 só é
confirmado **executando numa máquina Windows ARM de verdade** — compilar
não prova que abre. Enquanto isso, o `.exe` x86-64 também roda no Windows
ARM pela emulação x86-64 do próprio sistema (mais lenta que o nativo).
O caminho inverso também funciona: num Windows ARM64 com o alvo
`x86_64-pc-windows-msvc` instalado, o script gera os dois.

Linux — gera `dist/cue2chd-<versão>-linux-x86_64.elf` identificado por
arquitetura, copia os ícones PNG oficiais para `dist/icones/` e confere
com `ldd`. Rodando em Linux x86_64 (inclusive WSL), se o alvo
`aarch64-unknown-linux-gnu` (`rustup target add aarch64-unknown-linux-gnu`),
o linker cruzado (`sudo apt install -y gcc-aarch64-linux-gnu`) e a libX11
arm64 (`sudo dpkg --add-architecture arm64`, `sudo apt update`,
`sudo apt install -y libx11-dev:arm64`) estiverem disponíveis, o mesmo
script gera também `dist/cue2chd-<versão>-linux-arm64.elf` e mostra o
SHA-256 dos dois; faltando qualquer um, avisa o que instalar sem quebrar
o nativo. O caminho inverso também funciona num Linux ARM64. O `.elf` usa só
bibliotecas do sistema (diretas: libc e libX11) e roda nas distribuições Linux da
mesma arquitetura com glibc igual ou mais nova que a da máquina que
compilou — para distribuir para sistemas antigos, compile num sistema
antigo (ou com alvo musl):

```bash
./ferramentas/compilar.sh
./dist/cue2chd-<versão>-linux-x86_64.elf
./dist/cue2chd-<versão>-linux-x86_64.elf ajuda
```

macOS — gera `dist/CUE2CHD-<versão>-macos-<arquitetura>.dmg` (imagem de disco) contendo o
`CUE2CHD.app` com ícone oficial e o executável único dentro, mais o
executável solto `dist/cue2chd-<versão>-macos-<arquitetura>` para a CLI;
confere com `otool -L`. Sem assinatura/notarização; o DMG é criado com o
`hdiutil` do próprio macOS, então o DMG final só nasce num Mac:

```bash
./ferramentas/compilar.sh
open dist/CUE2CHD-<versão>-macos-arm64.dmg
./dist/cue2chd-<versão>-macos-arm64 ajuda
```

Outros sistemas (versão CLI, sem GUI) — o script gera
`dist/cue2chd-<versão>-<sistema>-<arquitetura>`:

```bash
./ferramentas/compilar.sh
./dist/cue2chd-<versão>-freebsd-x86_64 ajuda
```

## Como usar (CLI)

```text
cue2chd gui [jogo.cue]
cue2chd info <jogo.cue>
cue2chd chd <jogo.cue> [saida.chd] [--sem-compressao]
cue2chd iso <jogo.cue> [saida.iso]
cue2chd ambos <jogo.cue> [pasta-de-saida]
cue2chd verificar <jogo.chd>
cue2chd info-chd <jogo.chd>
cue2chd extrair <jogo.chd> [saida.cue]
cue2chd ajuda | versao
```

- `--sem-compressao` pode vir antes ou depois da saída; opção
  desconhecida, argumento a mais ou comando desconhecido é erro de uso
  (nada é ignorado em silêncio). Nome de arquivo começando com `-` pede
  `--` antes dele (`cue2chd info -- -jogo.cue`).
- Códigos de saída: `0` sucesso, `1` erro de execução, `2` erro de uso.
- A saída sobrescreve arquivo existente, mas **nunca a entrada** (o
  `.cue`, os `.bin` dele ou o `.chd` de origem): apontar a saída para a
  entrada é recusado. A gravação vai primeiro para um temporário ao lado
  do destino e só substitui no sucesso completo (o CHD ainda é
  verificado antes): em erro, o destino anterior fica intacto e não
  sobra arquivo parcial.
- `extrair` gera o par `saida.cue` + `saida.bin` (a saída pedida é o
  `.cue`); `ambos` exige que a pasta de saída já exista e confere o
  disco antes de gravar qualquer um dos dois arquivos.

Nas GUIs do Windows, Linux e macOS: arraste o `.cue` para a janela,
clique em **Selecionar...** ou abra o arquivo com o CUE2CHD
(`cue2chd jogo.cue` / `cue2chd gui jogo.cue` preenche o campo),
escolha CHD, ISO ou os dois e clique em **Converter**. O botão **Sobre** mostra nome, versão, licença,
desenvolvedor e a tabela de plataformas. Nos outros sistemas, a mesma
conversão é feita pela CLI (`cue2chd ambos jogo.cue`).

## Ícone oficial

A arte oficial fica em `icones/cue2chd-original.jpeg` e `icones/cue2chd.png`; os formatos
gerados dela (`cue2chd.ico`, `cue2chd.icns`, PNGs de 16 a 1024 e RGBA
embutido) vão no repositório e entram no executável: recurso do `.exe`
no Windows (gerado pelo `build.rs`, sem compilador de recursos), janela
X11 no Linux (`_NET_WM_ICON`), Dock/janela e `.app`/`.dmg` no macOS.
Para regenerar: `python3 ferramentas/gerar-icones.py` (Pillow só nessa
ferramenta de manutenção; o programa continua zero dependência). Pode ser
chamado de qualquer pasta e recusa arte original de tamanho diferente
do calibrado, em vez de recortar no lugar errado.

## macOS e Linux via Homebrew (tap próprio)

O Homebrew funciona no **macOS e no Linux** (Linuxbrew). Nos dois, a
instalação é a mesma:

```bash
brew tap devv-gabriel/tap
brew trust devv-gabriel/tap
brew install cue2chd
```

O passo `brew trust` é a proteção do Homebrew contra taps de terceiros:
confirme que o tap é o oficial (`devv-gabriel/tap`) antes de confiar.
A fórmula `cue2chd.rb` (repositório `homebrew-tap`) baixa o código-fonte
da release (tag `v1.4.1`:
`https://github.com/devv-gabriel/CUE2CHD/releases/download/v1.4.1/cue2chd-1.4.1-codigo-fonte.zip`),
confere o SHA-256, **compila na sua máquina** e instala o executável
único com GUI nativa (Cocoa/AppKit no macOS, X11 no Linux) + CLI.

Por compilar do código-fonte, o Homebrew instala várias dependências —
são dependências **de compilação** (Rust e ferramentas de build), não
do produto: o CUE2CHD continua **zero dependências externas**. Quem não
quer compilar nada baixa o executável pronto da release. No Linux, a
GUI precisa da **libX11** do sistema (a CLI funciona sem ela); no macOS
não há assinatura/notarização da Apple, mas como o Homebrew compila na
sua máquina, não há quarentena de download.

## Opções experimentais (desde a 1.4.0) — o estável continua sendo o padrão

As antigas limitações viraram **alternativas experimentais**, desligadas
por padrão na GUI (grupo "Opções experimentais (padrão: estável)") e na
CLI. Sem ligar nada, o comportamento e a saída são os da 1.3.0
(byte-idênticos no disco de regressão). Ligando, o registro avisa que é
experimental:

- `--experimental-audio`: aceita `FILE WAVE`/`FILE MP3` no CUE,
  decodificando com decodificadores próprios (zero dependências) para
  áudio de CD 44,1 kHz estéreo. WAVE RIFF/RF64/BW64 PCM/float/A-law/
  mu-law (mais de 2 canais passam por downmix estéreo normalizado);
  MP3 MPEG-1/2/2.5 Layer III, com corte gapless quando há quadro
  Xing/Info (tag LAME/Lavc). Áudio acima de 2 horas é recusado.
  Reamostragem linear: para precisão de estúdio, converta para BIN
  antes.
- `--subcanal=preservar|gerar|descartar` (padrão preservar): gerar cria
  subcanal P/Q **sintético** a partir da estrutura das trilhas — não é o
  subcanal original do disco; descartar zera mesmo se o BIN trouxer um
  real (2448).
- `--experimental-leitura-chd` em `verificar`/`extrair`: lê CHD de
  outras ferramentas com `cdlz` (LZMA), `cdfl` (FLAC estéreo de
  16 bits a 44,1 kHz), `lzma` e remoção de sync/ECC (reconstrução
  Reed-Solomon), validado contra o chdman 0.264. Sem a opção, esses
  CHDs são recusados com motivo. A extração confere o SHA-1 do
  cabeçalho antes de gerar o BIN e recusa CHD divergente.
- `--iso-setor=2048|2324|2336` (padrão 2048): 2324 guarda a MODE2 forma
  2 completa; 2336 guarda a MODE2 sem sync/cabeçalho. Não é ISO 9660
  padrão: muitos emuladores não leem 2324/2336 como ISO.
- O ícone embutido no `.exe` (recurso `.res` gerado pelo `build.rs`)
  foi conferido ligando nos alvos Windows-GNU/MinGW (llvm-mingw,
  `x86_64` e `aarch64-pc-windows-gnullvm`): RT_ICON em 7 tamanhos +
  RT_GROUP_ICON presentes no executável, só DLLs do Windows; nos
  alvos MSVC x86-64/ARM64 a conferência foi de compilação (`check`).
  Abrir num Windows de verdade é a confirmação final.

## Limites honestos

- As opções acima são experimentais: testadas contra chdman/ffmpeg e na
  suíte de regressão, mas o caminho estável é o recomendado para uso
  comum.
- Subcanal gerado é reconstrução sintética (P/Q a partir da estrutura
  do CUE, sem lead-in/TOC reais), não o original; R–W vão zerados. Ao extrair CHD com subcanal, o CUE usa trilhas `/2448`,
  relidas por este conversor mas não aceitas pelo chdman como entrada
  (ele descarta o subcanal ao extrair).
- ISO 2324/2336 não é ISO 9660 padrão e pode não abrir em emuladores.

## Validação

`ferramentas/validar_chd.py` é um validador independente (Python + zlib)
que confere cabeçalho, metadados, mapa, CRCs, DEFLATE e SHA-1 dos CHDs
gerados:

```bash
python3 ferramentas/validar_chd.py jogo.chd
```

Códigos de saída do validador: `0` válido, `1` inválido/ilegível (com o
motivo em português, sem traceback), `2` erro de uso. Ele cobre `cdzl` e
sem compressão; CHD com `cdlz`/`cdfl` é recusado com motivo.


## Estrutura do repositório

```text
src/          código-fonte Rust (núcleo, CLI e GUIs nativas)
tests/        testes automatizados e de auditoria
ferramentas/  scripts de compilação e validação
icones/       ícone oficial e formatos gerados
site/         site trilíngue de arquivo único
docs/         cópia pronta para o GitHub Pages (/docs)
```

`target/` e `dist/` são gerados localmente e ficam fora do Git pelo
`.gitignore`, assim como imagens de disco (`.cue`, `.bin`, `.chd`, `.iso`)
e executáveis compilados.
