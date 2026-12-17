#!/usr/bin/env bash
# Regenerates the synthetic corpus in tests/corpus/{ok,unsupported}.
# Needs ffmpeg with libwebp on PATH and a Rust toolchain (files are classified
# by running `prima convert`). Not run in CI: the files are committed.
# Every image comes from ffmpeg's lavfi testsrc2, so there are no licensing concerns.
set -euo pipefail
cd "$(dirname "$0")"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# gen <file> <WxH> <vf> [encoder args...]
gen() {
  local out=$1 size=$2 vf=$3
  shift 3
  ffmpeg -v error -y -f lavfi -i "testsrc2=size=$size:rate=10" -vf "$vf" -frames:v "${FRAMES:-1}" "$@" "$stage/$out"
}
A='format=rgba,colorchannelmixer=aa=0.5'

# PNG
gen png-rgb8.png 64x48 format=rgb24 -pix_fmt rgb24
gen png-rgba8.png 64x48 "$A" -pix_fmt rgba
gen png-gray8.png 64x48 format=gray -pix_fmt gray
gen png-gray-alpha8.png 64x48 "$A" -pix_fmt ya8
gen png-pal8.png 64x48 format=pal8 -pix_fmt pal8
gen png-rgb16.png 63x47 format=rgb48be -pix_fmt rgb48be
gen png-gray16.png 64x48 format=gray16be -pix_fmt gray16be
gen png-rgba16.png 64x48 "$A" -pix_fmt rgba64be
gen png-mono1.png 64x48 format=monob -pix_fmt monob
# JPEG baseline
gen jpeg-420.jpg 64x48 format=yuvj420p -pix_fmt yuvj420p
gen jpeg-422.jpg 63x47 format=yuvj422p -pix_fmt yuvj422p
gen jpeg-444.jpg 64x48 format=yuvj444p -pix_fmt yuvj444p
gen jpeg-gray.jpg 64x48 format=gray -pix_fmt gray
# WebP
gen webp-lossless.webp 64x48 format=rgb24 -c:v libwebp -lossless 1
gen webp-lossless-alpha.webp 63x47 "$A" -c:v libwebp -lossless 1 -pix_fmt rgba
gen webp-lossy.webp 64x48 format=yuv420p -c:v libwebp -lossless 0
gen webp-lossy-alpha.webp 64x48 "$A" -c:v libwebp -lossless 0 -pix_fmt yuva420p
# GIF
gen gif-static.gif 64x48 format=rgb24
FRAMES=5 gen gif-animated.gif 32x24 format=rgb24 -loop 0
# BMP
gen bmp-rgb24.bmp 64x48 format=bgr24 -pix_fmt bgr24
gen bmp-bgra.bmp 64x48 "$A" -pix_fmt bgra
gen bmp-pal8.bmp 63x47 format=pal8 -pix_fmt pal8
# TIFF
gen tiff-rgb-none.tif 64x48 format=rgb24 -pix_fmt rgb24 -compression_algo raw
gen tiff-rgb-lzw.tif 64x48 format=rgb24 -pix_fmt rgb24 -compression_algo lzw
gen tiff-rgb-deflate.tif 63x47 format=rgb24 -pix_fmt rgb24 -compression_algo deflate
gen tiff-rgb-packbits.tif 64x48 format=rgb24 -pix_fmt rgb24 -compression_algo packbits
gen tiff-ycbcr.tif 64x48 format=yuv420p -pix_fmt yuv420p
gen tiff-rgb16.tif 64x48 format=rgb48le -pix_fmt rgb48le
gen tiff-gray8.tif 64x48 format=gray -pix_fmt gray
# PNM
gen pnm-p6.ppm 64x48 format=rgb24 -pix_fmt rgb24
gen pnm-p6-16.ppm 63x47 format=rgb48be -pix_fmt rgb48be
gen pnm-p5.pgm 64x48 format=gray -pix_fmt gray
gen pnm-p4.pbm 64x48 format=monob -pix_fmt monob
gen pnm-pam-rgba.pam 64x48 "$A" -pix_fmt rgba
# ICO
gen ico-png.ico 32x32 "$A" -c:v png -pix_fmt rgba
gen ico-bmp.ico 32x32 "$A" -c:v bmp -pix_fmt bgra
# QOI
gen qoi-rgb.qoi 64x48 format=rgb24 -pix_fmt rgb24
gen qoi-rgba.qoi 64x48 "$A" -pix_fmt rgba
# TGA (ffmpeg compresses TGA unless told otherwise)
gen tga-bgr24.tga 64x48 format=bgr24 -pix_fmt bgr24 -rle 0
gen tga-bgra.tga 64x48 "$A" -pix_fmt bgra -rle 0
gen tga-gray.tga 64x48 format=gray -pix_fmt gray -rle 0
gen tga-pal8.tga 64x48 format=pal8 -pix_fmt pal8 -rle 0
gen tga-rle.tga 64x48 format=bgr24 -pix_fmt bgr24 -rle 1

