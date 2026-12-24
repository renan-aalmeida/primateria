#!/bin/sh
# Makes the animations of tests/fixtures with ffmpeg 6.0 (libwebp): eight frames of a disc
# with a half-transparent rim that crosses a transparent canvas, and stays for a while.
cd "$(dirname "$0")/fixtures" || exit 1
disc='hypot(X-7-5*min(N\,6)\,Y-13)'
source="nullsrc=s=45x27:r=25:d=0.32,format=rgba,geq=r='floor(X/9)*50':g='floor(Y/9)*90':b='N*30':a='if(lt($disc\,8)\,255\,if(lt($disc\,11)\,160\,0))',setpts='2*N+3*floor(N/3)'"
frames() { ffmpeg -v error -y -f lavfi -i "$source" -fps_mode passthrough "$@"; }

frames -plays 3 -f apng moving.png
frames -c:v libwebp_anim -lossless 1 -loop 3 moving.webp
# GIF has no half transparency; its own count leaves out the first time it plays.
frames -filter_complex 'split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse=dither=none:alpha_threshold=128' \
  -loop 2 moving.gif
