#!/usr/bin/env bash
# Regenerates the MP3 fixtures in tests/fixtures and ffmpeg's s16 decode of
# each (`<name>.raw`, the oracle). Run from the repository root.
#
# Made with ffmpeg 6.0 (gyan.dev full build) and its libmp3lame 3.100.
# `-id3v2_version 0` keeps ffmpeg's default ID3v2 tag out of every file but
# the one that tests it; `-bitexact` keeps version strings out of the tags.
set -euo pipefail

out=tests/fixtures
ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }

# Tones plus pink noise, nearly the same in both channels: LAME picks M/S
# stereo for every frame.
stereo() { # rate seconds
    echo "aevalsrc=exprs='0.3*sin(2*PI*440*t)+0.12*sin(2*PI*1250*t)+0.03*sin(2*PI*7000*t)+0.06*sin(2*PI*2100*t)|0.3*sin(2*PI*440*t)+0.12*sin(2*PI*1250*t)+0.03*sin(2*PI*7000*t)+0.06*sin(2*PI*3100*t)':s=$1:d=$2[t];anoisesrc=r=$1:a=0.1:c=pink:seed=7:d=$2,pan=stereo|c0=c0|c1=0.9*c0[n];[t][n]amix=inputs=2:normalize=0"
}
# Different tones in each channel: joint stereo mixes L/R and M/S frames.
wide() { # rate seconds
    echo "aevalsrc=exprs='0.35*sin(2*PI*440*t)+0.15*sin(2*PI*1250*t)+0.04*sin(2*PI*7000*t)|0.3*sin(2*PI*554*t)+0.15*sin(2*PI*2100*t)':s=$1:d=$2[t];anoisesrc=r=$1:a=0.1:c=pink:seed=7:d=$2,pan=stereo|c0=c0|c1=0.6*c0[n];[t][n]amix=inputs=2:normalize=0"
}
mono() { # rate seconds
    echo "aevalsrc=exprs='0.4*sin(2*PI*440*t)+0.15*sin(2*PI*1900*t)':s=$1:d=$2[t];anoisesrc=r=$1:a=0.1:c=pink:seed=3:d=$2[n];[t][n]amix=inputs=2:normalize=0"
}
# 2 ms noise clicks over a quiet tone, offset between the channels: LAME
# switches to short blocks around each click.
clicks() { # rate seconds
    echo "aevalsrc=exprs='if(lt(mod(t,0.04),0.002),0.8*(random(0)*2-1),0.02*sin(2*PI*300*t))|if(lt(mod(t+0.02,0.04),0.002),0.8*(random(1)*2-1),0.02*sin(2*PI*450*t))':s=$1:d=$2"
}

mp3() { # name filtergraph encoder-options...
    local name=$1 graph=$2
    shift 2
    ff -filter_complex "$graph" -c:a libmp3lame "$@" -bitexact "$out/$name"
}

mp3 mp3-cbr128-js-44k.mp3 "$(stereo 44100 0.25)" -b:a 128k -id3v2_version 0
mp3 mp3-vbr-q2-44k.mp3 "$(stereo 44100 0.25)" -q:a 2 -id3v2_version 0
mp3 mp3-mono64-48k.mp3 "$(mono 48000 0.4)" -b:a 64k -id3v2_version 0
mp3 mp3-mpeg2-22k.mp3 "$(stereo 22050 0.4)" -b:a 64k -id3v2_version 0
mp3 mp3-mpeg2-24k.mp3 "$(mono 24000 0.5)" -b:a 32k -id3v2_version 0
mp3 mp3-mpeg25-8k.mp3 "$(mono 8000 0.5)" -b:a 8k -id3v2_version 0
mp3 mp3-mpeg25-11k.mp3 "$(wide 11025 0.5)" -b:a 24k -id3v2_version 0
mp3 mp3-short-blocks-44k.mp3 "$(clicks 44100 0.25)" -b:a 160k -id3v2_version 0
mp3 mp3-stereo-plain-32k.mp3 "$(wide 32000 0.3)" -b:a 96k -joint_stereo 0 -id3v2_version 0
mp3 mp3-mono-forced-44k.mp3 "$(wide 44100 0.3)" -b:a 96k -ac 1 -joint_stereo 0 -id3v2_version 0
mp3 mp3-id3v2-44k.mp3 "$(mono 44100 0.2)" -b:a 64k -id3v2_version 3 -write_id3v1 1 \
    -metadata title="Primateria MP3 fixture"
mp3 mp3-noxing-44k.mp3 "$(mono 44100 0.2)" -b:a 64k -write_xing 0 -id3v2_version 0

# LAME never uses intensity stereo; the Windows Media Foundation encoder
# (Fraunhofer) does at 64 kbit/s. Windows only.
ff -filter_complex "$(wide 44100 0.25)" -c:a mp3_mf -b:a 64k -id3v2_version 0 -bitexact \
    "$out/mp3-intensity-44k.mp3"

for f in "$out"/mp3-*.mp3; do
    ff -i "$f" -f s16le -acodec pcm_s16le "$f.raw"
done

# Layer II, for the "mp3: Layer I/II" error; no oracle needed.
ff -f lavfi -i "sine=f=440:r=32000:d=0.1" -c:a mp2 -b:a 64k -bitexact "$out/mp3-layer2.mp2"