# Audio: 0.1 s of a 440 Hz sine from lavfi, so again no licensing concerns.
# gena <file> <rate> <channels> [encoder args...]
gena() {
  local out=$1 rate=$2 channels=$3
  shift 3
  ffmpeg -v error -y -f lavfi -i "sine=frequency=440:sample_rate=$rate:duration=0.1" -ac "$channels" "$@" "$stage/$out"
}
gena wav-s16-stereo.wav 44100 2 -c:a pcm_s16le
gena wav-s24-stereo.wav 48000 2 -c:a pcm_s24le
gena wav-u8-mono.wav 8000 1 -c:a pcm_u8
gena wav-f32-stereo.wav 44100 2 -c:a pcm_f32le
gena wav-s16-6ch.wav 48000 6 -c:a pcm_s16le
gena wav-alaw.wav 8000 1 -c:a pcm_alaw
gena wav-adpcm.wav 22050 2 -c:a adpcm_ms
gena aiff-s16-stereo.aiff 44100 2 -c:a pcm_s16be
gena aiff-s24-mono.aiff 48000 1 -c:a pcm_s24be
gena aiff-sowt.aifc 44100 2 -f aiff -c:a pcm_s16le
gena aiff-fl32.aifc 44100 2 -f aiff -c:a pcm_f32be
gena aiff-ulaw.aifc 8000 1 -f aiff -c:a pcm_mulaw
gena au-s16-stereo.au 22050 2 -c:a pcm_s16be -bitexact
gena au-mulaw.au 8000 1 -c:a pcm_mulaw -bitexact
gena flac-s16-stereo.flac 44100 2 -c:a flac
gena flac-s24-stereo.flac 48000 2 -c:a flac -sample_fmt s32 -bits_per_raw_sample 24
gena vorbis-stereo.ogg 44100 2 -c:a libvorbis -q:a 3 -fflags +bitexact
gena mp3-stereo.mp3 44100 2 -c:a libmp3lame -b:a 128k -fflags +bitexact

# Structured data, written by hand.
cat > "$stage/json-api.json" <<'DATA'
{"items": [{"id": 1, "name": "Café", "price": 12.5, "tags": ["hot", "drink"], "stock": null},
           {"id": 2, "name": "Pão de queijo", "price": 4.0, "tags": [], "stock": 30}],
 "page": {"next": null, "total": 2}}
DATA
cat > "$stage/yaml-compose.yaml" <<'DATA'
services:
  web:
    image: "nginx:1.27"
    ports:
      - "8080:80"
    environment:
      DEBUG: "false"
      WORKERS: 4
  db:
    image: postgres:16
    volumes: [data:/var/lib/postgresql/data]
volumes:
  data: {}
DATA
cat > "$stage/yaml-tag.yaml" <<'DATA'
when: !!timestamp 2026-12-15
DATA
cat > "$stage/toml-config.toml" <<'DATA'
title = "Midas"
released = 2026-12-15T10:00:00Z

