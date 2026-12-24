//! The pictures a package is written with.

use std::collections::HashMap;

use primateria_core::{picture, Inline};

use crate::xml::attr;

/// A file in the package.
pub(crate) struct File {
    /// `1.png`, by its place among the files.
    pub(crate) name: String,
    /// What comes after `image/` in its media type.
    pub(crate) kind: &'static str,
    /// In pixels, where the file says it.
    pub(crate) size: Option<(u32, u32)>,
    pub(crate) bytes: Vec<u8>,
}

/// Each picture once, however often it is shown.
#[derive(Default)]
pub(crate) struct Media {
    pub(crate) files: Vec<File>,
    by_url: HashMap<String, usize>,
}

impl Media {
    /// The picture that `url` holds; `None` when it holds none of these kinds.
    pub(crate) fn add(&mut self, url: &str, kinds: &[&str]) -> Option<&File> {
        if let Some(&at) = self.by_url.get(url) {
            return self.files.get(at);
        }
        let bytes = picture::from_url(url)?;
        let kind = picture::kind(&bytes).filter(|kind| kinds.contains(kind))?;
        let extension = kind.trim_start_matches("x-").trim_end_matches("+xml");
        self.by_url.insert(url.to_owned(), self.files.len());
        self.files.push(File {
            name: format!("{}.{extension}", self.files.len() + 1),
            kind,
            size: picture::size(&bytes),
            bytes,
        });
        self.files.last()
    }
}

/// The kinds that Word and LibreOffice both show.
pub(crate) const KINDS: [&str; 5] = ["png", "jpeg", "gif", "x-emf", "x-wmf"];

/// The width and height that a document says a picture has, as in [`Inline::Image`].
pub(crate) type Size = (Option<u32>, Option<u32>);

/// The size in inches of a picture of `own` pixels, where there is room for `width`
/// inches: what its document says, 96 pixels an inch if nothing, or smaller to fit.
pub(crate) fn inches(own: Option<(u32, u32)>, said: Size, width: f64) -> (f64, f64) {
    let size = picture::shown(own.unwrap_or((96, 96)), said.0, said.1);
    picture::fit(size, 1.0 / 96.0, (width, 8.5))
}

/// The size that `cx` and `cy` say, in English metric units: 9525 a pixel.
pub(crate) fn extent(attrs: &str) -> Size {
    let side = |name| {
        let units: f64 = attr(attrs, name)?.parse().ok()?;
        Some((units / 9525.0).round() as u32).filter(|&side| side > 0)
    };
    (side("cx"), side("cy"))
}

/// Whether one of these attributes, which cut a side of a picture off, is not zero.
pub(crate) fn cropped(attrs: &str, sides: [&str; 4]) -> bool {
    let cut = |side| attr(attrs, side).is_some_and(|cut| cut.contains(|c| matches!(c, '1'..='9')));
    sides.into_iter().any(cut)
}

/// Whether `url` is a picture itself, and no address to link to.
pub(crate) fn is_data(url: &str) -> bool {
    url.starts_with("data:")
}

