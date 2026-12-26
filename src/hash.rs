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

//! SHA-1, MD5 e CRC-16/CCITT implementados no projeto (sem dependências),
//! validados por vetores conhecidos nos testes.

pub struct Sha1 {
    estado: [u32; 5],
    bloco: [u8; 64],
    no_bloco: usize,
    total: u64,
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::novo()
    }
}

impl Sha1 {
    pub fn novo() -> Self {
        Sha1 {
            estado: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            bloco: [0; 64],
            no_bloco: 0,
            total: 0,
        }
    }
    pub fn atualizar(&mut self, mut dados: &[u8]) {
        self.total = self.total.wrapping_add(dados.len() as u64);
        if self.no_bloco > 0 {
            let falta = 64 - self.no_bloco;
            let pega = falta.min(dados.len());
            self.bloco[self.no_bloco..self.no_bloco + pega].copy_from_slice(&dados[..pega]);
            self.no_bloco += pega;
            dados = &dados[pega..];
            if self.no_bloco == 64 {
                let b = self.bloco;
                self.processar(&b);
                self.no_bloco = 0;
            }
        }
        while dados.len() >= 64 {
            let mut b = [0u8; 64];
            b.copy_from_slice(&dados[..64]);
            self.processar(&b);
            dados = &dados[64..];
        }
        if !dados.is_empty() {
            self.bloco[..dados.len()].copy_from_slice(dados);
            self.no_bloco = dados.len();
        }
    }
    fn processar(&mut self, bloco: &[u8; 64]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                bloco[i * 4],
                bloco[i * 4 + 1],
                bloco[i * 4 + 2],
                bloco[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (
            self.estado[0],
            self.estado[1],
            self.estado[2],
            self.estado[3],
            self.estado[4],
        );
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a827999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        self.estado[0] = self.estado[0].wrapping_add(a);
        self.estado[1] = self.estado[1].wrapping_add(b);
        self.estado[2] = self.estado[2].wrapping_add(c);
        self.estado[3] = self.estado[3].wrapping_add(d);
        self.estado[4] = self.estado[4].wrapping_add(e);
    }
    pub fn finalizar(mut self) -> [u8; 20] {
        let bits = self.total.wrapping_mul(8);
        self.atualizar(&[0x80]);
        while self.no_bloco != 56 {
            self.atualizar(&[0]);
        }
        // comprimento sem contar no total: escreve direto no bloco
        self.bloco[56..64].copy_from_slice(&bits.to_be_bytes());
        let b = self.bloco;
        self.processar(&b);
        let mut saida = [0u8; 20];
        for (i, v) in self.estado.iter().enumerate() {
            saida[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        saida
    }
}

pub fn sha1(dados: &[u8]) -> [u8; 20] {
    let mut h = Sha1::novo();
    h.atualizar(dados);
    h.finalizar()
}

pub struct Md5 {
    estado: [u32; 4],
    bloco: [u8; 64],
    no_bloco: usize,
    total: u64,
}

impl Default for Md5 {
    fn default() -> Self {
        Self::novo()
    }
}

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];
const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

impl Md5 {
    pub fn novo() -> Self {
        Md5 {
            estado: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            bloco: [0; 64],
            no_bloco: 0,
            total: 0,
        }
    }
    pub fn atualizar(&mut self, mut dados: &[u8]) {
        self.total = self.total.wrapping_add(dados.len() as u64);
        if self.no_bloco > 0 {
            let falta = 64 - self.no_bloco;
            let pega = falta.min(dados.len());
            self.bloco[self.no_bloco..self.no_bloco + pega].copy_from_slice(&dados[..pega]);
            self.no_bloco += pega;
            dados = &dados[pega..];
            if self.no_bloco == 64 {
                let b = self.bloco;
                self.processar(&b);
                self.no_bloco = 0;
            }
        }
        while dados.len() >= 64 {
            let mut b = [0u8; 64];
            b.copy_from_slice(&dados[..64]);
            self.processar(&b);
            dados = &dados[64..];
        }
        if !dados.is_empty() {
            self.bloco[..dados.len()].copy_from_slice(dados);
            self.no_bloco = dados.len();
        }
    }
    fn processar(&mut self, bloco: &[u8; 64]) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                bloco[i * 4],
                bloco[i * 4 + 1],
                bloco[i * 4 + 2],
                bloco[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (
            self.estado[0],
            self.estado[1],
            self.estado[2],
            self.estado[3],
        );
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | ((!b) & d), i),
                1 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let tmp = f.wrapping_add(a).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(tmp.rotate_left(MD5_S[i]));
        }
        self.estado[0] = self.estado[0].wrapping_add(a);
        self.estado[1] = self.estado[1].wrapping_add(b);
        self.estado[2] = self.estado[2].wrapping_add(c);
        self.estado[3] = self.estado[3].wrapping_add(d);
    }
    pub fn finalizar(mut self) -> [u8; 16] {
        let bits = self.total.wrapping_mul(8);
        self.atualizar(&[0x80]);
        while self.no_bloco != 56 {
            self.atualizar(&[0]);
        }
        self.bloco[56..64].copy_from_slice(&bits.to_le_bytes());
        let b = self.bloco;
        self.processar(&b);
        let mut saida = [0u8; 16];
        for (i, v) in self.estado.iter().enumerate() {
            saida[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        saida
    }
}

/// CRC-16/CCITT-FALSE (polinômio 0x1021, inicial 0xFFFF), o do CHD v5.
pub fn crc16_ccitt(dados: &[u8]) -> u16 {
    crc16_ccitt_parcial(0xffff, dados)
}

/// Continua um CRC-16 a partir de um valor parcial, sem precisar
/// juntar todos os dados num buffer só (ex.: o mapa expandido do CHD).
pub fn crc16_ccitt_parcial(mut crc: u16, dados: &[u8]) -> u16 {
    for &byte in dados {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

pub fn hex(dados: &[u8]) -> String {
    dados.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn vetores() {
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        let mut m = Md5::novo();
        m.atualizar(b"abc");
        assert_eq!(hex(&m.finalizar()), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(crc16_ccitt(b"123456789"), 0x29b1);
        // Vetores padrão de 1 milhão de 'a' (muitos blocos + padding).
        let milhoes = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(&sha1(&milhoes)),
            "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
        let mut m = Md5::novo();
        for pedaco in milhoes.chunks(65_537) {
            m.atualizar(pedaco);
        }
        assert_eq!(hex(&m.finalizar()), "7707d6ae4e027c70eea2a935c2296f21");
    }
}
