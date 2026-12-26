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

//! DEFLATE (RFC 1951) implementado neste projeto, sem dependências:
//! compressor com LZ77 + Huffman (fixo ou dinâmico, o menor) e
//! descompressor completo (blocos gravados, fixos e dinâmicos).
//! É o fluxo cru que o CHD usa nos codecs `zlib`/`cdzl` (sem cabeçalho zlib).

const COMPRIMENTOS_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const COMPRIMENTOS_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCIAS_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCIAS_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const ORDEM_COMPRIMENTOS: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

#[derive(Clone, Copy)]
enum Simbolo {
    Literal(u8),
    Copia { comprimento: u16, distancia: u16 },
}

fn simbolos_lz77(dados: &[u8]) -> Vec<Simbolo> {
    let n = dados.len();
    let mut saida: Vec<Simbolo> = Vec::with_capacity(n / 2 + 16);
    if n == 0 {
        return saida;
    }
    const BITS_HASH: u32 = 15;
    let mut cabecas = vec![usize::MAX; 1 << BITS_HASH];
    let mut anterior = vec![usize::MAX; n];
    let hash = |p: usize| -> usize {
        let v = (dados[p] as u32) << 16 | (dados[p + 1] as u32) << 8 | dados[p + 2] as u32;
        ((v.wrapping_mul(0x9e3779b1)) >> (32 - BITS_HASH)) as usize
    };
    let mut i = 0usize;
    while i < n {
        let mut melhor_comp = 0usize;
        let mut melhor_dist = 0usize;
        if i + 3 <= n {
            let mut candidato = cabecas[hash(i)];
            let mut tentativas = 0;
            while candidato != usize::MAX && i - candidato <= 32768 && tentativas < 128 {
                let maximo = (n - i).min(258);
                let mut comp = 0usize;
                while comp < maximo && dados[candidato + comp] == dados[i + comp] {
                    comp += 1;
                }
                if comp >= 3 && comp > melhor_comp {
                    melhor_comp = comp;
                    melhor_dist = i - candidato;
                    if comp >= 258 {
                        break;
                    }
                }
                candidato = anterior[candidato];
                tentativas += 1;
            }
        }
        if melhor_comp >= 3 {
            saida.push(Simbolo::Copia {
                comprimento: melhor_comp as u16,
                distancia: melhor_dist as u16,
            });
            // Indexa as posições cobertas (amostragem nas cópias longas).
            let fim = i + melhor_comp;
            let mut p = i;
            while p < fim {
                if p + 3 <= n {
                    let h = hash(p);
                    anterior[p] = cabecas[h];
                    cabecas[h] = p;
                }
                p += if melhor_comp > 32 { 4 } else { 1 };
            }
            i = fim;
        } else {
            saida.push(Simbolo::Literal(dados[i]));
            if i + 3 <= n {
                let h = hash(i);
                anterior[i] = cabecas[h];
                cabecas[h] = i;
            }
            i += 1;
        }
    }
    saida
}

struct EscritorBits {
    bytes: Vec<u8>,
    acumulador: u32,
    bits: u32,
}

impl EscritorBits {
    fn novo() -> Self {
        EscritorBits {
            bytes: Vec::new(),
            acumulador: 0,
            bits: 0,
        }
    }
    fn escrever(&mut self, valor: u32, quantidade: u32) {
        // Guardas contra shift inválido: os chamadores internos usam no
        // máximo 15 bits, mas quantidade 0 ou >= 32 derrubaria o processo.
        if quantidade == 0 || quantidade >= 32 {
            return;
        }
        self.acumulador |= (valor & ((1u32 << quantidade) - 1)) << self.bits;
        self.bits += quantidade;
        while self.bits >= 8 {
            self.bytes.push((self.acumulador & 0xff) as u8);
            self.acumulador >>= 8;
            self.bits -= 8;
        }
    }
    /// Código de Huffman: os bits vão do mais significativo para o menos.
    fn escrever_codigo(&mut self, codigo: u32, comprimento: u32) {
        if comprimento == 0 || comprimento >= 32 {
            return;
        }
        let invertido = codigo.reverse_bits() >> (32 - comprimento);
        self.escrever(invertido, comprimento);
    }
    fn terminar(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.bytes.push((self.acumulador & 0xff) as u8);
        }
        self.bytes
    }
}

