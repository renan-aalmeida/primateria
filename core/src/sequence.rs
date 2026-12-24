//! Files with more than one picture: animations and pages.

use crate::{Error, Image, ImageBuffer, Limits, PixelFormat, Result};

/// How many times `Limits::max_pixels` the pictures of one file may keep together.
const KEPT: u64 = 4;
/// And how many an animation may draw, as a small file can draw large pictures for ever.
const DRAWN: u64 = 32;
/// What a picture costs besides its pixels, in pixels.
const EACH: u64 = 16;

/// The pictures after the first one of a file.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Sequence {
    /// The first picture moves.
    Animation(Animation),
    /// The pages after the first, each with a size, a colour space and metadata of its own.
    Pages(Vec<Image>),
}

/// How a picture moves. [`Canvas`] makes one out of the pictures to show.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Animation {
    /// Milliseconds the first picture is shown.
    pub delay: u32,
    /// Times it plays; 0 is for ever.
    pub plays: u32,
    /// What changes after the first picture, in order.
    pub frames: Vec<Frame>,
}

/// One change of the canvas: `buffer` takes the place of what is at `x`, `y`, alpha
/// included, and the rest stays as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Pixels from the left edge; even in an [`Animation`], as WebP needs.
    pub x: u32,
    /// Pixels from the top edge; even in an [`Animation`], as WebP needs.
    pub y: u32,
    /// Milliseconds the canvas is shown after the change.
    pub delay: u32,
    /// The new pixels.
    pub buffer: ImageBuffer,
}

impl Animation {
    /// For encoders: `Corrupt` unless every frame lies inside a canvas of this size, at
    /// even places, with as many bytes as its size and format take.
    pub fn check(&self, width: u32, height: u32) -> Result<()> {
        for Frame { x, y, buffer, .. } in &self.frames {
            Rect::new(*x, *y, buffer, width, height)?;
            if (x | y) & 1 == 1 {
                return Err(Error::Corrupt("animation: frame at an odd place"));
            }
        }
        Ok(())
    }
}

/// What becomes of a picture's rectangle before the next picture is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispose {
    /// It stays.
    Keep,
    /// It becomes transparent.
    Clear,
    /// What was there before the picture comes back.
    Restore,
}

/// Draws the pictures of an animated file one after the other, by the rules that GIF,
/// APNG and WebP share, and keeps what each one changes.
#[derive(Debug)]
pub struct Canvas {
    width: u32,
    height: u32,
    /// What is on show, in `Rgba8`; empty before the first picture.
    pixels: Vec<u8>,
    /// The first picture, once a second one has taken its place in `pixels`.
    first: Option<Vec<u8>>,
    delay: u32,
    frames: Vec<Frame>,
    /// The rectangle that changes before the next picture, and what comes there:
    /// transparent when `None`.
    undo: Option<(Rect, Option<Vec<u8>>)>,
    /// Pixels that may still be kept and drawn.
    kept: u64,
    drawn: u64,
}

impl Canvas {
    /// An empty canvas; `limits.check_dimensions` applies.
    pub fn new(width: u32, height: u32, limits: &Limits) -> Result<Self> {
        limits.check_dimensions(width, height)?;
        let mut canvas = Self::unlimited(width, height);
        let area = u64::from(width) * u64::from(height);
        canvas.kept = limits.max_pixels.saturating_mul(KEPT).saturating_sub(area);
        canvas.drawn = limits.max_pixels.saturating_mul(DRAWN);
        Ok(canvas)
    }

    /// For pictures already in memory.
    pub(crate) fn unlimited(width: u32, height: u32) -> Self {
        Canvas {
            width,
            height,
            pixels: Vec::new(),
            first: None,
            delay: 0,
            frames: Vec::new(),
            undo: None,
            kept: u64::MAX,
            drawn: u64::MAX,
        }
    }

