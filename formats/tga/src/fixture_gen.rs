//! Test-only TGA builder and fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-tga --lib -- --ignored regenerate_fixtures
//! cargo test -p primateria-format-tga --lib -- --ignored regenerate_ffmpeg_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem.
//! `regenerate_fixtures` hand-builds the `tga-*` files that ffmpeg cannot
//! write: the four origins, RLE packets that cross scanlines, a 16-bit colour
//! map, 16-bit attribute alpha, grey+alpha, an image ID and an extension area.
//! `regenerate_ffmpeg_fixtures` runs ffmpeg 6.0 (on PATH) once per
//! `<fmt>` in `bgr24 bgra gray pal8 rgb555le`, `<rle>` in `0 1` and `<w>x<h>`
//! in `64x48 63x47`:
//!
//! ```text
//! ffmpeg -f lavfi -i testsrc2=size=64x48:rate=1 -frames:v 1 \
//!     -vf format=rgba,crop=<w>:<h>:0:0[,colorchannelmixer=aa=0.5 for bgra] \
//!     -pix_fmt <fmt> -rle <rle> tga-ffmpeg-<fmt>[-rle]-<w>x<h>.tga
//! ```
//!
//! ffmpeg writes top-left files with a TGA 2.0 footer; `pal8` gets a
//! 256-entry 24-bit colour map.

use std::path::PathBuf;

use crate::header::SIGNATURE;

/// A TGA file under construction; `build` fills in the counts.
pub(crate) struct TgaFile {
    image_type: u8,
    depth: u8,
    width: u16,
    height: u16,
    descriptor: u8,
    id: Vec<u8>,
    map: Option<(u16, u8, Vec<u8>)>,
    data: Vec<u8>,
    /// `Some(None)`: footer only; `Some(Some(t))`: extension area with
    /// Attributes Type `t`, then the footer.
    footer: Option<Option<u8>>,
}

impl TgaFile {
    /// Top-left origin, no alpha bits, no ID, map, pixels or footer.
    pub(crate) fn new(image_type: u8, depth: u8, width: u16, height: u16) -> Self {
        TgaFile {
            image_type,
            depth,
            width,
            height,
            descriptor: 0x20,
            id: Vec::new(),
            map: None,
            data: Vec::new(),
            footer: None,
        }
    }

    pub(crate) fn descriptor(mut self, descriptor: u8) -> Self {
        self.descriptor = descriptor;
        self
    }

    pub(crate) fn id(mut self, id: &[u8]) -> Self {
        self.id = id.to_vec();
        self
    }

    /// Colour map type 1 with entries of `bits` starting at index `first`.
    pub(crate) fn map(mut self, first: u16, bits: u8, entries: &[u8]) -> Self {
        self.map = Some((first, bits, entries.to_vec()));
        self
    }

    pub(crate) fn data(mut self, data: &[u8]) -> Self {
        self.data = data.to_vec();
        self
    }

    pub(crate) fn footer(mut self) -> Self {
        self.footer = Some(None);
        self
    }

    pub(crate) fn extension(mut self, attributes_type: u8) -> Self {
        self.footer = Some(Some(attributes_type));
        self
    }

    pub(crate) fn build(&self) -> Vec<u8> {
        let (map_type, first, bits, entries) = match &self.map {
            Some((first, bits, entries)) => (1, *first, *bits, entries.as_slice()),
            None => (0, 0, 0, &[][..]),
        };
        let count = (entries.len() / usize::from(bits).div_ceil(8).max(1)) as u16;
        let mut out = vec![self.id.len() as u8, map_type, self.image_type];
        out.extend_from_slice(&first.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&[bits, 0, 0, 0, 0]);
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&[self.depth, self.descriptor]);
        out.extend_from_slice(&self.id);
        out.extend_from_slice(entries);
        out.extend_from_slice(&self.data);
        if let Some(extension) = self.footer {
            let offset = match extension {
                Some(attributes_type) => {
                    let offset = out.len() as u32;
                    let mut area = vec![0u8; 495];
                    area[..2].copy_from_slice(&495u16.to_le_bytes());
                    area[494] = attributes_type;
                    out.extend_from_slice(&area);
                    offset
                }
                None => 0,
            };
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(SIGNATURE);
        }
        out
    }
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn write(name: &str, bytes: &[u8]) {
    std::fs::write(fixtures_dir().join(name), bytes).expect("write fixture");
}

/// The 5x3 picture every origin fixture stores; `tests/oracle.rs` has a copy.
fn origin_pixel(x: u16, y: u16) -> [u8; 3] {
    [
        (x * 60) as u8,
        (y * 120) as u8,
        (250 - x * 40 - y * 15) as u8,
    ]
}

