#!/usr/bin/env bash
# Regenerates the synthetic corpus in tests/corpus/{ok,unsupported}.
# Needs ffmpeg with libwebp on PATH and a Rust toolchain (files are classified
# by running `midas convert x.png`). Not run in CI: the files are committed.
# Every image comes from ffmpeg's lavfi testsrc2, so there are no licensing concerns.
set -euo pipefail
cd "$(dirname "$0")"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# gen <file> <WxH> <vf> [encoder args...]
gen() {
  local out=$1 size=$2 vf=$3
  shift 3
  ffmpeg -v error -y -f lavfi -i "testsrc2=size=$size:rate=10" -vf "$vf" -frames:v "${FRAMES:-1}" "$@" "$stage/$out"
}
A='format=rgba,colorchannelmixer=aa=0.5'

# PNG
gen png-rgb8.png 64x48 format=rgb24 -pix_fmt rgb24
gen png-rgba8.png 64x48 "$A" -pix_fmt rgba
gen png-gray8.png 64x48 format=gray -pix_fmt gray
gen png-gray-alpha8.png 64x48 "$A" -pix_fmt ya8
gen png-pal8.png 64x48 format=pal8 -pix_fmt pal8
gen png-rgb16.png 63x47 format=rgb48be -pix_fmt rgb48be
gen png-gray16.png 64x48 format=gray16be -pix_fmt gray16be
gen png-rgba16.png 64x48 "$A" -pix_fmt rgba64be
gen png-mono1.png 64x48 format=monob -pix_fmt monob
# JPEG baseline
gen jpeg-420.jpg 64x48 format=yuvj420p -pix_fmt yuvj420p
gen jpeg-422.jpg 63x47 format=yuvj422p -pix_fmt yuvj422p
gen jpeg-444.jpg 64x48 format=yuvj444p -pix_fmt yuvj444p
gen jpeg-gray.jpg 64x48 format=gray -pix_fmt gray
# WebP
gen webp-lossless.webp 64x48 format=rgb24 -c:v libwebp -lossless 1
gen webp-lossless-alpha.webp 63x47 "$A" -c:v libwebp -lossless 1 -pix_fmt rgba
gen webp-lossy.webp 64x48 format=yuv420p -c:v libwebp -lossless 0
gen webp-lossy-alpha.webp 64x48 "$A" -c:v libwebp -lossless 0 -pix_fmt yuva420p
# GIF
gen gif-static.gif 64x48 format=rgb24
FRAMES=5 gen gif-animated.gif 32x24 format=rgb24 -loop 0
# BMP
gen bmp-rgb24.bmp 64x48 format=bgr24 -pix_fmt bgr24
gen bmp-bgra.bmp 64x48 "$A" -pix_fmt bgra
gen bmp-pal8.bmp 63x47 format=pal8 -pix_fmt pal8
# TIFF
gen tiff-rgb-none.tif 64x48 format=rgb24 -pix_fmt rgb24 -compression_algo raw
gen tiff-rgb-lzw.tif 64x48 format=rgb24 -pix_fmt rgb24 -compression_algo lzw
gen tiff-rgb-deflate.tif 63x47 format=rgb24 -pix_fmt rgb24 -compression_algo deflate
gen tiff-rgb-packbits.tif 64x48 format=rgb24 -pix_fmt rgb24 -compression_algo packbits
gen tiff-ycbcr.tif 64x48 format=yuv420p -pix_fmt yuv420p
gen tiff-rgb16.tif 64x48 format=rgb48le -pix_fmt rgb48le
gen tiff-gray8.tif 64x48 format=gray -pix_fmt gray
# PNM
gen pnm-p6.ppm 64x48 format=rgb24 -pix_fmt rgb24
gen pnm-p6-16.ppm 63x47 format=rgb48be -pix_fmt rgb48be
gen pnm-p5.pgm 64x48 format=gray -pix_fmt gray
gen pnm-p4.pbm 64x48 format=monob -pix_fmt monob
gen pnm-pam-rgba.pam 64x48 "$A" -pix_fmt rgba
# ICO
gen ico-png.ico 32x32 "$A" -c:v png -pix_fmt rgba
gen ico-bmp.ico 32x32 "$A" -c:v bmp -pix_fmt bgra
# QOI
gen qoi-rgb.qoi 64x48 format=rgb24 -pix_fmt rgb24
gen qoi-rgba.qoi 64x48 "$A" -pix_fmt rgba
# TGA (ffmpeg compresses TGA unless told otherwise)
gen tga-bgr24.tga 64x48 format=bgr24 -pix_fmt bgr24 -rle 0
gen tga-bgra.tga 64x48 "$A" -pix_fmt bgra -rle 0
gen tga-gray.tga 64x48 format=gray -pix_fmt gray -rle 0
gen tga-pal8.tga 64x48 format=pal8 -pix_fmt pal8 -rle 0
gen tga-rle.tga 64x48 format=bgr24 -pix_fmt bgr24 -rle 1

# Classify by running the converter: ok/ if it converts to PNG, unsupported/ if
# the error is UnsupportedFeature. Anything else is a bug: stop and report it.
cargo build -q -p midas-cli
bin=../../target/debug/midas
rm -rf ok unsupported
mkdir ok unsupported
for f in "$stage"/*; do
  if err=$("$bin" convert "$f" "$stage/out.png" 2>&1); then
    cp "$f" ok/
  elif [[ $err == *"unsupported feature"* ]]; then
    cp "$f" unsupported/
  else
    echo "BUG: $(basename "$f"): $err" >&2
  fi
done
