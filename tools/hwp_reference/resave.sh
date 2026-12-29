#!/bin/zsh
# 한/글 Mac 12.30.0으로 문서를 뒤에서 열고 "파일 › 저장하기"만 AX로 눌러, 한/글이 계산한 줄 배치(lineseg)를 담아 다시 저장한다.
# 사람이 쓰는 동안에는 돌지 않는다(hwp-gui.zsh 참고).
# 쓰기: resave.sh <out-dir> <doc>...   → <out-dir>/<name> (원본은 건드리지 않는다)
set -u
source ${0:A:h}/hwp-gui.zsh
out=$1; shift
mkdir -p "$out"

# 0: OK, 1: 실패, 75: 사람이 돌아옴
resave_one() {
  local doc=$1 name=${1:t} target="$out/${1:t}"
  cp "$doc" "$target"
  local before=$(stat -f %m "$target")
  hwp_open "$target"; local rc=$?
  (( rc == 0 )) || return $rc
  hwp_tick 1 || return 75
  # 문서 창 하나뿐일 때만 저장한다. 다른 대화 상자가 떠 있으면 닫고 그만둔다.
  hwp_dismiss_unexpected "$name" && { echo "FAIL dialog $name" >&2; return 1; }
  hwp_menu "파일" "저장하기" >/dev/null
  for i in {1..40}; do
    [[ $(stat -f %m "$target") != "$before" ]] && { hwp_tick 1 || return 75; return 0; }
    (( i % 4 == 0 )) && hwp_dismiss_unexpected "$name" && { echo "FAIL dialog-after-save $name" >&2; return 1; }
    hwp_tick || return 75
  done
  echo "FAIL save $name: $(hwp_windows)" >&2
  return 1
}

for doc in "$@"; do
  while true; do
    hwp_wait_idle
    resave_one "$doc"; rc=$?
    hwp_quit
    if (( rc == 75 )); then
      echo "PAUSE 입력이 생겨 ${doc:t}에서 멈췄다. 한/글을 끝내고 유휴를 기다린다" >&2
      continue
    fi
    (( rc == 0 )) && echo "OK ${doc:t}"
    break
  done
done
