//! One channel's part of a frame (`individual_channel_stream`): its side
//! information, and the spectrum it gives.

use std::ops::Range;
use std::sync::LazyLock;

use primateria_core::{Error, Result};

use crate::adts::FRAME;
use crate::bits::BitReader;
use crate::huffman::{DIFFERENCES, SPECTRA};
use crate::tables::{LONG_BANDS, SHORT_BANDS};
use crate::tns::{self, Filter};

/// Codebook numbers with a meaning of their own.
pub(crate) const NOISE: u8 = 13;
/// Intensity stereo with the sign turned, and as it is.
pub(crate) const INTENSITY_NEGATIVE: u8 = 14;
pub(crate) const INTENSITY: u8 = 15;

/// `q^(4/3)` for every value a spectrum may hold but for pulses.
static POWERS: LazyLock<Vec<f32>> = LazyLock::new(|| {
    let power = |q: u32| f64::from(q).powf(4.0 / 3.0) as f32;
    (0..1 << 13).map(power).collect()
});

/// The windows a frame is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sequence {
    Long,
    /// Long, with a short slope at its end.
    Start,
    /// Eight short windows.
    Short,
    /// Long, with a short slope at its start.
    Stop,
}

/// `ics_info`: how a frame is split in time and frequency.
#[derive(Clone)]
pub(crate) struct Layout {
    pub(crate) sequence: Sequence,
    /// The slope at the end is Kaiser-Bessel derived, not a sine.
    pub(crate) kaiser: bool,
    /// Bands with content, in each group.
    pub(crate) bands: usize,
    /// Windows that share their side information: how many in each group.
    pub(crate) groups: Vec<usize>,
    /// Where each band starts, and the end of the last.
    pub(crate) offsets: &'static [u16],
    /// Index of the sample rate.
    pub(crate) rate: usize,
}

impl Layout {
    /// A long window of silence.
    pub(crate) fn silent(rate: usize) -> Self {
        Layout {
            sequence: Sequence::Long,
            kaiser: false,
            bands: 0,
            groups: vec![1],
            offsets: LONG_BANDS[rate],
            rate,
        }
    }

    pub(crate) fn parse(r: &mut BitReader, rate: usize) -> Result<Self> {
        r.skip(1);
        let sequence = match r.read(2) {
            0 => Sequence::Long,
            1 => Sequence::Start,
            2 => Sequence::Short,
            _ => Sequence::Stop,
        };
        let mut layout = Layout {
            sequence,
            kaiser: r.flag(),
            ..Self::silent(rate)
        };
        if sequence == Sequence::Short {
            layout.offsets = SHORT_BANDS[rate];
            layout.bands = r.read(4);
            for _ in 1..8 {
                match layout.groups.last_mut() {
                    Some(windows) if r.flag() => *windows += 1,
                    _ => layout.groups.push(1),
                }
            }
        } else {
            layout.bands = r.read(6);
            if r.flag() {
                return Err(Error::Corrupt("aac: prediction in AAC-LC"));
            }
        }
        if layout.bands >= layout.offsets.len() {
            return Err(Error::Corrupt("aac: too many bands"));
        }
        Ok(layout)
    }

    /// Bands of every group, and the group and band of each, in the order
    /// the frame lists them.
    pub(crate) fn all_bands(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.groups.len()).flat_map(|group| (0..self.bands).map(move |band| (group, band)))
    }

    /// The parts of the spectrum that a band of a group covers: one for each
    /// window.
    pub(crate) fn parts(&self, group: usize, band: usize) -> impl Iterator<Item = Range<usize>> {
        let first: usize = self.groups[..group].iter().sum();
        let (start, end) = (self.offsets[band], self.offsets[band + 1]);
        let windows = first..first + self.groups[group];
        windows.map(move |w| w * 128 + usize::from(start)..w * 128 + usize::from(end))
    }
}

pub(crate) struct Channel {
    pub(crate) layout: Layout,
    /// The codebook of each band, and what its scale factor stands for: the
    /// gain of a coded band, the level of noise, or the gain from the left
    /// channel to the right one of intensity stereo.
    pub(crate) books: Vec<u8>,
    pub(crate) gains: Vec<f32>,
    pub(crate) filters: Vec<Filter>,
    pub(crate) spectrum: Vec<f32>,
}

impl Channel {
    /// The next channel. `layout` is given when the frame shares one between
    /// both channels of a pair.
    pub(crate) fn parse(
        r: &mut BitReader,
        rate: usize,
        layout: Option<Layout>,
        random: &mut u32,
    ) -> Result<Self> {
        let global = r.read(8) as i32;
        let layout = match layout {
            Some(layout) => layout,
            None => Layout::parse(r, rate)?,
        };
        let books = sections(r, &layout)?;
        let gains = gains(r, &books, global)?;
        let mut values = vec![0i32; FRAME];
        let pulses = if r.flag() {
            pulses(r, &layout)?
        } else {
            Vec::new()
        };
        let filters = if r.flag() {
            tns::parse(r, &layout)?
        } else {
            Vec::new()
        };
        if r.flag() {
            return Err(Error::UnsupportedFeature("aac: gain control"));
        }
        for ((group, band), &book) in layout.all_bands().zip(&books) {
            if (1..=11).contains(&book) {
                for part in layout.parts(group, band) {
                    spectral_values(r, book, &mut values[part])?;
                }
            }
            r.check()?;
        }
        for (at, amount) in pulses {
            values[at] += if values[at] > 0 { amount } else { -amount };
        }
        let mut spectrum = vec![0.0; FRAME];
        let bands = layout.all_bands().zip(books.iter().zip(&gains));
        for ((group, band), (&book, &gain)) in bands {
            for part in layout.parts(group, band) {
                match book {
                    1..=11 => dequantize(&values[part.clone()], gain, &mut spectrum[part]),
                    NOISE => noise(random, gain, &mut spectrum[part]),
                    _ => {}
                }
            }
        }
        Ok(Channel {
            layout,
            books,
            gains,
            filters,
            spectrum,
        })
    }
}

