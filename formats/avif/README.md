# primateria-format-avif

Reads AVIF images for the [Primateria](https://github.com/renan-aalmeida/primateria) file converter. It does not write them. Pure Rust, no `unsafe`, no system codec.

## Patents: read this before you ship it

AVIF images are coded with AV1. The members of the Alliance for Open Media, which made it, license their patents on it free of charge. Others claim patents on it too: Sisvel and Access Advance sell licences for pools of them, and in March 2026 [Dolby sued Snap](https://www.techspot.com/news/111865-dolby-sues-snap-over-video-compression-patent-claims.html) over the use of AV1. The MIT and Apache-2.0 licences of this crate are about its code: they give you no rights to any patent. Whether you need a licence depends on what you ship and where, so ask someone who knows the law there.

For that reason no other Primateria crate turns this one on by default. The `avif` feature does:

```sh
cargo install primateria-cli --features avif
```

```toml
primateria = { version = "0.2", features = ["avif"] }
```

## What it reads

- One image, or a grid of tiles, in colour (4:2:0, 4:2:2 or 4:4:4) or grey, 8, 10 or 12 bits per sample, lossless included. More than 8 bits come out as 8. Of an animated AVIF, its main image.
- Alpha, also when the colours are multiplied with it, the ICC profile, EXIF, and how the image is turned and cropped.
- BT.601, BT.709 and BT.2020 colour and RGB, full or limited range. An image that names its colour space by number, without an ICC profile, comes out as if it were sRGB.
- Film grain, as the file asks for it.

Left out without an error: thumbnails, depth maps, and the map that makes an image brighter on HDR screens. The other images of a file with several are ignored.

`UnsupportedFeature`: HDR images coded as PQ or HLG, overlays, alpha of another size than the image, images in layers (progressive AVIF), images that are predicted from other images, and images at most 16 pixels wide that are to be upscaled, which other decoders do not agree on.
