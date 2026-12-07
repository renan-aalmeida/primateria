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
            )
            .register_encoder(
                midas_core::FormatId::Webp,
                Box::new(midas_format_webp::WebpEncoder),
            );
    }

    #[cfg(feature = "png")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Png,
                Box::new(midas_format_png::PngProbe),
            )
            .register_decoder(
                midas_core::FormatId::Png,
                Box::new(midas_format_png::PngDecoder),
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

    #[cfg(feature = "bmp")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Bmp,
                Box::new(midas_format_bmp::BmpProbe),
            )
            .register_decoder(
                midas_core::FormatId::Bmp,
                Box::new(midas_format_bmp::BmpDecoder),
            )
            .register_encoder(
                midas_core::FormatId::Bmp,
                Box::new(midas_format_bmp::BmpEncoder),
            );
    }

    #[cfg(feature = "gif")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Gif,
                Box::new(midas_format_gif::GifProbe),
            )
            .register_decoder(
                midas_core::FormatId::Gif,
                Box::new(midas_format_gif::GifDecoder),
            )
            .register_encoder(
                midas_core::FormatId::Gif,
                Box::new(midas_format_gif::GifEncoder),
            );
    }

    #[cfg(feature = "tiff")]
    {
        registry
            .register_probe(
                midas_core::FormatId::Tiff,
                Box::new(midas_format_tiff::TiffProbe),
            )
            .register_decoder(
                midas_core::FormatId::Tiff,
                Box::new(midas_format_tiff::TiffDecoder),
            )
            .register_encoder(
                midas_core::FormatId::Tiff,
                Box::new(midas_format_tiff::TiffEncoder),
            );
    }

    registry
}
