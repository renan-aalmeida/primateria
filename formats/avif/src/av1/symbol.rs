//! The arithmetic decoder and the chances it learns (AV1, 8.2 and 8.3).

use super::tables::*;

/// Reads the symbols of a tile.
pub(super) struct Symbols<'a> {
    data: &'a [u8],
    /// The value that is compared with the range in the upper 16 bits, and after
    /// it the bits to come, all inverted.
    value: u64,
    range: u32,
    /// How many bits to come are in `value`.
    ready: i32,
    /// How many bits were read after the end of the data.
    missing: i32,
    /// Whether chances change with what comes.
    adapts: bool,
}

impl<'a> Symbols<'a> {
    pub(super) fn new(data: &'a [u8], adapts: bool) -> Self {
        let mut symbols = Symbols {
            data,
            value: 0,
            range: 1 << 15,
            ready: -15,
            missing: 0,
            adapts,
        };
        symbols.fill();
        symbols
    }

    /// Adds as many bytes as fit. After the end of the data all bits are 0.
    fn fill(&mut self) {
        while self.ready <= 40 {
            let byte = match self.data.split_first() {
                Some((byte, rest)) => {
                    self.data = rest;
                    *byte
                }
                None => {
                    self.missing = self.missing.saturating_add(8);
                    0
                }
            };
            self.value |= u64::from(!byte) << (40 - self.ready);
            self.ready += 8;
        }
    }

    /// Whether more was read than the data has, so that it is damaged.
    pub(super) fn is_overrun(&self) -> bool {
        self.ready < self.missing.saturating_sub(14)
    }

    /// Goes on with the part of the range from `low` to `high`.
    #[inline(always)]
    fn choose(&mut self, low: u32, high: u32) {
        self.range = high - low;
        self.value -= u64::from(low) << 48;
        let bits = self.range.leading_zeros() - 16;
        self.range <<= bits;
        self.value <<= bits;
        self.ready -= bits as i32;
        if self.ready < 0 {
            self.fill();
        }
    }

    /// One of `count` symbols, whose chances are the first of `chances`.
    #[inline(always)]
    pub(super) fn one_of(&mut self, count: usize, chances: &mut [u16]) -> usize {
        let chances = &mut chances[..=count];
        let value = (self.value >> 48) as u32;
        let mut high = self.range;
        let mut symbol = 0;
        loop {
            let part = (1 << 15) - u32::from(chances[symbol]);
            let low = (((self.range >> 8) * (part >> 6)) >> 1) + 4 * (count - 1 - symbol) as u32;
            if value >= low {
                self.choose(low, high);
                break;
            }
            high = low;
            symbol += 1;
        }
        if self.adapts {
            let used = chances[count];
            let rate = 3 + u32::from(used > 15) + u32::from(used > 31) + count.ilog2().min(2);
            for (at, chance) in chances[..count - 1].iter_mut().enumerate() {
                if at < symbol {
                    *chance -= *chance >> rate;
                } else {
                    *chance += ((1 << 15) - *chance) >> rate;
                }
            }
            chances[count] += u16::from(used < 32);
        }
        symbol
    }

    /// One of as many symbols as `chances` are for.
    #[inline(always)]
    pub(super) fn symbol<const LEN: usize>(&mut self, chances: &mut [u16; LEN]) -> usize {
        self.one_of(LEN - 1, chances)
    }

    pub(super) fn flag(&mut self, chances: &mut [u16; 3]) -> bool {
        self.symbol(chances) == 1
    }

    /// A bit that is as often 0 as 1.
    #[inline]
    pub(super) fn bit(&mut self) -> bool {
        let low = ((self.range >> 8) << 7) + 4;
        let is_zero = (self.value >> 48) as u32 >= low;
        match is_zero {
            true => self.choose(low, self.range),
            false => self.choose(0, low),
        }
        !is_zero
    }

    pub(super) fn bits(&mut self, count: u32) -> u32 {
        (0..count).fold(0, |value, _| value << 1 | u32::from(self.bit()))
    }

    /// A number below `end`, which takes one bit less if it is low.
    pub(super) fn below(&mut self, end: u32) -> u32 {
        let bits = end.ilog2() + 1;
        let short = (1 << bits) - end;
        let value = self.bits(bits - 1);
        if value < short {
            return value;
        }
        value * 2 - short + self.bits(1)
    }

    /// A number within `min..=max` that is likely near `near`, and more so the
    /// smaller `spread` is.
    pub(super) fn near(&mut self, min: i32, max: i32, spread: u32, near: i32) -> i32 {
        let count = (max - min + 1) as u32;
        let near = (near - min) as u32;
        let mut distance = 0;
        let mut bits = spread;
        loop {
            if count <= distance + (3 << bits) {
                distance += self.below(count - distance);
                break;
            }
            if !self.bit() {
                distance += self.bits(bits);
                break;
            }
            distance += 1 << bits;
            // The first two steps are of one size.
            bits += u32::from(distance > 1 << spread);
        }
        // Numbers on both sides take turns, until one side ends.
        let around = |near: u32| match distance {
            _ if distance > 2 * near => distance,
            _ if distance % 2 == 1 => near - distance.div_ceil(2),
            _ => near + distance / 2,
        };
        let value = match near * 2 <= count {
            true => around(near),
            false => count - 1 - around(count - 1 - near),
        };
        value as i32 + min
    }
}