/// Códigos canônicos a partir dos comprimentos (RFC 1951).
fn codigos_canonicos(comprimentos: &[u8]) -> Vec<u32> {
    let maximo = *comprimentos.iter().max().unwrap_or(&0) as usize;
    let mut contagem = vec![0u32; maximo + 2];
    for &c in comprimentos {
        if c > 0 {
            contagem[c as usize] += 1;
        }
    }
    let mut proximo = vec![0u32; maximo + 2];
    let mut codigo = 0u32;
    for bits in 1..=maximo {
        codigo = (codigo + contagem[bits - 1]) << 1;
        proximo[bits] = codigo;
    }
    comprimentos
        .iter()
        .map(|&c| {
            if c == 0 {
                0
            } else {
                let v = proximo[c as usize];
                proximo[c as usize] += 1;
                v
            }
        })
        .collect()
}

/// Comprimentos de Huffman limitados, a partir das frequências.
fn comprimentos_huffman(frequencias: &[u32], limite: u8) -> Vec<u8> {
    let n = frequencias.len();
    let mut comprimentos = vec![0u8; n];
    let usados: Vec<usize> = (0..n).filter(|&i| frequencias[i] > 0).collect();
    if usados.is_empty() {
        return comprimentos;
    }
    if usados.len() == 1 {
        comprimentos[usados[0]] = 1;
        return comprimentos;
    }
    // Árvore de Huffman simples com fila ordenada (alfabetos pequenos).
    #[derive(Clone)]
    struct No {
        peso: u64,
        simbolo: Option<usize>,
        esquerda: Option<Box<No>>,
        direita: Option<Box<No>>,
    }
    fn profundidade(no: &No, nivel: u8, saida: &mut [u8]) {
        if let Some(s) = no.simbolo {
            saida[s] = nivel.max(1);
            return;
        }
        if let Some(e) = &no.esquerda {
            profundidade(e, nivel.saturating_add(1), saida);
        }
        if let Some(d) = &no.direita {
            profundidade(d, nivel.saturating_add(1), saida);
        }
    }
    let mut nos: Vec<No> = usados
        .iter()
        .map(|&s| No {
            peso: frequencias[s] as u64,
            simbolo: Some(s),
            esquerda: None,
            direita: None,
        })
        .collect();
    while nos.len() > 1 {
        nos.sort_by_key(|no| no.peso);
        let a = nos.remove(0);
        let b = nos.remove(0);
        nos.push(No {
            peso: a.peso + b.peso,
            simbolo: None,
            esquerda: Some(Box::new(a)),
            direita: Some(Box::new(b)),
        });
    }
    profundidade(&nos[0], 0, &mut comprimentos);
    if comprimentos.iter().all(|&c| c <= limite) {
        return comprimentos;
    }
    // Árvore mais funda que o limite (frequências muito tortas, comum em
    // áudio e em dados reais de jogo): comprimentos limitados exatos pelo
    // algoritmo package-merge. Cortar e redistribuir na mão gera código
    // incompleto ou sobrescrito (Kraft != 1), que o zlib/chdman rejeita
    // ("invalid code lengths set") e a nossa própria verificação acusa
    // como "código de Huffman inválido".
    let mut ordenados = usados.clone();
    ordenados.sort_by_key(|&s| (frequencias[s], s));
    // Item: (peso, símbolos contidos, com repetição entre pacotes).
    let folhas: Vec<(u64, Vec<usize>)> = ordenados
        .iter()
        .map(|&s| (frequencias[s] as u64, vec![s]))
        .collect();
    let mut atual = folhas.clone();
    for _ in 1..limite {
        let mut pacotes: Vec<(u64, Vec<usize>)> = Vec::with_capacity(atual.len() / 2);
        let mut i = 0;
        while i + 1 < atual.len() {
            let mut simbolos = atual[i].1.clone();
            simbolos.extend_from_slice(&atual[i + 1].1);
            pacotes.push((atual[i].0 + atual[i + 1].0, simbolos));
            i += 2;
        }
        atual = pacotes;
        atual.extend(folhas.iter().cloned());
        atual.sort_by_key(|item| item.0);
    }
    let mut limitados = vec![0u8; n];
    for (_, simbolos) in atual.iter().take(2 * usados.len() - 2) {
        for &s in simbolos {
            limitados[s] = limitados[s].saturating_add(1);
        }
    }
    limitados
}