/// `section_data`: the codebook of every band.
fn sections(r: &mut BitReader, layout: &Layout) -> Result<Vec<u8>> {
    let bits = if layout.sequence == Sequence::Short {
        3
    } else {
        5
    };
    let mut books = Vec::new();
    for group in 1..=layout.groups.len() {
        while books.len() < group * layout.bands {
            let book = r.read(4) as u8;
            if book == 12 {
                return Err(Error::Corrupt("aac: reserved codebook"));
            }
            let mut len = 0;
            loop {
                let more = r.read(bits);
                len += more;
                r.check()?;
                if more + 1 < 1 << bits {
                    break;
                }
            }
            if books.len() + len > group * layout.bands {
                return Err(Error::Corrupt("aac: section past the last band"));
            }
            books.resize(books.len() + len, book);
        }
    }
    Ok(books)
}

/// `scale_factor_data`, as gains.
fn gains(r: &mut BitReader, books: &[u8], global: i32) -> Result<Vec<f32>> {
    let (mut factor, mut level, mut position) = (global, global - 90, 0);
    let mut first_noise = true;
    let quarters = |exponent: i32| (f64::from(exponent) / 4.0).exp2() as f32;
    let mut gains = Vec::with_capacity(books.len());
    for &book in books {
        if book == 0 {
            gains.push(0.0);
            continue;
        }
        let difference = if book == NOISE && first_noise {
            first_noise = false;
            r.read(9) as i32 - 256
        } else {
            i32::from(DIFFERENCES.decode(r)[0])
        };
        gains.push(match book {
            NOISE => {
                level += difference;
                quarters(level.clamp(-100, 155))
            }
            INTENSITY | INTENSITY_NEGATIVE => {
                position += difference;
                quarters(-position.clamp(-155, 100))
            }
            _ => {
                factor += difference;
                if !(0..256).contains(&factor) {
                    return Err(Error::Corrupt("aac: scale factor out of range"));
                }
                quarters(factor - 100)
            }
        });
    }
    r.check()?;
    Ok(gains)
}

/// `pulse_data`: where in the spectrum to add how much.
fn pulses(r: &mut BitReader, layout: &Layout) -> Result<Vec<(usize, i32)>> {
    if layout.sequence == Sequence::Short {
        return Err(Error::Corrupt("aac: pulses in short windows"));
    }
    let count = r.read(2) + 1;
    let start = layout.offsets.get(r.read(6));
    let mut at = usize::from(*start.ok_or(Error::Corrupt("aac: pulse past the end"))?);
    let mut pulses = Vec::new();
    for _ in 0..count {
        at += r.read(5);
        if at >= FRAME {
            return Err(Error::Corrupt("aac: pulse past the end"));
        }
        pulses.push((at, r.read(4) as i32));
    }
    Ok(pulses)
}

/// The values of one band of one window, coded with `book`, 1 to 11.
fn spectral_values(r: &mut BitReader, book: u8, out: &mut [i32]) -> Result<()> {
    let codes = &SPECTRA[usize::from(book) - 1];
    let signed = matches!(book, 1 | 2 | 5 | 6);
    for out in out.chunks_exact_mut(if book < 5 { 4 } else { 2 }) {
        let values = codes.decode(r);
        for (out, value) in out.iter_mut().zip(values) {
            *out = i32::from(value);
        }
        if signed {
            continue;
        }
        let mut negative = [false; 4];
        for (negative, out) in negative.iter_mut().zip(&*out) {
            *negative = *out != 0 && r.flag();
        }
        for (out, negative) in out.iter_mut().zip(negative) {
            if book == 11 && *out == 16 {
                *out = escape(r)?;
            }
            if negative {
                *out = -*out;
            }
        }
    }
    Ok(())
}

/// A value from 16 up: as many ones as it has bits beyond 5, a zero, and the
/// bits below its first.
fn escape(r: &mut BitReader) -> Result<i32> {
    let mut bits = 4;
    while r.flag() {
        bits += 1;
        if bits > 12 {
            return Err(Error::Corrupt("aac: value out of range"));
        }
    }
    Ok(1 << bits | r.read(bits) as i32)
}

fn dequantize(values: &[i32], gain: f32, out: &mut [f32]) {
    for (out, &value) in out.iter_mut().zip(values) {
        let q = value.unsigned_abs() as usize;
        // Only a pulse on top of the largest value goes past the table.
        let power = POWERS.get(q).copied();
        let power = power.unwrap_or_else(|| (q as f32).powf(4.0 / 3.0));
        *out = if value < 0 { -power } else { power } * gain;
    }
}

/// Noise of a given level. The standard leaves the numbers open; these are
/// the ones ffmpeg draws, so that the two can be compared.
fn noise(random: &mut u32, level: f32, out: &mut [f32]) {
    for out in out.iter_mut() {
        *random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *out = *random as i32 as f32;
    }
    let energy: f32 = out.iter().map(|v| v * v).sum();
    let scale = level / energy.sqrt();
    out.iter_mut().for_each(|v| *v *= scale);
}
