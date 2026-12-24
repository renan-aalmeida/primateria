#!/usr/bin/env bash
# Regenerates the files of formats/avif/tests/fixtures: the .avif files, and the
# pixels of each (.raw) as ffmpeg's zimg makes them from the same pictures. Made
# with ffmpeg 6.0 (gyan.dev full build, libaom 3.6, SVT-AV1 1.4, dav1d 1.1) on
# Windows and Python 3.13. Tests read the committed files and never run ffmpeg.
#
# The av1-*.obu files are not made here: see tests/fixtures/README.md.
set -euo pipefail
cd "$(dirname "$0")/tests/fixtures"
streams="single gray gray-full bt709 bt2020-10 422 444 rgb corner two tile-0 tile-1 tile-2 tile-3 tile-4 tile-5"
trap 'for name in $streams; do rm -f "$name.obu"; done' EXIT

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# av1 <output> <source> <pixel format> <libaom options>...
av1() {
    local out=$1 source=$2 format=$3; shift 3
    ff -f lavfi -i "$source" -frames:v 1 -pix_fmt "$format" -c:v libaom-av1 -still-picture 1 \
        -cpu-used 4 "$@" -f obu "$out.obu"
}
detail="geq=r='128+100*sin(X/3)*cos(Y/5)':g='X*3+20*random(1)':b='255-Y*4'"
picture="color=black:s=70x50,format=gbrp,$detail"
av1 single "$picture" yuv420p -crf 12
av1 corner "$picture" yuv420p -crf 12 -bsf:v av1_metadata=chroma_sample_position=colocated
av1 bt709 "$picture" yuv420p -crf 20
av1 bt2020-10 "$picture" yuv420p10le -crf 20
av1 422 "$picture" yuv422p12le -crf 20
av1 444 "$picture" yuv444p -crf 20
av1 rgb "$picture" gbrp -crf 0
av1 gray "color=black:s=70x50,format=gray,geq=lum='X*3+Y'" gray -crf 20
av1 gray-full "color=black:s=70x50,format=gray,geq=lum='255-X*3-Y'" gray -crf 20 -color_range pc
tiles="color=black:s=192x128,format=gbrp,geq=r='X*4/3':g='Y*2':b='128+100*sin((X+Y)/6)'"
for at in 0 1 2 3 4 5; do
    av1 "tile-$at" "$tiles,crop=64:64:$((at % 3 * 64)):$((at / 3 * 64))" yuv420p -crf 16 -color_range pc
done
cat single.obu single.obu > two.obu

python ../../files.py .
# These are as ffmpeg writes them.
ff -flags unaligned -f obu -i single.obu -c copy avif-single.avif
ff -f lavfi -i "testsrc2=s=70x50:r=2" -frames:v 3 -pix_fmt yuv420p -c:v libaom-av1 -cpu-used 4 -crf 30 avif-animated.avif

# as <range> <matrix>: a filter that turns samples into full-range RGB, with
# chroma interpolated in lines and no dithering.
as() {
    echo "setparams=range=$1:color_primaries=bt709:color_trc=bt709,zscale=rangein=$1:matrixin=$2:chromalin=${3-left}:filter=bilinear:matrix=gbr:range=full:dither=none:primariesin=709:primaries=709:transferin=709:transfer=709,format=gbrp"
}
grey() { echo "zscale=rangein=$1:range=full:dither=none,format=gray"; }
# raw <output> <pixel format> <filter> <stream>...
raw() {
    local out=$1 format=$2 filter=$3 inputs=(); shift 3
    for stream in "$@"; do inputs+=(-c:v libdav1d -i "$stream"); done
    ff "${inputs[@]}" -filter_complex "$filter" -frames:v 1 -f rawvideo -pix_fmt "$format" "$out.raw"
}
raw avif-single rgb24 "$(as limited 470bg)" single.obu
raw avif-corner rgb24 "$(as limited 470bg topleft)" corner.obu
raw avif-cropped rgb24 "$(as limited 470bg),crop=40:30:11:5" single.obu
raw avif-10-bit rgb24 "$(as full 2020_ncl)" bt2020-10.obu
raw avif-422-12-bit rgb24 "$(as limited 470bg)" 422.obu
raw avif-444 rgb24 "$(as limited 470bg)" 444.obu
raw avif-rgb rgb24 null rgb.obu
raw avif-gray gray "$(grey limited)" gray.obu
raw avif-alpha rgba "[0]$(as limited 709)[a];[a][1]alphamerge" bt709.obu gray-full.obu
# As RGBA, since ffmpeg changes the alpha of some pixels by 1 on the way to ya8.
raw avif-gray-alpha rgba "[0]$(grey limited),format=gbrp[a];[a][1]alphamerge" gray.obu gray-full.obu
ff -c:v libdav1d -i avif-animated.avif -frames:v 1 -vf "$(as limited 470bg)" -f rawvideo -pix_fmt rgb24 avif-animated.raw
stack="[0][1][2][3][4][5]xstack=inputs=6:layout=0_0|w0_0|w0+w1_0|0_h0|w0_h0|w0+w1_h0"
raw avif-grid rgb24 "$stack,$(as full 470bg),crop=149:99:0:0" tile-?.obu
cp avif-grid.raw avif-long-boxes.raw