fn simbolo_comprimento(comprimento: u16) -> (usize, u32, u32) {
    // Total, sem unreachable: o LZ77 só gera 3..=258, mas um valor fora
    // disso é limitado em vez de derrubar o processo.
    let comprimento = comprimento.clamp(3, 258);
    for i in (0..29).rev() {
        if comprimento >= COMPRIMENTOS_BASE[i] {
            return (
                257 + i,
                (comprimento - COMPRIMENTOS_BASE[i]) as u32,
                COMPRIMENTOS_EXTRA[i],
            );
        }
    }
    (257, 0, 0)
}

fn simbolo_distancia(distancia: u16) -> (usize, u32, u32) {
    let distancia = distancia.clamp(1, 32768);
    for i in (0..30).rev() {
        if distancia >= DISTANCIAS_BASE[i] {
            return (
                i,
                (distancia - DISTANCIAS_BASE[i]) as u32,
                DISTANCIAS_EXTRA[i],
            );
        }
    }
    (0, 0, 0)
}

fn custo_bits(simbolos: &[Simbolo], comp_lit: &[u8], comp_dist: &[u8]) -> u64 {
    let mut custo = comp_lit[256] as u64;
    for s in simbolos {
        match *s {
            Simbolo::Literal(b) => custo += comp_lit[b as usize] as u64,
            Simbolo::Copia {
                comprimento,
                distancia,
            } => {
                let (sl, _, extra) = simbolo_comprimento(comprimento);
                let (sd, _, extra_d) = simbolo_distancia(distancia);
                custo += comp_lit[sl] as u64 + extra as u64 + comp_dist[sd] as u64 + extra_d as u64;
            }
        }
    }
    custo
}

fn escrever_simbolos(
    escritor: &mut EscritorBits,
    simbolos: &[Simbolo],
    comp_lit: &[u8],
    comp_dist: &[u8],
) {
    let cod_lit = codigos_canonicos(comp_lit);
    let cod_dist = codigos_canonicos(comp_dist);
    for s in simbolos {
        match *s {
            Simbolo::Literal(b) => {
                escritor.escrever_codigo(cod_lit[b as usize], comp_lit[b as usize] as u32)
            }
            Simbolo::Copia {
                comprimento,
                distancia,
            } => {
                let (sl, valor, extra) = simbolo_comprimento(comprimento);
                escritor.escrever_codigo(cod_lit[sl], comp_lit[sl] as u32);
                if extra > 0 {
                    escritor.escrever(valor, extra);
                }
                let (sd, valor_d, extra_d) = simbolo_distancia(distancia);
                escritor.escrever_codigo(cod_dist[sd], comp_dist[sd] as u32);
                if extra_d > 0 {
                    escritor.escrever(valor_d, extra_d);
                }
            }
        }
    }
    escritor.escrever_codigo(cod_lit[256], comp_lit[256] as u32);
}

