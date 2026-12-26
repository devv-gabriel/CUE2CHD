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

//! Decodificador LZMA1 implementado neste projeto, sem dependências.
//!
//! É o fluxo bruto usado pelo codec `cdlz` do CHD (chdman): sem cabeçalho
//! `.lzma`/alone (sem os 13 bytes de propriedades + tamanho) e sem contêiner
//! `.xz`/LZMA2. Quem chama fornece as propriedades separadamente — o byte de
//! propriedades (`lc`/`lp`/`pb`) seguido do tamanho do dicionário em
//! little-endian, exatamente como nos 5 primeiros bytes do cabeçalho alone —
//! e o tamanho descomprimido esperado (no CHD, o tamanho do hunk).
//!
//! Comportamento:
//! - Para assim que `tamanho_esperado` bytes foram produzidos; o marcador de
//!   fim do fluxo, se existir, não precisa ser lido, e bytes excedentes ao
//!   final de `dados` (preenchimento) são ignorados.
//! - Se o marcador de fim aparecer antes de completar o tamanho esperado,
//!   ou se uma cópia ultrapassar o tamanho esperado, retorna erro.
//! - O primeiro byte do fluxo deve ser `0x00`, como manda o codificador de
//!   faixa do LZMA1; fluxo truncado (leitura além de `dados`) é erro.
//! - O tamanho do dicionário é validado como parte das propriedades, mas
//!   não limita a decodificação: a saída inteira fica em memória, então
//!   qualquer distância válida (que não ultrapasse os bytes já produzidos)
//!   resolve igual à do dicionário circular. `0` é aceito.
//! - `tamanho_esperado == 0` retorna vazio sem ler o fluxo.

/// Propriedades de um fluxo LZMA1: `lc`, `lp`, `pb` e tamanho do dicionário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropriedadesLzma {
    /// Bits do byte anterior usados no contexto do literal (0..=4).
    pub lc: u32,
    /// Bits da posição usados no contexto do literal (0..=4, `lc + lp <= 4`).
    pub lp: u32,
    /// Bits da posição usados no estado de posição (0..=4).
    pub pb: u32,
    /// Tamanho do dicionário em bytes, como gravado nas propriedades.
    pub tamanho_dicionario: u32,
}

impl PropriedadesLzma {
    /// Valida e monta as propriedades a partir dos parâmetros soltos.
    pub fn novas(
        lc: u32,
        lp: u32,
        pb: u32,
        tamanho_dicionario: u32,
    ) -> Result<PropriedadesLzma, String> {
        if lc > 4 || lp > 4 || pb > 4 || lc + lp > 4 {
            return Err(format!(
                "propriedades LZMA inválidas: lc={lc}, lp={lp}, pb={pb} \
                 (cada um no máximo 4 e lc + lp no máximo 4)"
            ));
        }
        Ok(PropriedadesLzma {
            lc,
            lp,
            pb,
            tamanho_dicionario,
        })
    }

    /// Lê as propriedades dos 5 bytes do cabeçalho LZMA1: 1 byte com
    /// `lc`/`lp`/`pb` codificados como `(pb * 5 + lp) * 9 + lc`, seguido do
    /// tamanho do dicionário em little-endian.
    pub fn analisar(propriedades: [u8; 5]) -> Result<PropriedadesLzma, String> {
        let byte = propriedades[0] as u32;
        if byte >= 9 * 5 * 5 {
            return Err(format!(
                "byte de propriedades LZMA inválido: {byte} (máximo 224)"
            ));
        }
        let lc = byte % 9;
        let resto = byte / 9;
        let lp = resto % 5;
        let pb = resto / 5;
        let tamanho_dicionario = u32::from_le_bytes([
            propriedades[1],
            propriedades[2],
            propriedades[3],
            propriedades[4],
        ]);
        PropriedadesLzma::novas(lc, lp, pb, tamanho_dicionario)
    }

    /// Codifica de volta nos 5 bytes do cabeçalho LZMA1.
    pub fn codificar(&self) -> [u8; 5] {
        let byte = ((self.pb * 5 + self.lp) * 9 + self.lc) as u8;
        let dicionario = self.tamanho_dicionario.to_le_bytes();
        [
            byte,
            dicionario[0],
            dicionario[1],
            dicionario[2],
            dicionario[3],
        ]
    }
}

