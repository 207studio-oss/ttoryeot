#!/bin/zsh
# 한/글 Mac 12.30.0으로 기준 PDF를 만든다. 문서를 뒤에서 열고 "파일 › PDF로 저장하기..."와 저장 단추만 AX로 누른다.
# 앱 설정은 건드리지 않는다. 사람이 쓰는 동안에는 돌지 않는다(hwp-gui.zsh 참고).
# 쓰기: export-pdf.sh <out-dir> <doc>...   → <out-dir>/<stem>.pdf
set -u
source ${0:A:h}/hwp-gui.zsh
out=$1; shift
mkdir -p "$out/stage"
defaults read "/Applications/$HWP_APP.app/Contents/Info" CFBundleShortVersionString > "$out/HWP-VERSION"
SHEET="PDF로 저장하기"

# 0: OK, 1: 실패, 75: 사람이 돌아옴
export_one() {
  local doc=$1 name=${1:t} stem=${${1:t}:r}
  local stage="$out/stage/$name" pdf="$out/stage/$stem.pdf"
  cp "$doc" "$stage"
  rm -f "$pdf"
  hwp_open "$stage"; local rc=$?
  (( rc == 0 )) || return $rc
  hwp_tick 1 || return 75
  hwp_dismiss_unexpected "$name" && { echo "FAIL dialog $name" >&2; return 1; }
  hwp_menu "파일" "$SHEET..." >/dev/null
  local sheet=0
  for i in {1..20}; do
    [[ "$(hwp_windows)" == *"$SHEET"* ]] && { sheet=1; break; }
    hwp_tick || return 75
  done
  (( sheet )) || { hwp_dismiss_unexpected "$name"; echo "FAIL sheet $name: $(hwp_windows)" >&2; return 1; }
  hwp_tick || return 75
  # 창은 저장 창과 문서 창 둘뿐이어야 한다. 다른 대화 상자가 있으면 닫고 그만둔다.
  hwp_dismiss_unexpected "$SHEET" "$name" && { echo "FAIL dialog $name" >&2; return 1; }
  if ! hwp_click_button "$SHEET" "저장" "Save"; then
    echo "FAIL save-button $name: $(hwp_buttons "$SHEET")" >&2
    hwp_click_button "$SHEET" "취소" "Cancel"
    return 1
  fi
  for i in {1..120}; do
    [[ -s $pdf ]] && break
    # 같은 이름 파일이 있다는 물음 같은 것이 뜨면 닫고 그만둔다.
    (( i % 4 == 0 )) && hwp_dismiss_unexpected "$name" "$SHEET" && { echo "FAIL dialog-after-save $name" >&2; return 1; }
    hwp_tick || return 75
  done
  # 쓰기가 끝날 때까지 크기가 멈추기를 기다린다.
  local prev=-1 size
  for i in {1..20}; do
    size=$(stat -f %z "$pdf" 2>/dev/null || echo 0)
    [[ $size == $prev && $size != 0 ]] && break
    prev=$size
    hwp_tick || return 75
  done
  [[ -s $pdf ]] || { echo "FAIL save $name: $(hwp_windows)" >&2; return 1; }
  mv "$pdf" "$out/$stem.pdf"
  return 0
}

for doc in "$@"; do
  while true; do
    hwp_wait_idle
    export_one "$doc"; rc=$?
    hwp_quit
    rm -f "$out/stage/${doc:t}" "$out/stage/${${doc:t}:r}.pdf"
    if (( rc == 75 )); then
      echo "PAUSE 입력이 생겨 ${doc:t}에서 멈췄다. 한/글을 끝내고 유휴를 기다린다" >&2
      continue
    fi
    (( rc == 0 )) && echo "OK ${doc:t}"
    break
  done
done
