//! Binary integration tests: they spawn the built `prima` executable.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_prima");

fn fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/lossless.webp"
    ))
}

fn jpeg_fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/baseline-444.jpg"
    ))
}

fn bmp_fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/bmp-rgba32.bmp"
    ))
}

fn gif_fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/gif87a-static.gif"
    ))
}

fn tiff_fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/tiff-rgb8-none.tif"
    ))
}

fn bigtiff_fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/tiff-bigtiff.tif"
    ))
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("spawn prima")
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("exit code")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A file in the temp directory that is removed when the guard drops.
struct TempPath(PathBuf);

impl TempPath {
    fn new(name: &str) -> Self {
        TempPath(
            std::env::temp_dir().join(format!("primateria-cli-test-{}-{name}", std::process::id())),
        )
    }

    fn as_str(&self) -> &str {
        self.0.to_str().expect("utf-8 temp path")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn assert_same_rgba_as_fixture(png: &Path) {
    let fixture_bytes = std::fs::read(fixture()).expect("read fixture");
    let png_bytes = std::fs::read(png).expect("read converted png");
    let from_png = image::load_from_memory(&png_bytes)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_webp = image::load_from_memory(&fixture_bytes)
        .expect("oracle decodes webp")
        .to_rgba8();
    assert_eq!(from_png.width(), from_webp.width());
    assert_eq!(from_png.height(), from_webp.height());
    assert_eq!(from_png.as_raw(), from_webp.as_raw());
}

fn lossy_container() -> Vec<u8> {
    let payload = b"not really a lossy bitstream";
    let mut body = Vec::new();
    body.extend_from_slice(b"VP8 ");
    body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    body.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        body.push(0);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    out
}

fn sample_rgba() -> (u32, u32, Vec<u8>) {
    let (width, height) = (6u32, 5u32);
    let mut rgba = Vec::new();
    for y in 0..height {
        for x in 0..width {
            rgba.extend_from_slice(&[
                (x * 40) as u8,
                (y * 40) as u8,
                ((x + y) * 20) as u8,
                255 - (x * y) as u8,
            ]);
        }
    }
    (width, height, rgba)
}

fn png_bytes(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    use image::ImageEncoder;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .expect("image writes png");
    png
}

fn assert_webp_matches(width: u32, height: u32, rgba: &[u8], bytes: &[u8]) {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WEBP");
    assert_eq!(&bytes[12..16], b"VP8L");
    let decoded = image::load_from_memory(bytes)
        .expect("oracle decodes our webp")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), rgba);
}

#[test]
fn probe_prints_png() {
    let (width, height, rgba) = sample_rgba();
    let input = TempPath::new("probe.png");
    std::fs::write(input.path(), png_bytes(width, height, &rgba)).unwrap();
    let output = run(&["probe", input.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "png\n");
}

#[test]
fn convert_png_to_webp_by_extension() {
    let (width, height, rgba) = sample_rgba();
    let input = TempPath::new("source-by-extension.png");
    std::fs::write(input.path(), png_bytes(width, height, &rgba)).unwrap();

    let output_path = TempPath::new("converted-by-extension.webp");
    let output = run(&["convert", input.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));

    let bytes = std::fs::read(output_path.path()).expect("output exists");
    assert_webp_matches(width, height, &rgba, &bytes);
}

#[test]
fn convert_png_to_webp_with_to_flag() {
    let (width, height, rgba) = sample_rgba();
    let input = TempPath::new("source-with-to.png");
    std::fs::write(input.path(), png_bytes(width, height, &rgba)).unwrap();

    let output_path = TempPath::new("converted-with-to.bin");
    let output = run(&[
        "convert",
        input.as_str(),
        output_path.as_str(),
        "--to",
        "webp",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));

    let bytes = std::fs::read(output_path.path()).expect("output exists");
    assert_webp_matches(width, height, &rgba, &bytes);
}

#[test]
fn says_when_pictures_are_left_out() {
    let gif = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/gif-animated.gif"
    );
    for (name, warns) in [("moving.jpg", true), ("moving.webp", false)] {
        let out = TempPath::new(name);
        let output = run(&["convert", gif, out.as_str()]);
        assert_eq!(code(&output), 0, "{}", stderr(&output));
        let warned = stderr(&output).contains("does not have all the pictures");
        assert_eq!(warned, warns, "{}", stderr(&output));
    }
}