/// The chances of all symbols in a tile.
pub(super) struct Chances {
    pub(super) y_mode: [[[u16; 14]; 5]; 5],
    pub(super) uv_mode: [[[u16; 15]; 13]; 2],
    pub(super) angle_delta: [[u16; 8]; 8],
    pub(super) copies: [u16; 3],
    pub(super) partition: [[[u16; 11]; 4]; 5],
    pub(super) depth: [[[u16; 4]; 3]; 4],
    pub(super) splits: [[u16; 3]; 21],
    pub(super) filter_mode: [u16; 6],
    pub(super) filters: [[[u16; 3]; 4]; 4],
    pub(super) segment: [[u16; 9]; 3],
    pub(super) vector: VectorChances,
    pub(super) skip: [[u16; 3]; 3],
    pub(super) palette_size: [[[u16; 8]; 7]; 2],
    pub(super) palette_color: [[[[u16; 9]; 5]; 7]; 2],
    pub(super) palette_y: [[[u16; 3]; 3]; 7],
    pub(super) palette_uv: [[u16; 3]; 2],
    pub(super) delta_q: [u16; 5],
    /// For all edges together, then for each kind of them.
    pub(super) delta_filter: [[u16; 5]; 5],
    pub(super) kind: KindChances,
    pub(super) cfl_sign: [u16; 9],
    pub(super) cfl_alpha: [[u16; 17]; 6],
    pub(super) wiener: [u16; 3],
    pub(super) self_guided: [u16; 3],
    pub(super) restoration: [u16; 4],
    pub(super) coefficients: CoefficientChances,
}

/// Of vectors.
pub(super) struct VectorChances {
    pub(super) joint: [u16; 5],
    /// For parts that go down and to the right.
    pub(super) parts: [PartChances; 2],
}

pub(super) struct PartChances {
    pub(super) sign: [u16; 3],
    pub(super) class: [u16; 12],
    pub(super) lowest: [u16; 3],
    pub(super) bits: [[u16; 3]; 10],
}

/// Of the kinds of transforms, by whether the block is copied and by the set.
pub(super) struct KindChances {
    pub(super) intra_1: [[[u16; 8]; 13]; 2],
    pub(super) intra_2: [[[u16; 6]; 13]; 3],
    pub(super) inter_1: [[u16; 17]; 2],
    pub(super) inter_2: [u16; 13],
    pub(super) inter_3: [[u16; 3]; 4],
}

/// Of coefficients, mostly by the size of the transform, whether the plane is
/// chroma, and a context.
pub(super) struct CoefficientChances {
    pub(super) all_zero: [[[u16; 3]; 13]; 5],
    pub(super) end: [[[[u16; 12]; 2]; 2]; 7],
    pub(super) end_extra: [[[[u16; 3]; 9]; 2]; 5],
    pub(super) dc_sign: [[[u16; 3]; 3]; 2],
    pub(super) base_end: [[[[u16; 4]; 4]; 2]; 5],
    pub(super) base: [[[[u16; 5]; 42]; 2]; 5],
    pub(super) more: [[[[u16; 5]; 21]; 2]; 5],
}

impl Chances {
    /// What each tile starts with, by the quantizer of the frame.
    pub(super) fn new(q: i32) -> Box<Self> {
        let part = || PartChances {
            sign: MV_SIGN,
            class: MV_CLASS,
            lowest: MV_CLASS0_BIT,
            bits: MV_BIT,
        };
        let q = match q {
            ..=20 => 0,
            21..=60 => 1,
            61..=120 => 2,
            _ => 3,
        };
        Box::new(Chances {
            y_mode: Y_MODE,
            uv_mode: UV_MODE,
            angle_delta: ANGLE_DELTA,
            copies: INTRABC,
            partition: PARTITION,
            depth: TX_DEPTH,
            splits: TX_SPLIT,
            filter_mode: FILTER_MODE,
            filters: USE_FILTER,
            segment: SEGMENT,
            vector: VectorChances {
                joint: MV_JOINT,
                parts: [part(), part()],
            },
            skip: SKIP,
            palette_size: PALETTE_SIZE,
            palette_color: PALETTE_COLOR,
            palette_y: PALETTE_Y,
            palette_uv: PALETTE_UV,
            delta_q: DELTA_Q,
            delta_filter: [DELTA_LF; 5],
            kind: KindChances {
                intra_1: INTRA_TX_SET1,
                intra_2: INTRA_TX_SET2,
                inter_1: INTER_TX_SET1,
                inter_2: INTER_TX_SET2,
                inter_3: INTER_TX_SET3,
            },
            cfl_sign: CFL_SIGN,
            cfl_alpha: CFL_ALPHA,
            wiener: USE_WIENER,
            self_guided: USE_SGRPROJ,
            restoration: RESTORATION,
            coefficients: CoefficientChances {
                all_zero: ALL_ZERO[q],
                end: EOB_PT[q],
                end_extra: EOB_EXTRA[q],
                dc_sign: DC_SIGN[q],
                base_end: COEFF_BASE_EOB[q],
                base: COEFF_BASE[q],
                more: COEFF_BR[q],
            },
        })
    }
}
