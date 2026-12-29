#!/bin/sh
# 플랫폼 모듈을 지워도 엔진과 나머지가 빌드되는지 복사본에서 본다.
set -eu
repo=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/ttoryeot-removal.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
export CARGO_TARGET_DIR

check_without() {
    rm -rf "$work/tree"
    mkdir "$work/tree"
    (cd "$repo" && tar -cf - --exclude target --exclude ./dist --exclude ./.git --exclude node_modules .) | tar -xf - -C "$work/tree"
    for module in "$@"; do
        rm -rf "${work:?}/tree/$module"
    done
    printf '== %s 없이\n' "$*"
    if command -v hstn >/dev/null 2>&1; then
        (cd "$work/tree" && hstn cargo check --workspace --all-targets)
    else
        (cd "$work/tree" && cargo check --workspace --all-targets)
    fi
    "$work/tree/tools/check-boundaries.py"
    "$work/tree/tools/test-check-boundaries.sh" >/dev/null
}

private=$(python3 "$repo/tools/workspace.py")

check_without ttoryeot-cli
check_without ttoryeot-desktop
check_without ttoryeot-ffi
check_without ttoryeot-mcp
check_without ttoryeot-score
check_without ttoryeot-toss
check_without ttoryeot-capi
check_without ttoryeot-server ttoryeot-license-issuer ttoryeot-license
check_without ttoryeot-capi ttoryeot-server ttoryeot-extract
check_without ttoryeot-cli ttoryeot-ffi ttoryeot-mcp ttoryeot-capi ttoryeot-server ttoryeot-alloc
check_without $private
(cd "$work/tree" && if command -v hstn >/dev/null 2>&1; then python3 tools/test_ci.py -f; fi)
check_without $private ttoryeot-cli ttoryeot-ffi ttoryeot-mcp ttoryeot-score ttoryeot-alloc
