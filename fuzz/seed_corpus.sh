#!/bin/sh
# Seed cargo-fuzz corpora from committed fixtures. Run from the repo root.
# Idempotent; safe to re-run. Corpora are gitignored build inputs.
set -eu

copy_fixtures() {
    target=$1
    pattern=$2
    dest="fuzz/corpus/$target"
    mkdir -p "$dest"
    for file in tests/fixtures/$pattern tests/corpus/ok/$pattern formats/*/tests/fixtures/$pattern; do
        [ -e "$file" ] || continue
        # Prefixed with its folder's name: the folders share file names with different content.
        folder=${file%/*}
        cp -f "$file" "$dest/${folder##*/}-${file##*/}"
    done
}

copy_fixtures webp '*.webp'
copy_fixtures jpeg '*.jpg'
copy_fixtures bmp  '*.bmp'
copy_fixtures gif  '*.gif'
copy_fixtures tiff '*.tif'
copy_fixtures ico  'ico-*'
copy_fixtures pnm  'pnm-*'
copy_fixtures qoi  'qoi-*.qoi'
copy_fixtures psd 'psd-*.psd'
copy_fixtures svg 'svg-*.svg'
copy_fixtures pcx 'pcx-*.pcx'
copy_fixtures tga  'tga-*'
copy_fixtures wav  'wav-*.wav'
copy_fixtures aiff 'aiff-*.aif*'
copy_fixtures vtt 'vtt-*.vtt'
copy_fixtures srt 'srt-*.srt'
copy_fixtures ini 'ini-*.ini'
copy_fixtures toml 'toml-*.toml'
copy_fixtures tsv 'tsv-*.tsv'
copy_fixtures csv  'csv-*.csv'
copy_fixtures xml  'xml-*.xml'
copy_fixtures markdown 'markdown-*.md'
copy_fixtures epub 'epub-*.epub'
copy_fixtures pdf 'pdf-*.pdf'
copy_fixtures odt 'odt-*.odt'
copy_fixtures docx 'docx-*.docx'
copy_fixtures xls 'xls-*.xls'
copy_fixtures rtf 'rtf-*.rtf'
copy_fixtures doc 'doc-*.doc'
copy_fixtures pptx 'pptx-*.pptx'
copy_fixtures odp 'odp-*.odp'
copy_fixtures text 'markdown-*.md'
copy_fixtures html 'html-*.html'
copy_fixtures yaml 'yaml-*.yaml'
copy_fixtures flac 'flac-*.flac'
copy_fixtures aac 'aac-*.aac'
copy_fixtures opus 'opus-*.opus'
copy_fixtures m4a 'm4a-*.m4a'
copy_fixtures m4a 'mov-*.mov'
copy_fixtures m4a 'mp4-*.mp4'
copy_fixtures mka 'mka-*.webm'
copy_fixtures mka 'mka-*.mk[av]'
copy_fixtures json 'json-*.json'
copy_fixtures jsonl 'jsonl-*.jsonl'
copy_fixtures msgpack 'msgpack-*.msgpack'
copy_fixtures ods 'ods-*.ods'
copy_fixtures xlsx 'xlsx-*.xlsx'
copy_fixtures plist 'plist-*.plist'
copy_fixtures bson 'bson-*.bson'
copy_fixtures cbor 'cbor-*.cbor'
copy_fixtures au 'au-*.au'
copy_fixtures vorbis 'vorbis-*.ogg'
copy_fixtures mp3  'mp3-*.mp3'
copy_fixtures eml 'eml-*.eml'
copy_fixtures mobi 'mobi-*.mobi'
copy_fixtures adoc 'adoc-*.adoc'
copy_fixtures ipynb 'ipynb-*.ipynb'
copy_fixtures icns 'icns-*.icns'
copy_fixtures ttf 'ttf-*.ttf'
copy_fixtures woff 'woff-*.woff'
copy_fixtures woff2 'woff2-*.woff2'
copy_fixtures heic 'heic-*.heic'
copy_fixtures heic 'unsupported-*.heic'
copy_fixtures avif 'avif-*.avif'
copy_fixtures avif 'unsupported-*.avif'
copy_fixtures json5 'json5-*.json5'
copy_fixtures ics 'ics-*.ics'
copy_fixtures vcf 'vcf-*.vcf'
copy_fixtures ass 'ass-*.ass'
copy_fixtures ass 'ssa-*.ssa'

# No PNG fixture is committed (tests/fixtures has none), so derive three seeds
# through the existing CLI: RGB, palette and alpha-bearing sources.
mkdir -p fuzz/corpus/png
cargo run --quiet -p primateria-cli -- convert tests/fixtures/bmp-rgb24.bmp     fuzz/corpus/png/from-bmp-rgb24.png
cargo run --quiet -p primateria-cli -- convert tests/fixtures/bmp-palette8.bmp  fuzz/corpus/png/from-bmp-palette8.png
cargo run --quiet -p primateria-cli -- convert tests/fixtures/gif89a-transparent.gif fuzz/corpus/png/from-gif-transparent.png

# An empty corpus makes a fuzz run pass without testing anything, so fail here instead.
for source in fuzz/fuzz_targets/*.rs; do
    target=$(basename "$source" .rs)
    if [ -z "$(ls "fuzz/corpus/$target" 2>/dev/null)" ]; then
        echo "seed_corpus.sh: no seed for fuzz target '$target'" >&2
        exit 1
    fi
done