/// Comprime em DEFLATE cru (sem cabeçalho zlib, sem Adler).
pub fn comprimir(dados: &[u8]) -> Vec<u8> {
    let simbolos = simbolos_lz77(dados);
    // Frequências para o bloco dinâmico.
    let mut freq_lit = vec![0u32; 288];
    let mut freq_dist = [0u32; 32];
    freq_lit[256] = 1;
    for s in &simbolos {
        match *s {
            Simbolo::Literal(b) => freq_lit[b as usize] = freq_lit[b as usize].saturating_add(1),
            Simbolo::Copia {
                comprimento,
                distancia,
            } => {
                let indice = simbolo_comprimento(comprimento).0;
                freq_lit[indice] = freq_lit[indice].saturating_add(1);
                let indice = simbolo_distancia(distancia).0;
                freq_dist[indice] = freq_dist[indice].saturating_add(1);
            }
        }
    }
    // HLIT/HDIST enxutos.
    let hlit = (257..=288)
        .rev()
        .find(|&i| freq_lit[..i].iter().any(|&f| f > 0) && (i == 257 || freq_lit[i - 1] > 0))
        .unwrap_or(257);
    let hdist = (1..=32)
        .rev()
        .find(|&i| i == 1 || freq_dist[i - 1] > 0)
        .unwrap_or(1);
    let mut comp_lit_dyn = comprimentos_huffman(&freq_lit[..hlit], 15);
    comp_lit_dyn.resize(288, 0);
    let mut comp_dist_dyn = comprimentos_huffman(&freq_dist[..hdist.max(1)], 15);
    if comp_dist_dyn.iter().all(|&c| c == 0) {
        comp_dist_dyn = vec![1, 1];
    }
    comp_dist_dyn.resize(32, 0);

    // Comprimentos fixos (RFC 1951).
    let mut comp_lit_fixo = vec![8u8; 288];
    for c in comp_lit_fixo[144..256].iter_mut() {
        *c = 9;
    }
    for c in comp_lit_fixo[256..280].iter_mut() {
        *c = 7;
    }
    let comp_dist_fixo = vec![5u8; 32];

    let custo_dyn = custo_bits(&simbolos, &comp_lit_dyn, &comp_dist_dyn) + 200;
    let custo_fixo = custo_bits(&simbolos, &comp_lit_fixo, &comp_dist_fixo);

    let mut escritor = EscritorBits::novo();
    escritor.escrever(1, 1); // bloco final
    if custo_dyn < custo_fixo {
        escritor.escrever(2, 2); // dinâmico
        escritor.escrever((hlit - 257) as u32, 5);
        escritor.escrever((hdist - 1) as u32, 5);
        // Sequência de comprimentos com RLE (16/17/18).
        let sequencia: Vec<u8> = comp_lit_dyn[..hlit]
            .iter()
            .chain(comp_dist_dyn[..hdist].iter())
            .copied()
            .collect();
        #[derive(Clone, Copy)]
        enum Item {
            Valor(u8),
            Repete(u8),      // 16 + 2 bits
            ZerosCurtos(u8), // 17 + 3 bits
            ZerosLongos(u8), // 18 + 7 bits
        }
        let mut itens: Vec<Item> = Vec::new();
        let mut i = 0;
        while i < sequencia.len() {
            let valor = sequencia[i];
            let mut repeticoes = 1;
            while i + repeticoes < sequencia.len() && sequencia[i + repeticoes] == valor {
                repeticoes += 1;
            }
            if valor == 0 {
                let mut restam = repeticoes;
                while restam >= 11 {
                    let pega = restam.min(138);
                    itens.push(Item::ZerosLongos(pega as u8));
                    restam -= pega;
                }
                if restam >= 3 {
                    itens.push(Item::ZerosCurtos(restam as u8));
                    restam = 0;
                }
                for _ in 0..restam {
                    itens.push(Item::Valor(0));
                }
            } else {
                itens.push(Item::Valor(valor));
                let mut restam = repeticoes - 1;
                while restam >= 3 {
                    let pega = restam.min(6);
                    itens.push(Item::Repete(pega as u8));
                    restam -= pega;
                }
                for _ in 0..restam {
                    itens.push(Item::Valor(valor));
                }
            }
            i += repeticoes;
        }
        let mut freq_cl = vec![0u32; 19];
        for item in &itens {
            match item {
                Item::Valor(v) => freq_cl[*v as usize] += 1,
                Item::Repete(_) => freq_cl[16] += 1,
                Item::ZerosCurtos(_) => freq_cl[17] += 1,
                Item::ZerosLongos(_) => freq_cl[18] += 1,
            }
        }
        let comp_cl = comprimentos_huffman(&freq_cl, 7);
        let hclen = (4..=19)
            .rev()
            .find(|&i| i == 4 || comp_cl[ORDEM_COMPRIMENTOS[i - 1]] > 0)
            .unwrap_or(4);
        escritor.escrever((hclen - 4) as u32, 4);
        for &indice in ORDEM_COMPRIMENTOS[..hclen].iter() {
            escritor.escrever(comp_cl[indice] as u32, 3);
        }
        let cod_cl = codigos_canonicos(&comp_cl);
        for item in &itens {
            match *item {
                Item::Valor(v) => {
                    escritor.escrever_codigo(cod_cl[v as usize], comp_cl[v as usize] as u32)
                }
                Item::Repete(q) => {
                    escritor.escrever_codigo(cod_cl[16], comp_cl[16] as u32);
                    escritor.escrever((q - 3) as u32, 2);
                }
                Item::ZerosCurtos(q) => {
                    escritor.escrever_codigo(cod_cl[17], comp_cl[17] as u32);
                    escritor.escrever((q - 3) as u32, 3);
                }
                Item::ZerosLongos(q) => {
                    escritor.escrever_codigo(cod_cl[18], comp_cl[18] as u32);
                    escritor.escrever((q - 11) as u32, 7);
                }
            }
        }
        escrever_simbolos(&mut escritor, &simbolos, &comp_lit_dyn, &comp_dist_dyn);
    } else {
        escritor.escrever(1, 2); // fixo
        escrever_simbolos(&mut escritor, &simbolos, &comp_lit_fixo, &comp_dist_fixo);
    }
    escritor.terminar()
}

