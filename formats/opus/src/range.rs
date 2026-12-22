//! The range decoder (RFC 6716, section 4.1). It reads symbols from the front
//! of a frame, and plain bits from the back.

pub(crate) struct RangeDecoder<'a> {
    data: &'a [u8],
    /// Bytes taken from the front and from the back. Past the end there are
    /// zeros.
    front: usize,
    back: usize,
    /// Bits taken from the back and not given out yet, and how many.
    window: u32,
    held: u32,
    /// Bits used, with those the range still holds.
    total: i32,
    range: u32,
    value: u32,
    last: u32,
}

impl<'a> RangeDecoder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let mut r = RangeDecoder {
            data,
            front: 0,
            back: 0,
            window: 0,
            held: 0,
            total: 9,
            range: 1 << 7,
            value: 0,
            last: 0,
        };
        r.last = r.byte();
        r.value = r.range - 1 - (r.last >> 1);
        r.fill();
        r
    }

    fn byte(&mut self) -> u32 {
        let byte = self.data.get(self.front).copied().unwrap_or(0);
        self.front += 1;
        u32::from(byte)
    }

    fn fill(&mut self) {
        while self.range <= 1 << 23 {
            self.total += 8;
            self.range <<= 8;
            let high = self.last;
            self.last = self.byte();
            let byte = (high << 8 | self.last) >> 1 & 0xFF;
            self.value = (self.value << 8 | (0xFF ^ byte)) & 0x7FFF_FFFF;
        }
    }

    /// Bits in the frame.
    pub(crate) fn len(&self) -> i32 {
        self.data.len() as i32 * 8
    }

    /// Takes `count` bytes off the end of the frame.
    pub(crate) fn split_off(&mut self, count: usize) -> &'a [u8] {
        let (kept, rest) = self.data.split_at(self.data.len() - count);
        self.data = kept;
        rest
    }

    /// Bits used so far, rounded up.
    pub(crate) fn tell(&self) -> i32 {
        self.total - (32 - self.range.leading_zeros() as i32)
    }

    /// The same in eighths of a bit.
    pub(crate) fn tell_eighths(&self) -> i32 {
        let mut log = 32 - self.range.leading_zeros() as i32;
        let mut r = self.range >> (log - 16);
        for _ in 0..3 {
            r = (r * r) >> 15;
            let bit = r >> 16;
            log = log << 1 | bit as i32;
            r >>= bit;
        }
        (self.total << 3) - log
    }

    /// Counts the whole frame as used.
    pub(crate) fn finish(&mut self) {
        self.total += self.len() - self.tell();
    }

    /// Where, out of `total`, the next symbol is; `take` then says which part
    /// it was.
    pub(crate) fn place(&self, total: u32) -> u32 {
        let place = self.value / (self.range / total);
        total - (place + 1).min(total)
    }

    /// Takes the symbol that has `low..high` out of `total`.
    pub(crate) fn take(&mut self, low: u32, high: u32, total: u32) {
        let unit = self.range / total;
        let above = unit * (total - high);
        self.value = self.value.wrapping_sub(above);
        self.range = if low > 0 {
            unit * (high - low)
        } else {
            self.range - above
        };
        self.fill();
    }

    /// True with a chance of 1 in `2^log`.
    pub(crate) fn chance(&mut self, log: u32) -> bool {
        let part = self.range >> log;
        let hit = self.value < part;
        if hit {
            self.range = part;
        } else {
            self.value -= part;
            self.range -= part;
        }
        self.fill();
        hit
    }

    /// A symbol from a table of `2^bits` less the cumulative chances, which
    /// ends in 0.
    pub(crate) fn symbol_of(&mut self, table: &[u8], bits: u32) -> usize {
        let unit = self.range >> bits;
        let mut above = self.range;
        for (symbol, &entry) in table.iter().enumerate() {
            let below = unit * u32::from(entry);
            if self.value >= below {
                self.value -= below;
                self.range = above - below;
                self.fill();
                return symbol;
            }
            above = below;
        }
        0
    }

    /// The same for a table of 8 bits.
    pub(crate) fn symbol(&mut self, table: &[u8]) -> usize {
        self.symbol_of(table, 8)
    }

    /// A number below `total`, all as likely.
    pub(crate) fn uniform(&mut self, total: u32) -> u32 {
        let most = total - 1;
        let bits = 32 - most.leading_zeros();
        if bits <= 8 {
            let value = self.place(total);
            self.take(value, value + 1, total);
            return value;
        }
        let low = bits - 8;
        let high = (most >> low) + 1;
        let value = self.place(high);
        self.take(value, value + 1, high);
        (value << low | self.bits(low)).min(most)
    }

    /// `count` plain bits, at most 25.
    pub(crate) fn bits(&mut self, count: u32) -> u32 {
        while self.held < count {
            self.back += 1;
            let at = self.data.len().checked_sub(self.back);
            let byte = at.map_or(0, |at| self.data[at]);
            self.window |= u32::from(byte) << self.held;
            self.held += 8;
        }
        let value = self.window & ((1 << count) - 1);
        self.window >>= count;
        self.held -= count;
        self.total += count as i32;
        value
    }

    /// What is left of the state, which seeds the noise of CELT.
    pub(crate) fn range(&self) -> u32 {
        self.range
    }
}
