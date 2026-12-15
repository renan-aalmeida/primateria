#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum FormatId {
    Png,
    Webp,
    Jpeg,
    Bmp,
    Gif,
    Tiff,
}

impl FormatId {
    pub const ALL: &'static [FormatId] = &[
        FormatId::Png,
        FormatId::Webp,
        FormatId::Jpeg,
        FormatId::Bmp,
        FormatId::Gif,
        FormatId::Tiff,
    ];

    /// `"png" | "webp" | "jpeg" | "bmp" | "gif" | "tiff"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            FormatId::Png => "png",
            FormatId::Webp => "webp",
            FormatId::Jpeg => "jpeg",
            FormatId::Bmp => "bmp",
            FormatId::Gif => "gif",
            FormatId::Tiff => "tiff",
        }
    }

    /// Case-insensitive; also accepts `"jpg"` (= Jpeg) and `"tif"` (= Tiff).
    pub fn from_name(name: &str) -> Option<FormatId> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "png" => Some(FormatId::Png),
            "webp" => Some(FormatId::Webp),
            "jpeg" | "jpg" => Some(FormatId::Jpeg),
            "bmp" => Some(FormatId::Bmp),
            "gif" => Some(FormatId::Gif),
            "tiff" | "tif" => Some(FormatId::Tiff),
            _ => None,
        }
    }
}

impl std::fmt::Display for FormatId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_str_roundtrip() {
        for &id in FormatId::ALL {
            assert_eq!(FormatId::from_name(id.as_str()), Some(id));
        }
    }

    #[test]
    fn from_name_is_case_insensitive() {
        assert_eq!(FormatId::from_name("PNG"), Some(FormatId::Png));
        assert_eq!(FormatId::from_name("WebP"), Some(FormatId::Webp));
        assert_eq!(FormatId::from_name("TiFf"), Some(FormatId::Tiff));
    }

    #[test]
    fn from_name_accepts_short_aliases() {
        assert_eq!(FormatId::from_name("jpg"), Some(FormatId::Jpeg));
        assert_eq!(FormatId::from_name("tif"), Some(FormatId::Tiff));
    }

    #[test]
    fn from_name_rejects_unknown() {
        assert_eq!(FormatId::from_name("xyz"), None);
        assert_eq!(FormatId::from_name(""), None);
        assert_eq!(FormatId::from_name("png "), None);
    }

    #[test]
    fn display_matches_as_str() {
        assert_eq!(format!("{}", FormatId::Png), "png");
    }
}
