//! Whole files. The PNG next to each fixture is what Chrome 159 draws:
//! `drawImage` of the SVG on a canvas of its size.

use primateria_core::{
    Confidence, Error, FormatId, Image, Limits, Object, PixelFormat, Probe, Registry, Result,
};
use primateria_format_png::PngDecoder;
use primateria_format_svg::{SvgDecoder, SvgProbe};

fn decode_with(text: &[u8], limits: &Limits) -> Result<Image> {
    let mut registry = Registry::new();
    registry
        .register_decoder(FormatId::Svg, Box::new(SvgDecoder))
        .register_decoder(FormatId::Png, Box::new(PngDecoder));
    match registry.decode_from(text, FormatId::Svg, limits)? {
        Object::Image(image) => Ok(image),
        other => panic!("{other:?}"),
    }
}

fn decode(text: &str) -> Result<Image> {
    decode_with(text.as_bytes(), &Limits::default())
}

/// A 20 × 10 image with `body` in it.
fn draw(body: &str) -> Result<Image> {
    decode(&format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         width='20' height='10'>{body}</svg>"
    ))
}

fn pixel(image: &Image, x: usize, y: usize) -> [u8; 4] {
    let at = (y * image.buffer.width as usize + x) * 4;
    image.buffer.data[at..at + 4].try_into().unwrap()
}

/// Mean difference per channel, premultiplied, in levels of 255.
fn difference(ours: &Image, theirs: &Image) -> f64 {
    let theirs = theirs.buffer.to_format(PixelFormat::Rgba8).unwrap();
    assert_eq!(
        (ours.buffer.width, ours.buffer.height),
        (theirs.width, theirs.height)
    );
    let premultiplied = |data: &[u8]| -> Vec<f64> {
        let pixels = data.chunks_exact(4);
        pixels
            .flat_map(|p| {
                let alpha = f64::from(p[3]);
                [p[0], p[1], p[2], 255].map(|c| f64::from(c) * alpha / 255.0)
            })
            .collect()
    };
    let (a, b) = (
        premultiplied(&ours.buffer.data),
        premultiplied(&theirs.data),
    );
    a.iter().zip(&b).map(|(a, b)| (a - b).abs()).sum::<f64>() / a.len() as f64
}

#[test]
fn fixtures_look_as_in_chrome() {
    for (name, svg, png) in [
        (
            "shapes",
            &include_bytes!("fixtures/svg-shapes.svg")[..],
            &include_bytes!("fixtures/svg-shapes-chrome.png")[..],
        ),
        (
            "strokes",
            include_bytes!("fixtures/svg-strokes.svg"),
            include_bytes!("fixtures/svg-strokes-chrome.png"),
        ),
        (
            "gradients",
            include_bytes!("fixtures/svg-gradients.svg"),
            include_bytes!("fixtures/svg-gradients-chrome.png"),
        ),
        (
            "structure",
            include_bytes!("fixtures/svg-structure.svg"),
            include_bytes!("fixtures/svg-structure-chrome.png"),
        ),
        (
            "clips",
            include_bytes!("fixtures/svg-clips.svg"),
            include_bytes!("fixtures/svg-clips-chrome.png"),
        ),
        (
            "images",
            include_bytes!("fixtures/svg-images.svg"),
            include_bytes!("fixtures/svg-images-chrome.png"),
        ),
    ] {
        let mut registry = Registry::new();
        registry.register_decoder(FormatId::Png, Box::new(PngDecoder));
        let limits = Limits::default();
        let Object::Image(theirs) = registry.decode_from(png, FormatId::Png, &limits).unwrap()
        else {
            panic!()
        };
        let difference = difference(&decode_with(svg, &limits).unwrap(), &theirs);
        println!("{name}: {difference:.2}");
        assert!(difference < 1.0, "{name}: {difference}");
    }
}

#[test]
fn the_size_of_the_image() {
    for (attrs, size) in [
        ("width='30' height='20'", (30, 20)),
        ("width='1in' height='10mm'", (96, 38)),
        ("viewBox='0 0 48 24'", (48, 24)),
        ("viewBox='0 0 48 24' width='96'", (96, 48)),
        ("viewBox='0 0 48 24' height='6'", (12, 6)),
        ("viewBox='0 0 48 24' width='100%' height='100%'", (48, 24)),
        ("viewBox='0 0 .1 .1'", (1, 1)),
        ("", (300, 150)),
    ] {
        let svg = format!("<svg {attrs}><rect width='100%' height='100%' fill='red'/></svg>");
        let image = decode(&svg).unwrap();
        assert_eq!((image.buffer.width, image.buffer.height), size, "{attrs}");
        let corner = pixel(&image, size.0 as usize - 1, size.1 as usize - 1);
        assert_eq!(corner, [255, 0, 0, 255], "{attrs}");
    }
}