/// The text of a picture's description.
pub(crate) fn plain_text(alt: &[Inline]) -> String {
    let mut out = String::new();
    for inline in alt {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emphasis(inner) | Inline::Strong(inner) => out.push_str(&plain_text(inner)),
            Inline::Link { content, .. } => out.push_str(&plain_text(content)),
            Inline::Image { alt, .. } => out.push_str(&plain_text(alt)),
            _ => out.push(' '),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use primateria_core::{picture::each_image, DecodeContext, Decoder, Limits, Object};

    use super::*;
    use crate::{DocxDecoder, OdpDecoder, OdtDecoder, PptxDecoder};

    const GIF: &[u8] = b"GIF89a\x03\0\x02\0\0\0\0";

    /// A JPEG file that a turn to the right puts upright, up to its image data.
    fn on_its_side() -> Vec<u8> {
        let mut out = b"\xFF\xD8\xFF\xE1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
        out.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        out.extend(b"\xFF\xC0\0\x0B\x08\0\x07\x01\x04\x01\x01\x11\0\xFF\xDA\0\x02");
        out
    }

    /// What each picture's document says of its size. Files `a` is upright and `b` on
    /// its side.
    fn sizes(decoder: &dyn Decoder, parts: &[(&str, String)]) -> Vec<Size> {
        let mut package = vec![("m/a.gif", GIF.to_vec()), ("m/b.jpg", on_its_side())];
        package.extend(
            parts
                .iter()
                .map(|(name, part)| (*name, part.clone().into_bytes())),
        );
        let package = crate::zip::write(&package).unwrap();
        let limits = Limits::default();
        let read = decoder.decode(&package, &DecodeContext::new(&limits));
        let Object::Document(mut document) = read.unwrap() else {
            panic!()
        };
        let mut sizes = Vec::new();
        each_image(&mut document.blocks, &mut |image| {
            if let Inline::Image { width, height, .. } = image {
                sizes.push((*width, *height));
            }
            Ok(())
        })
        .unwrap();
        sizes
    }

    const RELS: &str = r#"<Relationships><Relationship Id="a" Type="x/image" Target="/m/a.gif"/>
<Relationship Id="b" Type="x/image" Target="/m/b.jpg"/></Relationships>"#;

    #[test]
    fn sizes_in_word_documents() {
        let drawing = |extent: &str, inside: &str| {
            format!("<w:drawing><wp:inline><wp:extent {extent}/><wp:docPr/>{inside}</wp:inline></w:drawing>")
        };
        let blip = |id: &str, crop: &str| {
            format!(r#"<pic:blipFill><a:blip r:embed="{id}"/>{crop}</pic:blipFill>"#)
        };
        let shape = |style: &str, crop: &str| {
            format!(
                r#"<w:pict><v:shape style="{style}"><v:imagedata r:id="a"{crop}/></v:shape></w:pict>"#
            )
        };
        let both = r#"cx="1905000" cy="952500""#;
        let runs = [
            drawing(both, &blip("a", "")),
            drawing(both, &blip("b", "")),
            drawing(both, &blip("a", r#"<a:srcRect l="0" r="0"/>"#)),
            drawing(both, &blip("a", r#"<a:srcRect l="2500"/>"#)),
            drawing(both, &format!("<wpg:wgp>{0}{0}</wpg:wgp>", blip("a", ""))),
            drawing(r#"cx="0" cy="-5""#, &blip("a", "")),
            shape("position:absolute; width:90pt;height:1in", ""),
            shape("width:90pt;height:1in", r#" croptop="0.1f""#),
            shape("", ""),
        ];
        let body = runs.concat();
        let document =
            format!("<w:document><w:body><w:p><w:r>{body}</w:r></w:p></w:body></w:document>");
        let parts = [
            ("word/document.xml", document),
            ("word/_rels/document.xml.rels", RELS.to_owned()),
        ];
        let (none, both) = ((None, None), (Some(200), Some(100)));
        let turned = (Some(100), Some(200));
        assert_eq!(
            sizes(&DocxDecoder, &parts),
            [
                both,
                turned,
                both,
                none,
                none,
                none,
                none,
                (Some(120), Some(96)),
                none,
                none
            ]
        );
    }

    #[test]
    fn sizes_on_slides() {
        let picture = |id: &str, crop: &str| {
            format!(
                r#"<p:pic><p:nvPicPr><p:cNvPr descr="d"/></p:nvPicPr><p:blipFill><a:blip r:embed="{id}"><a:extLst>
<a:ext uri="x"/></a:extLst></a:blip>{crop}</p:blipFill><p:spPr><a:xfrm><a:ext cx="952500" cy="476250"/></a:xfrm></p:spPr></p:pic>"#
            )
        };
        // Twice as wide, and no taller.
        let group = |inner: &str| {
            format!(
                r#"<p:grpSp><p:grpSpPr><a:xfrm><a:ext cx="1905000" cy="9525"/><a:chExt cx="952500" cy="9525"/></a:xfrm></p:grpSpPr>{inner}</p:grpSp>"#
            )
        };
        let a = picture("a", "");
        let shapes = [
            a.clone(),
            picture("b", ""),
            picture("a", r#"<a:srcRect b="1"/>"#),
            group(&(group(&a) + &a)),
            a,
            r#"<p:pic><p:blipFill><a:blip r:embed="a"/></p:blipFill><p:spPr/></p:pic>"#.to_owned(),
        ];
        let slide = format!(
            r#"<p:sld><p:spTree><p:grpSpPr><a:xfrm><a:ext cx="9525" cy="9525"/><a:chExt cx="1" cy="1"/></a:xfrm></p:grpSpPr>{}</p:spTree></p:sld>"#,
            shapes.concat()
        );
        let slides = r#"<Relationships><Relationship Id="s" Type="x/slide" Target="s.xml"/></Relationships>"#;
        let parts = [
            ("ppt/presentation.xml", r#"<p:sldId r:id="s"/>"#.to_owned()),
            ("ppt/_rels/presentation.xml.rels", slides.to_owned()),
            ("ppt/s.xml", slide),
            ("ppt/_rels/s.xml.rels", RELS.to_owned()),
        ];
        let both = |width, height| (Some(width), Some(height));
        assert_eq!(
            sizes(&PptxDecoder, &parts),
            [
                both(100, 50),
                both(50, 100),
                (None, None),
                both(400, 50),
                both(200, 50),
                both(100, 50),
                (None, None),
            ]
        );
    }

    #[test]
    fn sizes_in_opendocument() {
        let frame = |style: &str, file: &str| {
            format!(
                r#"<draw:frame draw:style-name="{style}" svg:width="2.54cm" svg:height="36pt"><draw:image xlink:href="m/{file}"/></draw:frame>"#
            )
        };
        let boxed = |inner: &str| {
            format!(
                r#"<draw:frame svg:width="9in"><draw:text-box><text:p>{inner}</text:p></draw:text-box></draw:frame>"#
            )
        };
        let frames = [
            frame("whole", "a.gif"),
            frame("", "b.jpg"),
            frame("cut", "a.gif"),
            frame("child", "a.gif"),
        ];
        let content = |body: &str| {
            format!(
                r#"<office:document-content><style:style style:name="whole" style:parent-style-name="cut">
<style:graphic-properties fo:clip="rect(0cm, 0cm, 0cm, 0cm)"/></style:style><style:style style:name="cut">
<style:graphic-properties fo:clip="rect(0cm, 0.2cm, 0cm, 0cm)"/></style:style>
<style:style style:name="child" style:parent-style-name="cut"/><office:body>{body}</office:body></office:document-content>"#
            )
        };
        let (none, both) = ((None, None), (Some(96), Some(48)));
        let turned = (Some(48), Some(96));
        let body = frames.concat() + &boxed(&frames[0]);
        let text = content(&format!(
            "<office:text><text:p>{body}</text:p></office:text>"
        ));
        assert_eq!(
            sizes(&OdtDecoder, &[("content.xml", text)]),
            [both, turned, none, none, both]
        );
        let slides = frames.concat();
        let slides =
            format!("<office:presentation><draw:page>{slides}</draw:page></office:presentation>");
        assert_eq!(
            sizes(&OdpDecoder, &[("content.xml", content(&slides))]),
            [both, turned, none, none]
        );
    }
}
