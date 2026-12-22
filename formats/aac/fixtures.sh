#!/usr/bin/env bash
# Regenerates formats/aac/tests/fixtures: AAC files, and ffmpeg's own s16le
# decode of each (.raw). Made with ffmpeg 6.0 (gyan.dev full build) on Windows
# and Python 3.13. Tests read the committed files and never run ffmpeg.
set -euo pipefail
cd "$(dirname "$0")/tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# aac <output> <source> <ffmpeg args...>: ffmpeg's own encoder.
aac() { local out=$1 source=$2; shift 2; ff -f lavfi -i "$source" -c:a aac -flags:a +bitexact "$@" "$out"; }

music="0.5*sin(440*2*PI*t)+0.1*sin(3000*2*PI*t)+0.05*random(0)|0.4*sin(440*2*PI*t+0.3)+0.1*sin(5000*2*PI*t)+0.05*random(1)"
# Mid/side stereo and noise substitution.
aac aac-stereo-44k.aac "aevalsrc=$music:s=44100:d=0.3" -b:a 96k
# Intensity stereo, which takes a low bitrate.
aac aac-intensity-48k.aac "aevalsrc=0.5*random(0)*sin(3*PI*t)|0.25*random(0)*sin(3*PI*t):s=48000:d=0.3" -b:a 32k -aac_pns 0
# Clicks: short windows, and TNS.
aac aac-clicks-44k.aac "aevalsrc=if(lt(mod(t\,0.06)\,0.002)\,0.9*random(0)\,0)+0.05*sin(2*PI*500*t):s=44100:d=0.3" -b:a 64k
# A tone in each channel, so that a wrong order shows.
aac aac-6ch-48k.aac "aevalsrc=0.4*sin(330*2*PI*t)|0.4*sin(495*2*PI*t)|0.4*sin(742*2*PI*t)|0.4*sin(60*2*PI*t)|0.4*sin(1113*2*PI*t)|0.4*sin(1670*2*PI*t):s=48000:d=0.12:c=5.1" -b:a 256k
# Windows' encoder.
ff -f lavfi -i "aevalsrc=$music:s=44100:d=0.3" -c:a aac_mf -b:a 128k aac-windows-44k.aac
# Every sample rate, with what encoders do not use: see synthetic.py.
for rate in 0 1 2 3 4 5 6 7 8 9 10 11 12; do
    python ../../synthetic.py "aac-synthetic-$rate.aac" "$rate" "$rate" 2 4
done

for file in aac-*.aac; do
    ff -i "$file" -f s16le -c:a pcm_s16le "${file%.*}.raw"
done
