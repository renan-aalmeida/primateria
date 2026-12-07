//! Length-limited Huffman construction and the VP8L normal-form serializer.

use crate::bitwriter::BitWriter;
use crate::huffman::CODE_LENGTH_ORDER;

/// One item of the package-merge list: a leaf, or a package of leaves.
#[derive(Debug, Clone)]
struct Item {
    weight: u64,
    symbol: usize,
    leaves: Vec<usize>,
}

fn item_key(item: &Item) -> (u64, usize) {
    (item.weight, item.symbol)
}

/// Package-merge over `freqs`, tie-breaking by `(freq, symbol)`.
///
/// Zero used symbols ⇒ symbol 0 gets length 1; one ⇒ length 1; two ⇒ `[1, 1]`.
/// Otherwise the result is a complete prefix code of length at most `max_len`
/// (the decoder demands Kraft equality).
pub(crate) fn huffman_lengths(freqs: &[u32], max_len: u8) -> Vec<u8> {
    let mut lengths = vec![0u8; freqs.len()];
    let used: Vec<usize> = freqs
        .iter()
        .enumerate()
        .filter(|(_, &freq)| freq > 0)
        .map(|(symbol, _)| symbol)
        .collect();

    match used.len() {
        0 => {
            if let Some(first) = lengths.first_mut() {
                *first = 1;
            }
            return lengths;
        }
        1 => {
            lengths[used[0]] = 1;
            return lengths;
        }
        2 => {
            lengths[used[0]] = 1;
            lengths[used[1]] = 1;
            return lengths;
        }
        _ => {}
    }

    let mut leaves: Vec<Item> = used
        .iter()
        .map(|&symbol| Item {
            weight: u64::from(freqs[symbol]),
            symbol,
            leaves: vec![symbol],
        })
        .collect();
    leaves.sort_by_key(|item| (item.weight, item.symbol));

    let mut current = leaves.clone();
    for _ in 1..max_len {
        let packages: Vec<Item> = current
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| Item {
                weight: pair[0].weight + pair[1].weight,
                symbol: pair[0].symbol.min(pair[1].symbol),
                leaves: pair[0]
                    .leaves
                    .iter()
                    .chain(pair[1].leaves.iter())
                    .copied()
                    .collect(),
            })
            .collect();
        current = merge(&leaves, &packages);
    }

    // Every symbol's code length is how often its coin was selected.
    let take = used.len() * 2 - 2;
    for item in current.iter().take(take) {
        for &leaf in &item.leaves {
            if let Some(length) = lengths.get_mut(leaf) {
                *length = length.saturating_add(1);
            }
        }
    }
    lengths
}

fn merge(leaves: &[Item], packages: &[Item]) -> Vec<Item> {
    let mut merged = Vec::with_capacity(leaves.len() + packages.len());
    let mut leaf = 0usize;
    let mut package = 0usize;
    while leaf < leaves.len() && package < packages.len() {
        if item_key(&leaves[leaf]) <= item_key(&packages[package]) {
            merged.push(leaves[leaf].clone());
            leaf += 1;
        } else {
            merged.push(packages[package].clone());
            package += 1;
        }
    }
    merged.extend_from_slice(&leaves[leaf..]);
    merged.extend_from_slice(&packages[package..]);
    merged
}

/// Canonical codes (MSB-first values) indexed by symbol; 0 for unused symbols.
pub(crate) fn canonical_codes(lengths: &[u8]) -> Vec<u32> {
    let mut counts = [0u32; 16];
    for &length in lengths {
        if length != 0 {
            if let Some(count) = counts.get_mut(length as usize) {
                *count += 1;
            }
        }
    }

    let mut next_code = [0u32; 16];
    let mut code = 0u32;
    for bits in 1..16usize {
        code = (code + counts[bits - 1]) << 1;
        next_code[bits] = code;
    }

    let mut codes = vec![0u32; lengths.len()];
    for (symbol, &length) in lengths.iter().enumerate() {
        if length == 0 {
            continue;
        }
        let length = length as usize;
        let Some(next) = next_code.get_mut(length) else {
            continue;
        };
        if let Some(slot) = codes.get_mut(symbol) {
            *slot = *next;
        }
        *next += 1;
    }
    codes
}

/// Writes the normal form `read_huffman_code` parses: no simple code, all 19
/// code-length-code lengths, an explicit `max_symbol`, then one literal code
/// length per symbol (no repeat codes).
pub(crate) fn write_huffman_code(bw: &mut BitWriter, lengths: &[u8]) {
    if lengths.len() < 2 {
        return;
    }
    let last_used = lengths.iter().rposition(|&length| length != 0);
    let max_symbol = last_used.map_or(2, |index| (index + 1).max(2));
    let max_symbol = max_symbol.min(lengths.len());

    let mut freqs = [0u32; 19];
    for &length in &lengths[..max_symbol] {
        if let Some(count) = freqs.get_mut(length as usize) {
            *count += 1;
        }
    }
    let code_length_lengths = huffman_lengths(&freqs, 7);

    bw.push_bits(0, 1); // not a simple code
    bw.push_bits(19 - 4, 4);
    for &symbol in CODE_LENGTH_ORDER.iter() {
        bw.push_bits(u32::from(code_length_lengths[symbol]), 3);
    }

    let value = (max_symbol - 2) as u32;
    let mut nbits = bits_needed(value).max(2);
    if !nbits.is_multiple_of(2) {
        nbits += 1;
    }
    bw.push_bits(1, 1); // explicit max_symbol
    bw.push_bits((nbits - 2) / 2, 3);
    bw.push_bits(value, nbits);

    let codes = canonical_codes(&code_length_lengths);
    let single = code_length_lengths
        .iter()
        .filter(|&&length| length != 0)
        .count()
        == 1;
    if !single {
        for &length in &lengths[..max_symbol] {
            let length = length as usize;
            if let (Some(&code), Some(&code_len)) =
                (codes.get(length), code_length_lengths.get(length))
            {
                bw.write_code(code, code_len);
            }
        }
    }
}