[server]
host = "0.0.0.0"
ports = [8080, 8081]

[[users]]
name = "ana"
admin = true

[[users]]
name = "bruno"
admin = false
DATA
printf 'nome;valor;cidade\r\nJoão;1,50;São Paulo\r\nMaria;2,75;"Recife; PE"\r\n' > "$stage/csv-semicolon.csv"
printf 'id,name,note\n1,Ana,"hello, world"\n2,Bruno,"say ""hi"""\n' > "$stage/csv-comma.csv"
printf 'produto\tpreço\tobs\r\nCafé\t12,50\tmoído, 500 g\r\nAçúcar\t4,99\t"pacote\tcom aba"\r\n' > "$stage/tsv-sheet.tsv"
printf 'Querida Ana,\r\n\r\nSegue a lista do mercado:\r\ncafé, açúcar e *pão*.\r\n\r\nAbraços,\r\nJoão\r\n' > "$stage/text-letter.txt"
printf '<!DOCTYPE html>\r\n<html lang="pt-BR">\r\n<head><meta charset="utf-8"><title>Receita</title>\r\n<style>body { font: 16px serif }</style></head>\r\n<body>\r\n<h1>P&atilde;o de queijo</h1>\r\n<p>Rende <b>20</b> unidades.<br>Forno a 180&deg;C.\r\n<h2>Ingredientes</h2>\r\n<ul><li>500 g de polvilho<li>2 ovos<li>1 x&iacute;cara de leite</ul>\r\n<p>Veja <a href="https://example.com/receitas">mais receitas</a>.\r\n<script>console.log("<p>ignorado</p>")</script>\r\n</body>\r\n</html>\r\n' > "$stage/html-recipe.html"
# Two documents back to back, as mongodump writes a collection.
printf '\x5c\x00\x00\x00\x07\x5f\x69\x64\x00\x65\xf1\xc0\xde\x00\x00\x00\x00\x00\x00\x00\xa1\x02\x6e\x6f\x6d\x65\x00\x06\x00\x00\x00\x4a\x6f\xc3\xa3\x6f\x00\x09\x63\x72\x69\x61\x64\x6f\x00\xfa\x9e\x06\x34\x8f\x01\x00\x00\x04\x69\x74\x65\x6e\x73\x00\x17\x00\x00\x00\x10\x30\x00\x01\x00\x00\x00\x01\x31\x00\x00\x00\x00\x00\x00\x00\x04\x40\x00\x08\x61\x74\x69\x76\x6f\x00\x01\x00\x5a\x00\x00\x00\x07\x5f\x69\x64\x00\x65\xf1\xc0\xde\x00\x00\x00\x00\x00\x00\x00\xa2\x02\x6e\x6f\x6d\x65\x00\x04\x00\x00\x00\x5a\xc3\xa9\x00\x09\x63\x72\x69\x61\x64\x6f\x00\x00\x68\xe5\xcf\x8b\x01\x00\x00\x04\x69\x74\x65\x6e\x73\x00\x17\x00\x00\x00\x10\x30\x00\x01\x00\x00\x00\x01\x31\x00\x00\x00\x00\x00\x00\x00\x04\x40\x00\x08\x61\x74\x69\x76\x6f\x00\x00\x00' > "$stage/bson-dump.bson"
cat > "$stage/xml-feed.xml" <<'DATA'
<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Midas &amp; friends</title>
    <item><title>One</title><link>https://example.com/1</link></item>
    <item><title>Two</title><link>https://example.com/2</link></item>
  </channel>
</rss>
DATA
cat > "$stage/xml-doctype.xml" <<'DATA'
<?xml version="1.0"?>
<!DOCTYPE note [<!ENTITY who "world">]>
<note>hello &who;</note>
DATA

