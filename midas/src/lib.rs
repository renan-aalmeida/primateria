#![deny(unsafe_code)]
//! Midas facade: the `midas-core` API plus a registry with the default format set.

pub use midas_core::{
    apply_orientation, exif, ColorSpace, Confidence, DecodeContext, Decoder, EncodeOptions,
    Encoder, Error, FormatId, Image, ImageBuffer, Limits, Metadata, Object, PixelFormat, Probe,
    Registry, Result,
};

/// Builds a `Registry` containing every format compiled into this build.
///
/// With default features that is every format: PNG, WebP, JPEG, BMP, GIF, TIFF
/// and PNM.
/// With no format features it is empty and every `convert` returns
/// `Error::UnsupportedFormat`.
pub fn registry() -> Registry {
    // Unused when no format feature is enabled.
    #[allow(unused_mut)]
    let mut registry = Registry::new();

    #[cfg(feature = "png")]
    {
        registry
            .register_probe(FormatId::Png, Box::new(midas_format_png::PngProbe))
            .register_decoder(FormatId::Png, Box::new(midas_format_png::PngDecoder))
            .register_encoder(FormatId::Png, Box::new(midas_format_png::PngEncoder));
    }

    #[cfg(feature = "webp")]
    {
        registry
            .register_probe(FormatId::Webp, Box::new(midas_format_webp::WebpProbe))
            .register_decoder(FormatId::Webp, Box::new(midas_format_webp::WebpDecoder))
            .register_encoder(FormatId::Webp, Box::new(midas_format_webp::WebpEncoder));
    }

    #[cfg(feature = "jpeg")]
    {
        registry
            .register_probe(FormatId::Jpeg, Box::new(midas_format_jpeg::JpegProbe))
            .register_decoder(FormatId::Jpeg, Box::new(midas_format_jpeg::JpegDecoder))
            .register_encoder(FormatId::Jpeg, Box::new(midas_format_jpeg::JpegEncoder));
    }

    #[cfg(feature = "bmp")]
    {
        registry
            .register_probe(FormatId::Bmp, Box::new(midas_format_bmp::BmpProbe))
            .register_decoder(FormatId::Bmp, Box::new(midas_format_bmp::BmpDecoder))
            .register_encoder(FormatId::Bmp, Box::new(midas_format_bmp::BmpEncoder));
    }

    #[cfg(feature = "gif")]
    {
        registry
            .register_probe(FormatId::Gif, Box::new(midas_format_gif::GifProbe))
            .register_decoder(FormatId::Gif, Box::new(midas_format_gif::GifDecoder))
            .register_encoder(FormatId::Gif, Box::new(midas_format_gif::GifEncoder));
    }

    #[cfg(feature = "tiff")]
    {
        registry
            .register_probe(FormatId::Tiff, Box::new(midas_format_tiff::TiffProbe))
            .register_decoder(FormatId::Tiff, Box::new(midas_format_tiff::TiffDecoder))
            .register_encoder(FormatId::Tiff, Box::new(midas_format_tiff::TiffEncoder));
    }

    #[cfg(feature = "pnm")]
    {
        registry
            .register_probe(FormatId::Pnm, Box::new(midas_format_pnm::PnmProbe))
            .register_decoder(FormatId::Pnm, Box::new(midas_format_pnm::PnmDecoder))
            .register_encoder(FormatId::Pnm, Box::new(midas_format_pnm::PnmEncoder));
    }

    registry
}