// ---------- Descompressor ----------

struct LeitorBits<'a> {
    dados: &'a [u8],
    posicao: usize,
    // u64: com u32, ler 32 bits fazia (1 << 32) e acumulador >> 32,
    // panic de shift em debug. Os chamadores leem no máximo 16, mas
    // a guarda abaixo promete até 32 e tem de cumprir.
    acumulador: u64,
    bits: u32,
}

impl<'a> LeitorBits<'a> {
    fn novo(dados: &'a [u8]) -> Self {
        LeitorBits {
            dados,
            posicao: 0,
            acumulador: 0,
            bits: 0,
        }
    }
    fn ler(&mut self, quantidade: u32) -> Result<u32, String> {
        if quantidade == 0 {
            return Ok(0);
        }
        if quantidade > 32 {
            return Err("leitura de bits DEFLATE grande demais".to_string());
        }
        while self.bits < quantidade {
            if self.posicao >= self.dados.len() {
                return Err("fluxo DEFLATE truncado".to_string());
            }
            self.acumulador |= (self.dados[self.posicao] as u64) << self.bits;
            self.posicao += 1;
            self.bits += 8;
        }
        let valor = (self.acumulador & ((1u64 << quantidade) - 1)) as u32;
        self.acumulador >>= quantidade;
        self.bits -= quantidade;
        Ok(valor)
    }
    fn alinhar_byte(&mut self) {
        let descarta = self.bits % 8;
        self.acumulador >>= descarta;
        self.bits -= descarta;
    }
}

struct Decodificador {
    // (comprimento, código) -> símbolo, busca simples por tamanho.
    comprimentos: Vec<u8>,
    codigos: Vec<u32>,
    maximo: u8,
}