/// A 5-5-5 word without the attribute bit.
fn rgb555(r: u16, g: u16, b: u16) -> u16 {
    r << 10 | g << 5 | b
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    std::fs::create_dir_all(fixtures_dir()).expect("create fixtures dir");

    // The same 5x3 picture stored in each of the four pixel orders.
    for (descriptor, name) in [
        (0x00, "tga-origin-bottom-left.tga"),
        (0x10, "tga-origin-bottom-right.tga"),
        (0x20, "tga-origin-top-left.tga"),
        (0x30, "tga-origin-top-right.tga"),
    ] {
        let mut data = Vec::new();
        for row in 0..3 {
            for col in 0..5 {
                let x = if descriptor & 0x10 != 0 { 4 - col } else { col };
                let y = if descriptor & 0x20 != 0 { row } else { 2 - row };
                let [r, g, b] = origin_pixel(x, y);
                data.extend_from_slice(&[b, g, r]);
            }
        }
        let file = TgaFile::new(2, 24, 5, 3).descriptor(descriptor).data(&data);
        write(name, &file.build());
    }

    // 5x3 bottom-left RLE: a run of 7 crosses file rows 0-1, a raw packet of
    // 4 crosses rows 1-2, a run of 4 ends row 2.
    let mut data = vec![0x86, 10, 20, 30, 0x03];
    data.extend_from_slice(&[40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150]);
    data.extend_from_slice(&[0x83, 160, 170, 180]);
    let file = TgaFile::new(10, 24, 5, 3).descriptor(0x00).data(&data);
    write("tga-rle-cross-scanline.tga", &file.build());

    // 4x2 indices into a 16-bit map whose first entry is index 2; one entry
    // sets the attribute bit, which alpha bits 0 ignore.
    let mut entries = Vec::new();
    for word in [
        rgb555(31, 0, 0),
        rgb555(0, 31, 0),
        rgb555(0, 0, 31),
        0x8000 | rgb555(10, 20, 30),
    ] {
        entries.extend_from_slice(&word.to_le_bytes());
    }
    let file = TgaFile::new(1, 8, 4, 2)
        .map(2, 16, &entries)
        .data(&[2, 3, 4, 5, 5, 4, 3, 2]);
    write("tga-cmap16.tga", &file.build());

    // 4x2 16-bit truecolour, alpha bits 1: the attribute bit is alpha.
    let mut data = Vec::new();
    for (i, word) in [
        rgb555(31, 0, 0),
        rgb555(0, 31, 0),
        rgb555(0, 0, 31),
        rgb555(31, 31, 31),
        rgb555(1, 2, 3),
        rgb555(15, 16, 17),
        rgb555(30, 29, 28),
        rgb555(0, 0, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let attribute = if i % 2 == 0 { 0x8000 } else { 0 };
        data.extend_from_slice(&(attribute | word).to_le_bytes());
    }
    let file = TgaFile::new(2, 16, 4, 2).descriptor(0x21).data(&data);
    write("tga-rgb16-attribute-alpha.tga", &file.build());

    // 4x3 bottom-left grey+alpha, alpha bits 8.
    let data: Vec<u8> = (0..12u8).flat_map(|i| [i * 20, 255 - i * 20]).collect();
    let file = TgaFile::new(3, 16, 4, 3).descriptor(0x08).data(&data);
    write("tga-gray-alpha16.tga", &file.build());

    // 3x2 24-bit with a 17-byte image ID.
    let data: Vec<u8> = (0..18u8).map(|i| i * 13).collect();
    let file = TgaFile::new(2, 24, 3, 2)
        .id(b"Midas TGA fixture")
        .data(&data);
    write("tga-image-id.tga", &file.build());

    // 3x2 32-bit, alpha bits 8, but the extension area says "no alpha".
    let data: Vec<u8> = (0..24u8).map(|i| i * 10).collect();
    let file = TgaFile::new(2, 32, 3, 2)
        .descriptor(0x28)
        .data(&data)
        .extension(0);
    write("tga-footer-extension.tga", &file.build());
}

#[test]
#[ignore]
fn regenerate_ffmpeg_fixtures() {
    for (width, height) in [(64, 48), (63, 47)] {
        for pixel_format in ["bgr24", "bgra", "gray", "pal8", "rgb555le"] {
            for rle in ["0", "1"] {
                let alpha = if pixel_format == "bgra" {
                    ",colorchannelmixer=aa=0.5"
                } else {
                    ""
                };
                let filter = format!("format=rgba,crop={width}:{height}:0:0{alpha}");
                let suffix = if rle == "1" { "-rle" } else { "" };
                let name = format!("tga-ffmpeg-{pixel_format}{suffix}-{width}x{height}.tga");
                let path = fixtures_dir().join(name);
                let status = std::process::Command::new("ffmpeg")
                    .args(["-hide_banner", "-loglevel", "error", "-y"])
                    .args(["-f", "lavfi", "-i", "testsrc2=size=64x48:rate=1"])
                    .args(["-frames:v", "1", "-vf", &filter])
                    .args(["-pix_fmt", pixel_format, "-rle", rle])
                    .arg(&path)
                    .status()
                    .expect("run ffmpeg");
                assert!(status.success(), "ffmpeg for {path:?}");
            }
        }
    }
}