#[test]
fn webp_png_webp_roundtrip() {
    let png_path = TempPath::new("roundtrip.png");
    let webp_path = TempPath::new("roundtrip.webp");

    let to_png = run(&["convert", fixture().to_str().unwrap(), png_path.as_str()]);
    assert_eq!(code(&to_png), 0, "{}", stderr(&to_png));
    let to_webp = run(&["convert", png_path.as_str(), webp_path.as_str()]);
    assert_eq!(code(&to_webp), 0, "{}", stderr(&to_webp));

    let fixture_bytes = std::fs::read(fixture()).expect("read fixture");
    let from_fixture = image::load_from_memory(&fixture_bytes)
        .expect("oracle decodes the fixture")
        .to_rgba8();
    for path in [png_path.path(), webp_path.path()] {
        let bytes = std::fs::read(path).expect("converted file exists");
        let decoded = image::load_from_memory(&bytes)
            .expect("oracle decodes the converted file")
            .to_rgba8();
        assert_eq!(decoded.width(), from_fixture.width(), "{}", path.display());
        assert_eq!(
            decoded.height(),
            from_fixture.height(),
            "{}",
            path.display()
        );
        assert_eq!(
            decoded.as_raw(),
            from_fixture.as_raw(),
            "{}",
            path.display()
        );
    }
}

