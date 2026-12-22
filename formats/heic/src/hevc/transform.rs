//! From coefficients back to differences (H.265, 8.6.4).

use super::picture::Plane;

/// 64 √2 cos(jπ/64), rounded as the standard has it; the first is 64.
const COSINES: [i32; 33] = [
    64, 90, 90, 90, 89, 88, 87, 85, 83, 82, 80, 78, 75, 73, 70, 67, 64, 61, 57, 54, 50, 46, 43, 38,
    36, 31, 25, 22, 18, 13, 9, 4, 0,
];

/// How much of each of 32 frequencies there is at the first 16 places; the
/// others mirror them.
const MATRIX: [[i32; 16]; 32] = {
    let mut matrix = [[0; 16]; 32];
    let mut at = 0;
    while at < 32 * 16 {
        let (row, place) = (at / 16, at % 16);
        matrix[row][place] = match row * (2 * place + 1) % 128 {
            angle @ 0..=32 => COSINES[angle],
            angle @ 33..=64 => -COSINES[64 - angle],
            angle @ 65..=96 => -COSINES[angle - 64],
            angle => COSINES[128 - angle],
        };
        at += 1;
    }
    matrix
};

type Block<const N: usize> = [[i32; N]; N];

/// One pass over the columns, of which the first `rows` values are not all
/// zero. The result is over `1 << shift` and kept to 16 bits.
fn columns<const N: usize>(input: &Block<N>, rows: usize, shift: u32) -> Block<N> {
    let mut out = [[0; N]; N];
    for c in 0..N {
        let (a, b) = (64 * input[0][c], 64 * input[N / 2][c]);
        out[0][c] = a + b;
        out[1][c] = a - b;
    }
    // Each round takes the frequencies between those it has, and doubles the
    // places: the new ones mirror the others, but for the sign of what is new.
    let mut size = 4;
    while size <= N {
        let step = N / size;
        for place in 0..size / 2 {
            let mut odd = [0; N];
            for row in (step..rows).step_by(2 * step) {
                let scale = MATRIX[row * (32 / N)][place];
                for (sum, value) in odd.iter_mut().zip(&input[row]) {
                    *sum += scale * value;
                }
            }
            for (c, odd) in odd.iter().enumerate() {
                let even = out[place][c];
                out[place][c] = even + odd;
                out[size - 1 - place][c] = even - odd;
            }
        }
        size *= 2;
    }
    finish(out, shift)
}

fn finish<const N: usize>(mut block: Block<N>, shift: u32) -> Block<N> {
    let half = 1 << (shift - 1);
    for value in block.as_flattened_mut() {
        *value = ((*value + half) >> shift).clamp(-0x8000, 0x7fff);
    }
    block
}

fn transpose<const N: usize>(block: &Block<N>) -> Block<N> {
    std::array::from_fn(|y| std::array::from_fn(|x| block[x][y]))
}

/// How a block's coefficients become differences.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Cosine,
    /// For the luma of blocks of 4.
    Sine,
    /// Scaled only.
    Skip,
    /// Not even that.
    Lossless,
}

/// Adds the block of `coefficients` to `plane` at `(x, y)`, and clears them.
/// The last column and row that are not all zero are `last`.
pub(super) fn add(
    plane: &mut Plane,
    (x, y): (usize, usize),
    side: usize,
    coefficients: &mut [i32; 1024],
    last: (usize, usize),
    kind: Kind,
) {
    match side {
        4 => add_sized::<4>(plane, x, y, coefficients, last, kind),
        8 => add_sized::<8>(plane, x, y, coefficients, last, kind),
        16 => add_sized::<16>(plane, x, y, coefficients, last, kind),
        _ => add_sized::<32>(plane, x, y, coefficients, last, kind),
    }
}

fn add_sized<const N: usize>(
    plane: &mut Plane,
    x: usize,
    y: usize,
    coefficients: &mut [i32; 1024],
    last: (usize, usize),
    kind: Kind,
) {
    let (rows, _) = coefficients.as_chunks_mut::<N>();
    let Some(block) = rows.first_chunk_mut::<N>() else {
        return;
    };
    let shift = 20 - plane.depth;
    let differences = match kind {
        Kind::Lossless => *block,
        Kind::Skip => finish(block.map(|row| row.map(|value| value << 7)), shift),
        Kind::Sine => {
            let pass = |input: &Block<N>, shift| finish(sines(input), shift);
            transpose(&pass(&transpose(&pass(block, 7)), shift))
        }
        Kind::Cosine if last == (0, 0) => {
            let value = (64 * block[0][0] + 64) >> 7;
            [[(64 * value + (1 << (shift - 1))) >> shift; N]; N]
        }
        Kind::Cosine => {
            let half = transpose(&columns(block, last.1 + 1, 7));
            transpose(&columns(&half, last.0 + 1, shift))
        }
    };
    *block = [[0; N]; N];
    let max = (1 << plane.depth) - 1;
    for (row, differences) in differences.iter().enumerate() {
        let samples = &mut plane.row_mut(y + row)[x..x + N];
        for (sample, difference) in samples.iter_mut().zip(differences) {
            *sample = (i32::from(*sample) + difference).clamp(0, max) as u16;
        }
    }
}

/// The sine transform of the four columns.
fn sines<const N: usize>(input: &Block<N>) -> Block<N> {
    const SINES: [[i32; 4]; 4] = [
        [29, 55, 74, 84],
        [74, 74, 0, -74],
        [84, -29, -74, 55],
        [55, -84, 74, -29],
    ];
    let mut out = [[0; N]; N];
    for (scales, input) in SINES.iter().zip(input) {
        for (scale, out) in scales.iter().zip(&mut out) {
            for (sum, value) in out.iter_mut().zip(input) {
                *sum += scale * value;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of the matrix are the cosines they stand for, within the
    /// rounding by hand of the standard: 34.64 became 36.
    #[test]
    fn the_matrix_is_made_of_cosines() {
        for (row, scales) in MATRIX.iter().enumerate() {
            for (place, scale) in scales.iter().enumerate() {
                let angle = (row * (2 * place + 1)) as f64 * std::f64::consts::PI / 64.0;
                let size = if row == 0 { 64.0 } else { 64.0 * 2f64.sqrt() };
                assert!((size * angle.cos() - f64::from(*scale)).abs() < 1.5);
            }
        }
    }
}
