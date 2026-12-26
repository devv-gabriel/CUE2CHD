#!/usr/bin/env python3
# CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
# Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
"""Gera os ícones oficiais (ICO/ICNS/PNG/RGBA) da arte original.

Ferramenta de manutenção: usa Pillow só aqui; o programa em Rust
continua com zero dependências externas e os ícones gerados já vão no
repositório (o build não precisa disto). Pode ser chamada de qualquer
pasta: os caminhos saem da localização deste script. Todos os arquivos
são montados em memória antes de gravar qualquer um, para uma falha no
meio não deixar o conjunto de ícones misturado (metade novo, metade
velho). Uso: python3 ferramentas/gerar-icones.py
"""
import io
import os
import struct
import sys
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
PASTA_ICONES = RAIZ / "icones"
ORIGEM = PASTA_ICONES / "cue2chd-original.jpeg"

# Recorte do quadrado arredondado detectado na arte original
# (2048x2048): x/y de 201 a 1847. Se a arte for trocada por outra de
# tamanho diferente, o recorte precisa ser recalibrado à mão — por
# isso o tamanho é conferido em vez de recortar no lugar errado em
# silêncio.
TAMANHO_ORIGINAL = (2048, 2048)
RECORTE = (201, 201, 1847, 1847)


def gerar() -> dict:
    """Monta todos os arquivos em memória: {caminho_relativo: bytes}."""
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        raise SystemExit(
            "erro: Pillow não encontrado (só esta ferramenta de manutenção "
            "precisa dele): instale com 'pip install Pillow' e tente de novo"
        )
    if not ORIGEM.is_file():
        raise SystemExit(f"erro: arte original não encontrada: {ORIGEM}")
    with Image.open(ORIGEM) as aberta:
        if aberta.size != TAMANHO_ORIGINAL:
            raise SystemExit(
                f"erro: {ORIGEM.name} tem {aberta.size[0]}x{aberta.size[1]}, "
                f"mas o recorte foi calibrado para "
                f"{TAMANHO_ORIGINAL[0]}x{TAMANHO_ORIGINAL[1]}: recalibre "
                "RECORTE em ferramentas/gerar-icones.py para a arte nova"
            )
        im = aberta.convert("RGB").crop(RECORTE)
    lado = im.width
    mascara = Image.new("L", (lado, lado), 0)
    desenho = ImageDraw.Draw(mascara)
    desenho.rounded_rectangle(
        [0, 0, lado - 1, lado - 1], radius=int(lado * 0.225), fill=255
    )
    base = im.convert("RGBA")
    base.putalpha(mascara)

    tamanhos = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    pngs = {}
    arquivos = {}
    for tamanho in tamanhos:
        redimensionada = base.resize((tamanho, tamanho), Image.LANCZOS)
        memoria = io.BytesIO()
        redimensionada.save(memoria, "PNG")
        pngs[tamanho] = memoria.getvalue()
        arquivos[f"cue2chd-{tamanho}.png"] = pngs[tamanho]
        if tamanho in (32, 64):
            arquivos[f"cue2chd-{tamanho}.rgba"] = redimensionada.tobytes()
    # PNG principal também em 1024 (não a arte recortada em tamanho cheio).
    arquivos["cue2chd.png"] = pngs[1024]

    # ICO com entradas PNG.
    tamanhos_ico = [16, 24, 32, 48, 64, 128, 256]
    cabecalho = struct.pack("<HHH", 0, 1, len(tamanhos_ico))
    entradas = b""
    dados = b""
    deslocamento = 6 + 16 * len(tamanhos_ico)
    for tamanho in tamanhos_ico:
        dados_png = pngs[tamanho]
        # 0 no byte de largura/altura significa 256 no formato ICO.
        lado_byte = 0 if tamanho == 256 else tamanho
        entradas += struct.pack(
            "<BBBBHHII", lado_byte, lado_byte, 0, 0, 1, 32,
            len(dados_png), deslocamento,
        )
        dados += dados_png
        deslocamento += len(dados_png)
    arquivos["cue2chd.ico"] = cabecalho + entradas + dados

    # ICNS (tipos @1x e @2x do macOS).
    tipos_icns = [
        (b"icp4", 16), (b"icp5", 32), (b"ic11", 32), (b"ic12", 64),
        (b"ic07", 128), (b"ic13", 256), (b"ic08", 256), (b"ic14", 512),
        (b"ic09", 512), (b"ic10", 1024),
    ]
    corpo = b"".join(
        tipo + struct.pack(">I", len(pngs[tamanho]) + 8) + pngs[tamanho]
        for tipo, tamanho in tipos_icns
    )
    arquivos["cue2chd.icns"] = b"icns" + struct.pack(">I", len(corpo) + 8) + corpo

    # Iconset (mesmos PNGs com os nomes que o iconutil espera).
    for nome, tamanho in [
        ("icon_16x16.png", 16), ("icon_16x16@2x.png", 32),
        ("icon_32x32.png", 32), ("icon_32x32@2x.png", 64),
        ("icon_128x128.png", 128), ("icon_128x128@2x.png", 256),
        ("icon_256x256.png", 256), ("icon_256x256@2x.png", 512),
        ("icon_512x512.png", 512), ("icon_512x512@2x.png", 1024),
    ]:
        arquivos[f"CUE2CHD.iconset/{nome}"] = pngs[tamanho]
    return arquivos


def main() -> int:
    # Argumento desconhecido não regenera nada em silêncio
    # (--help antes regenerava o conjunto inteiro).
    if sys.argv[1:] in (["-h"], ["--help"], ["ajuda"]):
        print("uso: python3 ferramentas/gerar-icones.py")
        print("Gera ICO/ICNS/PNG/RGBA em icones/ a partir da arte original.")
        return 0
    if len(sys.argv) > 1:
        print(
            f"erro: argumento desconhecido: {' '.join(sys.argv[1:])} "
            "(uso: python3 ferramentas/gerar-icones.py)",
            file=sys.stderr,
        )
        return 2
    arquivos = gerar()
    for relativo, conteudo in sorted(arquivos.items()):
        destino = PASTA_ICONES / relativo
        destino.parent.mkdir(parents=True, exist_ok=True)
        # Grava via temporário ao lado e renomeia: leitor nunca vê
        # arquivo de ícone pela metade.
        temporario = destino.with_name(f".{destino.name}.tmp-{os.getpid()}")
        temporario.write_bytes(conteudo)
        os.replace(temporario, destino)
    print(f"{len(arquivos)} arquivos de ícone gerados em {PASTA_ICONES}:")
    for relativo in sorted(arquivos):
        print(f"  {relativo} ({len(arquivos[relativo])} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
