//! The pictures a package is written with.

use std::collections::HashMap;

use primateria_core::{picture, Inline};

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

/// The size in inches of a picture where there is room for `width` inches: 96
/// pixels an inch, or smaller to fit.
pub(crate) fn inches(size: Option<(u32, u32)>, width: f64) -> (f64, f64) {
    picture::fit(size.unwrap_or((96, 96)), 1.0 / 96.0, (width, 8.5))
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
