# primateria-format-heic

Reads HEIC photos, as iPhones and other phones store them, for the [Primateria](https://github.com/renan-aalmeida/primateria) file converter. It does not write them. Pure Rust, no `unsafe`, no system codec.

## Patents: read this before you ship it

HEIC images are coded with HEVC (H.265), which is covered by patents that are still in force in many countries. Companies license them through pools such as Access Advance and Via LA, and some on their own. The MIT and Apache-2.0 licences of this crate are about its code: they give you no rights to those patents. Whether you need a licence depends on what you ship and where, so ask someone who knows the law there.

For that reason no other Primateria crate turns this one on by default. The `heic` feature does:

```sh
cargo install primateria-cli --features heic
```

```toml
primateria = { version = "0.2", features = ["heic"] }
```

## What it reads

- One image, or a grid of tiles as phones write it, in colour (4:2:0) or grey, 8 to 12 bits per sample. More than 8 bits come out as 8.
- Alpha, the ICC profile, EXIF, and how the photo is turned and cropped.
- BT.601, BT.709 and BT.2020 colour, full or limited range. A photo that names its colour space by number, without an ICC profile, comes out as if it were sRGB.

Left out without an error: thumbnails, depth maps, and the map that makes a photo brighter on HDR screens. The other images of a file with several are ignored.

`UnsupportedFeature`: HDR photos coded as PQ or HLG, 4:2:2 and 4:4:4 colour, overlays, premultiplied alpha, and images that are predicted from other images, as in bursts and Live Photos kept as sequences.
