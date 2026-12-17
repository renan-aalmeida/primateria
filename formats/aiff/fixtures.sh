#!/usr/bin/env bash
# Regenerates the AIFF fixtures in tests/fixtures with ffmpeg (6.0 was used).
# Each aiff-<name>.aif[fc] is ffmpeg's encode; aiff-<name>.raw is ffmpeg's
# decode of it as little-endian raw PCM (u8 for the 8-bit file).
set -euo pipefail
cd "$(dirname "$0")/../../tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# A tone plus noise in every channel, so every bit of 24- and 32-bit samples is used.
tone() { # tone <rate> <channels> [duration]
    local expr="0.6*sin(2*PI*440*t)+0.3*random(0)"
    [ "$2" = 2 ] && expr="$expr|0.5*sin(2*PI*660*t)-0.4*random(1)"
    echo "aevalsrc=$expr:s=$1:d=${3:-0.1}"
}
make() { # make <file> <raw format> <lavfi source> <encoder args...>
    local file=$1 raw=$2 src=$3
    shift 3
    ff -f lavfi -i "$src" -map_metadata -1 -bitexact "$@" "$file"
    ff -i "$file" -f "$raw" "${file%.*}.raw"
}

make aiff-s16-stereo.aiff s16le "$(tone 44100 2)" -c:a pcm_s16be
make aiff-s24-mono.aiff s24le "$(tone 48000 1)" -c:a pcm_s24be
make aiff-s32-stereo.aiff s32le "$(tone 22050 2)" -c:a pcm_s32be
# 801 frames: the odd SSND data is followed by a pad byte.
make aiff-s8-mono.aiff u8 "$(tone 8000 1 0.2)" -af atrim=end_sample=801 -c:a pcm_s8
make aiff-sowt.aifc s16le "$(tone 16000 2)" -c:a pcm_s16le
make aiff-fl32.aifc f32le "$(tone 48000 1)" -c:a pcm_f32be
# NAME and ANNO chunks before COMM, an ID3 chunk after SSND.
make aiff-extra-chunks.aiff s16le "$(tone 22050 1)" -c:a pcm_s16be \
    -metadata title=Primateria -metadata comment="extra chunks" -write_id3v2 1