/// Descomprime um fluxo LZMA1 bruto (codec `cdlz` do CHD).
///
/// `dados` é só o fluxo codificado, sem cabeçalho. `propriedades` são os
/// 5 bytes de propriedades (byte `lc`/`lp`/`pb` + dicionário little-endian).
/// A saída tem exatamente `tamanho_esperado` bytes ou a função retorna erro
/// em português descrevendo o problema.
pub fn descomprimir_lzma(
    dados: &[u8],
    propriedades: [u8; 5],
    tamanho_esperado: usize,
) -> Result<Vec<u8>, String> {
    let propriedades = PropriedadesLzma::analisar(propriedades)?;
    descomprimir_com_propriedades(dados, &propriedades, tamanho_esperado)
}

/// Igual a [`descomprimir_lzma`], mas recebendo `lc`/`lp`/`pb` e o tamanho
/// do dicionário como parâmetros soltos.
pub fn descomprimir_lzma_parametros(
    dados: &[u8],
    lc: u32,
    lp: u32,
    pb: u32,
    tamanho_dicionario: u32,
    tamanho_esperado: usize,
) -> Result<Vec<u8>, String> {
    let propriedades = PropriedadesLzma::novas(lc, lp, pb, tamanho_dicionario)?;
    descomprimir_com_propriedades(dados, &propriedades, tamanho_esperado)
}

// ---------------------------------------------------------------------------
// Codificador de faixa (range coder) e modelo de probabilidades.
// Probabilidades são valores de 11 bits inicializados em 1024 (metade de
// 2048) e adaptadas a cada bit decodificado, como manda o formato LZMA1.
// ---------------------------------------------------------------------------

const PROBABILIDADE_INICIAL: u16 = 1024;

struct DecodificadorFaixa<'a> {
    dados: &'a [u8],
    posicao: usize,
    faixa: u32,
    codigo: u32,
}

impl<'a> DecodificadorFaixa<'a> {
    fn novo(dados: &'a [u8]) -> Result<DecodificadorFaixa<'a>, String> {
        if dados.len() < 5 {
            return Err(format!(
                "fluxo LZMA truncado: {} byte(s), o codificador de faixa \
                 precisa de pelo menos 5",
                dados.len()
            ));
        }
        if dados[0] != 0 {
            return Err(format!(
                "fluxo LZMA inválido: primeiro byte {:#04x}, esperado 0x00",
                dados[0]
            ));
        }
        Ok(DecodificadorFaixa {
            dados,
            posicao: 5,
            faixa: 0xFFFF_FFFF,
            codigo: u32::from_be_bytes([dados[1], dados[2], dados[3], dados[4]]),
        })
    }

    fn normalizar(&mut self) -> Result<(), String> {
        if self.faixa < 0x0100_0000 {
            let byte = *self.dados.get(self.posicao).ok_or_else(|| {
                "fluxo LZMA truncado: fim dos dados durante a decodificação".to_string()
            })?;
            self.posicao += 1;
            self.faixa <<= 8;
            self.codigo = (self.codigo << 8) | byte as u32;
        }
        Ok(())
    }

    /// Decodifica um bit usando (e adaptando) a probabilidade dada.
    fn bit(&mut self, probabilidade: &mut u16) -> Result<u32, String> {
        let limite = (self.faixa >> 11) * (*probabilidade as u32);
        let bit = if self.codigo < limite {
            self.faixa = limite;
            *probabilidade += (2048 - *probabilidade) >> 5;
            0
        } else {
            self.codigo -= limite;
            self.faixa -= limite;
            *probabilidade -= *probabilidade >> 5;
            1
        };
        self.normalizar()?;
        Ok(bit)
    }

    /// Decodifica bits "diretos", sem modelo de probabilidade (parte alta
    /// das distâncias grandes).
    fn bits_diretos(&mut self, quantidade: u32) -> Result<u32, String> {
        let mut valor = 0u32;
        for _ in 0..quantidade {
            self.faixa >>= 1;
            if self.codigo >= self.faixa {
                self.codigo -= self.faixa;
                valor = (valor << 1) | 1;
            } else {
                valor <<= 1;
            }
            self.normalizar()?;
        }
        Ok(valor)
    }

    /// Decodifica um símbolo em árvore binária de probabilidades.
    /// `probabilidades[1..]` são os nós da árvore (índice 0 não é usado).
    fn arvore(&mut self, probabilidades: &mut [u16], bits: u32) -> Result<u32, String> {
        let mut simbolo = 1u32;
        for _ in 0..bits {
            simbolo = (simbolo << 1) | self.bit(&mut probabilidades[simbolo as usize])?;
        }
        Ok(simbolo - (1 << bits))
    }

    /// Como [`DecodificadorFaixa::arvore`], mas o primeiro bit decodificado
    /// é o menos significativo do valor (distâncias especiais e alinhamento).
    fn arvore_inversa(&mut self, probabilidades: &mut [u16], bits: u32) -> Result<u32, String> {
        let mut simbolo = 1u32;
        let mut valor = 0u32;
        for deslocamento in 0..bits {
            let bit = self.bit(&mut probabilidades[simbolo as usize])?;
            simbolo = (simbolo << 1) | bit;
            valor |= bit << deslocamento;
        }
        Ok(valor)
    }
}

/// Codificador de comprimento (de correspondência nova ou de repetição):
/// escolha entre faixas baixa (0..=7), média (8..=15) e alta (16..=271).
/// O valor retornado é o comprimento menos 2 (mínimo de cópia do LZMA1).
struct CodificadorComprimento {
    escolha: u16,
    escolha2: u16,
    baixo: [[u16; 8]; 16],
    medio: [[u16; 8]; 16],
    alto: [u16; 256],
}

impl CodificadorComprimento {
    fn novo() -> CodificadorComprimento {
        CodificadorComprimento {
            escolha: PROBABILIDADE_INICIAL,
            escolha2: PROBABILIDADE_INICIAL,
            baixo: [[PROBABILIDADE_INICIAL; 8]; 16],
            medio: [[PROBABILIDADE_INICIAL; 8]; 16],
            alto: [PROBABILIDADE_INICIAL; 256],
        }
    }