impl Decodificador {
    fn novo(comprimentos: &[u8]) -> Result<Self, String> {
        let maximo = *comprimentos.iter().max().unwrap_or(&0);
        if maximo > 15 {
            return Err("comprimento de Huffman acima de 15 no DEFLATE".to_string());
        }
        // Comprimentos sobrescritos (Kraft > 1) nunca são válidos: os
        // códigos canônicos colidiriam e a decodificação sairia errada
        // em silêncio. Código incompleto de um símbolo só (distância
        // única de 1 bit) é válido e continua aceito.
        if maximo > 0 {
            let soma: u64 = comprimentos
                .iter()
                .filter(|&&c| c > 0)
                .map(|&c| 1u64 << (maximo - c))
                .sum();
            if soma > (1u64 << maximo) {
                return Err("comprimentos de Huffman sobrescritos no DEFLATE".to_string());
            }
        }
        Ok(Decodificador {
            comprimentos: comprimentos.to_vec(),
            codigos: codigos_canonicos(comprimentos),
            maximo,
        })
    }
    fn decodificar(&self, leitor: &mut LeitorBits) -> Result<usize, String> {
        let mut codigo: u32 = 0;
        for comprimento in 1..=self.maximo {
            codigo = (codigo << 1) | leitor.ler(1)?;
            for (simbolo, &comp) in self.comprimentos.iter().enumerate() {
                if comp == comprimento && self.codigos[simbolo] == codigo {
                    return Ok(simbolo);
                }
            }
        }
        Err("código de Huffman inválido no DEFLATE".to_string())
    }
}