fn bits_needed(value: u32) -> u32 {
    u32::BITS - value.leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitreader::BitReader;
    use crate::bitwriter::BitWriter;
    use crate::huffman::read_huffman_code;

    fn kraft_sum(lengths: &[u8]) -> Option<u64> {
        let max = lengths.iter().copied().filter(|&l| l != 0).max()? as u32;
        let mut sum = 0u64;
        for &length in lengths {
            if length != 0 {
                sum += 1u64 << (max - u32::from(length));
            }
        }
        Some(sum)
    }

    fn assert_complete(lengths: &[u8], max_len: u8) {
        let used = lengths.iter().filter(|&&l| l != 0).count();
        assert!(used > 0);
        assert!(lengths.iter().all(|&l| l == 0 || l <= max_len));
        if used >= 2 {
            let max = lengths.iter().copied().max().unwrap() as u32;
            assert_eq!(kraft_sum(lengths), Some(1u64 << max));
        }
    }

    /// Deterministic LCG so the "random-ish" histograms are fixed.
    fn lcg(seed: u32) -> impl FnMut() -> u32 {
        let mut state = seed;
        move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state
        }
    }

    #[test]
    fn empty_histogram_gives_symbol_zero_length_one() {
        let lengths = huffman_lengths(&[0, 0, 0], 15);
        assert_eq!(lengths, vec![1, 0, 0]);
    }

    #[test]
    fn single_symbol_gets_length_one() {
        let lengths = huffman_lengths(&[0, 7, 0, 0], 15);
        assert_eq!(lengths, vec![0, 1, 0, 0]);
    }

    #[test]
    fn two_symbols_get_one_bit_each() {
        let lengths = huffman_lengths(&[5, 9], 15);
        assert_eq!(lengths, vec![1, 1]);
    }

    #[test]
    fn random_histograms_are_complete_and_bounded() {
        for seed in [1u32, 7, 42, 1234] {
            for size in [3usize, 4, 8, 64, 536] {
                let mut next = lcg(seed);
                let freqs: Vec<u32> = (0..size).map(|_| next() % 10_000 + 1).collect();
                let lengths = huffman_lengths(&freqs, 15);
                assert_eq!(lengths.len(), size);
                assert_complete(&lengths, 15);
            }
        }
    }

    #[test]
    fn fibonacci_weights_respect_the_length_limit() {
        let mut freqs = vec![1u32, 1];
        while freqs.len() < 20 {
            let next = freqs[freqs.len() - 1] + freqs[freqs.len() - 2];
            freqs.push(next);
        }
        let lengths = huffman_lengths(&freqs, 15);
        assert_complete(&lengths, 15);
    }

    #[test]
    fn code_length_code_is_at_most_seven_bits() {
        let mut next = lcg(99);
        let freqs: Vec<u32> = (0..19).map(|_| next() % 1_000 + 1).collect();
        let lengths = huffman_lengths(&freqs, 7);
        assert_complete(&lengths, 7);
    }

    #[test]
    fn canonical_codes_match_the_two_bit_vector() {
        assert_eq!(canonical_codes(&[1, 2, 2]), vec![0, 2, 3]);
    }

    #[test]
    fn written_code_round_trips_through_the_reader() {
        let histograms: [&[u32]; 4] = [
            &[1, 1, 1, 1],
            &[9, 1, 5, 3, 2],
            &[1, 0, 0],
            &[100, 1, 1, 1, 1, 1, 1, 1, 1],
        ];
        for freqs in histograms {
            let lengths = huffman_lengths(freqs, 15);
            let codes = canonical_codes(&lengths);
            let used: Vec<usize> = lengths
                .iter()
                .enumerate()
                .filter(|(_, &length)| length != 0)
                .map(|(symbol, _)| symbol)
                .collect();
            let single = used.len() == 1;

            let mut writer = BitWriter::new();
            write_huffman_code(&mut writer, &lengths);
            for _ in 0..3 {
                for &symbol in &used {
                    if !single {
                        writer.write_code(codes[symbol], lengths[symbol]);
                    }
                }
            }
            let bytes = writer.finish();

            let mut reader = BitReader::new(&bytes);
            let code = read_huffman_code(&mut reader, freqs.len()).unwrap();
            for _ in 0..3 {
                for &symbol in &used {
                    assert_eq!(code.read_symbol(&mut reader).unwrap() as usize, symbol);
                }
            }
        }
    }
}
