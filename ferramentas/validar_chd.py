#!/usr/bin/env python3
# CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
# Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
"""Validador independente de CHD v5 (cdzl/sem compressão) usando só a biblioteca do Python.

Confere cabeçalho, metadados CHT2, mapa comprimido, CRC-16 dos hunks e do
mapa, DEFLATE via zlib e SHA-1 bruto/combinado. Uso: validar_chd.py jogo.chd

Códigos de saída: 0 = CHD válido, 1 = CHD inválido ou ilegível,
2 = erro de uso. As conferências não usam ``assert`` de propósito:
``python3 -O`` apaga asserts e o validador aprovaria qualquer arquivo.
Limites: cobre os codecs ``cdzl`` e sem compressão, hunks de CD
(19584 bytes, unidade 2448), e mantém os dados lógicos inteiros em
memória — CHD de outra ferramenta com cdlz/cdfl é recusado com motivo.
"""
import hashlib
import struct
import sys
import zlib


class ChdInvalido(Exception):
    """CHD malformado ou fora do escopo deste validador."""


def texto_seguro(texto):
    """Remove controles/ESC: metadado de CHD alheio não injeta no terminal."""
    return "".join(c if c.isprintable() else "�" for c in texto)[:512]


def conferir(condicao, mensagem):
    if not condicao:
        raise ChdInvalido(mensagem)


def crc16(dados):
    crc = 0xFFFF
    for byte in dados:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


