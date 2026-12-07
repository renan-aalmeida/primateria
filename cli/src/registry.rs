use midas_core::Registry;

pub(crate) fn build() -> Registry {
    let mut registry = Registry::new();

    #[cfg(feature = "webp")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Webp,
                Box::new(midas_format_webp::WebpProbe),
            )
            .register_decoder(
                midas_core::FormatId::Webp,
                Box::new(midas_format_webp::WebpDecoder),
            );
    }

    #[cfg(feature = "png")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Png,
                Box::new(midas_format_png::PngProbe),
            )
            .register_encoder(
                midas_core::FormatId::Png,
                Box::new(midas_format_png::PngEncoder),
            );
    }

    #[cfg(feature = "jpeg")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Jpeg,
                Box::new(midas_format_jpeg::JpegProbe),
            )
            .register_decoder(
                midas_core::FormatId::Jpeg,
                Box::new(midas_format_jpeg::JpegDecoder),
            )
            .register_encoder(
                midas_core::FormatId::Jpeg,
                Box::new(midas_format_jpeg::JpegEncoder),
            );
    }

    registry
}