#[test]
fn what_is_not_drawn_on_is_transparent() {
    let image = draw("<rect width='10' height='10' fill='#0f08'/>").unwrap();
    assert_eq!(pixel(&image, 5, 5), [0, 255, 0, 136]);
    assert_eq!(pixel(&image, 15, 5), [0; 4]);
    let image = decode("<svg width='4' height='4' style='background: #fff'/>").unwrap();
    assert_eq!(pixel(&image, 0, 0), [255; 4]);
}

#[test]
fn what_is_missing_is_an_error() {
    for (body, what) in [
        ("<text>hi</text>", "svg: text"),
        ("<text><tspan>hi</tspan></text>", "svg: text"),
        ("<filter id='f'/><g filter='url(#f)'/>", "svg: filter"),
        ("<g style='filter: blur(2px)'/>", "svg: filter"),
        (
            "<pattern id='p'/><rect width='9' height='9' fill='url(#p)'/>",
            "svg: pattern",
        ),
        (
            "<marker id='m'/><path d='M0 0h9' marker-end='url(#m)'/>",
            "svg: marker",
        ),
        ("<g style='mix-blend-mode: multiply'/>", "svg: blend mode"),
        ("<foreignObject/>", "svg: embedded HTML"),
        (
            "<image width='9' height='9' xlink:href='http://a/b.png'/>",
            "svg: linked image",
        ),
        ("<script>draw()</script>", "svg: script"),
        (
            "<g style='clip-path: circle(5px)'/>",
            "svg: CSS clip-path shape",
        ),
    ] {
        match draw(body) {
            Err(Error::UnsupportedFeature(found)) => assert_eq!(found, what),
            other => panic!("{body}: {other:?}"),
        }
    }
    // What is never drawn does not matter.
    for body in [
        "<defs><text>hi</text></defs>",
        "<g display='none'><text>hi</text></g>",
        "<g filter='url(#none)'/>",
        "<switch><foreignObject requiredExtensions='x'/><g/></switch>",
    ] {
        draw(body).unwrap_or_else(|error| panic!("{body}: {error}"));
    }
}

#[test]
fn references_to_themselves_and_empty_clips() {
    for body in [
        "<g id='a'><use href='#a'/></g>",
        "<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/></g>",
        "<clipPath id='a' clip-path='url(#a)'/><rect clip-path='url(#a)' width='9' height='9'/>",
        "<mask id='a'><g mask='url(#a)'/></mask><rect mask='url(#a)' width='9' height='9'/>",
        "<linearGradient id='a' href='#a'/><rect fill='url(#a)' width='9' height='9'/>",
        // The clip is past the right border, and the group past the clip.
        "<clipPath id='a'><path d='M50 0h9v9z'/></clipPath><g clip-path='url(#a)'>\
         <g opacity='.5' clip-path='url(#a)'><rect width='99' height='9'/></g></g>",
    ] {
        let image = draw(body).unwrap_or_else(|error| panic!("{body}: {error}"));
        assert!(image.buffer.data.iter().all(|&b| b == 0), "{body}");
    }
}

#[test]
fn limits() {
    let limit = |text: &str, limits: &Limits| match decode_with(text.as_bytes(), limits) {
        Err(Error::LimitExceeded(what)) => what,
        other => panic!("{other:?}"),
    };
    let default = Limits::default();
    let wide = "<svg width='99999' height='1'/>";
    assert_eq!(limit(wide, &default), "dimension");
    let deep = format!("<svg>{}{}</svg>", "<g>".repeat(200), "</g>".repeat(200));
    assert_eq!(limit(&deep, &default), "data depth");
    // Each group draws the one before it ten times.
    let mut bomb = "<svg width='9' height='9'><defs><path id='a0' d='M0 0h9v9z'/>".to_owned();
    for i in 0..12 {
        let uses = format!("<use href='#a{i}'/>").repeat(10);
        bomb += &format!("<g id='a{}'>{uses}</g>", i + 1);
    }
    bomb += "</defs><use href='#a12'/></svg>";
    let small = Limits {
        max_pixels: 100,
        ..default
    };
    assert_eq!(limit(&bomb, &small), "svg: work");
}

#[test]
fn malformed() {
    for text in ["", "<svg", "<html/>", "<svg><g></svg>x</g>", "\u{0}"] {
        let error = decode(text).unwrap_err();
        assert!(matches!(error, Error::Corrupt(_)), "{text}: {error}");
    }
}

#[test]
fn probe() {
    let certain = |text: &str| SvgProbe.probe(text.as_bytes()) == Confidence::Certain;
    assert!(certain("<svg>"));
    assert!(certain(
        "\u{feff} <?xml version='1.0'?>\n<!-- x --><!DOCTYPE svg><svg\nwidth='1'"
    ));
    assert!(certain(
        "<!DOCTYPE svg [ <!ENTITY a 'b'> ]><svg:svg xmlns:svg='x'>"
    ));
    for text in [
        "",
        "<html><svg/></html>",
        "<svgz/>",
        "svg",
        "<?xml",
        "<!-- <svg/> -->",
    ] {
        assert_eq!(SvgProbe.probe(text.as_bytes()), Confidence::No, "{text}");
    }
}
