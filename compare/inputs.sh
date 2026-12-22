#!/usr/bin/env bash
# Makes the speed inputs from the Kodak photos (run fetch.sh first).
# Needs ffmpeg 6 with libwebp, libmp3lame, libvorbis and libopus, python with
# PyYAML, and the venv of fetch.sh, whose Pillow writes the HEIC and ICNS files.
#   inputs/images/  kodim01, kodim05, kodim23 (768×512) and large (3072×2048)
#                   as png, jpg (baseline 4:2:0 q3), lossy.webp (q80),
#                   lossless.webp, bmp, gif, tif (LZW), qoi, tga, ppm and heic
#                   (q80); icon.icns (16 to 1024 px) and drawing.svg
#   inputs/audio/   music.*: 60 s stereo 44.1 kHz tones plus pink noise, as
#                   wav (s16), aiff, flac (level 5), mp3 (192k), ogg (q5), m4a
#                   and aac (AAC-LC 128k), alac.m4a and opus (96k, 48 kHz)
#   inputs/data/    records-1k and records-50k as json, yaml, toml, csv, xml,
#                   json5, xls, vcf and ics
#   inputs/documents/  book.* (76,052 words) as pdf, rtf, mobi and eml
set -euo pipefail
cd "$(dirname "$0")"
PY=.venv/Scripts/python.exe
[ -x "$PY" ] || PY=.venv/bin/python
IN=${COMPARE_INPUTS:-inputs}
mkdir -p "$IN/images" "$IN/audio" "$IN/data"
ff() { ffmpeg -nostdin -hide_banner -loglevel error -y "$@"; }
img() { ff -i "$1" "${@:3}" -frames:v 1 -update 1 -fflags +bitexact "$2"; }

img "$IN/kodak/kodim23.png" "$IN/images/large.png" -vf scale=3072:2048:flags=lanczos -pix_fmt rgb24 -pred mixed
for name in kodim01 kodim05 kodim23 large; do
    src="$IN/kodak/$name.png"
    [ "$name" = large ] && src="$IN/images/large.png"
    o="$IN/images/$name"
    [ "$name" = large ] || img "$src" "$o.png" -pix_fmt rgb24 -pred mixed
    img "$src" "$o.jpg" -c:v mjpeg -q:v 3 -pix_fmt yuvj420p
    img "$src" "$o.lossy.webp" -c:v libwebp -quality 80
    img "$src" "$o.lossless.webp" -c:v libwebp -lossless 1
    img "$src" "$o.bmp" -pix_fmt bgr24
    img "$src" "$o.gif" -vf "split[a][b];[a]palettegen[p];[b][p]paletteuse"
    img "$src" "$o.tif" -c:v tiff -compression_algo lzw -pix_fmt rgb24
    img "$src" "$o.qoi" -c:v qoi -pix_fmt rgb24
    img "$src" "$o.tga" -c:v targa -pix_fmt bgr24
    img "$src" "$o.ppm" -pix_fmt rgb24
done

A="$IN/audio/music"
TONES='0.25*sin(2*PI*220*t)*(1+0.5*sin(2*PI*0.25*t))+0.15*sin(2*PI*331*t)+0.1*sin(2*PI*1320*t)*sin(2*PI*3*t)|0.25*sin(2*PI*277*t)*(1+0.5*sin(2*PI*0.3*t))+0.15*sin(2*PI*415*t)+0.1*sin(2*PI*990*t)'
ff -f lavfi -i "aevalsrc=$TONES:s=44100:d=60" -f lavfi -i "anoisesrc=c=pink:a=0.05:r=44100:d=60:s=7" \
    -filter_complex "[1]aformat=channel_layouts=stereo[n];[0][n]amix=inputs=2:normalize=0" \
    -c:a pcm_s16le -fflags +bitexact "$A.wav"
au() { ff -i "$A.wav" "${@:2}" -map_metadata -1 -fflags +bitexact "$A.$1"; }
au aiff -c:a pcm_s16be
au flac -c:a flac -compression_level 5
au mp3 -c:a libmp3lame -b:a 192k
au ogg -c:a libvorbis -q:a 5
au m4a -c:a aac -b:a 128k
au alac.m4a -c:a alac
au aac -c:a aac -b:a 128k
au opus -c:a libopus -b:a 96k

"$PY" - "$IN/images" <<'EOF'
import sys
import pillow_heif
from PIL import Image
pillow_heif.register_heif_opener()
folder = sys.argv[1]
for name in ["kodim01", "kodim05", "kodim23", "large"]:
    Image.open(f"{folder}/{name}.png").save(f"{folder}/{name}.heic", quality=80)
Image.open(f"{folder}/large.png").crop((1000, 500, 2024, 1524)).save(f"{folder}/icon.icns")
EOF

python gen_data.py "$IN/data"
python gen_documents.py "$IN/documents" "$IN/images"
echo "inputs: done"
ls -la "$IN/images" "$IN/audio" "$IN/data" "$IN/documents" | awk '{print $5, $9}' | grep -v '^ *$'
