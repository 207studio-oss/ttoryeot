#!/bin/zsh
# 유휴 지킴이를 한/글을 띄우지 않고 시험한다. 유휴 시간은 파일로 흉내 내고, open은 가짜로 바꾼다.
# 쓰기: zsh tools/hwp_reference/test-guard.sh
set -u
here=${0:A:h}
tmp=$(mktemp -d)
mkdir -p $tmp/bin $tmp/out
fail=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi }

# 가짜 open: 받은 인자를 적기만 하고 아무것도 띄우지 않는다.
print -r -- '#!/bin/zsh
print -r -- "$*" >> '"$tmp"'/open.log' > $tmp/bin/open
chmod +x $tmp/bin/open
touch $tmp/doc.hwpx

# 1. 기준은 600초 아래로 내릴 수 없다.
HWP_IDLE_MIN=60 zsh $here/export-pdf.sh $tmp/out $tmp/doc.hwpx > $tmp/1.log 2>&1
check "600초보다 짧은 기준은 거절" '[[ $? == 2 ]] && grep -q 600 $tmp/1.log'

# 2. 사람이 쓰는 중(유휴 5초)이면 열지 않고 기다리기만 한다.
echo 5 > $tmp/idle
PATH=$tmp/bin:$PATH HWP_IDLE_CMD="cat $tmp/idle" HWP_POLL=1 zsh $here/export-pdf.sh $tmp/out $tmp/doc.hwpx > $tmp/2.log 2>&1 &
pid=$!
sleep 3
check "쓰는 중에는 WAIT" 'grep -q WAIT $tmp/2.log'
check "쓰는 중에는 open을 부르지 않음" '[[ ! -e $tmp/open.log ]]'

# 3. 유휴가 되면 뒤에서(-g -j) 연다. 여는 중 입력이 생기면 PAUSE하고 다시 기다린다.
echo 700 > $tmp/idle
sleep 3
check "유휴가 되면 open -g -j" 'grep -q -- "-g -j -a Hancom Office HWP" $tmp/open.log 2>/dev/null'
echo 3 > $tmp/idle
sleep 4
check "입력이 생기면 PAUSE" 'grep -q PAUSE $tmp/2.log'
opens=$(wc -l < $tmp/open.log)
sleep 2
check "PAUSE 뒤에는 다시 열지 않음" '[[ $(wc -l < $tmp/open.log) == $opens ]]'
kill $pid 2>/dev/null; wait $pid 2>/dev/null

# 4. 스크립트에 키 입력이 없다.
check "keystroke·key code 없음" '! grep -hvE "^\s*#" $here/hwp-gui.zsh $here/export-pdf.sh $here/resave.sh | grep -qE "keystroke|key code"'

rm -rf $tmp
exit $fail
