//! Pictures inside of documents, from format to format: a target gets kinds of
//! picture that its readers show, and upright.

#![cfg(all(
    feature = "png",
    feature = "jpeg",
    feature = "webp",
    feature = "svg",
    feature = "html",
    feature = "docx",
    feature = "odt",
    feature = "epub",
    feature = "rtf",
    feature = "pdf",
    feature = "markdown"
))]

use primateria::{registry, Block, Class, Error, FormatId, Inline, Limits, Object};
use primateria_core::picture::{each_image, from_url, kind, to_url, Jpeg};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

/// A 64x48 JPEG file that is to be shown turned a quarter.
fn turned() -> Vec<u8> {
    let jpeg = fixture("jpeg-progressive-444.jpg");
    let mut exif = b"\xFF\xE1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
    exif.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    [&jpeg[..2], &exif, &jpeg[2..]].concat()
}

const SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"30\" height=\"20\">\
    <rect width=\"30\" height=\"20\" fill=\"#c00\"/></svg>";

fn page(pictures: &[Vec<u8>]) -> Vec<u8> {
    let mut page = String::from("<html><body>");
    for picture in pictures {
        let url = to_url(picture).unwrap();
        page += &format!("<p>A <img src=\"{url}\" alt=\"cat\"> here.</p>");
    }
    page.into_bytes()
}

/// The pictures of a file, and what of the text is not in them.
fn pictures(file: &[u8], format: FormatId) -> (Vec<Vec<u8>>, String) {
    let object = registry().decode_from(file, format, &Limits::default());
    let Object::Document(mut document) = object.unwrap() else {
        panic!("not a document");
    };
    let mut found = Vec::new();
    each_image(&mut document.blocks, &mut |inline| {
        if let Inline::Image { url, alt, .. } = inline {
            found.push(from_url(url).unwrap());
            assert_eq!(*alt, [Inline::Text("cat".to_owned())]);
        }
        Ok(())
    })
    .unwrap();
    let text = document.blocks.iter().flat_map(|block| match block {
        Block::Paragraph(content) => content.clone(),
        block => panic!("{block:?}"),
    });
    let text = text.filter_map(|inline| match inline {
        Inline::Text(text) => Some(text),
        _ => None,
    });
    (found, text.collect())
}

fn kinds(pictures: &[Vec<u8>]) -> Vec<&'static str> {
    pictures.iter().map(|p| kind(p).unwrap()).collect()
}

#[test]
fn each_target_gets_pictures_it_can_show() {
    let source = [
        fixture("png-rgba8.png"),
        fixture("photo-like-q90.jpg"),
        turned(),
        fixture("gif87a-static.gif"),
        fixture("lossless.webp"),
        SVG.to_vec(),
    ];
    let page = page(&source);
    for to in [FormatId::Docx, FormatId::Odt] {
        let (found, text) = pictures(&registry().convert(&page, to).unwrap(), to);
        assert_eq!(kinds(&found), ["png", "jpeg", "jpeg", "gif", "png", "png"]);
        assert_eq!(text, "A  here.".repeat(6));
        // What needs no change is left alone.
        assert_eq!((&found[..2], &found[3]), (&source[..2], &source[3]));
        let before = Jpeg::read(&source[2]).unwrap();
        let after = Jpeg::read(&found[2]).unwrap();
        assert_eq!(
            (before.orientation, before.width, before.height),
            (6, 64, 48)
        );
        assert_eq!((after.orientation, after.width, after.height), (1, 48, 64));
    }
    for to in [FormatId::Epub, FormatId::Html, FormatId::Markdown] {
        let (found, _) = pictures(&registry().convert(&page, to).unwrap(), to);
        assert_eq!(found, source, "{to}");
    }
    let rtf = registry().convert(&page, FormatId::Rtf).unwrap();
    let rtf = String::from_utf8(rtf).unwrap();
    assert_eq!(rtf.matches("\\pngblip").count(), 4);
    assert_eq!(rtf.matches("\\jpegblip").count(), 2);
    let pdf = registry().convert(&page, FormatId::Pdf).unwrap();
    let pdf = String::from_utf8_lossy(&pdf);
    // The PNG and the drawing have transparency, which is a picture of its own.
    assert!(pdf.matches("/Subtype /Image").count() >= 7);
    assert_eq!(pdf.matches("/DCTDecode").count(), 2);
}

#[test]
fn a_picture_that_does_not_decode_is_its_description() {
    let mut damaged = fixture("lossless.webp");
    damaged.truncate(40);
    let page = page(&[damaged]);
    for to in [FormatId::Docx, FormatId::Odt] {
        let (found, text) = pictures(&registry().convert(&page, to).unwrap(), to);
        assert_eq!((found.len(), text.as_str()), (0, "A cat here."));
    }
}

#[test]
fn pictures_to_convert_are_limited_together() {
    let limits = Limits {
        max_pixels: 64 * 48,
        ..Limits::default()
    };
    let convert = |count| {
        let page = page(&vec![fixture("lossless.webp"); count]);
        let options = primateria::EncodeOptions::default();
        registry().convert_with(&page, FormatId::Docx, &limits, &options)
    };
    assert!(convert(16).is_ok());
    assert!(matches!(convert(17), Err(Error::LimitExceeded("pixels"))));
}

#[test]
fn an_image_becomes_a_page() {
    let jpeg = turned();
    let pdf = registry().convert(&jpeg, FormatId::Pdf).unwrap();
    // The file itself, turned as EXIF says: 48 wide and 64 high.
    assert!(pdf.windows(jpeg.len()).any(|bytes| bytes == jpeg));
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("q 0 -48 36 0 279.64 444.94 cm /I0 Do Q"));

    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/corpus/ok");
    let mut images = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        let hint = path
            .extension()
            .and_then(|e| FormatId::from_name(e.to_str()?));
        let from = registry().detect(&bytes, hint).unwrap();
        if from.class() != Class::Image {
            continue;
        }
        images += 1;
        let limits = Limits::default();
        let image = registry().decode_from(&bytes, from, &limits).unwrap();
        let buffer = &image.as_image().unwrap().buffer;
        let (width, height) = (buffer.width, buffer.height);
        let size = format!("/Width {width} /Height {height} ");
        let turned = format!("/Width {height} /Height {width} ");
        let options = primateria::EncodeOptions::default();
        let pdf = registry().convert_from(&bytes, from, FormatId::Pdf, &limits, &options);
        let pdf = pdf.unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains(&size) || text.contains(&turned), "{path:?}");
        assert!(text.contains(" cm /I0 Do Q"), "{path:?}");
    }
    assert!(images > 40);
}

#[test]
fn other_classes_still_do_not_mix() {
    let png = fixture("png-rgba8.png");
    for to in [FormatId::Docx, FormatId::Html, FormatId::Markdown] {
        let error = registry().convert(&png, to).unwrap_err();
        assert!(matches!(error, Error::ClassMismatch { .. }), "{to}");
    }
    let page = page(&[png]);
    let error = registry().convert(&page, FormatId::Png).unwrap_err();
    assert!(matches!(error, Error::ClassMismatch { .. }));
}
