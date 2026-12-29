# 한/글 Mac 12.30.0 GUI 자동화의 공통 부분. export-pdf.sh, resave.sh가 source로 읽는다.
#
# 이 맥은 사람이 쓰는 기계다. 그래서 아래를 지킨다.
# - 사용자 입력이 HWP_IDLE_MIN초(기본·최소 600초) 넘게 없을 때만 한/글을 띄운다.
# - 돌리는 중에 입력이 한 번이라도 생기면 띄운 한/글을 바로 끝내고, 다시 유휴가 될 때까지 기다린다.
# - 한/글은 open -g -j로 열어 앞으로 띄우지 않는다. 앞으로 나오면 원래 앱을 다시 앞으로 돌린다.
# - 키 입력(keystroke, key code)은 쓰지 않는다. 메뉴와 단추는 손쉬운 사용(AX)으로 직접 누른다.
# - 예상하지 못한 대화 상자는 취소 쪽 단추로 닫고 그 문서는 실패로 넘긴다. 사람이 눌러야 하는 길은 없다.
# - 이 스크립트가 띄우지 않은 한/글(사람이 연 것)은 끝내지 않는다. 그런 한/글이 떠 있으면 기다린다.

HWP_BUNDLE=com.hancom.office.hwp12.mac.general
HWP_APP="Hancom Office HWP"
HWP_IDLE_MIN=${HWP_IDLE_MIN:-600}
HWP_POLL=${HWP_POLL:-60}
if (( HWP_IDLE_MIN < 600 )); then
  echo "HWP_IDLE_MIN은 600초보다 작게 둘 수 없다" >&2
  exit 2
fi
HWP_PID=""        # 이 스크립트가 띄운 한/글
HWP_PREV_FRONT="" # 띄우기 전 맨 앞 앱

# 마지막 입력 뒤로 지난 초. 시험할 때만 HWP_IDLE_CMD로 바꾼다.
hwp_idle() {
  if [[ -n ${HWP_IDLE_CMD:-} ]]; then
    eval "$HWP_IDLE_CMD"
  else
    ioreg -c IOHIDSystem | awk '/HIDIdleTime/ {print int($NF / 1000000000); exit}'
  fi
}

hwp_running_pids() { pgrep -f "$HWP_APP.app/Contents/MacOS" }

# 유휴가 HWP_IDLE_MIN을 넘고, 사람이 띄운 한/글이 없을 때까지 기다린다.
hwp_wait_idle() {
  local said=0 idle
  while true; do
    idle=$(hwp_idle)
    if (( idle >= HWP_IDLE_MIN )) && [[ -z $(hwp_running_pids) ]]; then
      (( said )) && echo "RESUME idle ${idle}s" >&2
      return 0
    fi
    if (( ! said )); then
      if [[ -n $(hwp_running_pids) ]]; then
        echo "WAIT 한/글이 이미 떠 있다(사람이 연 것일 수 있어 건드리지 않는다)" >&2
      else
        echo "WAIT 입력 뒤 ${idle}s, ${HWP_IDLE_MIN}s가 될 때까지 기다린다" >&2
      fi
      said=1
    fi
    sleep $HWP_POLL
  done
}

# 사람이 입력했으면 참. 유휴 시간은 입력이 없으면 줄지 않으므로, 기준보다 작아졌다는 것은 입력이 있었다는 뜻이다.
hwp_user_back() { (( $(hwp_idle) < HWP_IDLE_MIN )) }

# 기다리는 고리에서 부른다. 사람이 돌아왔으면 1을 돌려준다.
hwp_tick() {
  sleep ${1:-0.5}
  ! hwp_user_back
}

hwp_ui() {
  osascript -e "tell application \"System Events\" to tell (first process whose bundle identifier is \"$HWP_BUNDLE\")" \
    -e "$1" -e "end tell" 2>&1
}

hwp_windows() { hwp_ui 'get name of every window' }

