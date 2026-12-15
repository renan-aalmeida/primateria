#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum FormatId {
    Png,
    Webp,
    Jpeg,
    Bmp,
    Gif,
    Tiff,
    Ico,
    Pnm,
    Qoi,
    Tga,
}

impl FormatId {
    pub const ALL: &'static [FormatId] = &[
        FormatId::Png,
        FormatId::Webp,
        FormatId::Jpeg,
        FormatId::Bmp,
        FormatId::Gif,
        FormatId::Tiff,
        FormatId::Pnm,
    ];

    /// `"png" | "webp" | "jpeg" | "bmp" | "gif" | "tiff" | "ico" | "pnm" | "qoi" | "tga"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            FormatId::Png => "png",
            FormatId::Webp => "webp",
            FormatId::Jpeg => "jpeg",
            FormatId::Bmp => "bmp",
            FormatId::Gif => "gif",
            FormatId::Tiff => "tiff",
            FormatId::Ico => "ico",
            FormatId::Pnm => "pnm",
            FormatId::Qoi => "qoi",
            FormatId::Tga => "tga",
        }
    }

    /// Case-insensitive; also accepts `"jpg"` (= Jpeg), `"tif"` (= Tiff) and
    /// the Netpbm extensions `"pbm"`, `"pgm"`, `"ppm"`, `"pam"` (= Pnm).
    pub fn from_name(name: &str) -> Option<FormatId> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "png" => Some(FormatId::Png),
            "webp" => Some(FormatId::Webp),
            "jpeg" | "jpg" => Some(FormatId::Jpeg),
            "bmp" => Some(FormatId::Bmp),
            "gif" => Some(FormatId::Gif),
            "tiff" | "tif" => Some(FormatId::Tiff),
            "ico" => Some(FormatId::Ico),
            "pnm" | "pbm" | "pgm" | "ppm" | "pam" => Some(FormatId::Pnm),
            "qoi" => Some(FormatId::Qoi),
            "tga" => Some(FormatId::Tga),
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
        for netpbm in ["pbm", "pgm", "ppm", "pam"] {
            assert_eq!(FormatId::from_name(netpbm), Some(FormatId::Pnm));
        }
    }

    #[test]
    fn wave_three_names_roundtrip() {
        // Not in `ALL` until each format is registered by the facade.
        for id in [FormatId::Ico, FormatId::Pnm, FormatId::Qoi, FormatId::Tga] {
            assert_eq!(FormatId::from_name(id.as_str()), Some(id));
        }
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
