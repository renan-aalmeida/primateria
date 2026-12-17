//! PackBits, the run-length scheme of PSD scan lines (Apple TN1023).

/// Unpacks `input` into exactly `out.len()` bytes; `None` when it runs short,
/// overflows or leaves bytes over.
pub(crate) fn unpack(input: &[u8], out: &mut [u8]) -> Option<()> {
    let (mut at, mut filled) = (0, 0);
    while filled < out.len() {
        let header = *input.get(at)? as i8;
        at += 1;
        match header {
            0..=127 => {
                let len = header as usize + 1;
                let literal = input.get(at..at + len)?;
                out.get_mut(filled..filled + len)?.copy_from_slice(literal);
                at += len;
                filled += len;
            }
            -127..=-1 => {
                let len = (1 - header as isize) as usize;
                let value = *input.get(at)?;
                out.get_mut(filled..filled + len)?.fill(value);
                at += 1;
                filled += len;
            }
            -128 => {}
        }
    }
    (at == input.len()).then_some(())
}

/// Appends `row` packed: runs of 3 or more equal bytes as repeats, the rest
/// as literals, each at most 128 bytes.
pub(crate) fn pack(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let run = row[i..]
            .iter()
            .take(128)
            .take_while(|&&b| b == row[i])
            .count();
        if run >= 3 {
            out.push((1 - run as isize) as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        let start = i;
        i += 1;
        while i < row.len()
            && i - start < 128
            && !(i + 2 < row.len() && row[i] == row[i + 1] && row[i] == row[i + 2])
        {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_technical_note_example() {
        let packed = [
            0xFE, 0xAA, 0x02, 0x80, 0x00, 0x2A, 0xFD, 0xAA, 0x03, 0x80, 0x00, 0x2A, 0x22, 0xF7,
            0xAA,
        ];
        let unpacked = [
            0xAA, 0xAA, 0xAA, 0x80, 0x00, 0x2A, 0xAA, 0xAA, 0xAA, 0xAA, 0x80, 0x00, 0x2A, 0x22,
            0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA,
        ];
        let mut out = [0; 24];
        assert_eq!(unpack(&packed, &mut out), Some(()));
        assert_eq!(out, unpacked);
        assert_eq!(unpack(&packed[..14], &mut out), None);
        assert_eq!(unpack(&packed, &mut [0; 23]), None);
    }

    #[test]
    fn pack_round_trips() {
        let rows: [Vec<u8>; 5] = [
            vec![],
            vec![7],
            vec![1, 2, 2, 3, 3, 3, 4, 4, 4, 4],
            (0..=255).collect(),
            vec![9; 300],
        ];
        for row in rows {
            let mut packed = Vec::new();
            pack(&row, &mut packed);
            let mut back = vec![0; row.len()];
            assert_eq!(unpack(&packed, &mut back), Some(()), "{row:?}");
            assert_eq!(back, row);
        }
    }
}
