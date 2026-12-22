//! The orders in which coefficients are stored (H.265, 6.5.3 to 6.5.5).

/// The places of a square block along its diagonals, each from the bottom left
/// up.
pub(super) fn diagonal(side: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..2 * side - 1)
        .flat_map(|sum| (0..=sum).map(move |x| (x, sum - x)))
        .filter(move |&(x, y)| x < side && y < side)
}

/// The places in a square of 1, 2, 4 or 8, by its size as a power of 2 and by
/// the scan: diagonal, in rows, or in columns. The bits of `x` are the low 3.
pub(super) static PLACES: [[[u8; 64]; 3]; 4] = [tables(0), tables(1), tables(2), tables(3)];

const fn tables(log2: u32) -> [[u8; 64]; 3] {
    let side = 1 << log2;
    let mut out = [[0; 64]; 3];
    let (mut at, mut sum) = (0, 0);
    while at < side * side {
        let mut x = 0;
        while x <= sum {
            if x < side && sum - x < side {
                out[0][at] = (x | (sum - x) << 3) as u8;
                at += 1;
            }
            x += 1;
        }
        sum += 1;
    }
    let mut at = 0;
    while at < side * side {
        out[1][at] = ((at % side) | ((at / side) << 3)) as u8;
        out[2][at] = ((at / side) | ((at % side) << 3)) as u8;
        at += 1;
    }
    out
}
