//! How CELT shares a frame's bits among its bands (RFC 6716, section 4.3.3).
//! Bits are counted in eighths.

use crate::range::RangeDecoder;
use crate::tables::*;

pub(crate) const COUNT: usize = 21;

pub(crate) struct Allocation {
    /// Bits for the shape of each band.
    pub(crate) shape: [i32; COUNT],
    /// Whole bits for each channel's fine energy.
    pub(crate) fine: [i32; COUNT],
    /// Whether what is left at the end goes to other bands first.
    pub(crate) last: [bool; COUNT],
    /// Bits that the bands so far did not use.
    pub(crate) balance: i32,
    /// Bands from here on have no shape.
    pub(crate) coded: usize,
    /// Stereo bands from here on have one shape for both channels.
    pub(crate) intensity: usize,
    /// Left and right, not mid and side.
    pub(crate) dual: bool,
}

/// The size of a frame and the bands in it.
#[derive(Clone, Copy)]
pub(crate) struct Shape {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) channels: usize,
    /// log2 of the frame's length in 2.5 ms.
    pub(crate) size: usize,
}

pub(crate) fn width(band: usize) -> i32 {
    i32::from(BANDS[band + 1]) - i32::from(BANDS[band])
}

impl Shape {
    /// The most bits that a band can use.
    pub(crate) fn cap(&self, band: usize) -> i32 {
        let cap = CACHE_CAPS[2 * self.size + self.channels - 1][band];
        ((i32::from(cap) + 64) * self.channels as i32 * (width(band) << self.size)) >> 2
    }

