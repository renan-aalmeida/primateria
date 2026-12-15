#!/usr/bin/env bash
# Regenerates tests/fixtures/flac-*: FLAC files written by ffmpeg's encoder
# and ffmpeg's own raw PCM decode of each (.raw, little-endian, s16le for
# 16-bit, s24le for 24-bit, s32le for 32-bit). Made with ffmpeg 6.0
# (gyan.dev full build). Tests read the committed files and never run ffmpeg.
set -euo pipefail
cd "$(dirname "$0")/../../tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# -bitexact keeps the encoder version string out of VORBIS_COMMENT.
out=(-fflags +bitexact -flags:a +bitexact -metadata_header_padding 0 -c:a flac)

# 16-bit stereo 44.1 kHz, correlated channels, level 5 (LPC up to order 8).
# Carries a PICTURE block, plus 64 bytes of PADDING, for the metadata skip.
ff -f lavfi -i "aevalsrc=0.6*sin(440*2*PI*t)+0.1*sin(3000*2*PI*t)|0.5*sin(440*2*PI*t+0.3)+0.1*sin(5000*2*PI*t):s=44100:d=0.11" \
    -i png-gray1-trns.png -map 0 -map 1 -c:v copy -disposition:v attached_pic \
    "${out[@]}" -metadata_header_padding 64 -sample_fmt s16 -compression_level 5 \
    flac-s16-stereo-44k-l5.flac
# The same signal at level 0: fixed predictors only.
ff -f lavfi -i "aevalsrc=0.6*sin(440*2*PI*t)+0.1*sin(3000*2*PI*t)|0.5*sin(440*2*PI*t+0.3)+0.1*sin(5000*2*PI*t):s=44100:d=0.1" \
    "${out[@]}" -sample_fmt s16 -compression_level 0 flac-s16-stereo-44k-l0.flac
# 24-bit stereo 48 kHz chirp, level 8 (LPC up to order 12, 5-bit Rice).
ff -f lavfi -i "aevalsrc=0.7*sin(2*PI*(200+2000*t)*t)|0.7*sin(2*PI*(200+2000*t)*t+0.5):s=48000:d=0.1" \
    "${out[@]}" -sample_fmt s32 -bits_per_raw_sample 24 -compression_level 8 flac-s24-stereo-48k-l8.flac
# Mono 8 kHz, level 0, written to a pipe: ffmpeg cannot seek back, so
# STREAMINFO keeps 0 total samples (unknown) and the decoder reads to the end.
ff -f lavfi -i "aevalsrc=0.8*sin(300*2*PI*t):s=8000:d=0.3" \
    "${out[@]}" -sample_fmt s16 -compression_level 0 -f flac - > flac-mono-8k-l0.flac
# 6 channels (5.1), 16-bit 44.1 kHz, level 5.
ff -f lavfi -i "aevalsrc=0.5*sin(220*2*PI*t)|0.5*sin(330*2*PI*t)|0.4*sin(440*2*PI*t)|0.3*sin(55*2*PI*t)|0.2*sin(660*2*PI*t)|0.2*sin(770*2*PI*t):s=44100:d=0.05:c=5.1" \
    "${out[@]}" -sample_fmt s16 -compression_level 5 flac-6ch-l5.flac
# 1024-sample frames: silence (CONSTANT), full-scale white noise on both
# channels (VERBATIM), noise quantised to 8 bits (8 wasted bits), silence.
# Every random() state starts at 0, so the right channel draws two values
# per sample to differ from the left.
burst() {
    echo "if(lt(n\,1024)\,0\,if(lt(n\,2048)\,0.99*(2*$1-1)\,if(lt(n\,3072)\,floor(127*(2*$1-1))/128\,0)))"
}
ff -f lavfi -i "aevalsrc=$(burst 'random(0)')|$(burst '(random(1)+0*random(1))'):s=44100:d=0.1" \
    "${out[@]}" -sample_fmt s16 -compression_level 8 -frame_size 1024 flac-noise-l8.flac
# Mono 16-bit, LPC of order 32 (outside the streamable subset).
ff -f lavfi -i "aevalsrc=0.5*sin(440*2*PI*t)+0.3*sin(1250*2*PI*t)+0.1*sin(7000*2*PI*t):s=48000:d=0.05" \
    "${out[@]}" -sample_fmt s16 -compression_level 8 -lpc_type cholesky \
    -min_prediction_order 32 -max_prediction_order 32 -strict experimental flac-lpc32-l8.flac
# 32-bit stereo, channels in opposite phase near full scale: the side
# channel needs 33 bits.
ff -f lavfi -i "aevalsrc=0.99*sin(440*2*PI*t)|-0.99*sin(440*2*PI*t)+0.001*sin(3000*2*PI*t):s=48000:d=0.05" \
    "${out[@]}" -sample_fmt s32 -bits_per_raw_sample 32 -strict experimental -compression_level 5 \
    flac-s32-stereo-48k-l5.flac
# Each stereo decorrelation mode, forced.
for mode in indep:0 left_side:1 right_side:2 mid_side:3; do
    ff -f lavfi -i "aevalsrc=0.6*sin(440*2*PI*t)|0.5*sin(440*2*PI*t+0.2)+0.05*sin(2500*2*PI*t):s=44100:d=0.05" \
        "${out[@]}" -sample_fmt s16 -compression_level 5 -ch_mode "${mode#*:}" "flac-stereo-${mode%%:*}.flac"
done

for flac in flac-*.flac; do
    case "$(ffprobe -v error -select_streams a:0 -show_entries stream=bits_per_raw_sample -of csv=p=0 "$flac")" in
        24) fmt=s24le ;;
        32) fmt=s32le ;;
        *) fmt=s16le ;;
    esac
    ff -i "$flac" -map 0:a -f "$fmt" "${flac%.flac}.raw"
done
