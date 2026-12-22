#!/usr/bin/env bash
# Regenerates formats/opus/tests/fixtures: Ogg Opus files from libopus 1.3.1,
# and its own decode of each as s16le (.raw). Made with ffmpeg 6.0 (gyan.dev
# full build) on Windows and Python 3.13. Tests read the committed files and
# never run ffmpeg.
set -euo pipefail
cd "$(dirname "$0")/tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# opus <output> <source> <ffmpeg args...>
opus() { local out=$1 source=$2; shift 2; ff -f lavfi -i "$source" -c:a libopus -flags:a +bitexact -fflags +bitexact "$@" "$out"; }

# A buzz whose pitch and colour move, with some noise.
pitch="(130+15*sin(2*PI*1.5*t))*t"
voice="0.4*(0.6+0.4*sin(2*PI*4*t))*(sin(2*PI*$pitch)+0.5*sin(6*PI*$pitch)*sin(2*PI*2*t)+0.3*sin(26*PI*$pitch)*sin(2*PI*3*t)+0.1*(random(0)-0.5))"
other="0.5*$voice+0.1*sin(2*PI*600*t)"
music="0.4*sin(440*2*PI*t)+0.1*sin(3000*2*PI*t)+0.05*random(0)|0.3*sin(440*2*PI*t+0.3)+0.1*sin(5000*2*PI*t)+0.05*random(1)"
clicks="if(lt(mod(t\,0.06)\,0.002)\,0.8*random(0)\,0)+0.05*sin(2*PI*500*t)"

# SILK: every rate, one to six frames in a packet, and copies of frames in the
# next packet.
opus opus-silk-8k.opus "aevalsrc=$voice:s=8000:d=0.3" -application voip -b:a 10k
opus opus-silk-12k.opus "aevalsrc=$voice:s=12000:d=0.3" -application voip -b:a 14k -frame_duration 10
opus opus-silk-16k.opus "aevalsrc=$voice:s=16000:d=0.36" -application voip -b:a 18k -frame_duration 60 -fec 1 -packet_loss 30
opus opus-silk-stereo.opus "aevalsrc=$voice|$other:s=16000:d=0.32" -application voip -b:a 26k -frame_duration 40
# SILK below and CELT above.
opus opus-hybrid.opus "aevalsrc=$voice:s=48000:d=0.3" -application voip -b:a 32k
opus opus-hybrid-stereo.opus "aevalsrc=$voice|$other:s=24000:d=0.2" -application voip -b:a 36k -frame_duration 10
# CELT: every block size.
opus opus-celt.opus "aevalsrc=$music:s=48000:d=0.2" -application audio -b:a 96k
opus opus-celt-low.opus "aevalsrc=$music:s=48000:d=0.2" -application lowdelay -b:a 32k -frame_duration 10
opus opus-celt-clicks.opus "aevalsrc=$clicks:s=48000:d=0.3" -application lowdelay -b:a 48k
opus opus-celt-2ms.opus "aevalsrc=$clicks|0.5*$clicks:s=48000:d=0.15" -application lowdelay -b:a 96k -frame_duration 2.5
opus opus-celt-5ms.opus "aevalsrc=$clicks:s=48000:d=0.2" -application lowdelay -b:a 40k -frame_duration 5
# From one to the other, with the 5 ms that bridge them.
opus opus-mode-hybrid-celt.opus "aevalsrc=if(lt(t\,0.2)\,$voice\,0.3*sin(2*PI*880*t)+0.2*sin(2*PI*1320*t)):s=48000:d=0.55" -application audio -b:a 48k
opus opus-mode-celt-silk.opus "aevalsrc=$voice:s=16000:d=0.1" -application audio -b:a 24k -frame_duration 10

# What encoders do not write: see splice.py. Of 391 seeds, these are the fewest
# whose files notice, between them, every one of 20 breaks made in the decoder
# that the files above do not.
for seed in 11 106 135 140 204 211 228 283 352 415; do
    python ../../splice.py "opus-splice-$seed.opus" "$seed" $((1 + seed / 2 % 2)) 12000 opus-[chs][^p]*.opus
done

# As float, which libopus gives without softening the peaks, and then clipped.
for file in opus-*.opus; do
    ff -c:a libopus -request_sample_fmt flt -i "$file" -f s16le -c:a pcm_s16le "${file%.*}.raw"
done
