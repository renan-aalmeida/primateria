#!/usr/bin/env bash
# Regenerates formats/matroska/tests/fixtures: files written by ffmpeg, and
# ffmpeg's own 16-bit decode of each (.raw, s16le). Made with ffmpeg 6.0
# (gyan.dev full build). Tests read the committed files and never run ffmpeg.
set -euo pipefail
cd "$(dirname "$0")/tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
exact=(-fflags +bitexact -flags:a +bitexact)
# make <file> <sample rate> <channels> <options>
make() {
    ff -f lavfi -i "sine=frequency=440:sample_rate=$2:duration=0.1" -ac "$3" "${@:4}" "${exact[@]}" "$1"
}

make mka-opus.webm 48000 2 -c:a libopus -b:a 48k
# As a browser records: clusters and a segment of no known size.
make mka-live.webm 48000 1 -c:a libopus -b:a 24k -live 1
make mka-vorbis.webm 44100 2 -c:a libvorbis -q:a 1
make mka-aac.mkv 44100 2 -c:a aac -b:a 64k
make mka-mp3.mkv 44100 1 -c:a libmp3lame -b:a 48k
make mka-flac.mka 22050 1 -c:a flac
make mka-pcm-u8.mka 8000 2 -c:a pcm_u8
make mka-pcm-s16be.mka 8000 2 -c:a pcm_s16be
make mka-pcm-s24le.mka 8000 1 -c:a pcm_s24le
make mka-pcm-f32le.mka 8000 1 -c:a pcm_f32le
# The sound of a video, which comes second.
ff -f lavfi -i "testsrc=size=16x16:rate=10:duration=0.2" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=0.2" \
    -c:v libvpx -b:v 20k -c:a libopus -b:a 24k "${exact[@]}" -flags:v +bitexact mka-video.webm
ff -f lavfi -i "testsrc=size=16x16:rate=10:duration=0.1" \
    -c:v libvpx -b:v 20k -fflags +bitexact -flags:v +bitexact silent.webm
make unsupported-ac3.mka 48000 1 -c:a ac3

for file in mka-*; do
    # Opus is read by its reference decoder: ffmpeg's own is off by up to 15.
    case $file in
        *.raw) continue ;;
        mka-opus.* | mka-live.* | mka-video.*) decoder=(-c:a libopus) ;;
        *) decoder=() ;;
    esac
    ff "${decoder[@]}" -i "$file" -vn -f s16le "${file%.*}.raw"
done