class Bits:
    def __init__(self, dados):
        self.dados = dados
        self.i = 0

    def ler(self, quantidade):
        conferir(
            self.i + quantidade <= len(self.dados) * 8,
            "mapa comprimido truncado (bits acabaram no meio da leitura)",
        )
        valor = 0
        for _ in range(quantidade):
            valor = (valor << 1) | ((self.dados[self.i // 8] >> (7 - self.i % 8)) & 1)
            self.i += 1
        return valor


def validar(caminho):
    try:
        with open(caminho, "rb") as arquivo:
            dados = arquivo.read()
    except FileNotFoundError:
        raise ChdInvalido(f"arquivo não encontrado: '{caminho}'")
    except IsADirectoryError:
        raise ChdInvalido(f"'{caminho}' é uma pasta, não um arquivo CHD")
    except PermissionError:
        raise ChdInvalido(f"sem permissão para ler '{caminho}'")
    except OSError as erro:
        raise ChdInvalido(f"não consegui ler '{caminho}' (erro do sistema {erro.errno})")
    conferir(len(dados) >= 124, f"arquivo curto demais para ser CHD ({len(dados)} bytes)")
    conferir(dados[:8] == b"MComprHD", "assinatura MComprHD ausente: não é um CHD")
    tamanho, versao = struct.unpack(">II", dados[8:16])
    conferir(
        (tamanho, versao) == (124, 5),
        f"cabeçalho inesperado (tamanho {tamanho}, versão {versao}); este validador cobre CHD v5",
    )
    codec = dados[16:20]
    logico, mapa, meta = struct.unpack(">QQQ", dados[32:56])
    hunk, unidade = struct.unpack(">II", dados[56:64])
    conferir(hunk > 0 and unidade > 0, f"hunk/unidade zerados no cabeçalho ({hunk}/{unidade})")
    conferir(
        (hunk, unidade) == (19584, 2448),
        f"hunk de {hunk} bytes/unidade {unidade}: este validador cobre CHD de CD "
        "(hunk 19584, unidade 2448)",
    )
    conferir(logico > 0, "tamanho lógico zerado no cabeçalho")
    conferir(mapa < len(dados), "deslocamento do mapa fora do arquivo")
    nome_codec = codec.decode("ascii", "replace").strip("\0") or "nenhum (sem compressão)"
    print(f"codec={texto_seguro(nome_codec)} logico={logico} hunk={hunk} unidade={unidade}")
    bruto = dados[64:84].hex()
    combinado = dados[84:104].hex()

    metas = []
    posicao = meta
    visitados = set()
    while posicao:
        conferir(posicao not in visitados, "metadados em ciclo (ponteiro volta para trás)")
        visitados.add(posicao)
        conferir(
            posicao + 16 <= len(dados),
            "metadado truncado (cabeçalho passa do fim do arquivo)",
        )
        tag = dados[posicao : posicao + 4]
        comprimento = int.from_bytes(dados[posicao + 5 : posicao + 8], "big")
        proximo = struct.unpack(">Q", dados[posicao + 8 : posicao + 16])[0]
        conferir(
            posicao + 16 + comprimento <= len(dados),
            "metadado truncado (conteúdo passa do fim do arquivo)",
        )
        flags = dados[posicao + 4]
        metas.append((tag, flags, dados[posicao + 16 : posicao + 16 + comprimento]))
        print(
            texto_seguro(tag.decode("ascii", "replace")),
            texto_seguro(metas[-1][2].rstrip(b"\0").decode("utf-8", "replace")),
        )
        posicao = proximo

    total = logico // hunk + (1 if logico % hunk else 0)
    saida = bytearray()
    if codec == b"\0\0\0\0":
        conferir(
            mapa + total * 4 <= len(dados),
            "mapa sem compressão truncado (entradas passam do fim do arquivo)",
        )
        for i in range(total):
            valor = struct.unpack(">I", dados[mapa + i * 4 : mapa + i * 4 + 4])[0]
            if valor == 0:
                saida += b"\0" * hunk
            else:
                bloco = dados[valor * hunk : (valor + 1) * hunk]
                conferir(len(bloco) == hunk, f"hunk {i} fora do arquivo")
                saida += bloco
    else:
        conferir(
            codec == b"cdzl",
            f"codec {nome_codec!r} fora do escopo deste validador (só cdzl e sem compressão)",
        )
        conferir(mapa + 16 <= len(dados), "mapa comprimido truncado")
        comprimento_mapa = struct.unpack(">I", dados[mapa : mapa + 4])[0]
        inicio = int.from_bytes(dados[mapa + 4 : mapa + 10], "big")
        crc_mapa = struct.unpack(">H", dados[mapa + 10 : mapa + 12])[0]
        bits_comprimento = dados[mapa + 12]
        bits_proprio = dados[mapa + 13]
        bits_pai = dados[mapa + 14]
        conferir(
            1 <= bits_comprimento <= 24 and bits_proprio <= 32 and bits_pai <= 32,
            f"bits do mapa absurdos: {bits_comprimento}/{bits_proprio}/{bits_pai}",
        )
        conferir(
            mapa + 16 + comprimento_mapa == len(dados),
            "mapa comprimido não termina no fim do arquivo",
        )
        leitor = Bits(dados[mapa + 16 : mapa + 16 + comprimento_mapa])
        comprimentos = [0] * 16
        indice = 0
        while indice < 16:
            valor = leitor.ler(4)
            if valor == 1:
                seguinte = leitor.ler(4)
                if seguinte == 1:
                    comprimentos[indice] = 1
                    indice += 1
                else:
                    repeticoes = leitor.ler(4) + 3
                    conferir(
                        indice + repeticoes <= 16,
                        "código de Huffman do mapa estoura os 16 símbolos",
                    )
                    for _ in range(repeticoes):
                        comprimentos[indice] = seguinte
                        indice += 1
            else:
                comprimentos[indice] = valor
                indice += 1
        conferir(max(comprimentos) > 0, "código de Huffman do mapa vazio")
        codigos = {}
        atual = 0
        for comprimento in range(max(comprimentos), 0, -1):
            for simbolo in range(16):
                if comprimentos[simbolo] == comprimento:
                    codigos[(comprimento, atual)] = simbolo
                    atual += 1
            atual >>= 1

        def ler_tipo():
            codigo = 0
            for comprimento in range(1, max(comprimentos) + 1):
                codigo = (codigo << 1) | leitor.ler(1)
                if (comprimento, codigo) in codigos:
                    return codigos[(comprimento, codigo)]
            raise ChdInvalido("tipo inválido no mapa comprimido")

        tipos = []
        anterior = 0  # o chdman abre o mapa repetindo o codec 0
        while len(tipos) < total:
            tipo = ler_tipo()
            if tipo == 7:
                repeticoes = 3 + ler_tipo()
            elif tipo == 8:
                repeticoes = 19 + (ler_tipo() << 4) + ler_tipo()
            else:
                tipos.append(tipo)
                anterior = tipo
                continue
            tipos.extend([anterior] * min(repeticoes, total - len(tipos)))
        posicao = inicio
        expandido = bytearray()
        quadros = []  # hunk descomprimido por índice (p/ autorreferência)
        ultimo_proprio = 0
        for numero, tipo in enumerate(tipos):
            conferir(
                tipo in (0, 4, 5, 9, 10),
                f"hunk {numero} com tipo {tipo}: fora do escopo deste validador "
                "(0=cdzl, 4=sem compressão, 5/9/10=autorreferência; "
                "delta com pai não é coberto)",
            )
            if tipo in (5, 9, 10):
                # Autorreferência: copia um hunk anterior já conferido.
                if tipo == 5:
                    ultimo_proprio = leitor.ler(bits_proprio)
                elif tipo == 10:
                    ultimo_proprio += 1
                conferir(
                    ultimo_proprio < numero,
                    f"hunk {numero} referencia o hunk {ultimo_proprio}, "
                    "que ainda não foi lido (ciclo ou fora do vetor)",
                )
                quadro = quadros[ultimo_proprio]
                quadros.append(quadro)
                saida += quadro
                expandido += (
                    bytes([5])
                    + (0).to_bytes(3, "big")
                    + ultimo_proprio.to_bytes(6, "big")
                    + (0).to_bytes(2, "big")
                )
                continue
            if tipo != 4:
                comprimento = leitor.ler(bits_comprimento)
                crc = leitor.ler(16)
                conferir(
                    0 < comprimento and posicao + comprimento <= len(dados),
                    f"hunk {numero} fora do arquivo",
                )
                bloco = dados[posicao : posicao + comprimento]
                conferir(len(bloco) >= 3, f"hunk {numero} curto demais")
                conferir(bloco[0] == 0, f"hunk {numero}: mapa ECC não zerado (sync/ECC removido por outra ferramenta não é coberto)")
                comp_setores = struct.unpack(">H", bloco[1:3])[0]
                conferir(
                    3 + comp_setores <= len(bloco),
                    f"hunk {numero}: fluxo de setores passa do bloco",
                )
                try:
                    setores = zlib.decompress(bloco[3 : 3 + comp_setores], -15)
                    subcanal = zlib.decompress(bloco[3 + comp_setores :], -15)
                except zlib.error as erro:
                    raise ChdInvalido(f"hunk {numero}: DEFLATE inválido ({erro})")
                conferir(
                    len(setores) == 8 * 2352 and len(subcanal) == 8 * 96,
                    f"hunk {numero} descomprimiu para {len(setores)}+{len(subcanal)} bytes "
                    "(esperado 18816+768)",
                )
                quadro = bytearray()
                for q in range(8):
                    quadro += setores[q * 2352 : (q + 1) * 2352]
                    quadro += subcanal[q * 96 : (q + 1) * 96]
            else:
                comprimento = hunk
                crc = leitor.ler(16)
                quadro = dados[posicao : posicao + hunk]
                conferir(len(quadro) == hunk, f"hunk {numero} fora do arquivo")
            conferir(crc16(quadro) == crc, f"CRC do hunk {numero} não confere")
            quadros.append(bytes(quadro))
            saida += quadro
            expandido += (
                bytes([tipo])
                + comprimento.to_bytes(3, "big")
                + posicao.to_bytes(6, "big")
                + crc.to_bytes(2, "big")
            )
            posicao += comprimento
        conferir(crc16(expandido) == crc_mapa, "CRC do mapa não confere")

    saida = bytes(saida[:logico])
    sha = hashlib.sha1(saida).hexdigest()
    print("sha1 bruto:", sha)
    print("md5 bruto (só reportado; CHD não guarda MD5 no cabeçalho):",
          hashlib.md5(saida).hexdigest())
    if bruto != "00" * 20:
        conferir(sha == bruto, "SHA-1 bruto não confere com o cabeçalho")
        # Só metadados com a flag "entra no hash" (bit 0), com a tag real:
        # assumir CHT2 para todos reprovava CHD válido com metadado extra.
        hashes = sorted(
            tag + hashlib.sha1(m).digest() for tag, flags, m in metas if flags & 1
        )
        conferir(
            hashlib.sha1(bytes.fromhex(bruto) + b"".join(hashes)).hexdigest() == combinado,
            "SHA-1 combinado não confere com o cabeçalho",
        )
        print("sha1 combinado confere")
    else:
        print("cabeçalho sem hashes (CHD sem compressão): CRCs e estrutura conferidos")
    print("CHD OK (validação independente)")


def main(argumentos):
    if len(argumentos) != 1 or argumentos[0] in ("-h", "--ajuda", "--help"):
        print("uso: validar_chd.py <jogo.chd>", file=sys.stderr)
        return 0 if len(argumentos) == 1 else 2
    try:
        validar(argumentos[0])
    except ChdInvalido as erro:
        print(f"erro: {erro}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
