#!/bin/sh
# Regenerates tests/fixtures/vorbis-* with ffmpeg + libvorbis (ffmpeg 6.0 was
# used). Tests never run ffmpeg: they read the committed files.
#
# Each vorbis-<name>.ogg gets ffmpeg's own decode beside it as
# vorbis-<name>.ogg.raw (interleaved s16le, ffmpeg's channel order), which is
# the oracle. -fflags +bitexact pins the Ogg serial number so reruns give the
# same bytes; -page_duration splits the audio into several Ogg pages.
set -eu
cd "$(dirname "$0")/../../tests/fixtures"

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
# vorbis <output> <ffmpeg args...>: bitexact applies to the muxer, so it goes last.
vorbis() { out=$1; shift; ff "$@" -fflags +bitexact "$out"; }

# Stereo 44.1 kHz at q 3: two chords with a little noise, 50 ms pages.
vorbis vorbis-stereo44-q3.ogg -f lavfi -i "aevalsrc=0.30*sin(2*PI*440*t)+0.15*sin(2*PI*1320*t)+0.05*random(0)|0.25*sin(2*PI*554*t)+0.20*sin(2*PI*2217*t+1)+0.05*random(1):s=44100:d=0.2" \
    -c:a libvorbis -q:a 3 -page_duration 50000
# Mono 8 kHz at q -1, 100 ms pages.
vorbis vorbis-mono8-qm1.ogg -f lavfi -i "aevalsrc=0.5*sin(2*PI*300*t)+0.2*sin(2*PI*1200*t)+0.03*random(0):s=8000:d=0.5" \
    -c:a libvorbis -q:a -1 -page_duration 100000
# Stereo 48 kHz at q 10: a chirp and noise, 30 ms pages.
vorbis vorbis-stereo48-q10.ogg -f lavfi -i "aevalsrc=0.4*sin(2*PI*(200+4000*t)*t)+0.1*random(0)|0.3*sin(2*PI*(3000-2000*t)*t)+0.1*random(1):s=48000:d=0.12" \
    -c:a libvorbis -q:a 10 -page_duration 30000
# 5.1 at 44.1 kHz: one tone per channel, so a wrong channel order shows.
# Default page duration: all audio sits in the one (EOS) page.
vorbis vorbis-5.1.ogg -f lavfi -i "aevalsrc=0.4*sin(2*PI*330*t)|0.4*sin(2*PI*495*t)|0.4*sin(2*PI*742*t)|0.4*sin(2*PI*60*t)|0.4*sin(2*PI*1113*t)|0.4*sin(2*PI*1670*t):s=44100:d=0.12:c=5.1" \
    -c:a libvorbis -q:a 2
# Transients for short blocks: 2 ms clicks every 60 ms over a quiet tone.
vorbis vorbis-transient.ogg -f lavfi -i "aevalsrc=if(lt(mod(t\,0.06)\,0.002)\,0.9*random(0)\,0)+0.05*sin(2*PI*500*t):s=44100:d=0.2" \
    -c:a libvorbis -q:a 4 -page_duration 50000
# Shorter than a short block: 150 samples.
vorbis vorbis-short.ogg -f lavfi -i "aevalsrc=0.5*sin(2*PI*1000*t):s=44100:d=0.0034" \
    -c:a libvorbis -q:a 3

# Crafted from vorbis-mono8-qm1.ogg, page CRCs refreshed, to pin ffmpeg's
# trim rule: the first audio page's granule lowered by 1000 (ffmpeg does no
# start trim) and the EOS flag cleared (no end trim).
python - <<'EOF'
import struct

def crc(data):
    c = 0
    for byte in data:
        c ^= byte << 24
        for _ in range(8):
            c = (c << 1) ^ 0x04C11DB7 if c & 0x80000000 else c << 1
            c &= 0xFFFFFFFF
    return c

def pages(data):
    at = 0
    while at < len(data):
        n = data[at + 26]
        size = 27 + n + sum(data[at + 27:at + 27 + n])
        yield at, size
        at += size

def refresh(data, at, size):
    data[at + 22:at + 26] = bytes(4)
    data[at + 22:at + 26] = struct.pack('<I', crc(data[at:at + size]))

source = open('vorbis-mono8-qm1.ogg', 'rb').read()
layout = list(pages(source))
start = bytearray(source)
at, size = layout[2]
granule = struct.unpack('<q', start[at + 6:at + 14])[0]
start[at + 6:at + 14] = struct.pack('<q', granule - 1000)
refresh(start, at, size)
open('vorbis-start-granule.ogg', 'wb').write(start)
no_eos = bytearray(source)
at, size = layout[-1]
no_eos[at + 5] &= ~0x04
refresh(no_eos, at, size)
open('vorbis-no-eos.ogg', 'wb').write(no_eos)
EOF

for f in vorbis-stereo44-q3 vorbis-mono8-qm1 vorbis-stereo48-q10 vorbis-5.1 vorbis-transient vorbis-short \
    vorbis-start-granule vorbis-no-eos; do
    ff -i "$f.ogg" -f s16le -acodec pcm_s16le "$f.ogg.raw"
done

# Other Ogg codecs, for the probe: Opus, FLAC and Theora.
vorbis vorbis-probe-opus.ogg -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=0.05" -c:a libopus -b:a 16k
vorbis vorbis-probe-flac.ogg -f lavfi -i "sine=frequency=440:sample_rate=8000:duration=0.05" -c:a flac -f ogg
vorbis vorbis-probe-theora.ogg -f lavfi -i "testsrc=size=16x16:rate=1" -frames:v 1 -c:v libtheora