/// Descomprime DEFLATE cru. Se `esperado` for dado, confere o tamanho
/// e nunca produz mais que ele. Sem `esperado`, a saída pode ser muito
/// maior que a entrada (é a natureza do DEFLATE): quem lê formato não
/// confiável deve sempre passar o tamanho esperado.
pub fn descomprimir(dados: &[u8], esperado: Option<usize>) -> Result<Vec<u8>, String> {
    let mut leitor = LeitorBits::novo(dados);
    // Pré-alocação limitada: `esperado` vem do cabeçalho do arquivo e
    // um valor absurdo não pode virar tentativa de alocar gigabytes
    // antes de ler um único byte do fluxo.
    let pre_aloca = esperado.unwrap_or(0).min(1 << 20);
    let mut saida: Vec<u8> = Vec::with_capacity(pre_aloca);
    loop {
        let final_bloco = leitor.ler(1)?;
        let tipo = leitor.ler(2)?;
        match tipo {
            0 => {
                leitor.alinhar_byte();
                let comprimento = leitor.ler(16)? as usize;
                let complemento = leitor.ler(16)? as usize;
                if comprimento != (!complemento & 0xffff) {
                    return Err("bloco gravado DEFLATE com comprimento inválido".to_string());
                }
                // Confere antes de expandir: sem isto, blocos gravados
                // em sequência produziam a saída inteira mesmo com
                // `esperado` pequeno (o erro só vinha no fim).
                if let Some(esperado) = esperado {
                    if saida.len() + comprimento > esperado {
                        return Err("DEFLATE produziu mais bytes que o esperado".into());
                    }
                }
                for _ in 0..comprimento {
                    saida.push(leitor.ler(8)? as u8);
                }
            }
            1 | 2 => {
                let (comp_lit, comp_dist) = if tipo == 1 {
                    let mut lit = vec![8u8; 288];
                    for c in lit[144..256].iter_mut() {
                        *c = 9;
                    }
                    for c in lit[256..280].iter_mut() {
                        *c = 7;
                    }
                    (lit, vec![5u8; 32])
                } else {
                    let hlit = leitor.ler(5)? as usize + 257;
                    let hdist = leitor.ler(5)? as usize + 1;
                    let hclen = leitor.ler(4)? as usize + 4;
                    let mut comp_cl = vec![0u8; 19];
                    for &indice in ORDEM_COMPRIMENTOS[..hclen].iter() {
                        comp_cl[indice] = leitor.ler(3)? as u8;
                    }
                    let dec_cl = Decodificador::novo(&comp_cl)?;
                    let mut sequencia: Vec<u8> = Vec::with_capacity(hlit + hdist);
                    while sequencia.len() < hlit + hdist {
                        let simbolo = dec_cl.decodificar(&mut leitor)?;
                        match simbolo {
                            0..=15 => sequencia.push(simbolo as u8),
                            16 => {
                                let repete = leitor.ler(2)? as usize + 3;
                                let valor =
                                    *sequencia.last().ok_or("RLE de comprimentos sem anterior")?;
                                for _ in 0..repete {
                                    sequencia.push(valor);
                                }
                            }
                            17 => {
                                let repete = leitor.ler(3)? as usize + 3;
                                sequencia.extend(std::iter::repeat_n(0, repete));
                            }
                            18 => {
                                let repete = leitor.ler(7)? as usize + 11;
                                sequencia.extend(std::iter::repeat_n(0, repete));
                            }
                            _ => return Err("símbolo inválido nos comprimentos DEFLATE".into()),
                        }
                    }
                    if sequencia.len() != hlit + hdist {
                        return Err("comprimentos DEFLATE excedem o declarado".into());
                    }
                    let mut lit = sequencia[..hlit].to_vec();
                    lit.resize(288, 0);
                    let mut dist = sequencia[hlit..].to_vec();
                    dist.resize(32, 0);
                    (lit, dist)
                };
                if comp_lit.get(256).copied().unwrap_or(0) == 0 {
                    return Err("DEFLATE sem código de fim de bloco (símbolo 256)".to_string());
                }
                let dec_lit = Decodificador::novo(&comp_lit)?;
                let dec_dist = Decodificador::novo(&comp_dist)?;
                loop {
                    let simbolo = dec_lit.decodificar(&mut leitor)?;
                    match simbolo {
                        0..=255 => saida.push(simbolo as u8),
                        256 => break,
                        257..=285 => {
                            let indice = simbolo - 257;
                            let comprimento = COMPRIMENTOS_BASE[indice] as usize
                                + leitor.ler(COMPRIMENTOS_EXTRA[indice])? as usize;
                            let simbolo_dist = dec_dist.decodificar(&mut leitor)?;
                            if simbolo_dist >= 30 {
                                return Err("distância inválida no DEFLATE".into());
                            }
                            let distancia = DISTANCIAS_BASE[simbolo_dist] as usize
                                + leitor.ler(DISTANCIAS_EXTRA[simbolo_dist])? as usize;
                            if distancia > saida.len() {
                                return Err("cópia DEFLATE antes do início".into());
                            }
                            if let Some(esperado) = esperado {
                                if saida.len() + comprimento > esperado {
                                    return Err("DEFLATE produziu mais bytes que o esperado".into());
                                }
                            }
                            let inicio = saida.len() - distancia;
                            for k in 0..comprimento {
                                let byte = saida[inicio + k];
                                saida.push(byte);
                            }
                        }
                        _ => return Err("símbolo literal inválido no DEFLATE".into()),
                    }
                    if let Some(esperado) = esperado {
                        if saida.len() > esperado {
                            return Err("DEFLATE produziu mais bytes que o esperado".into());
                        }
                    }
                }
            }
            _ => return Err("tipo de bloco DEFLATE reservado".into()),
        }
        if final_bloco == 1 {
            break;
        }
    }
    if let Some(esperado) = esperado {
        if saida.len() != esperado {
            return Err(format!(
                "DEFLATE produziu {} bytes, esperado {esperado}",
                saida.len()
            ));
        }
    }
    Ok(saida)
}

#[cfg(test)]
mod testes {
    use super::*;
    fn ida_e_volta(dados: &[u8]) {
        let comprimido = comprimir(dados);
        let volta = descomprimir(&comprimido, Some(dados.len())).unwrap();
        assert_eq!(volta, dados);
    }
    #[test]
    fn varios() {
        ida_e_volta(b"");
        ida_e_volta(b"a");
        ida_e_volta(&vec![0u8; 100_000]);
        ida_e_volta(b"abcabcabcabcabcabcabcabcabcabcabcabc");
        let mut pseudo: Vec<u8> = Vec::new();
        let mut estado: u32 = 12345;
        for _ in 0..50_000 {
            estado = estado.wrapping_mul(1103515245).wrapping_add(12345);
            pseudo.push((estado >> 16) as u8);
        }
        ida_e_volta(&pseudo);
        let texto = "O rato roeu a roupa do rei de Roma. ".repeat(2000);
        ida_e_volta(texto.as_bytes());
        let comprimido = comprimir(texto.as_bytes());
        assert!(comprimido.len() < texto.len() / 5);
    }