    /// Shows the next picture for `picture.delay` milliseconds. Its pixels go over what is
    /// there when `over`, and otherwise replace it, alpha included. `x` and `y` may be odd.
    ///
    /// `Corrupt` for a picture outside the canvas, which leaves the canvas as it was;
    /// `LimitExceeded("pixels")` past 4 times `Limits::max_pixels` kept or 32 times drawn.
    pub fn draw(&mut self, picture: Frame, over: bool, dispose: Dispose) -> Result<()> {
        let Frame {
            x,
            y,
            delay,
            mut buffer,
        } = picture;
        let rect = Rect::new(x, y, &buffer, self.width, self.height)?;
        if buffer.format != PixelFormat::Rgba8 {
            buffer = buffer.to_format(PixelFormat::Rgba8)?.into_owned();
        }

        if self.pixels.is_empty() {
            self.delay = delay;
            self.undo = (dispose != Dispose::Keep).then_some((rect, None));
            if (buffer.width, buffer.height) == (self.width, self.height) {
                self.pixels = buffer.data;
            } else {
                self.pixels = vec![0; self.width as usize * self.height as usize * 4];
                self.put(rect, Some(&buffer.data));
            }
            return Ok(());
        }

        let seen = self
            .undo
            .as_ref()
            .map_or(rect, |(last, _)| rect.with(*last));
        spend(&mut self.drawn, seen.area())?;
        if self.first.is_none() {
            self.first = Some(self.pixels.clone());
        }
        let before = self.cut(seen);
        if let Some((last, under)) = self.undo.take() {
            self.put(last, under.as_deref());
        }
        self.undo = match dispose {
            Dispose::Keep => None,
            Dispose::Clear => Some((rect, None)),
            Dispose::Restore => Some((rect, Some(self.cut(rect)))),
        };
        if over {
            self.blend(rect, &buffer.data);
        } else {
            self.put(rect, Some(&buffer.data));
        }

        let changed = self.changed(seen, &before);
        spend(&mut self.kept, changed.area() + EACH)?;
        let (width, height) = (changed.right - changed.x, changed.bottom - changed.y);
        self.frames.push(Frame {
            x: changed.x as u32,
            y: changed.y as u32,
            delay,
            buffer: ImageBuffer::rgba8(width as u32, height as u32, self.cut(changed))?,
        });
        Ok(())
    }

    /// The pictures drawn, which play `plays` times, 0 being for ever. After only one it is
    /// a still image; before any, `Corrupt`.
    pub fn finish(self, plays: u32) -> Result<Image> {
        let animation = self.first.is_some().then_some(Animation {
            delay: self.delay,
            plays,
            frames: self.frames,
        });
        let first = self.first.unwrap_or(self.pixels);
        let mut image = Image::new(ImageBuffer::rgba8(self.width, self.height, first)?);
        image.sequence = animation.map(Sequence::Animation);
        Ok(image)
    }

    /// The bytes of each row of `rect`.
    fn rows(&self, rect: Rect) -> impl Iterator<Item = &[u8]> {
        let rows = self.pixels.chunks_exact(self.width as usize * 4);
        rows.take(rect.bottom)
            .skip(rect.y)
            .map(move |row| &row[rect.x * 4..rect.right * 4])
    }

    fn rows_mut(&mut self, rect: Rect) -> impl Iterator<Item = &mut [u8]> {
        let rows = self.pixels.chunks_exact_mut(self.width as usize * 4);
        rows.take(rect.bottom)
            .skip(rect.y)
            .map(move |row| &mut row[rect.x * 4..rect.right * 4])
    }

    fn cut(&self, rect: Rect) -> Vec<u8> {
        let mut out = Vec::with_capacity(rect.area() as usize * 4);
        self.rows(rect).for_each(|row| out.extend_from_slice(row));
        out
    }

    /// `pixels` in `rect`, or nothing but transparency.
    fn put(&mut self, rect: Rect, pixels: Option<&[u8]>) {
        let Some(pixels) = pixels else {
            return self.rows_mut(rect).for_each(|row| row.fill(0));
        };
        let new = pixels.chunks_exact((rect.right - rect.x) * 4);
        for (row, new) in self.rows_mut(rect).zip(new) {
            row.copy_from_slice(new);
        }
    }

    fn blend(&mut self, rect: Rect, pixels: &[u8]) {
        let new = pixels.chunks_exact((rect.right - rect.x) * 4);
        for (row, new) in self.rows_mut(rect).zip(new) {
            for (under, over) in row.as_chunks_mut().0.iter_mut().zip(new.as_chunks().0) {
                *under = blend(*under, *over);
            }
        }
    }

