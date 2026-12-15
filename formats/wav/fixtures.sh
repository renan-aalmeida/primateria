#!/usr/bin/env bash
# Regenerates tests/fixtures/wav-*.wav and their raw PCM, wav-*.wav.raw.
# Made with ffmpeg 6.0 (gyan.dev full build). Not run by the tests or CI: the
# files are committed. Each WAV is ffmpeg's `-bitexact` output, so it has no
# LIST/INFO chunk, and each .raw is ffmpeg's own decode of that WAV.
set -euo pipefail
cd "$(dirname "$0")/../../tests/fixtures"

# wav <name> <lavfi source> <codec> <raw format> [extra args...]
wav() {
  local name=$1 src=$2 codec=$3 raw=$4
  shift 4
  ffmpeg -v error -y -f lavfi -i "$src" "$@" -c:a "$codec" -bitexact "wav-$name.wav"
  ffmpeg -v error -y -i "wav-$name.wav" -f "$raw" "wav-$name.wav.raw"
}
S='0.8*sin(2*PI*440*t)|0.5*sin(2*PI*660*t)-0.3*sin(2*PI*97*t)'

# 1599 frames: an odd data size, so ffmpeg writes the pad byte.
wav u8-mono-8k "sine=frequency=440:sample_rate=8000:duration=0.2" pcm_u8 u8 -af atrim=end_sample=1599
wav s16-stereo-44k "aevalsrc=$S:s=44100:d=0.1" pcm_s16le s16le
wav s24-stereo-48k "aevalsrc=$S:s=48000:d=0.1" pcm_s24le s24le
wav s32-mono-16k "aevalsrc=0.9*sin(2*PI*1000*t*t):s=16000:d=0.1" pcm_s32le s32le
wav f32-stereo-22k "aevalsrc=$S:s=22050:d=0.1" pcm_f32le f32le
# ffmpeg's default 6-channel layout is 5.1(back): mask 0x3F, EXTENSIBLE.
wav s16-6ch-8k "aevalsrc=$S|0.2|-0.2|sin(2*PI*50*t)|0.7*sin(2*PI*3000*t):s=8000:d=0.1" pcm_s16le s16le
# Above 48 kHz ffmpeg writes EXTENSIBLE even for 16-bit stereo.
wav s16-stereo-96k "aevalsrc=$S:s=96000:d=0.01" pcm_s16le s16le