    fn kraft_completo(comprimentos: &[u8]) -> bool {
        let maximo = *comprimentos.iter().max().unwrap_or(&0);
        if maximo == 0 {
            return false;
        }
        let soma: u64 = comprimentos
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| 1u64 << (maximo - c))
            .sum();
        soma == (1u64 << maximo)
    }

    /// Regressão do erro relatado em 26/12/2026 ("código de Huffman
    /// inválido" convertendo jogo de Saturn para CHD): frequências muito
    /// tortas faziam a árvore passar do limite e a redistribuição antiga
    /// gerava código incompleto/sobrescrito. Os comprimentos limitados
    /// têm de ser completos (Kraft = 1) e dentro do limite, sempre.
    #[test]
    fn comprimentos_limitados_sempre_completos() {
        let mut estado: u32 = 987_654_321;
        let mut aleatorio = move || {
            estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            estado >> 8
        };
        for rodada in 0..3000 {
            let (alfabeto, limite) = match rodada % 3 {
                0 => (19usize, 7u8),
                1 => (32, 15),
                _ => (288, 15),
            };
            let mut frequencias = vec![0u32; alfabeto];
            match rodada % 4 {
                0 => {
                    for f in frequencias.iter_mut() {
                        *f =
                            [0, 0, 1, 2, 3, 5, 10, 100, 1000, 100_000][(aleatorio() % 10) as usize];
                    }
                }
                1 => {
                    for (i, f) in frequencias.iter_mut().enumerate() {
                        *f = (1_000_000 / (i as u32 + 1).pow(2)).max(1);
                        if aleatorio() % 5 == 0 {
                            *f = 0;
                        }
                    }
                }
                2 => {
                    let (mut a, mut b) = (1u32, 1u32);
                    for f in frequencias.iter_mut().take(28) {
                        *f = a;
                        let proximo = a.saturating_add(b);
                        a = b;
                        b = proximo;
                    }
                }
                _ => {
                    for f in frequencias.iter_mut() {
                        *f = aleatorio() % 100;
                    }
                }
            }
            if frequencias.iter().filter(|&&f| f > 0).count() < 2 {
                continue;
            }
            let comprimentos = comprimentos_huffman(&frequencias, limite);
            assert!(
                comprimentos.iter().all(|&c| c <= limite),
                "rodada {rodada}: comprimento acima do limite"
            );
            assert!(
                kraft_completo(&comprimentos),
                "rodada {rodada}: código incompleto ou sobrescrito"
            );
            for (f, c) in frequencias.iter().zip(&comprimentos) {
                assert_eq!(*f > 0, *c > 0, "rodada {rodada}: símbolo sem código");
            }
        }
    }

    /// Áudio senoidal de 4096 bytes era o caso mínimo que o zlib
    /// rejeitava ("invalid code lengths set") antes da correção.
    #[test]
    fn audio_e_dados_tortos() {
        let mut audio: Vec<u8> = Vec::new();
        for i in 0..2048 {
            let amostra = (8000.0 * ((i as f64) / 13.7).sin()) as i16;
            audio.extend_from_slice(&amostra.to_le_bytes());
        }
        ida_e_volta(&audio);
        // Hunk de CD cheio: setores com padrão + áudio torto.
        let mut hunk: Vec<u8> = Vec::new();
        for setor in 0..8 {
            hunk.extend_from_slice(&[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
            hunk.extend_from_slice(&[setor as u8, 0, 2, 1]);
            for i in 0..2336 {
                let amostra = (12000.0 * ((i + setor * 100) as f64 / 7.3).sin()) as i16;
                hunk.push((amostra >> 8) as u8);
            }
        }
        ida_e_volta(&hunk);
    }
}
