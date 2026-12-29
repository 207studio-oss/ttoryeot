#!/usr/bin/env bash
# 추적되는 파일에 개인 경로, 내부 말뭉치 ID, 비공개 문서와 글꼴이 들어오지 않게 막는다.
# 공개 저장소에서 다시 새지 않게 하는 검사이고, 히스토리는 보지 않는다.
set -u
cd "$(git rev-parse --show-toplevel)"
status=0

case "${1:-}" in
  --community)
    private=()
    while IFS= read -r path; do
      private+=("$path")
    done < <(python3 tools/workspace.py)
    [ "${#private[@]}" -gt 0 ] || exit 1
    tracked=$(git ls-files -- "${private[@]}") || exit 1
    if [ -n "$tracked" ]; then
      printf 'error: private paths in community mirror\n%s\n' "$tracked" >&2
      status=1
    fi
    ;;
  "") ;;
  *) echo "usage: $0 [--community]" >&2; exit 2 ;;
esac

pattern='/Users/[A-Za-z0-9_]|/home/[a-z][a-z0-9_-]+/|C:\\Users\\|Scratch/|\.t3/|t3code|k[0-9]{9}|맥미니|Macmini|chalkieboard|juicos|207ui|유일 님|TTORYEOT-LIC-1\.[A-Za-z0-9_-]{20,}'
if git grep -nIE "$pattern" -- . ':!tools/check-private.sh' ':!Cargo.lock' ':!third-party/dependencies.md' ':!vendor'; then
  echo "error: 비공개 정보로 보이는 문자열이 있습니다" >&2
  status=1
fi

allowed='^(assets/fonts/LiberationSans-Regular\.ttf|hwp-core/tests/fixtures/synthetic[^/]*)$'
binaries=$(git ls-files | grep -iE '\.(hwp|hwpx|hwt|hwtx|pdf|ttf|otf|ttc|docx|xlsx|pptx)$' | grep -vE "$allowed" || true)
if [ -n "$binaries" ]; then
  printf '%s\n' "$binaries"
  echo "error: 허용되지 않은 문서나 글꼴 파일이 있습니다" >&2
  status=1
fi

[ "$status" -eq 0 ] && echo "check-private: ok"
exit "$status"