# 이 스크립트가 띄운 한/글만 끝낸다. 저장하지 않는다.
hwp_quit() {
  [[ -n $HWP_PID ]] || return 0
  if kill -0 $HWP_PID 2>/dev/null; then
    osascript -e "tell application id \"$HWP_BUNDLE\" to quit saving no" >/dev/null 2>&1
    for i in {1..20}; do kill -0 $HWP_PID 2>/dev/null || break; sleep 0.5; done
    kill -0 $HWP_PID 2>/dev/null && kill -TERM $HWP_PID 2>/dev/null
    for i in {1..10}; do kill -0 $HWP_PID 2>/dev/null || break; sleep 0.5; done
    kill -0 $HWP_PID 2>/dev/null && kill -KILL $HWP_PID 2>/dev/null
  fi
  HWP_PID=""
}

trap 'hwp_quit' EXIT
trap 'hwp_quit; exit 130' INT TERM

hwp_front_bundle() {
  osascript -e 'tell application "System Events" to get bundle identifier of first process whose frontmost is true' 2>/dev/null
}

# 한/글이 맨 앞에 나왔으면 원래 앱을 다시 앞으로 돌린다.
hwp_keep_background() {
  local front=$(hwp_front_bundle)
  if [[ $front == $HWP_BUNDLE && -n $HWP_PREV_FRONT && $HWP_PREV_FRONT != $HWP_BUNDLE ]]; then
    osascript -e "tell application id \"$HWP_PREV_FRONT\" to activate" >/dev/null 2>&1
    echo "NOTE 한/글이 앞으로 나와 $HWP_PREV_FRONT 을(를) 다시 앞으로 돌렸다" >&2
  fi
}

# 문서를 뒤에서 열고, 그 이름의 창이 생길 때까지 기다린다.
# 0: 열림, 1: 실패, 75: 사람이 돌아옴
hwp_open() {
  local file=$1 name=${1:t}
  HWP_PREV_FRONT=$(hwp_front_bundle)
  open -g -j -a "$HWP_APP" "$file" || return 1
  for i in {1..40}; do
    HWP_PID=$(hwp_running_pids | head -1)
    [[ -n $HWP_PID ]] && break
    hwp_tick || return 75
  done
  [[ -n $HWP_PID ]] || return 1
  for i in {1..90}; do
    hwp_keep_background
    [[ "$(hwp_windows)" == *"$name"* ]] && return 0
    # 숨긴 채 뜬 앱은 창을 손쉬운 사용에 내놓지 않을 수 있다. 앞으로 부르지 않고 보이게만 한다.
    (( i == 20 )) && hwp_ui 'set visible to true' >/dev/null
    hwp_tick || return 75
  done
  return 1
}

# 메뉴 항목을 AX로 누른다(앞으로 띄우지 않는다).
hwp_menu() {
  hwp_ui "click menu item \"$2\" of menu 1 of menu bar item \"$1\" of menu bar 1"
}

# 창 안의 단추를 이름 차례대로 찾아 처음 있는 것을 누른다. 눌렀으면 0.
hwp_click_button() {
  local window=$1; shift
  local label result
  for label in "$@"; do
    result=$(hwp_ui "if exists button \"$label\" of window \"$window\" then
click button \"$label\" of window \"$window\"
return \"clicked\"
end if
repeat with s in sheets of window \"$window\"
if exists button \"$label\" of s then
click button \"$label\" of s
return \"clicked\"
end if
end repeat
return \"none\"")
    [[ $result == clicked ]] && return 0
  done
  return 1
}

hwp_buttons() {
  hwp_ui "get name of every button of window \"$1\""
}

# 허용한 창 말고 다른 창(대화 상자)이 있으면 취소 쪽 단추로 닫는다. 닫은 것이 있으면 0.
hwp_dismiss_unexpected() {
  local allowed=("$@") dismissed=1 w
  local -a windows
  windows=("${(@s:, :)$(hwp_windows)}")
  for w in $windows; do
    [[ -z $w ]] && continue
    (( ${allowed[(Ie)$w]} )) && continue
    echo "NOTE 예상하지 못한 창 '$w' (단추: $(hwp_buttons "$w"))" >&2
    hwp_click_button "$w" "취소" "Cancel" "아니요" "No" "닫기" "Close" "확인" "OK" && dismissed=0
  done
  return $dismissed
}
