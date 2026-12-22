//! The arithmetic decoder and its contexts (H.265, 9.3).

/// The part of the range that the less likely value takes, by how likely it
/// is and by the range's highest bits.
#[rustfmt::skip]
const LESS_LIKELY: [[u8; 4]; 64] = [
    [128, 176, 208, 240], [128, 167, 197, 227], [128, 158, 187, 216], [123, 150, 178, 205],
    [116, 142, 169, 195], [111, 135, 160, 185], [105, 128, 152, 175], [100, 122, 144, 166],
    [95, 116, 137, 158], [90, 110, 130, 150], [85, 104, 123, 142], [81, 99, 117, 135],
    [77, 94, 111, 128], [73, 89, 105, 122], [69, 85, 100, 116], [66, 80, 95, 110],
    [62, 76, 90, 104], [59, 72, 86, 99], [56, 69, 81, 94], [53, 65, 77, 89],
    [51, 62, 73, 85], [48, 59, 69, 80], [46, 56, 66, 76], [43, 53, 63, 72],
    [41, 50, 59, 69], [39, 48, 56, 65], [37, 45, 54, 62], [35, 43, 51, 59],
    [33, 41, 48, 56], [32, 39, 46, 53], [30, 37, 43, 50], [29, 35, 41, 48],
    [27, 33, 39, 45], [26, 31, 37, 43], [24, 30, 35, 41], [23, 28, 33, 39],
    [22, 27, 32, 37], [21, 26, 30, 35], [20, 24, 29, 33], [19, 23, 27, 31],
    [18, 22, 26, 30], [17, 21, 25, 28], [16, 20, 23, 27], [15, 19, 22, 25],
    [14, 18, 21, 24], [14, 17, 20, 23], [13, 16, 19, 22], [12, 15, 18, 21],
    [12, 14, 17, 20], [11, 14, 16, 19], [11, 13, 15, 18], [10, 12, 15, 17],
    [10, 12, 14, 16], [9, 11, 13, 15], [9, 11, 12, 14], [8, 10, 12, 14],
    [8, 9, 11, 13], [7, 9, 11, 12], [7, 9, 10, 12], [7, 8, 10, 11],
    [6, 8, 9, 11], [6, 7, 9, 10], [6, 7, 8, 9], [2, 2, 2, 2],
];

/// How likely the values are after the less likely one came.
#[rustfmt::skip]
const AFTER_LESS_LIKELY: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21,
    21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, 33, 33, 34,
    34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// Each state (how likely, times 2, and the more likely value) after its less
/// likely value, and after the other.
const NEXT: [[u8; 128]; 2] = {
    let mut next = [[0; 128]; 2];
    let mut state = 0;
    while state < 128 {
        let (likely, value) = (state / 2, state as u8 % 2);
        let flipped = if likely == 0 { 1 - value } else { value };
        next[0][state] = AFTER_LESS_LIKELY[likely] * 2 + flipped;
        next[1][state] = if likely < 62 {
            state as u8 + 2
        } else {
            state as u8
        };
        state += 1;
    }
    next
};

/// Where each kind of value has its contexts.
pub(super) const SAO_MERGE: usize = 0;
pub(super) const SAO_TYPE: usize = 1;
pub(super) const SPLIT_CU: usize = 2;
pub(super) const LOSSLESS: usize = 5;
pub(super) const PART_MODE: usize = 6;
pub(super) const LIKELY_MODE: usize = 7;
pub(super) const CHROMA_MODE: usize = 8;
pub(super) const SPLIT_TRANSFORM: usize = 9;
pub(super) const CODED_LUMA: usize = 12;
pub(super) const CODED_CHROMA: usize = 14;
pub(super) const QP_DELTA: usize = 18;
pub(super) const TRANSFORM_SKIP: usize = 20;
pub(super) const LAST_X: usize = 22;
pub(super) const LAST_Y: usize = 40;
pub(super) const CODED_GROUP: usize = 58;
pub(super) const SIGNIFICANT: usize = 62;
pub(super) const OVER_1: usize = 104;
pub(super) const OVER_2: usize = 128;
const COUNT: usize = 134;

/// The start values for slices predicted within the picture.
#[rustfmt::skip]
const START: [u8; COUNT] = [
    153,
    200,
    139, 141, 157,
    154,
    184,
    184,
    63,
    153, 138, 138,
    111, 141,
    94, 138, 182, 154,
    154, 154,
    139, 139,
    110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63,
    110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63,
    91, 171, 134, 141,
    111, 111, 125, 110, 110, 94, 124, 108, 124, 107, 125, 141, 179, 153, 125, 107, 125, 141, 179,
    153, 125, 107, 125, 141, 179, 153, 125, 140, 139, 182, 182, 152, 136, 152, 136, 153, 136, 139,
    111, 136, 139, 111,
    140, 92, 137, 138, 140, 152, 138, 139, 153, 74, 149, 92, 139, 107, 122, 152, 140, 179, 166,
    182, 140, 227, 122, 197,
    138, 153, 136, 167, 152, 152,
];

