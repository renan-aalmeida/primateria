#!/usr/bin/env bash
# Regenerates the .heic files of formats/heic/tests/fixtures, and the pixels of
# each (.raw) as ffmpeg's zimg makes them from the same pictures. Made with
# ffmpeg 6.0 (gyan.dev full build, x265 3.5) on Windows and Python 3.13. Tests
# read the committed files and never run ffmpeg.
#
# The hevc-*.hevc files are not made here: see tests/fixtures/README.md.
set -euo pipefail
cd "$(dirname "$0")/tests/fixtures"
trap 'rm -f single.hevc gray.hevc gray-full.hevc bt709.hevc bt2020-10.hevc tile-?.hevc' EXIT

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# hevc <output> <source> <pixel format> <x265 options>
hevc() {
    ff -f lavfi -i "$2" -frames:v 1 -pix_fmt "$3" -c:v libx265 \
        -x265-params "log-level=none:info=0:keyint=1:pools=1:frame-threads=1:$4" -f hevc "$1"
}
detail="geq=r='128+100*sin(X/3)*cos(Y/5)':g='X*3+20*random(1)':b='255-Y*4'"
hevc single.hevc "color=black:s=70x50,format=gbrp,$detail" yuv420p crf=12
hevc bt709.hevc "color=black:s=70x50,format=gbrp,$detail" yuv420p crf=20
hevc bt2020-10.hevc "color=black:s=70x50,format=gbrp,$detail" yuv420p10le crf=20
hevc gray.hevc "color=black:s=70x50,format=gray,geq=lum='X*3+Y'" gray crf=20
hevc gray-full.hevc "color=black:s=70x50,format=gray,geq=lum='255-X*3-Y'" gray crf=20:range=full
picture="color=black:s=192x128,format=gbrp,geq=r='X*4/3':g='Y*2':b='128+100*sin((X+Y)/6)'"
for at in 0 1 2 3 4 5; do
    hevc "tile-$at.hevc" "$picture,crop=64:64:$((at % 3 * 64)):$((at / 3 * 64))" yuv420p crf=16:range=full
done

python ../../heif.py .

# as <range> <matrix>: a filter that turns samples into full-range RGB, with
# chroma interpolated in lines and no dithering.
as() {
    echo "setparams=range=$1:color_primaries=bt709:color_trc=bt709,zscale=rangein=$1:matrixin=$2:chromalin=left:filter=bilinear:matrix=gbr:range=full:dither=none:primariesin=709:primaries=709:transferin=709:transfer=709,format=gbrp"
}
grey() { echo "zscale=rangein=$1:range=full:dither=none,format=gray"; }
# raw <output> <pixel format> <filter> <stream>...
raw() {
    local out=$1 format=$2 filter=$3 inputs=(); shift 3
    for stream in "$@"; do inputs+=(-flags unaligned -f hevc -i "$stream"); done
    ff "${inputs[@]}" -filter_complex "$filter" -frames:v 1 -f rawvideo -pix_fmt "$format" "$out.raw"
}
raw heic-single rgb24 "$(as limited 470bg)" single.hevc
raw heic-cropped rgb24 "$(as limited 470bg),crop=40:30:11:5" single.hevc
raw heic-10-bit rgb24 "$(as full 2020_ncl)" bt2020-10.hevc
raw heic-gray gray "$(grey limited)" gray.hevc
raw heic-alpha rgba "[0]$(as limited 709)[a];[a][1]alphamerge" bt709.hevc gray.hevc
# As RGBA, since ffmpeg changes the alpha of some pixels by 1 on the way to ya8.
raw heic-gray-alpha rgba "[0]$(grey full),format=gbrp[a];[a][1]alphamerge" gray-full.hevc gray.hevc
stack="[0][1][2][3][4][5]xstack=inputs=6:layout=0_0|w0_0|w0+w1_0|0_h0|w0_h0|w0+w1_h0"
raw heic-grid rgb24 "$stack,$(as full 470bg),crop=149:99:0:0" tile-?.hevc
cp heic-grid.raw heic-long-boxes.raw