    /// The smallest rectangle at an even place around what differs from `before`, the
    /// pixels `seen` had; one pixel when nothing does.
    fn changed(&self, seen: Rect, before: &[u8]) -> Rect {
        let mut changed: Option<Rect> = None;
        let before = before.chunks_exact((seen.right - seen.x) * 4);
        for (y, (now, was)) in (seen.y..).zip(self.rows(seen).zip(before)) {
            if now == was {
                continue;
            }
            // What transparent pixels hide does not count.
            let differ = |(a, b): (&[u8; 4], &[u8; 4])| a != b && a[3] | b[3] != 0;
            let mut pixels = now.as_chunks().0.iter().zip(was.as_chunks().0);
            let Some(left) = pixels.clone().position(differ) else {
                continue;
            };
            let right = pixels.rposition(differ).unwrap_or(left);
            let row = Rect {
                x: seen.x + left,
                y,
                right: seen.x + right + 1,
                bottom: y + 1,
            };
            changed = Some(changed.map_or(row, |rect| rect.with(row)));
        }
        let changed = changed.unwrap_or(Rect {
            x: 0,
            y: 0,
            right: 1,
            bottom: 1,
        });
        Rect {
            x: changed.x & !1,
            y: changed.y & !1,
            ..changed
        }
    }
}

fn spend(budget: &mut u64, pixels: u64) -> Result<()> {
    *budget = budget
        .checked_sub(pixels)
        .ok_or(Error::LimitExceeded("pixels"))?;
    Ok(())
}

/// `over` on `under`, neither premultiplied, as the PNG specification has it.
fn blend(under: [u8; 4], over: [u8; 4]) -> [u8; 4] {
    match over[3] {
        255 => over,
        0 => under,
        alpha => {
            let front = u32::from(alpha) * 255;
            let back = (255 - u32::from(alpha)) * u32::from(under[3]);
            let both = front + back;
            let mix =
                |i: usize| ((u32::from(over[i]) * front + u32::from(under[i]) * back) / both) as u8;
            [mix(0), mix(1), mix(2), (both / 255) as u8]
        }
    }
}

/// Never empty, and inside the canvas it was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: usize,
    y: usize,
    right: usize,
    bottom: usize,
}

impl Rect {
    fn new(x: u32, y: u32, buffer: &ImageBuffer, width: u32, height: u32) -> Result<Self> {
        let end = |at: u32, length: u32, edge: u32| {
            let end = at.checked_add(length).filter(|&end| end <= edge);
            end.filter(|_| length > 0)
                .ok_or(Error::Corrupt("animation: frame outside the canvas"))
        };
        let right = end(x, buffer.width, width)?;
        let bottom = end(y, buffer.height, height)?;
        let bytes = ImageBuffer::expected_len(buffer.width, buffer.height, buffer.format);
        if bytes != Some(buffer.data.len()) {
            return Err(Error::Corrupt("image buffer: size mismatch"));
        }
        Ok(Rect {
            x: x as usize,
            y: y as usize,
            right: right as usize,
            bottom: bottom as usize,
        })
    }

    fn area(self) -> u64 {
        (self.right - self.x) as u64 * (self.bottom - self.y) as u64
    }

