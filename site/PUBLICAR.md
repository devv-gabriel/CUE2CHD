# Como publicar o site do CUE2CHD no GitHub Pages

O site é um único arquivo: `site/index.html` (CSS e JavaScript embutidos,
ícone em base64, nenhum recurso externo). Não há etapa de compilação —
o GitHub Pages serve o arquivo como ele está.

O GitHub Pages publica a partir da **raiz do repositório** ou de uma pasta
**`docs/`** na raiz. A pasta `site/` não é uma opção de origem do Pages,
então copie o `index.html` para um desses dois lugares no repositório:

## Opção A — publicar a partir de `docs/` (recomendada)

Mantém a raiz do repositório limpa:

```bash
mkdir -p docs
cp site/index.html docs/index.html
git add docs/index.html
git commit -m "Publica o site do CUE2CHD no GitHub Pages"
git push
```

No Windows (PowerShell), o equivalente da cópia é:

```powershell
New-Item -ItemType Directory -Force docs
Copy-Item site\index.html docs\index.html
git add docs/index.html
git commit -m "Publica o site do CUE2CHD no GitHub Pages"
git push
```

## Opção B — publicar a partir da raiz

```bash
cp site/index.html index.html
git add index.html
git commit -m "Publica o site do CUE2CHD no GitHub Pages"
git push
```

## Ativar o GitHub Pages

1. No GitHub, abra o repositório e vá em **Settings** (Configurações).
2. No menu lateral, clique em **Pages**.
3. Em **Build and deployment → Source**, escolha **Deploy from a branch**.
4. Em **Branch**, selecione a branch principal (por exemplo, `main`) e a
   pasta correspondente à opção escolhida: **`/docs`** (opção A) ou
   **`/ (root)`** (opção B).
5. Clique em **Save**.

O GitHub mostra o endereço do site publicado nessa mesma tela
(**Settings → Pages**) assim que a primeira publicação termina — em geral,
alguns minutos após o `push`. A aba **Actions** do repositório mostra o
andamento da publicação (`pages build and deployment`).

## Atualizar o site depois

Edite `site/index.html`, copie de novo para o destino escolhido
(`docs/index.html` ou `index.html` na raiz), faça commit e push. Cada push
na branch configurada republica o site automaticamente.

## Observações

- Como o arquivo é autossuficiente (sem fontes, scripts ou imagens
  externas), ele também abre direto do disco, com duplo clique, para
  conferência antes de publicar.
- O idioma padrão é o português (pt-BR); o seletor no topo troca para
  inglês e espanhol, e a escolha fica guardada no navegador do visitante.
  Também dá para compartilhar o link já num idioma com `?lang=en` ou
  `?lang=es` no fim do endereço.
- Domínio próprio é opcional e se configura em **Settings → Pages →
  Custom domain**; sem ele, o site fica no endereço padrão do GitHub Pages
  mostrado na tela de configurações.