    /// Shares `total` bits. `boosts` are bits that a band has on top; `trim`
    /// tilts the rest to low or high bands.
    pub(crate) fn allocate(
        &self,
        r: &mut RangeDecoder,
        boosts: &[i32; COUNT],
        trim: i32,
        total: i32,
    ) -> Allocation {
        let &Shape { start, end, .. } = self;
        let channels = self.channels as i32;
        let size = self.size as i32;
        let mut total = total.max(0);
        let mut reserve = |bits: i32| {
            let bits = if total >= bits { bits } else { 0 };
            total -= bits;
            bits
        };
        let skip_bit = reserve(8);
        let (mut intensity_bits, mut dual_bit) = (0, 0);
        if channels == 2 {
            intensity_bits = reserve(i32::from(LOG2_FRACTION[end - start]));
            if intensity_bits > 0 {
                dual_bit = reserve(8);
            }
        }

        let mut least = [0; COUNT];
        let mut tilt = [0; COUNT];
        for i in start..end {
            least[i] = (channels << 3).max((3 * width(i)) << size << 3 >> 4);
            tilt[i] = (channels
                * width(i)
                * (trim - 5 - size)
                * (end - i - 1) as i32
                * (1 << (size + 3)))
                >> 6;
            // One value: it has no shape, only a sign.
            if width(i) << size == 1 {
                tilt[i] -= channels << 3;
            }
        }
        let quality = |row: usize, i: usize| {
            let bits = (channels * width(i) * i32::from(ALLOCATION[row][i])) << size >> 2;
            if bits > 0 {
                (bits + tilt[i]).max(0)
            } else {
                0
            }
        };
        // What bands add up to: from the top, those that get little get a
        // sign's worth until one gets enough.
        let sum = |bits: &dyn Fn(usize) -> i32| {
            let mut enough = false;
            let mut sum = 0;
            for i in (start..end).rev() {
                let bits = bits(i);
                if bits >= least[i] || enough {
                    enough = true;
                    sum += bits.min(self.cap(i));
                } else if bits >= channels << 3 {
                    sum += channels << 3;
                }
            }
            sum
        };
        let (mut low, mut high) = (1, ALLOCATION.len() - 1);
        while low <= high {
            let middle = (low + high) / 2;
            if sum(&|i| quality(middle, i) + boosts[i]) > total {
                high = middle - 1;
            } else {
                low = middle + 1;
            }
        }
        let (above, below) = (low, low - 1);
        // Bands with a boost, and those before them, are not skipped.
        let mut keep = start;
        let mut base = [0; COUNT];
        let mut more = [0; COUNT];
        for i in start..end {
            base[i] = quality(below, i) + if below > 0 { boosts[i] } else { 0 };
            let top = if above < ALLOCATION.len() {
                quality(above, i)
            } else {
                self.above_all(i, tilt[i])
            };
            more[i] = (top + boosts[i] - base[i]).max(0);
            if boosts[i] > 0 {
                keep = i;
            }
        }
        // Between the two qualities, in steps of 1/64.
        let (mut low, mut high) = (0, 64);
        for _ in 0..6 {
            let middle = (low + high) / 2;
            if sum(&|i| base[i] + ((middle * more[i]) >> 6)) > total {
                high = middle;
            } else {
                low = middle;
            }
        }
        let floor = channels << 3;
        let mut bits = [0; COUNT];
        let mut enough = false;
        for i in (start..end).rev() {
            let mut value = base[i] + ((low * more[i]) >> 6);
            if value < least[i] && !enough {
                value = if value >= floor { floor } else { 0 };
            } else {
                enough = true;
            }
            bits[i] = value.min(self.cap(i));
        }
        let mut used: i32 = bits[start..end].iter().sum();

        // Bands from the top that the encoder says to skip.
        let edge = |i: usize| i32::from(BANDS[i]) - i32::from(BANDS[start]);
        let mut coded = end;
        loop {
            let i = coded - 1;
            if i <= keep {
                total += skip_bit;
                break;
            }
            let left = total - used;
            let each = left / edge(coded);
            let rest = (left - edge(coded) * each - edge(i)).max(0);
            let mut band = bits[i] + each * width(i) + rest;
            if band >= least[i].max(floor + 8) {
                if r.chance(1) {
                    break;
                }
                used += 8;
                band -= 8;
            }
            used -= bits[i] + intensity_bits;
            if intensity_bits > 0 {
                intensity_bits = i32::from(LOG2_FRACTION[i - start]);
            }
            used += intensity_bits;
            bits[i] = if band >= floor { floor } else { 0 };
            used += bits[i];
            coded -= 1;
        }

        let mut intensity = 0;
        if intensity_bits > 0 {
            intensity = start + r.uniform((coded + 1 - start) as u32) as usize;
        }
        if intensity <= start {
            total += dual_bit;
            dual_bit = 0;
        }
        let dual = dual_bit > 0 && r.chance(1);

        let left = total - used;
        let each = left / edge(coded);
        let mut left = left - edge(coded) * each;
        for (i, bits) in bits.iter_mut().enumerate().take(coded).skip(start) {
            let extra = left.min(width(i));
            *bits += each * width(i) + extra;
            left -= extra;
        }

        let mut out = Allocation {
            shape: [0; COUNT],
            fine: [0; COUNT],
            last: [false; COUNT],
            balance: 0,
            coded,
            intensity,
            dual,
        };
        for i in start..coded {
            let n = width(i) << size;
            let total = bits[i] + out.balance;
            let mut excess;
            if n > 1 {
                excess = (total - self.cap(i)).max(0);
                let bits = total - excess;
                // Values to code, one more for the angle between channels.
                let angle = channels == 2 && n > 2 && !dual && i < intensity;
                let values = channels * n + i32::from(angle);
                let log = values * (LOG_WIDTH[i] + (size << 3));
                let mut offset = (log >> 1) - values * 21;
                if n == 2 {
                    offset += values << 3 >> 2;
                }
                if bits + offset < (values * 2) << 3 {
                    offset += log >> 2;
                } else if bits + offset < (values * 3) << 3 {
                    offset += log >> 3;
                }
                let mut fine = ((bits + offset + (values << 2)).max(0) / values) >> 3;
                if channels * fine > bits >> 3 {
                    fine = bits >> (channels - 1) >> 3;
                }
                let fine = fine.min(8);
                out.fine[i] = fine;
                out.last[i] = fine * (values << 3) >= bits + offset;
                out.shape[i] = bits - ((channels * fine) << 3);
            } else {
                excess = (total - floor).max(0);
                out.shape[i] = total - excess;
                out.last[i] = true;
            }
            if excess > 0 {
                let extra = (excess >> (channels + 2)).min(8 - out.fine[i]);
                out.fine[i] += extra;
                let bits = (extra * channels) << 3;
                out.last[i] = bits >= excess - out.balance;
                excess -= bits;
            }
            out.balance = excess;
        }
        for (i, bits) in bits.iter().enumerate().take(end).skip(coded) {
            out.fine[i] = bits >> (channels - 1) >> 3;
            out.last[i] = out.fine[i] < 1;
        }
        out
    }

    /// Above the best quality there is only the cap.
    fn above_all(&self, band: usize, tilt: i32) -> i32 {
        match self.cap(band) {
            0 => 0,
            cap => (cap + tilt).max(0),
        }
    }
}
