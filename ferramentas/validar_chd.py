#!/usr/bin/env python3
# CUE2CHD — conversor de CUE/BIN para CHD v5 e ISO 9660
# Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
"""Validador independente de CHD v5 (cdzl) usando só a biblioteca do Python.

Confere cabeçalho, metadados CHT2, mapa comprimido, CRC-16 dos hunks e do
mapa, DEFLATE via zlib e SHA-1 bruto/combinado. Uso: validar_chd.py jogo.chd
"""
import hashlib
import struct
import sys
import zlib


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
        valor = 0
        for _ in range(quantidade):
            valor = (valor << 1) | ((self.dados[self.i // 8] >> (7 - self.i % 8)) & 1)
            self.i += 1
        return valor


def validar(caminho):
    dados = open(caminho, "rb").read()
    assert dados[:8] == b"MComprHD", "assinatura"
    tamanho, versao = struct.unpack(">II", dados[8:16])
    assert (tamanho, versao) == (124, 5), (tamanho, versao)
    codec = dados[16:20]
    logico, mapa, meta = struct.unpack(">QQQ", dados[32:56])
    hunk, unidade = struct.unpack(">II", dados[56:64])
    print(f"codec={codec} logico={logico} hunk={hunk} unidade={unidade}")
    bruto = dados[64:84].hex()
    combinado = dados[84:104].hex()

    metas = []
    posicao = meta
    while posicao:
        tag = dados[posicao : posicao + 4]
        comprimento = int.from_bytes(dados[posicao + 5 : posicao + 8], "big")
        proximo = struct.unpack(">Q", dados[posicao + 8 : posicao + 16])[0]
        metas.append(dados[posicao + 16 : posicao + 16 + comprimento])
        print(tag.decode(), metas[-1].rstrip(b"\0").decode())
        posicao = proximo

    total = logico // hunk + (1 if logico % hunk else 0)
    saida = bytearray()
    if codec == b"\0\0\0\0":
        for i in range(total):
            valor = struct.unpack(">I", dados[mapa + i * 4 : mapa + i * 4 + 4])[0]
            if valor == 0:
                saida += b"\0" * hunk
            else:
                saida += dados[valor * hunk : (valor + 1) * hunk]
    else:
        assert codec == b"cdzl", codec
        comprimento_mapa = struct.unpack(">I", dados[mapa : mapa + 4])[0]
        inicio = int.from_bytes(dados[mapa + 4 : mapa + 10], "big")
        crc_mapa = struct.unpack(">H", dados[mapa + 10 : mapa + 12])[0]
        bits_comprimento = dados[mapa + 12]
        assert mapa + 16 + comprimento_mapa == len(dados), "mapa no fim do arquivo"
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
                    for _ in range(leitor.ler(4) + 3):
                        comprimentos[indice] = seguinte
                        indice += 1
            else:
                comprimentos[indice] = valor
                indice += 1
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
            raise AssertionError("tipo inválido no mapa")

        tipos = [ler_tipo() for _ in range(total)]
        posicao = inicio
        expandido = bytearray()
        for tipo in tipos:
            if tipo != 4:
                comprimento = leitor.ler(bits_comprimento)
                crc = leitor.ler(16)
                bloco = dados[posicao : posicao + comprimento]
                assert bloco[0] == 0, "mapa ECC zerado"
                comp_setores = struct.unpack(">H", bloco[1:3])[0]
                setores = zlib.decompress(bloco[3 : 3 + comp_setores], -15)
                subcanal = zlib.decompress(bloco[3 + comp_setores :], -15)
                quadro = bytearray()
                for q in range(8):
                    quadro += setores[q * 2352 : (q + 1) * 2352]
                    quadro += subcanal[q * 96 : (q + 1) * 96]
            else:
                comprimento = hunk
                crc = leitor.ler(16)
                quadro = dados[posicao : posicao + hunk]
            assert crc16(quadro) == crc, "crc do hunk"
            saida += quadro
            expandido += (
                bytes([tipo])
                + comprimento.to_bytes(3, "big")
                + posicao.to_bytes(6, "big")
                + crc.to_bytes(2, "big")
            )
            posicao += comprimento
        assert crc16(expandido) == crc_mapa, "crc do mapa"

    saida = bytes(saida[:logico])
    sha = hashlib.sha1(saida).hexdigest()
    print("sha1 bruto:", sha)
    print("md5 bruto:", hashlib.md5(saida).hexdigest())
    if bruto != "00" * 20:
        assert sha == bruto, "sha1 bruto"
        hashes = sorted(b"CHT2" + hashlib.sha1(m).digest() for m in metas)
        assert hashlib.sha1(bytes.fromhex(bruto) + b"".join(hashes)).hexdigest() == combinado
        print("sha1 combinado confere")
    print("CHD OK (validação independente)")


if __name__ == "__main__":
    validar(sys.argv[1])