    fn decodificar(
        &mut self,
        faixa: &mut DecodificadorFaixa,
        estado_posicao: usize,
    ) -> Result<usize, String> {
        if faixa.bit(&mut self.escolha)? == 0 {
            Ok(faixa.arvore(&mut self.baixo[estado_posicao], 3)? as usize)
        } else if faixa.bit(&mut self.escolha2)? == 0 {
            Ok(8 + faixa.arvore(&mut self.medio[estado_posicao], 3)? as usize)
        } else {
            Ok(16 + faixa.arvore(&mut self.alto, 8)? as usize)
        }
    }
}

/// Todas as probabilidades do modelo LZMA1.
struct Probabilidades {
    /// Literal (0) ou correspondência (1), por estado e estado de posição.
    eh_correspondencia: [[u16; 16]; 12],
    /// Correspondência é repetição de distância anterior, por estado.
    eh_repeticao: [u16; 12],
    /// Repetição usa a distância mais recente (grupo 0), por estado.
    repeticao_grupo0: [u16; 12],
    /// Repetição usa a segunda distância mais recente, por estado.
    repeticao_grupo1: [u16; 12],
    /// Repetição usa a terceira (0) ou quarta (1) distância, por estado.
    repeticao_grupo2: [u16; 12],
    /// Repetição da distância mais recente é longa (1) ou de 1 byte (0).
    repeticao_longa: [[u16; 16]; 12],
    /// Faixa de posição (slot) da distância, por estado de comprimento.
    faixa_posicao: [[u16; 64]; 4],
    /// Bits baixos das distâncias de faixa 4..=13; o deslocamento dentro
    /// do vetor depende da faixa (ver decodificação da distância).
    posicao_especial: [u16; 115],
    /// Bits baixos (alinhamento) das distâncias de faixa 14 ou maior.
    alinhamento: [u16; 16],
    comprimento: CodificadorComprimento,
    comprimento_repeticao: CodificadorComprimento,
    /// Literais: 0x300 probabilidades por contexto (`lc`/`lp`).
    literal: Vec<u16>,
}

impl Probabilidades {
    fn novas(lc: u32, lp: u32) -> Probabilidades {
        Probabilidades {
            eh_correspondencia: [[PROBABILIDADE_INICIAL; 16]; 12],
            eh_repeticao: [PROBABILIDADE_INICIAL; 12],
            repeticao_grupo0: [PROBABILIDADE_INICIAL; 12],
            repeticao_grupo1: [PROBABILIDADE_INICIAL; 12],
            repeticao_grupo2: [PROBABILIDADE_INICIAL; 12],
            repeticao_longa: [[PROBABILIDADE_INICIAL; 16]; 12],
            faixa_posicao: [[PROBABILIDADE_INICIAL; 64]; 4],
            posicao_especial: [PROBABILIDADE_INICIAL; 115],
            alinhamento: [PROBABILIDADE_INICIAL; 16],
            comprimento: CodificadorComprimento::novo(),
            comprimento_repeticao: CodificadorComprimento::novo(),
            literal: vec![PROBABILIDADE_INICIAL; 0x300usize << (lc + lp)],
        }
    }
}

fn descomprimir_com_propriedades(
    dados: &[u8],
    propriedades: &PropriedadesLzma,
    tamanho_esperado: usize,
) -> Result<Vec<u8>, String> {
    if tamanho_esperado == 0 {
        return Ok(Vec::new());
    }
    let mascara_posicao = (1usize << propriedades.pb) - 1;
    let mascara_posicao_literal = (1usize << propriedades.lp) - 1;
    let mut probabilidades = Probabilidades::novas(propriedades.lc, propriedades.lp);
    let mut faixa = DecodificadorFaixa::novo(dados)?;
    // Não pré-aloca o tamanho inteiro de uma vez: um tamanho esperado
    // absurdo não deve derrubar o processo antes de qualquer leitura.
    let mut saida: Vec<u8> = Vec::with_capacity(tamanho_esperado.min(8 * 1024 * 1024));
    let mut estado = 0usize;
    // Distâncias recentes menos 1 (repeticoes[0] é a mais recente).
    let mut repeticoes = [0u32; 4];

    while saida.len() < tamanho_esperado {
        let estado_posicao = saida.len() & mascara_posicao;
        if faixa.bit(&mut probabilidades.eh_correspondencia[estado][estado_posicao])? == 0 {
            // Literal.
            let byte_anterior = saida.last().copied().unwrap_or(0) as usize;
            let contexto = ((saida.len() & mascara_posicao_literal) << propriedades.lc)
                + (byte_anterior >> (8 - propriedades.lc));
            let base = contexto * 0x300;
            let probs_literal = &mut probabilidades.literal[base..base + 0x300];
            let mut simbolo = 1u32;
            if estado >= 7 {
                // Literal logo após correspondência: decodificado com o
                // byte que a cópia produziria como referência, até o
                // primeiro bit divergir; o resto vai pela árvore comum.
                let distancia = repeticoes[0] as usize + 1;
                if distancia > saida.len() {
                    return Err(format!(
                        "fluxo LZMA inválido: literal de correspondência com \
                         distância {distancia} e só {} byte(s) produzidos",
                        saida.len()
                    ));
                }
                let byte_correspondente = saida[saida.len() - distancia] as u32;
                let mut deslocamento = 7i32;
                loop {
                    let bit_correspondente = ((byte_correspondente >> deslocamento) & 1) as usize;
                    let indice = 0x100 + (bit_correspondente << 8) + simbolo as usize;
                    let bit = faixa.bit(&mut probs_literal[indice])?;
                    simbolo = (simbolo << 1) | bit;
                    deslocamento -= 1;
                    if bit_correspondente as u32 != bit || deslocamento < 0 {
                        break;
                    }
                }
            }
            while simbolo < 0x100 {
                simbolo = (simbolo << 1) | faixa.bit(&mut probs_literal[simbolo as usize])?;
            }
            saida.push((simbolo - 0x100) as u8);
            estado = if estado < 4 {
                0
            } else if estado < 10 {
                estado - 3
            } else {
                estado - 6
            };
            continue;
        }

        // Correspondência (cópia do histórico).
        let comprimento: usize;
        if faixa.bit(&mut probabilidades.eh_repeticao[estado])? == 1 {
            // Repetição de uma das quatro distâncias recentes.
            if saida.is_empty() {
                return Err("fluxo LZMA inválido: repetição antes de qualquer byte".to_string());
            }
            let mut repeticao_curta = false;
            if faixa.bit(&mut probabilidades.repeticao_grupo0[estado])? == 0 {
                if faixa.bit(&mut probabilidades.repeticao_longa[estado][estado_posicao])? == 0 {
                    // Repetição curta: 1 byte da distância mais recente.
                    estado = if estado < 7 { 9 } else { 11 };
                    repeticao_curta = true;
                }
                // Senão, repetição longa da distância mais recente.
            } else {
                let distancia_repetida: u32;
                if faixa.bit(&mut probabilidades.repeticao_grupo1[estado])? == 0 {
                    distancia_repetida = repeticoes[1];
                } else {
                    if faixa.bit(&mut probabilidades.repeticao_grupo2[estado])? == 0 {
                        distancia_repetida = repeticoes[2];
                    } else {
                        distancia_repetida = repeticoes[3];
                        repeticoes[3] = repeticoes[2];
                    }
                    repeticoes[2] = repeticoes[1];
                }
                repeticoes[1] = repeticoes[0];
                repeticoes[0] = distancia_repetida;
            }
            if repeticao_curta {
                comprimento = 1;
            } else {
                comprimento = probabilidades
                    .comprimento_repeticao
                    .decodificar(&mut faixa, estado_posicao)?
                    + 2;
                estado = if estado < 7 { 8 } else { 11 };
            }
        } else {
            // Correspondência nova, com distância própria.
            repeticoes[3] = repeticoes[2];
            repeticoes[2] = repeticoes[1];
            repeticoes[1] = repeticoes[0];
            let comprimento_decodificado = probabilidades
                .comprimento
                .decodificar(&mut faixa, estado_posicao)?;
            estado = if estado < 7 { 7 } else { 10 };
            let estado_comprimento = comprimento_decodificado.min(3);
            let faixa_posicao =
                faixa.arvore(&mut probabilidades.faixa_posicao[estado_comprimento], 6)?;
            if faixa_posicao < 4 {
                repeticoes[0] = faixa_posicao;
            } else {
                let bits_diretos = (faixa_posicao >> 1) - 1;
                repeticoes[0] = (2 | (faixa_posicao & 1)) << bits_diretos;
                if faixa_posicao >= 14 {
                    repeticoes[0] += faixa.bits_diretos(bits_diretos - 4)? << 4;
                    repeticoes[0] += faixa.arvore_inversa(&mut probabilidades.alinhamento, 4)?;
                } else {
                    // As probabilidades dos bits baixos ficam em trechos
                    // contíguos de `posicao_especial`, um por faixa.
                    let deslocamento = (repeticoes[0] - faixa_posicao) as usize;
                    repeticoes[0] += faixa.arvore_inversa(
                        &mut probabilidades.posicao_especial[deslocamento..],
                        bits_diretos,
                    )?;
                }
            }
            if repeticoes[0] == 0xFFFF_FFFF {
                return Err(format!(
                    "marcador de fim LZMA após {} de {} byte(s) esperados",
                    saida.len(),
                    tamanho_esperado
                ));
            }
            comprimento = comprimento_decodificado + 2;
        }

        if repeticoes[0] as usize >= saida.len() {
            return Err(format!(
                "fluxo LZMA inválido: distância {} com só {} byte(s) produzidos",
                repeticoes[0] as u64 + 1,
                saida.len()
            ));
        }
        if comprimento > tamanho_esperado - saida.len() {
            return Err(format!(
                "fluxo LZMA inválido: cópia de {comprimento} byte(s) ultrapassa \
                 o tamanho esperado de {tamanho_esperado} (já há {})",
                saida.len()
            ));
        }
        let distancia = repeticoes[0] as usize + 1;
        let inicio = saida.len() - distancia;
        for i in 0..comprimento {
            let byte = saida[inicio + i];
            saida.push(byte);
        }
    }
    Ok(saida)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn de_hexadecimal(texto: &str) -> Vec<u8> {
        (0..texto.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&texto[i..i + 2], 16).unwrap())
            .collect()
    }

