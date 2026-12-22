#!/usr/bin/env bash
# Regenerates formats/mp4/tests/fixtures: files written by ffmpeg and ffmpeg's
# own raw PCM decode of each (.raw, little-endian, s16le for 16-bit and s24le
# for 24-bit). Made with ffmpeg 6.0 (gyan.dev full build). Tests read the
# committed files and never run ffmpeg.
set -euo pipefail
cd "$(dirname "$0")/tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
out=(-fflags +bitexact -flags:a +bitexact -c:a alac)

# Correlated channels with a little noise; the last packet is a short one. The
# edit list rounds the 8834 frames to 200 ms, which is 14 frames less.
music="0.6*sin(440*2*PI*t)+0.1*sin(3000*2*PI*t)+0.01*random(0)|0.5*sin(440*2*PI*t+0.3)+0.1*sin(5000*2*PI*t)+0.01*random(1)"
ff -f lavfi -i "aevalsrc=$music:s=44100:d=0.2003" "${out[@]}" -sample_fmt s16p m4a-s16-stereo.m4a
# 24-bit: 8 of the bits are stored apart. The moov box comes first.
ff -f lavfi -i "aevalsrc=$music:s=48000:d=0.1" "${out[@]}" -sample_fmt s32p -movflags +faststart m4a-s24-stereo.m4a
# Mono, high prediction orders.
ff -f lavfi -i "aevalsrc=0.5*sin(440*2*PI*t)+0.3*sin(1250*2*PI*t)+0.1*sin(3000*2*PI*t):s=8000:d=0.6" \
    "${out[@]}" -sample_fmt s16p -min_prediction_order 30 -max_prediction_order 30 m4a-mono-order30.m4a
# No LPC: every sample from the one before.
ff -f lavfi -i "aevalsrc=0.8*sin(300*2*PI*t)|0.8*sin(300*2*PI*t):s=22050:d=0.2" \
    "${out[@]}" -sample_fmt s16p -compression_level 0 m4a-level0.m4a
# Silence, full-scale white noise (stored as it is), silence.
burst="if(between(n\,4096\,8191)\,0.99*(2*random(0)-1)\,0)"
ff -f lavfi -i "aevalsrc=$burst|$burst*0.5:s=44100:d=0.3" "${out[@]}" -sample_fmt s16p m4a-noise.m4a
# 5.1 and 7.1: the channels are stored in another order.
ff -f lavfi -i "aevalsrc=0.5*sin(220*2*PI*t)|0.5*sin(330*2*PI*t)|0.4*sin(440*2*PI*t)|0.3*sin(55*2*PI*t)|0.2*sin(660*2*PI*t)|0.2*sin(770*2*PI*t):s=44100:d=0.05:c=5.1" \
    "${out[@]}" -sample_fmt s16p m4a-6ch.m4a
ff -f lavfi -i "aevalsrc=0.5*sin(220*2*PI*t)|0.5*sin(330*2*PI*t)|0.4*sin(440*2*PI*t)|0.3*sin(55*2*PI*t)|0.2*sin(660*2*PI*t)|0.2*sin(770*2*PI*t)|0.1*sin(880*2*PI*t)|0.1*sin(990*2*PI*t):s=44100:d=0.05:c=7.1(wide)" \
    "${out[@]}" -sample_fmt s16p m4a-8ch.m4a
# QuickTime: another sample description, with the ALAC box inside a wave box.
ff -f lavfi -i "aevalsrc=$music:s=44100:d=0.1" "${out[@]}" -sample_fmt s16p mov-s16-stereo.mov
# Cut without decoding: an edit list drops the start of the first packet.
ff -ss 0.12 -i m4a-s16-stereo.m4a -fflags +bitexact -c copy m4a-edit.m4a
# A video track before the audio one.
ff -f lavfi -i "color=red:s=16x16:r=10:d=0.2" -f lavfi -i "aevalsrc=$music:s=44100:d=0.2" -map 0 -map 1 \
    -c:v mpeg4 -fflags +bitexact -flags:v +bitexact "${out[@]}" -sample_fmt s16p mp4-video.mp4

# Packets in fragments, two of them.
ff -f lavfi -i "aevalsrc=$music:s=44100:d=0.1" "${out[@]}" -sample_fmt s16p -movflags frag_keyframe+empty_moov m4a-fragmented.m4a

# AAC, which primateria/tests/m4a_aac.rs decodes: a lone track, one cut without
# decoding, and one in fragments beside a video track.
aac=(-fflags +bitexact -flags:a +bitexact -c:a aac)
ff -f lavfi -i "sine=440:r=44100:d=0.05" "${aac[@]}" aac-mono.m4a
ff -f lavfi -i "aevalsrc=$music:s=44100:d=0.4" "${aac[@]}" whole.m4a
ff -ss 0.123 -i whole.m4a -t 0.2 -fflags +bitexact -c copy aac-cut.m4a
rm whole.m4a
ff -f lavfi -i "color=red:s=16x16:r=10:d=0.4" -f lavfi -i "aevalsrc=$music:s=48000:d=0.4" -map 0 -map 1 \
    -c:v mpeg4 -g 1 -flags:v +bitexact "${aac[@]}" -movflags frag_keyframe+empty_moov+default_base_moof aac-fragmented.mp4

for file in m4a-*.m4a mov-*.mov mp4-*.mp4 aac-*.m4a aac-*.mp4; do
    case "$(ffprobe -v error -select_streams a:0 -show_entries stream=bits_per_raw_sample -of csv=p=0 "$file")" in
        24) fmt=s24le ;;
        *) fmt=s16le ;;
    esac
    ff -i "$file" -map 0:a -f "$fmt" "${file%.*}.raw"
done

# A file with no sound.
ff -f lavfi -i "color=red:s=16x16:r=10:d=0.2" -c:v mpeg4 -fflags +bitexact -flags:v +bitexact unsupported-silent.mp4
