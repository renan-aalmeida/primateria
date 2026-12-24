#!/usr/bin/env bash
# Writes fixtures/tags.*, which tags.rs reads. Needs ffmpeg 6.0.
set -euo pipefail
cd "$(dirname "$0")/fixtures"
tags=(-metadata title="Canção nº 1" -metadata artist="Ana & Bia" -metadata album="Disco"
  -metadata album_artist="Vários" -metadata track="3/12" -metadata date="2004"
  -metadata genre="Rock" -metadata comment="feito para o teste" -metadata composer="Clara")
make() {
  ffmpeg -hide_banner -loglevel error -y -f lavfi \
    -i "sine=440:sample_rate=48000:duration=0.05" "${tags[@]}" "$@"
}
make -fflags +bitexact tags.flac
make -c:a libvorbis -q:a 0 -fflags +bitexact tags.ogg
make -c:a libopus -b:a 16k -fflags +bitexact tags.opus
make -c:a libmp3lame -b:a 32k -id3v2_version 3 -write_id3v1 1 -fflags +bitexact tags.mp3
make -c:a alac -fflags +bitexact tags.m4a
make -c:a pcm_u8 tags.wav
make -write_id3v2 1 -c:a pcm_s8 tags.aiff
