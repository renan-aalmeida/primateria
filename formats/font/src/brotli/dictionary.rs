//! The static dictionary: words of 4 to 24 bytes, each in 121 forms.

static WORDS: &[u8; 122_784] = include_bytes!("dictionary.bin");

/// For each length, the number of its words as a power of two; there are none below 4.
const BITS: [u32; 25] = [
    0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5,
];

/// The forms of a word: what goes before it, what is done to it and what goes after it.
/// 0 is nothing, 1 a capital first letter, 2 all capitals, 3 to 11 leave out the first 1 to 9
/// bytes, and 12 to 20 the last 1 to 9.
const FORMS: [(&str, u8, &str); 121] = [
    ("", 0, ""),
    ("", 0, " "),
    (" ", 0, " "),
    ("", 3, ""),
    ("", 1, " "),
    ("", 0, " the "),
    (" ", 0, ""),
    ("s ", 0, " "),
    ("", 0, " of "),
    ("", 1, ""),
    ("", 0, " and "),
    ("", 4, ""),
    ("", 12, ""),
    (", ", 0, " "),
    ("", 0, ", "),
    (" ", 1, " "),
    ("", 0, " in "),
    ("", 0, " to "),
    ("e ", 0, " "),
    ("", 0, "\""),
    ("", 0, "."),
    ("", 0, "\">"),
    ("", 0, "\n"),
    ("", 14, ""),
    ("", 0, "]"),
    ("", 0, " for "),
    ("", 5, ""),
    ("", 13, ""),
    ("", 0, " a "),
    ("", 0, " that "),
    (" ", 1, ""),
    ("", 0, ". "),
    (".", 0, ""),
    (" ", 0, ", "),
    ("", 6, ""),
    ("", 0, " with "),
    ("", 0, "'"),
    ("", 0, " from "),
    ("", 0, " by "),
    ("", 7, ""),
    ("", 8, ""),
    (" the ", 0, ""),
    ("", 15, ""),
    ("", 0, ". The "),
    ("", 2, ""),
    ("", 0, " on "),
    ("", 0, " as "),
    ("", 0, " is "),
    ("", 18, ""),
    ("", 12, "ing "),
    ("", 0, "\n\t"),
    ("", 0, ":"),
    (" ", 0, ". "),
    ("", 0, "ed "),
    ("", 11, ""),
    ("", 9, ""),
    ("", 17, ""),
    ("", 0, "("),
    ("", 1, ", "),
    ("", 19, ""),
    ("", 0, " at "),
    ("", 0, "ly "),
    (" the ", 0, " of "),
    ("", 16, ""),
    ("", 20, ""),
    (" ", 1, ", "),
    ("", 1, "\""),
    (".", 0, "("),
    ("", 2, " "),
    ("", 1, "\">"),
    ("", 0, "=\""),
    (" ", 0, "."),
    (".com/", 0, ""),
    (" the ", 0, " of the "),
    ("", 1, "'"),
    ("", 0, ". This "),
    ("", 0, ","),
    (".", 0, " "),
    ("", 1, "("),
    ("", 1, "."),
    ("", 0, " not "),
    (" ", 0, "=\""),
    ("", 0, "er "),
    (" ", 2, " "),
    ("", 0, "al "),
    (" ", 2, ""),
    ("", 0, "='"),
    ("", 2, "\""),
    ("", 1, ". "),
    (" ", 0, "("),
    ("", 0, "ful "),
    (" ", 1, ". "),
    ("", 0, "ive "),
    ("", 0, "less "),
    ("", 2, "'"),
    ("", 0, "est "),
    (" ", 1, "."),
    ("", 2, "\">"),
    (" ", 0, "='"),
    ("", 1, ","),
    ("", 0, "ize "),
    ("", 2, "."),
    ("\u{a0}", 0, ""),
    (" ", 0, ","),
    ("", 1, "=\""),
    ("", 2, "=\""),
    ("", 0, "ous "),
    ("", 2, ", "),
    ("", 1, "='"),
    (" ", 1, ","),
    (" ", 2, "=\""),
    (" ", 2, ", "),
    ("", 2, ","),
    ("", 2, "("),
    ("", 2, ". "),
    (" ", 2, "."),
    ("", 2, "='"),
    (" ", 2, ". "),
    (" ", 1, "=\""),
    (" ", 2, "='"),
    (" ", 1, "='"),
];

/// Adds word `id` of length `len` to `out`, or gives `None` if there is no such word.
pub(super) fn push(out: &mut Vec<u8>, len: usize, id: u32) -> Option<()> {
    let bits = *BITS.get(len).filter(|bits| **bits > 0)?;
    let (before, change, after) = *FORMS.get((id >> bits) as usize)?;
    let start: usize = (4..len).map(|len| len << BITS[len]).sum();
    let at = start + (id as usize & ((1 << bits) - 1)) * len;
    let cut = |from: u8| usize::from(change - from).min(len);
    let word = &WORDS[at..at + len];
    let word = match change {
        0..=2 => word,
        3..=11 => &word[cut(2)..],
        _ => &word[..len - cut(11)],
    };
    out.extend_from_slice(before.as_bytes());
    let mut at = out.len();
    out.extend_from_slice(word);
    let end = out.len();
    let mut letters = match change {
        1 => 1,
        2 => usize::MAX,
        _ => 0,
    };
    // Not quite capitals outside ASCII, but it is what the RFC says.
    while letters > 0 && at < end {
        let (long, flip) = match out[at] {
            b'a'..=b'z' => (1, 32),
            0..=191 => (1, 0),
            192..=223 => (2, 32),
            _ => (3, 5),
        };
        if at + long <= end {
            out[at + long - 1] ^= flip;
        }
        at += long;
        letters -= 1;
    }
    out.extend_from_slice(after.as_bytes());
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::crc32;
    use super::*;

    #[test]
    fn the_words_and_their_forms_are_those_of_the_rfc() {
        assert_eq!(crc32(WORDS), 0x5136_cb04);
        let mut forms = Vec::new();
        for (before, change, after) in FORMS {
            forms.extend_from_slice(before.as_bytes());
            forms.extend_from_slice(&[0, change]);
            forms.extend_from_slice(after.as_bytes());
            forms.push(0);
        }
        assert_eq!((forms.len(), crc32(&forms)), (648, 0x3d96_5f81));
        let words = |(len, bits): (usize, &u32)| ((*bits > 0) as usize * len) << bits;
        assert_eq!(BITS.iter().enumerate().map(words).sum::<usize>(), 122_784);
    }

    #[test]
    fn a_word_in_its_forms() {
        let word = |len, id| {
            let mut out = Vec::new();
            push(&mut out, len, id).map(|()| String::from_utf8(out).unwrap())
        };
        assert_eq!(word(4, 0).unwrap(), "time");
        assert_eq!(word(4, 1).unwrap(), "down");
        assert_eq!(word(4, 1 << 10).unwrap(), "time ");
        // 4 is a capital letter first, 9 leaves out the last, 44 is all capitals.
        assert_eq!(word(4, 4 << 10).unwrap(), "Time ");
        assert_eq!(word(4, 12 << 10).unwrap(), "tim");
        assert_eq!(word(4, 44 << 10).unwrap(), "TIME");
        assert_eq!(word(4, 121 << 10), None);
        assert_eq!(word(3, 0), None);
        assert_eq!(word(25, 0), None);
    }
}
