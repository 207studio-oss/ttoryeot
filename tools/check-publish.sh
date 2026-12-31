#!/bin/sh
# 공개 크레이트를 실제로 올리지 않고 crates.io에 올릴 수 있는지 본다.
# 아직 올라가지 않은 ttoryeot-krilla는 path로 잇는다.
set -eu
repo=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)

if command -v hstn >/dev/null 2>&1; then set -- hstn cargo; else set -- cargo; fi
(cd "$repo/vendor/krilla" && "$@" publish --dry-run --locked --allow-dirty)
cd "$repo"
"$@" publish --dry-run --locked --allow-dirty \
    --config 'patch.crates-io.ttoryeot-krilla.path="vendor/krilla"' \
    -p ttoryeot-metafile -p hwp-model -p hwp-hwp3 -p hwp-hwp5 -p hwp-hwpml -p hwp-hwpx -p ttoryeot-doc -p ttoryeot-docx -p ttoryeot-rtf -p ttoryeot-equation -p ttoryeot-fonts -p ttoryeot-layout -p ttoryeot-hwp-core -p ttoryeot \
    -p ttoryeot-raster -p ttoryeot-alloc -p ttoryeot-cli -p ttoryeot-mcp