    /// The smallest rectangle around both.
    fn with(self, other: Rect) -> Rect {
        Rect {
            x: self.x.min(other.x),
            y: self.y.min(other.y),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const NONE: [u8; 4] = [0; 4];

    fn frame(x: u32, y: u32, width: u32, height: u32, colour: [u8; 4]) -> Frame {
        let data = colour.repeat((width * height) as usize);
        Frame {
            x,
            y,
            delay: 40,
            buffer: ImageBuffer::rgba8(width, height, data).unwrap(),
        }
    }

    fn canvas() -> Canvas {
        let mut canvas = Canvas::new(6, 4, &Limits::default()).unwrap();
        canvas
            .draw(frame(0, 0, 6, 4, RED), false, Dispose::Keep)
            .unwrap();
        canvas
    }

    fn animation(canvas: Canvas) -> Animation {
        match canvas.finish(0).unwrap().sequence {
            Some(Sequence::Animation(animation)) => animation,
            other => panic!("{other:?}"),
        }
    }

    /// Where a frame is and what it holds.
    fn at(frame: &Frame) -> (u32, u32, u32, u32) {
        (frame.x, frame.y, frame.buffer.width, frame.buffer.height)
    }

    #[test]
    fn one_picture_is_a_still_image() {
        let image = canvas().finish(3).unwrap();
        assert_eq!(image.sequence, None);
        assert_eq!(image.buffer.data, RED.repeat(24));
        let empty = Canvas::new(2, 2, &Limits::default()).unwrap();
        assert!(empty.finish(0).is_err());
    }

    #[test]
    fn a_frame_holds_what_changed_at_an_even_place() {
        let mut canvas = canvas();
        canvas
            .draw(frame(3, 1, 2, 2, BLUE), false, Dispose::Keep)
            .unwrap();
        // The same again changes nothing, and is still a frame.
        canvas
            .draw(frame(3, 1, 2, 2, BLUE), true, Dispose::Keep)
            .unwrap();
        let animation = animation(canvas);
        animation.check(6, 4).unwrap();
        assert_eq!((animation.delay, animation.frames.len()), (40, 2));
        assert_eq!(at(&animation.frames[0]), (2, 0, 3, 3));
        let row = [RED, BLUE, BLUE].concat();
        let expected = [RED.repeat(3), row.clone(), row].concat();
        assert_eq!(animation.frames[0].buffer.data, expected);
        assert_eq!(at(&animation.frames[1]), (0, 0, 1, 1));
    }

    #[test]
    fn a_picture_is_disposed_of_before_the_next() {
        for (dispose, left_behind) in [
            (Dispose::Keep, BLUE),
            (Dispose::Clear, NONE),
            (Dispose::Restore, RED),
        ] {
            let mut canvas = canvas();
            canvas
                .draw(frame(0, 0, 2, 2, BLUE), false, dispose)
                .unwrap();
            canvas
                .draw(frame(4, 2, 2, 2, BLUE), false, Dispose::Keep)
                .unwrap();
            assert_eq!(&canvas.pixels[..4], left_behind, "{dispose:?}");
            assert_eq!(&canvas.pixels[23 * 4..], BLUE, "{dispose:?}");
            let expected = match dispose {
                Dispose::Keep => (4, 2, 2, 2),
                _ => (0, 0, 6, 4),
            };
            assert_eq!(at(&animation(canvas).frames[1]), expected, "{dispose:?}");
        }
    }

    #[test]
    fn blending_mixes_by_alpha() {
        assert_eq!(blend(RED, [0, 0, 255, 128]), [127, 0, 128, 255]);
        assert_eq!(blend(NONE, [9, 8, 7, 100]), [9, 8, 7, 100]);
        assert_eq!(blend(RED, NONE), RED);
        assert_eq!(blend(RED, BLUE), BLUE);
    }

    #[test]
    fn a_picture_outside_the_canvas_is_corrupt_and_draws_nothing() {
        let mut canvas = canvas();
        for (x, y) in [(5, 0), (0, 3), (u32::MAX, 0)] {
            let error = canvas.draw(frame(x, y, 2, 2, BLUE), false, Dispose::Keep);
            assert!(matches!(error, Err(Error::Corrupt(_))));
        }
        assert_eq!(canvas.finish(0).unwrap().sequence, None);
    }

    #[test]
    fn pictures_stay_within_the_limits() {
        let limits = Limits {
            max_pixels: 100,
            ..Limits::default()
        };
        // 100 of the 400 pixels are the first picture's; then 100 + 16 each.
        let mut canvas = Canvas::new(10, 10, &limits).unwrap();
        let drawn = (0..10)
            .take_while(|i| {
                let colour = if i % 2 == 0 { RED } else { BLUE };
                canvas
                    .draw(frame(0, 0, 10, 10, colour), false, Dispose::Keep)
                    .is_ok()
            })
            .count();
        assert_eq!(drawn, 3);
        // Pictures that change nothing are only drawn: 32 times 100 pixels.
        let mut canvas = Canvas::new(10, 10, &limits).unwrap();
        let drawn = (0..100)
            .take_while(|_| {
                canvas
                    .draw(frame(0, 0, 10, 10, RED), false, Dispose::Keep)
                    .is_ok()
            })
            .count();
        assert!(drawn < 34, "{drawn}");
    }

    #[test]
    fn an_animation_with_frames_out_of_place_is_corrupt() {
        let mut odd = animation({
            let mut canvas = canvas();
            canvas
                .draw(frame(0, 0, 2, 2, BLUE), false, Dispose::Keep)
                .unwrap();
            canvas
        });
        assert!(odd.check(6, 4).is_ok());
        assert!(odd.check(1, 4).is_err());
        odd.frames[0].x = 1;
        assert!(odd.check(6, 4).is_err());
        odd.frames[0].x = 0;
        odd.frames[0].buffer.data.pop();
        assert!(odd.check(6, 4).is_err());
    }
}
