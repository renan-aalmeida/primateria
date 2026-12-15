pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("unsupported format")]
    UnsupportedFormat,
    #[error("unsupported feature: {0}")]
    UnsupportedFeature(&'static str),
    #[error("corrupt data: {0}")]
    Corrupt(&'static str),
    #[error("limit exceeded: {0}")]
    LimitExceeded(&'static str),
    #[error("invalid option: {0}")]
    InvalidOption(&'static str),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_unsupported_feature() {
        assert_eq!(
            Error::UnsupportedFeature("webp: lossy VP8").to_string(),
            "unsupported feature: webp: lossy VP8"
        );
    }

    #[test]
    fn display_invalid_option() {
        assert_eq!(
            Error::InvalidOption("quality must be 1..=100").to_string(),
            "invalid option: quality must be 1..=100"
        );
    }

    #[test]
    fn display_corrupt() {
        assert_eq!(Error::Corrupt("x").to_string(), "corrupt data: x");
    }

    #[test]
    fn from_io_error() {
        let err = Error::from(std::io::Error::new(std::io::ErrorKind::NotFound, "nope"));
        assert!(matches!(err, Error::Io(_)));
        assert!(err.to_string().starts_with("i/o error: "));
    }
}