/// What the decoder has learned of each kind of value.
#[derive(Clone)]
pub(super) struct Contexts([u8; COUNT]);

impl Contexts {
    pub(super) fn new(qp: i32) -> Self {
        Contexts(START.map(|start| {
            let (slope, offset) = (i32::from(start >> 4), i32::from(start & 15));
            let state = (((slope * 5 - 45) * qp.clamp(0, 51)) >> 4) + offset * 8 - 16;
            let state = state.clamp(1, 126);
            match state >= 64 {
                true => (state - 64) as u8 * 2 + 1,
                false => (63 - state) as u8 * 2,
            }
        }))
    }
}

pub(super) struct Cabac<'a> {
    data: &'a [u8],
    /// The next byte to read, which may be past the end: zeros follow.
    at: usize,
    pub(super) contexts: Contexts,
    range: u32,
    /// The offset within the range, with `ahead` more bits below it.
    value: u64,
    ahead: u32,
}

impl<'a> Cabac<'a> {
    pub(super) fn new(data: &'a [u8], at: usize, contexts: Contexts) -> Self {
        let mut cabac = Cabac {
            data,
            at,
            contexts,
            range: 0,
            value: 0,
            ahead: 0,
        };
        cabac.restart(at);
        cabac
    }

    /// Starts over from the byte at `at`, with the same contexts.
    pub(super) fn restart(&mut self, at: usize) {
        self.at = at;
        self.range = 510;
        self.value = self.four_bytes();
        self.ahead = 32 - 9;
    }

    #[inline]
    fn four_bytes(&mut self) -> u64 {
        let rest = self.data.get(self.at..).unwrap_or_default();
        self.at += 4;
        let bytes = match rest.first_chunk::<4>() {
            Some(bytes) => *bytes,
            None => std::array::from_fn(|i| rest.get(i).copied().unwrap_or(0)),
        };
        u64::from(u32::from_be_bytes(bytes))
    }

    /// Makes sure of `count` bits ahead, at most 16.
    #[inline]
    fn need(&mut self, count: u32) {
        if self.ahead < count {
            self.value = self.value << 32 | self.four_bytes();
            self.ahead += 32;
        }
    }

    /// A value of 0 or 1 of the kind that has `context`.
    #[inline]
    pub(super) fn bin(&mut self, context: usize) -> bool {
        self.need(8);
        let state = &mut self.contexts.0[context];
        let less = LESS_LIKELY[usize::from(*state >> 1 & 63)][(self.range >> 6 & 3) as usize];
        let less = u32::from(less);
        let more = self.range - less;
        let scaled = u64::from(more) << self.ahead;
        let likely = *state & 1 == 1;
        let is_likely = self.value < scaled;
        *state = NEXT[usize::from(is_likely)][usize::from(*state & 127)];
        let (range, shift) = if is_likely {
            (more, u32::from(more < 256))
        } else {
            self.value -= scaled;
            (less, less.leading_zeros() - 23)
        };
        self.range = range << shift;
        self.ahead -= shift;
        likely == is_likely
    }

    /// A bit that is as likely 0 as 1.
    #[inline]
    pub(super) fn bypass(&mut self) -> bool {
        self.need(1);
        self.ahead -= 1;
        let scaled = u64::from(self.range) << self.ahead;
        let bit = self.value >= scaled;
        if bit {
            self.value -= scaled;
        }
        bit
    }

    /// `count` bits of that kind, at most 32.
    #[inline]
    pub(super) fn bypass_bits(&mut self, count: u32) -> u32 {
        (0..count).fold(0, |value, _| value << 1 | u32::from(self.bypass()))
    }

    /// Whether something ends here: a slice, a part of it, or the coded part
    /// before raw samples. After that, `byte_after` says where the next starts.
    #[inline]
    pub(super) fn ends(&mut self) -> bool {
        self.need(8);
        self.range -= 2;
        if self.value >= u64::from(self.range) << self.ahead {
            return true;
        }
        if self.range < 256 {
            self.range <<= 1;
            self.ahead -= 1;
        }
        false
    }

    pub(super) fn data(&self) -> &'a [u8] {
        self.data
    }

    /// The first whole byte that was not read.
    pub(super) fn byte_after(&self) -> usize {
        (self.at * 8 - self.ahead as usize).div_ceil(8)
    }

    /// Whether more was read than there is.
    pub(super) fn is_past_end(&self) -> bool {
        self.byte_after() > self.data.len() + 2
    }
}