#[test]
fn probe_prints_webp() {
    let output = run(&["probe", fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "webp\n");
}

#[test]
fn probe_unknown_input_exits_1() {
    let input = TempPath::new("hello.bin");
    // Binary, not text: YAML claims any UTF-8 text.
    std::fs::write(input.path(), b"\xffhello\x00").unwrap();
    let output = run(&["probe", input.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("unknown"), "{}", stderr(&output));
}

#[test]
fn convert_by_extension_writes_png() {
    let output_path = TempPath::new("by-extension.png");
    let output = run(&["convert", fixture().to_str().unwrap(), output_path.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let bytes = std::fs::read(output_path.path()).expect("output exists");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_same_rgba_as_fixture(output_path.path());
}

#[test]
fn convert_with_to_flag_writes_png() {
    let output_path = TempPath::new("with-to.bin");
    let output = run(&[
        "convert",
        fixture().to_str().unwrap(),
        output_path.as_str(),
        "--to",
        "png",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert_same_rgba_as_fixture(output_path.path());
}

#[test]
fn convert_unknown_output_extension_exits_1() {
    let output_path = TempPath::new("unknown.xyz");
    let output = run(&["convert", fixture().to_str().unwrap(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("error:"), "{}", stderr(&output));
}

#[test]
fn convert_unknown_to_flag_exits_2() {
    let output_path = TempPath::new("bad-to.png");
    let output = run(&[
        "convert",
        fixture().to_str().unwrap(),
        output_path.as_str(),
        "--to",
        "xyz",
    ]);
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("unknown target format"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn convert_missing_input_exits_1() {
    let missing = TempPath::new("nope.webp");
    let output_path = TempPath::new("missing-input.png");
    let output = run(&["convert", missing.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("error:"), "{}", stderr(&output));
}

#[test]
fn convert_corrupt_lossy_webp_exits_1() {
    let input = TempPath::new("lossy.webp");
    std::fs::write(input.path(), lossy_container()).unwrap();
    let output_path = TempPath::new("lossy.png");
    let output = run(&["convert", input.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("corrupt data: webp: lossy VP8"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn formats_lists_compiled_formats() {
    let output = run(&["formats"]);
    assert_eq!(code(&output), 0);
    // HEIC and AVIF are there only for those who ask for them.
    let mut listed = stdout(&output);
    for (name, is_on) in [
        ("heic", cfg!(feature = "heic")),
        ("avif", cfg!(feature = "avif")),
    ] {
        assert_eq!(listed.contains(name), is_on);
        listed = listed.replace(&format!("{name}\timage\n"), "");
    }
    assert_eq!(
        listed,
        "png\timage\nwebp\timage\njpeg\timage\nbmp\timage\ngif\timage\n\
         tiff\timage\nico\timage\nicns\timage\npnm\timage\nqoi\timage\ntga\timage\npcx\timage\npsd\timage\nsvg\timage\n\
         wav\taudio\naiff\taudio\nflac\taudio\nmp3\taudio\nvorbis\taudio\nau\taudio\nm4a\taudio\naac\taudio\nopus\taudio\nmka\taudio\n\
         json\tdata\nyaml\tdata\ntoml\tdata\nini\tdata\nsrt\tdata\nvtt\tdata\nass\tdata\nvcf\tdata\nics\tdata\ncsv\tdata\ntsv\tdata\nxml\tdata\n\
         jsonl\tdata\njson5\tdata\nmsgpack\tdata\ncbor\tdata\nbson\tdata\nplist\tdata\nxlsx\tdata\nods\tdata\nxls\tdata\n\
         markdown\tdocument\nhtml\tdocument\ntext\tdocument\nadoc\tdocument\ndocx\tdocument\nodt\tdocument\nrtf\tdocument\ndoc\tdocument\npptx\tdocument\nodp\tdocument\nepub\tdocument\nmobi\tdocument\npdf\tdocument\nipynb\tdocument\neml\tdocument\n\
         ttf\tfont\nwoff\tfont\nwoff2\tfont\n"
    );
}

/// By default there is no HEIC and no AVIF, and the message says how to get them.
#[test]
fn heic_and_avif_convert_or_say_how_to_get_them() {
    converts_or_says_how("heic", cfg!(feature = "heic"));
    converts_or_says_how("avif", cfg!(feature = "avif"));
}

fn converts_or_says_how(name: &str, is_on: bool) {
    let input = format!(
        "{}/../formats/{name}/tests/fixtures/{name}-grid.{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let target = std::env::temp_dir().join(format!("prima-{name}-{}.jpg", std::process::id()));
    let output = run(&["convert", &input, target.to_str().unwrap()]);
    if is_on {
        assert_eq!(code(&output), 0, "{}", stderr(&output));
        let info = run(&["info", target.to_str().unwrap()]);
        // Stored as 149 by 99 and turned.
        assert!(stdout(&info).contains("size: 99x149"), "{}", stdout(&info));
        std::fs::remove_file(target).unwrap();
    } else {
        assert_eq!(code(&output), 1);
        assert!(stderr(&output).contains(&format!("--features {name}")));
        assert!(!target.exists());
    }
}

fn png_fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/photo-like.png"
    ))
}

#[test]
fn convert_from_flag_forces_the_source_format() {
    let input = TempPath::new("x.dat");
    std::fs::copy(png_fixture(), input.path()).expect("copy png fixture");

    let output_path = TempPath::new("from-dat.bmp");
    let output = run(&[
        "convert",
        input.as_str(),
        output_path.as_str(),
        "--from",
        "png",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let bmp = std::fs::read(output_path.path()).expect("read converted bmp");
    assert_eq!(&bmp[..2], b"BM");
    let decoded = image::load_from_memory(&bmp)
        .expect("oracle decodes our bmp")
        .to_rgba8();
    let png = image::load_from_memory(&std::fs::read(png_fixture()).expect("read png"))
        .expect("oracle decodes png")
        .to_rgba8();
    assert_eq!(decoded.dimensions(), png.dimensions());
    assert_eq!(decoded.as_raw(), png.as_raw());

    // Forced, not probed: the BMP decoder gets the PNG bytes and rejects them.
    let wrong = run(&[
        "convert",
        input.as_str(),
        output_path.as_str(),
        "--from",
        "bmp",
    ]);
    assert_eq!(code(&wrong), 1, "{}", stderr(&wrong));
    assert!(stderr(&wrong).contains("error:"), "{}", stderr(&wrong));
}

#[test]
fn convert_unknown_from_flag_exits_2() {
    let output_path = TempPath::new("bad-from.png");
    let output = run(&[
        "convert",
        png_fixture().to_str().unwrap(),
        output_path.as_str(),
        "--from",
        "nope",
    ]);
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("unknown source format: nope"),
        "{}",
        stderr(&output)
    );
    assert!(!output_path.path().exists());
}

/// 22 bytes that both the ICO probe (a CUR header whose entry points past the
/// end) and the TGA probe (a 1x1 24-bit image) answer `Weak` on. ICO is
/// registered first, so it wins unless the extension says TGA.
const ICO_OR_TGA: [u8; 22] = [
    0, 0, 2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 24, 0, 0, 0, 0, 0,
];

#[test]
fn input_extension_is_the_source_hint() {
    let unhinted = TempPath::new("weak.bin");
    let hinted = TempPath::new("weak.tga");
    std::fs::write(unhinted.path(), ICO_OR_TGA).unwrap();
    std::fs::write(hinted.path(), ICO_OR_TGA).unwrap();

    assert_eq!(stdout(&run(&["probe", unhinted.as_str()])), "ico\n");
    assert_eq!(stdout(&run(&["probe", hinted.as_str()])), "tga\n");

    let output_path = TempPath::new("from-hinted-tga.png");
    let output = run(&["convert", hinted.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let png = std::fs::read(output_path.path()).expect("read converted png");
    let decoded = image::load_from_memory(&png).expect("oracle decodes our png");
    assert_eq!((decoded.width(), decoded.height()), (1, 1));
}

#[test]
fn probe_prints_jpeg() {
    let output = run(&["probe", jpeg_fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "jpeg\n");
}

/// Max absolute RGB difference between two RGBA buffers.
fn max_rgb_diff(first: &image::RgbaImage, second: &image::RgbaImage) -> u32 {
    assert_eq!(first.width(), second.width());
    assert_eq!(first.height(), second.height());
    let mut max = 0u32;
    for (a, b) in first
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(second.as_raw().as_chunks::<4>().0.iter())
    {
        for channel in 0..3 {
            max = max.max(u32::from(a[channel].abs_diff(b[channel])));
        }
    }
    max
}

fn mean_rgb_diff(first: &image::RgbaImage, second: &image::RgbaImage) -> f64 {
    assert_eq!(first.width(), second.width());
    assert_eq!(first.height(), second.height());
    let mut total = 0u64;
    let mut count = 0u64;
    for (a, b) in first
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(second.as_raw().as_chunks::<4>().0.iter())
    {
        for channel in 0..3 {
            total += u64::from(a[channel].abs_diff(b[channel]));
            count += 1;
        }
    }
    total as f64 / count as f64
}

#[test]
fn convert_jpeg_to_png_matches_oracle() {
    let output_path = TempPath::new("from-jpeg.png");
    let output = run(&[
        "convert",
        jpeg_fixture().to_str().unwrap(),
        output_path.as_str(),
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let png = std::fs::read(output_path.path()).expect("read converted png");
    let jpeg = std::fs::read(jpeg_fixture()).expect("read jpeg fixture");
    let from_png = image::load_from_memory(&png)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_jpeg = image::load_from_memory(&jpeg)
        .expect("oracle decodes jpeg")
        .to_rgba8();
    let diff = max_rgb_diff(&from_png, &from_jpeg);
    assert!(diff <= 2, "max channel diff {diff}");
}

#[test]
fn convert_webp_to_jpeg_matches_oracle() {
    let output_path = TempPath::new("from-webp.jpg");
    let output = run(&["convert", fixture().to_str().unwrap(), output_path.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let jpeg = std::fs::read(output_path.path()).expect("read converted jpeg");
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
    let decoded = image::load_from_memory(&jpeg)
        .expect("oracle decodes our jpeg")
        .to_rgba8();
    let mut webp = image::load_from_memory(&std::fs::read(fixture()).expect("read webp"))
        .expect("oracle decodes webp")
        .to_rgba8();
    // 64 pixels are translucent: JPEG composites them onto the default white.
    for pixel in webp.pixels_mut() {
        let a = u32::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = ((u32::from(pixel[channel]) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    let mean = mean_rgb_diff(&decoded, &webp);
    assert!(mean <= 3.0, "mean abs error {mean}");
}

#[test]
fn convert_with_jpg_alias_writes_jpeg() {
    let output_path = TempPath::new("alias.bin");
    let output = run(&[
        "convert",
        fixture().to_str().unwrap(),
        output_path.as_str(),
        "--to",
        "jpg",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let bytes = std::fs::read(output_path.path()).expect("read converted jpeg");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
}

#[test]
fn probe_prints_bmp() {
    let output = run(&["probe", bmp_fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "bmp\n");
}

#[test]
fn convert_bmp_to_png_matches_oracle() {
    let output_path = TempPath::new("from-bmp.png");
    let output = run(&[
        "convert",
        bmp_fixture().to_str().unwrap(),
        output_path.as_str(),
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let png = std::fs::read(output_path.path()).expect("read converted png");
    let bmp = std::fs::read(bmp_fixture()).expect("read bmp fixture");
    let from_png = image::load_from_memory(&png)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_bmp = image::load_from_memory(&bmp)
        .expect("oracle decodes bmp")
        .to_rgba8();
    assert_eq!(from_png.width(), from_bmp.width());
    assert_eq!(from_png.height(), from_bmp.height());
    assert_eq!(from_png.as_raw(), from_bmp.as_raw());
}

#[test]
fn convert_webp_to_bmp_preserves_alpha() {
    let output_path = TempPath::new("from-webp.bmp");
    let output = run(&["convert", fixture().to_str().unwrap(), output_path.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let bmp = std::fs::read(output_path.path()).expect("read converted bmp");
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 134);
    let decoded = image::load_from_memory(&bmp)
        .expect("oracle decodes our bmp")
        .to_rgba8();
    let webp = image::load_from_memory(&std::fs::read(fixture()).expect("read webp"))
        .expect("oracle decodes webp")
        .to_rgba8();
    assert_eq!(decoded.width(), webp.width());
    assert_eq!(decoded.height(), webp.height());
    assert_eq!(decoded.as_raw(), webp.as_raw());
}

#[test]
fn convert_png_to_bmp_with_to_flag() {
    let (width, height, rgba) = sample_rgba();
    let input = TempPath::new("source-to-bmp.png");
    std::fs::write(input.path(), png_bytes(width, height, &rgba)).unwrap();

    let output_path = TempPath::new("converted-to.bmp");
    let output = run(&[
        "convert",
        input.as_str(),
        output_path.as_str(),
        "--to",
        "bmp",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));

    let bmp = std::fs::read(output_path.path()).expect("read converted bmp");
    assert_eq!(&bmp[..2], b"BM");
    let decoded = image::load_from_memory(&bmp)
        .expect("oracle decodes our bmp")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), rgba.as_slice());
}

#[test]
fn convert_palette_bmp_to_png() {
    let palette_fixture = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/bmp-palette8.bmp"
    ));
    let output_path = TempPath::new("from-palette-bmp.png");
    let output = run(&[
        "convert",
        palette_fixture.to_str().unwrap(),
        output_path.as_str(),
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let png = std::fs::read(output_path.path()).expect("read converted png");
    let bmp = std::fs::read(&palette_fixture).expect("read bmp fixture");
    let from_png = image::load_from_memory(&png)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_bmp = image::load_from_memory(&bmp)
        .expect("oracle decodes bmp")
        .to_rgba8();
    assert_eq!(from_png.width(), from_bmp.width());
    assert_eq!(from_png.height(), from_bmp.height());
    assert_eq!(from_png.as_raw(), from_bmp.as_raw());
}

#[test]
fn probe_prints_gif() {
    let output = run(&["probe", gif_fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "gif\n");
}

#[test]
fn convert_gif_to_png_matches_oracle() {
    let output_path = TempPath::new("from-gif.png");
    let output = run(&[
        "convert",
        gif_fixture().to_str().unwrap(),
        output_path.as_str(),
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let png = std::fs::read(output_path.path()).expect("read converted png");
    let gif = std::fs::read(gif_fixture()).expect("read gif fixture");
    let from_png = image::load_from_memory(&png)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_gif = image::load_from_memory(&gif)
        .expect("oracle decodes gif")
        .to_rgba8();
    assert_eq!(from_png.width(), from_gif.width());
    assert_eq!(from_png.height(), from_gif.height());
    assert_eq!(from_png.as_raw(), from_gif.as_raw());
}

#[test]
fn probe_prints_tiff() {
    let output = run(&["probe", tiff_fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "tiff\n");
}

#[test]
fn convert_tiff_to_png_matches_oracle() {
    let output_path = TempPath::new("from-tiff.png");
    let output = run(&[
        "convert",
        tiff_fixture().to_str().unwrap(),
        output_path.as_str(),
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let png = std::fs::read(output_path.path()).expect("read converted png");
    let tiff = std::fs::read(tiff_fixture()).expect("read tiff fixture");
    let from_png = image::load_from_memory(&png)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_tiff = image::load_from_memory(&tiff)
        .expect("oracle decodes tiff")
        .to_rgba8();
    assert_eq!(from_png.width(), from_tiff.width());
    assert_eq!(from_png.height(), from_tiff.height());
    assert_eq!(from_png.as_raw(), from_tiff.as_raw());
}

#[test]
fn convert_png_to_gif_decodes_with_oracle() {
    let (width, height, rgba) = sample_rgba(); // 30 distinct opaque colours
    let input = TempPath::new("source-to-gif.png");
    std::fs::write(input.path(), png_bytes(width, height, &rgba)).unwrap();

    let output_path = TempPath::new("converted.gif");
    let output = run(&[
        "convert",
        input.as_str(),
        output_path.as_str(),
        "--to",
        "gif",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));

    let gif = std::fs::read(output_path.path()).expect("read converted gif");
    assert_eq!(&gif[..6], b"GIF89a");
    let decoded = image::load_from_memory(&gif)
        .expect("oracle decodes our gif")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    // GIF has 1-bit alpha: every opaque sample pixel decodes as alpha 255.
    let mut expected = rgba.clone();
    for pixel in expected.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    assert_eq!(decoded.as_raw().as_slice(), expected.as_slice());
}

#[test]
fn convert_png_to_tiff_preserves_alpha() {
    let (width, height, rgba) = sample_rgba();
    let input = TempPath::new("source-to-tiff.png");
    std::fs::write(input.path(), png_bytes(width, height, &rgba)).unwrap();

    let output_path = TempPath::new("converted-to.bin");
    let output = run(&[
        "convert",
        input.as_str(),
        output_path.as_str(),
        "--to",
        "tiff",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));

    let tiff = std::fs::read(output_path.path()).expect("read converted tiff");
    assert_eq!(&tiff[..2], b"II");
    assert_eq!(u32::from_le_bytes(tiff[4..8].try_into().unwrap()), 8);
    let decoded = image::load_from_memory(&tiff)
        .expect("oracle decodes our tiff")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), rgba.as_slice());
}

#[test]
fn convert_bigtiff_exits_1_with_unsupported_feature() {
    let input = TempPath::new("copy-bigtiff.tif");
    std::fs::copy(bigtiff_fixture(), input.path()).expect("copy bigtiff fixture");
    let output_path = TempPath::new("from-bigtiff.png");
    let output = run(&["convert", input.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("unsupported feature: tiff: BigTIFF"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn no_arguments_prints_usage() {
    // Plan §4.4: no arguments is `Help` (exit 0), which contradicts §5.4's
    // `no_arguments_exits_2`; the args module contract wins.
    let output = run(&[]);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("usage"), "{}", stdout(&output));
}

#[test]
fn version_prints_the_crate_version() {
    for flag in ["--version", "-V", "version"] {
        let output = run(&[flag]);
        assert_eq!(code(&output), 0, "{flag}");
        assert_eq!(
            stdout(&output).trim_end(),
            concat!("prima ", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn unknown_command_exits_2() {
    let output = run(&["frobnicate"]);
    assert_eq!(code(&output), 2);
    assert!(stderr(&output).contains("usage"), "{}", stderr(&output));
}

#[test]
fn convert_invalid_quality_exits_2() {
    for quality in ["0", "101", "high"] {
        let output_path = TempPath::new("bad-quality.jpg");
        let output = run(&[
            "convert",
            fixture().to_str().unwrap(),
            output_path.as_str(),
            "--quality",
            quality,
        ]);
        assert_eq!(code(&output), 2, "{quality}");
        assert!(
            stderr(&output).contains("invalid --quality"),
            "{}",
            stderr(&output)
        );
        assert!(!output_path.path().exists());
    }
}

#[test]
fn convert_invalid_background_exits_2() {
    let output_path = TempPath::new("bad-background.jpg");
    let output = run(&[
        "convert",
        fixture().to_str().unwrap(),
        output_path.as_str(),
        "--background",
        "white",
    ]);
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("invalid --background"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn convert_quality_shrinks_jpeg() {
    let photo = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/photo-like.png"
    ));
    let default_path = TempPath::new("quality-default.jpg");
    let low_path = TempPath::new("quality-30.jpg");
    let default = run(&["convert", photo.to_str().unwrap(), default_path.as_str()]);
    assert_eq!(code(&default), 0, "{}", stderr(&default));
    let low = run(&[
        "convert",
        photo.to_str().unwrap(),
        low_path.as_str(),
        "--quality",
        "30",
    ]);
    assert_eq!(code(&low), 0, "{}", stderr(&low));
    let default_len = std::fs::metadata(default_path.path()).unwrap().len();
    let low_len = std::fs::metadata(low_path.path()).unwrap().len();
    assert!(
        low_len < default_len,
        "q30 {low_len}, default {default_len}"
    );
}

#[test]
fn convert_subsampling_420_shrinks_jpeg_and_bad_values_exit_2() {
    let photo = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/photo-like.png"
    ));
    let full_path = TempPath::new("subsampling-444.jpg");
    let half_path = TempPath::new("subsampling-420.jpg");
    for (path, subsampling) in [(&full_path, "444"), (&half_path, "420")] {
        let output = run(&[
            "convert",
            photo.to_str().unwrap(),
            path.as_str(),
            "--quality",
            "75",
            "--subsampling",
            subsampling,
        ]);
        assert_eq!(code(&output), 0, "{}", stderr(&output));
    }
    let full = std::fs::metadata(full_path.path()).unwrap().len();
    let half = std::fs::metadata(half_path.path()).unwrap().len();
    assert!(half < full, "4:2:0 {half}, 4:4:4 {full}");

    let bad_path = TempPath::new("bad-subsampling.jpg");
    let output = run(&[
        "convert",
        photo.to_str().unwrap(),
        bad_path.as_str(),
        "--subsampling",
        "411",
    ]);
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("invalid --subsampling"),
        "{}",
        stderr(&output)
    );
    assert!(!bad_path.path().exists());
}

#[test]
fn convert_background_fills_transparent_pixels() {
    let input = TempPath::new("transparent.png");
    std::fs::write(input.path(), png_bytes(16, 16, &[0u8; 16 * 16 * 4])).unwrap();
    for (args, expected) in [
        (&[][..], [255u8, 255, 255]),
        (&["--background", "ff0000"][..], [255, 0, 0]),
    ] {
        let output_path = TempPath::new("transparent.jpg");
        let mut argv = vec!["convert", input.as_str(), output_path.as_str()];
        argv.extend_from_slice(args);
        let output = run(&argv);
        assert_eq!(code(&output), 0, "{}", stderr(&output));
        let jpeg = std::fs::read(output_path.path()).expect("read converted jpeg");
        let decoded = image::load_from_memory(&jpeg)
            .expect("oracle decodes our jpeg")
            .to_rgba8();
        for (&actual, &want) in decoded.as_raw().iter().zip(&expected) {
            assert!(actual.abs_diff(want) <= 2, "{args:?}: {actual} vs {want}");
        }
    }
}

/// A 16x8 JPEG written by the library with a 3000-byte RGB profile, EXIF
/// Orientation 6 and 300 x 150 dpi.
fn jpeg_with_metadata() -> Vec<u8> {
    let mut profile: Vec<u8> = (0..3000).map(|i| (i * 7) as u8).collect();
    profile[16..20].copy_from_slice(b"RGB ");
    let mut exif = b"II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    let buffer = primateria::ImageBuffer::rgba8(16, 8, [9, 99, 199, 255].repeat(16 * 8)).unwrap();
    let mut image = primateria::Image::new(buffer);
    image.meta.icc = Some(profile);
    image.meta.exif = Some(exif);
    image.meta.dpi = Some((300.0, 150.0));
    let registry = primateria::registry();
    let encoder = registry.encoder(primateria::FormatId::Jpeg).unwrap();
    encoder
        .encode(
            &primateria::Object::Image(image),
            &primateria::EncodeOptions::default(),
        )
        .unwrap()
}

#[test]
fn info_prints_image_size_and_metadata() {
    let input = TempPath::new("info.jpg");
    std::fs::write(input.path(), jpeg_with_metadata()).unwrap();
    let output = run(&["info", input.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "format: jpeg\nclass: image\nsize: 16x8\npixel format: Rgba8\norientation: 6\n\
         dpi: 300 x 150\nicc: 3000 bytes, RGB\nexif: 26 bytes\n"
    );

    // Converting turns the pixels upright, and PNG keeps the rest.
    let png = TempPath::new("info.png");
    assert_eq!(code(&run(&["convert", input.as_str(), png.as_str()])), 0);
    let output = run(&["info", png.as_str()]);
    assert_eq!(
        stdout(&output),
        "format: png\nclass: image\nsize: 8x16\npixel format: Rgba8\norientation: 1\n\
         dpi: 300 x 150\nicc: 3000 bytes, RGB\nexif: 26 bytes\n"
    );
}

#[test]
fn info_says_none_for_missing_metadata() {
    let output = run(&["info", fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    for line in [
        "format: webp",
        "orientation: none",
        "dpi: none",
        "icc: none",
        "exif: none",
    ] {
        assert!(text.lines().any(|l| l == line), "{line:?} in\n{text}");
    }
}

#[test]
fn info_prints_audio_rate_channels_and_duration() {
    let flac = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/flac-6ch-l5.flac"
    ));
    let output = run(&["info", flac.to_str().unwrap()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("format: flac\nclass: audio\nsample rate: "),
        "{text}"
    );
    assert!(text.contains("\nchannels: 6\n"), "{text}");
    assert!(text.contains("\nduration: "), "{text}");
}

#[test]
fn info_prints_outlines_glyphs_and_tables_of_a_font() {
    let font = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../formats/font/tests/fixtures/ttf-letters.ttf"
    );
    let woff2 = TempPath::new("info.woff2");
    assert_eq!(code(&run(&["convert", font, woff2.as_str()])), 0);
    let output = run(&["info", woff2.as_str()]);
    assert_eq!(
        stdout(&output),
        "format: woff2\nclass: font\noutlines: TrueType\nglyphs: 11\n\
         tables: OS/2 cmap glyf head hhea hmtx loca maxp name post\n"
    );
    // The outlines stay as they are, whatever the name of the file.
    let otf = TempPath::new("info.otf");
    assert_eq!(code(&run(&["convert", woff2.as_str(), otf.as_str()])), 0);
    assert!(std::fs::read(otf.path())
        .unwrap()
        .starts_with(&[0, 1, 0, 0]));
}

#[test]
fn info_on_unknown_input_exits_1() {
    let input = TempPath::new("unknown.bin");
    std::fs::write(input.path(), b"\x00\x01 not a known format").unwrap();
    let output = run(&["info", input.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("unknown"), "{}", stderr(&output));
}

#[test]
fn tables_of_a_document_become_a_spreadsheet() {
    let (page, csv) = (TempPath::new("tables.md"), TempPath::new("tables.csv"));
    let table = |name: &str| format!("## {name}\n\n| a |\n|---|\n| {name} |\n\n");
    std::fs::write(page.path(), table("One") + &table("Two")).unwrap();
    let convert =
        |options: &[&str]| run(&[&["convert", page.as_str(), csv.as_str()], options].concat());
    let output = convert(&[]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("hint: the document has 2 tables: \"One\", \"Two\""),
        "{}",
        stderr(&output)
    );
    for table in ["Two", "2"] {
        assert_eq!(code(&convert(&["--sheet", table])), 0);
        assert_eq!(std::fs::read_to_string(csv.path()).unwrap(), "a\r\nTwo\r\n");
    }
    assert!(stderr(&convert(&["--sheet", "3"])).contains("no table \"3\" in this document"));

    // What is in no table is left out only when asked.
    std::fs::write(page.path(), "Text.\n\n".to_owned() + &table("One")).unwrap();
    std::fs::remove_file(csv.path()).unwrap();
    let output = convert(&[]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("hint: --tables"),
        "{}",
        stderr(&output)
    );
    assert!(!csv.path().exists());
    assert_eq!(code(&convert(&["--tables"])), 0);
    assert_eq!(std::fs::read_to_string(csv.path()).unwrap(), "a\r\nOne\r\n");
}

#[test]
fn sheet_picks_one_sheet_of_a_workbook() {
    let workbook = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../formats/office/tests/fixtures/xlsx-two-sheets.xlsx"
    );
    let csv = TempPath::new("sheet.csv");
    // Several sheets do not fit one CSV: the hint names them.
    let output = run(&["convert", workbook, csv.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("hint: the workbook has 2 sheets: \"Um\", \"Dois\""),
        "{}",
        stderr(&output)
    );
    assert!(!csv.path().exists());
    for (sheet, expected) in [("Dois", "Nome\n1904-01-01\n"), ("1", "Total\n1\n")] {
        let output = run(&["convert", workbook, csv.as_str(), "--sheet", sheet]);
        assert_eq!(code(&output), 0, "{}", stderr(&output));
        let text = std::fs::read_to_string(csv.path()).unwrap();
        assert_eq!(text.replace("\r\n", "\n"), expected);
    }
    let output = run(&["convert", workbook, csv.as_str(), "--sheet", "3"]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("no sheet \"3\""),
        "{}",
        stderr(&output)
    );
    // ODS goes the same way.
    let ods = TempPath::new("sheet.ods");
    assert_eq!(code(&run(&["convert", workbook, ods.as_str()])), 0);
    let output = run(&["convert", ods.as_str(), csv.as_str(), "--sheet", "Um"]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    // One sheet of a document of them all.
    let page = TempPath::new("sheet.md");
    let output = run(&["convert", workbook, page.as_str(), "--sheet", "Um"]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let text = std::fs::read_to_string(page.path()).unwrap();
    assert_eq!(text, "| Total |\n| --- |\n| 1 |\n");
    assert_eq!(code(&run(&["convert", workbook, page.as_str()])), 0);
    let text = std::fs::read_to_string(page.path()).unwrap();
    assert!(text.contains("## Um") && text.contains("## Dois"), "{text}");
    let output = run(&["convert", csv.as_str(), "x.json", "--sheet", "1"]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("--sheet applies to XLSX and ODS"));
}