    // Vetores gerados com o módulo lzma do Python (FORMAT_RAW, filtro
    // LZMA1 com lc=3, lp=0, pb=2, dicionário de 1 MiB), salvo onde dito.
    const PROPRIEDADES_PADRAO: [u8; 5] = [0x5d, 0x00, 0x00, 0x10, 0x00];

    #[test]
    fn propriedades_ida_e_volta() {
        let propriedades = PropriedadesLzma::analisar(PROPRIEDADES_PADRAO).unwrap();
        assert_eq!(
            propriedades,
            PropriedadesLzma {
                lc: 3,
                lp: 0,
                pb: 2,
                tamanho_dicionario: 1 << 20,
            }
        );
        assert_eq!(propriedades.codificar(), PROPRIEDADES_PADRAO);
        assert!(PropriedadesLzma::analisar([225, 0, 0, 0, 0]).is_err());
        // lc=4, lp=1: lc + lp > 4.
        assert!(PropriedadesLzma::novas(4, 1, 2, 4096).is_err());
        assert!(PropriedadesLzma::novas(3, 0, 5, 4096).is_err());
    }

    #[test]
    fn vazio_e_um_byte() {
        let vazio = de_hexadecimal("0083fffbffffc0000000");
        assert_eq!(
            descomprimir_lzma(&vazio, PROPRIEDADES_PADRAO, 0).unwrap(),
            Vec::<u8>::new()
        );
        let um = de_hexadecimal("0020c1fbffffffe0000000");
        assert_eq!(
            descomprimir_lzma(&um, PROPRIEDADES_PADRAO, 1).unwrap(),
            b"A".to_vec()
        );
    }