# Excel's "Unicode text" export: UTF-16LE with a BOM, tabs, CRLF.
{ printf '\xff\xfe'; printf 'nome\tvalor\tcidade\r\nJoão\t1,50\tSão Paulo\r\nMaria\t2,75\tRecife\r\n' | iconv -f UTF-8 -t UTF-16LE; } > "$stage/csv-excel-utf16.csv"
cat > "$stage/jsonl-log.jsonl" <<'DATA'
{"ts": "2026-12-16T10:00:00Z", "level": "info", "msg": "started", "port": 8080}
{"ts": "2026-12-16T10:00:01Z", "level": "warn", "msg": "slow query", "ms": 812.5}

{"ts": "2026-12-16T10:00:02Z", "level": "error", "msg": "Conexão perdida", "retry": null, "tags": ["db", "net"]}
DATA
# Binary data, byte by byte: every integer and float width, str8, bin, array16.
printf '\x89\xa2\x75\x38\xcc\xc8\xa3\x75\x36\x34\xcf\x00\x00\x01\x00\x00\x00\x00\x00\xa3\x6e\x65\x67\xd1\xff\x38\xa3\x66\x33\x32\xca\x3f\xc0\x00\x00\xa3\x66\x36\x34\xcb\xbf\xd0\x00\x00\x00\x00\x00\x00\xa4\x73\x74\x72\x38\xd9\x28\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\x78\xa3\x62\x69\x6e\xc4\x04\x00\x01\x02\xff\xa4\x6c\x69\x73\x74\xdc\x00\x03\xc0\xc3\xc2\xa6\x6e\x65\x73\x74\x65\x64\x81\xa2\xc3\xa9\x90' > "$stage/msgpack-types.msgpack"
# Self-describe tag, indefinite map, text, bytes and array, a half float, uint64.
# No tag 0: a CBOR datetime becomes text in the other formats of its model.
printf '\xd9\xd9\xf7\xbf\x65\x74\x69\x74\x6c\x65\x7f\x62\x4d\x69\x63\x64\x61\x73\xff\x64\x68\x61\x6c\x66\xf9\x3e\x00\x65\x62\x79\x74\x65\x73\x5f\x42\x01\x02\x41\x03\xff\x64\x6c\x69\x73\x74\x9f\x01\x20\xf6\xf5\xff\x63\x62\x69\x67\x1b\x00\x00\x00\x01\x00\x00\x00\x00\xff' > "$stage/cbor-indefinite.cbor"
cat > "$stage/markdown-readme.md" <<'DATA'
# Café da manhã

Um cardápio *simples*, com **pão de queijo** e `café coado`.

## Itens

1. Pão de queijo
2. Café
   - coado
   - expresso

> Aberto das 7h às 11h.
> Veja o [mapa][mapa] ou escreva para <contato@example.com>.

```sh
echo "bom dia" <&3
```

Preço: R$ 12,50 &mdash; troco &lt;não&gt; incluso.\
Até logo!

[mapa]: https://example.com/mapa "Como chegar"
DATA

# Classify by running the converter: ok/ if it converts to PNG (to WAV for
# audio, to YAML for data, to HTML for documents), unsupported/ if the error
# is UnsupportedFeature.
# Anything else is a bug: stop and report it.
cargo build -q -p primateria-cli
bin=../../target/debug/prima
rm -rf ok unsupported
mkdir ok unsupported
for f in "$stage"/*; do
  case $f in
    *.wav | *.aiff | *.aifc | *.au | *.flac | *.mp3 | *.ogg) out=out.wav ;;
    *.json | *.jsonl | *.yaml | *.toml | *.csv | *.tsv | *.xml) out=out.yaml ;;
    # Byte strings have no text form: check the binary formats on each other.
    *.msgpack) out=out.cbor ;;
    *.cbor) out=out.msgpack ;;
    *.bson) out=out.json ;;
    *.md | *.txt) out=out.html ;;
    *.html) out=out.md ;;
    *) out=out.png ;;
  esac
  if err=$("$bin" convert "$f" "$stage/$out" 2>&1); then
    cp "$f" ok/
  elif [[ $err == *"unsupported feature"* ]]; then
    cp "$f" unsupported/
  else
    echo "BUG: $(basename "$f"): $err" >&2
  fi
done