    #[test]
    fn texto_com_repeticoes() {
        let fluxo = de_hexadecimal("00279b0822c0599d5f6384eb8981355380c6a84ef3ffff7f900000");
        let esperado = b"Ola, mundo! Ola, mundo! Ola, mundo!\n".to_vec();
        assert_eq!(
            descomprimir_lzma(&fluxo, PROPRIEDADES_PADRAO, esperado.len()).unwrap(),
            esperado
        );
        // Mesma coisa pela API de parâmetros soltos.
        assert_eq!(
            descomprimir_lzma_parametros(&fluxo, 3, 0, 2, 1 << 20, esperado.len()).unwrap(),
            esperado
        );
    }

    #[test]
    fn mil_zeros() {
        let fluxo = de_hexadecimal("00006ffdffffa3b75ad3aedbffff9ff00000");
        assert_eq!(
            descomprimir_lzma(&fluxo, PROPRIEDADES_PADRAO, 1000).unwrap(),
            vec![0u8; 1000]
        );
    }

    #[test]
    fn cabecalho_alone() {
        // FORMAT_ALONE do Python: 5 bytes de propriedades, 8 de tamanho
        // (0xFF... = desconhecido) e o fluxo bruto em seguida.
        let alone = de_hexadecimal(
            "5d00001000ffffffffffffffff00279b0822c0599d5f6384eb8981355380c6a84ef3ffff7f900000",
        );
        let mut propriedades = [0u8; 5];
        propriedades.copy_from_slice(&alone[..5]);
        let esperado = b"Ola, mundo! Ola, mundo! Ola, mundo!\n".to_vec();
        assert_eq!(
            descomprimir_lzma(&alone[13..], propriedades, esperado.len()).unwrap(),
            esperado
        );
    }

    #[test]
    fn erros() {
        let fluxo = de_hexadecimal("00279b0822c0599d5f6384eb8981355380c6a84ef3ffff7f900000");
        // Truncado.
        assert!(descomprimir_lzma(&fluxo[..8], PROPRIEDADES_PADRAO, 36).is_err());
        // Primeiro byte diferente de zero.
        let mut adulterado = fluxo.clone();
        adulterado[0] = 1;
        assert!(descomprimir_lzma(&adulterado, PROPRIEDADES_PADRAO, 36).is_err());
        // Tamanho esperado maior que o fluxo (marcador de fim antes).
        assert!(descomprimir_lzma(&fluxo, PROPRIEDADES_PADRAO, 100).is_err());
        // Propriedades inválidas.
        assert!(descomprimir_lzma(&fluxo, [0xff, 0, 0, 0, 0], 36).is_err());
    }
}
