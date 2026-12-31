# 데스크톱 뷰어 (macOS, Windows)

`ttoryeot-desktop`은 HWP/HWPX를 보는 데스크톱 앱입니다. 열기, 닫기, 탭 전환, 쪽 넘겨 보기,
확대·축소, 주석 모드에 더해 HWPX와 HML은 문단과 표 칸의 글을 고쳐 같은 형식으로 저장할 수 있습니다.
엔진(`hwp-core`, `ttoryeot`)에 한 방향으로만
의존하는 플랫폼 모듈이므로 이 크레이트를 지워도 엔진과 다른 모듈은 그대로 빌드됩니다.

## 쓰는 법

- 열기: `열기` 단추, ⌘O / Ctrl+O, 창에 끌어다 놓기, 명령줄 인자(`ttoryeot-viewer 문서.hwp`)
- 닫기: 탭의 `×`, ⌘W / Ctrl+W
- 암호 문서: 암호 입력란이 나옵니다. 틀리면 다시 묻습니다.
- 확대: `−`, `+`, `폭 맞춤`, ⌘= / ⌘- / ⌘0 (Windows는 Ctrl). macOS는 메뉴 막대(파일·편집·보기)가 있어 한글을 조합하는 중에도
  ⌘Z·⌘S·⌘C 같은 단축키가 바로 먹습니다.
- 글 고치기(HWPX·HML): 한/글처럼 보이는 그대로 고칩니다. 글자를 누르면 그 자리에 커서가 서고, 치는 대로
  쪽이 실제 글꼴·간격·줄 나눔으로 바로 다시 그려집니다(한글 조합 중인 글자도 보입니다). 끌어서 고르고,
  두 번 눌러 낱말을 고르며, ↑↓·Home·End(⌘←→)는 화면의 줄을 따릅니다. 다른 문단을 누르거나 Enter·Esc를
  누르면 그 문단을 반영합니다. ⌘Z / Ctrl+Z는 고치는 중에는 그 문단 안에서, 반영한 뒤에는 문단 단위로
  되돌립니다. 고친 탭은 이름 앞에 `●`가 붙습니다. 글자 모양·문단 모양·줄 간격은 그대로이고, 글자 수가 달라지면
  그 문단의 줄을 다시 나누고 뒤 내용을 밀고 당깁니다. 서식이 다른 글에 걸친 글처럼 고칠 수 없는 글은 커서 아래에
  까닭을 보여 주고 바로 앞 글로 돌아갑니다. Ctrl+Enter(맥은 ⌘·Control+Enter도)와 Shift+Enter는 문단 안에서 줄을 바꿉니다
  (한/글의 강제 줄 나눔). 빈 문단도 누르면 커서가 서고 바로 글을 넣습니다(표·그림만 든 문단은 아직 아닙니다).
  치는 동안의 미리 보기는 화면에 보이는 쪽만 PDF로 만들어 큰 문서에서도 빨리 따라옵니다. HWP 파일은 보기만 됩니다.
- 서식: 글을 고르는 중에 **글과 문단**을 열면 굵기, 기울임, 글자 크기와 색, 문단의 배치와 줄 간격을 바꿀 수 있습니다.
  **표와 그림**에서는 행·열 추가와 삭제, 높이·너비, 칸 안쪽 여백과 글 위치를 바꿀 수 있습니다.
  합친 칸 사이에 행이나 열을 넣으면 칸이 넓어집니다. 행이나 열을 지울 때 합친 칸의 일부가 남으면 그 안의 글과 테두리도 남습니다.
  합친 칸의 전체 크기만 기록된 경우 그 안의 한 행이나 열의 크기는 따로 바꿀 수 없습니다.
  합칠 첫 칸과 끝 칸을 고르면 글을 읽는 순서대로 한 칸에 모읍니다. 나누면 글은 왼쪽 위 칸에 남습니다.
  그림은 크기를 바꿀 수 있고, 글과 따로 놓인 그림과 도형은 위치를 바꿀 수 있습니다.
- 저장(⌘S / Ctrl+S)은 현재 파일에 씁니다. 다른 곳에서 파일이 바뀌었거나 파일 이름 끝이 형식과 다르면
  **다른 이름으로 저장**을 사용하세요. 저장하지 않고 탭을 닫거나 끝내면 저장할지 묻습니다.
- 주석(댓글): `주석` 단추나 ⌘⇧A / Ctrl+Shift+A로 주석 모드를 켭니다. 요소를 누르거나 영역을 끌어
  고르면 그 옆에 댓글 칸이 뜨고, `저장`(⌘Enter / Ctrl+Enter)하면 쪽 위에 번호 핀이 남습니다. 문단 하나를
  고르면 `바꿀 글`도 적어 둘 수 있습니다. 핀이나 아래 목록의 `열기`로 고치거나 지웁니다. 주석 모드에서는
  글을 고치지 않습니다.
- 에이전트에게 맡기기: 아래 목록의 `에이전트에게 보내기`가 요청 한 줄과 문서 경로를 복사합니다. 이것을
  Codex나 Claude 같은 에이전트 대화에 붙여 넣으면, 에이전트가 또렷 MCP의 `list_annotations`로 댓글과 고른
  자리(경로, 글, 잘라 그린 그림)를 읽고 `replace_text`(`in_place`)로 문서를 바로 고친 뒤 `resolve_annotation`으로
  해결 표시합니다. 해결된 핀은 회색 ✓로 바뀌고 목록에 에이전트가 남긴 말이 보입니다(1초마다 다시 읽습니다).
- 에이전트와 대화하며 고치기: 에이전트에게 "또렷에서 ○○ 파일 열어 줘"라고 하면 MCP `open_in_viewer`가 이 앱을
  띄우거나(꺼져 있을 때) 새 탭으로 열고 창을 앞으로 가져옵니다. 주석을 남기고 "반영해 줘"라고 하면 에이전트가
  문서를 고치고, 앱은 바뀐 파일을 바로 다시 읽어 보여 줍니다(`바뀐 문서를 다시 불러왔어요`). ⌘Z / Ctrl+Z로
  에이전트가 고치기 전으로 돌아갈 수 있고, 고치기 전 사본은 주석 폴더의 `backups`에도 남습니다. 저장하지 않고
  고친 것이 있으면 바뀐 파일로 덮지 않고 알립니다.
- 주석은 문서 파일을 건드리지 않고 앱 데이터 폴더에 문서마다 JSON 하나로 둡니다. macOS는
  `~/Library/Application Support/Ttoryeot/notes`, Windows는 `%APPDATA%\Ttoryeot\notes`, 그 밖에는
  `$XDG_DATA_HOME/Ttoryeot/notes`입니다(`XDG_DATA_HOME`이 없으면 `~/.local/share/Ttoryeot/notes`).
  `TTORYEOT_NOTES_DIR`로 바꿀 수 있습니다. MCP 서버도 같은 규칙을 씁니다.

## 그리는 방법

엔진 일꾼 스레드 하나가 글꼴 색인을 들고 문서를 PDF로 바꾼 뒤, 화면에 보이는 쪽만 hayro로 그립니다.
화면 배율이 바뀌면 그 쪽만 다시 그리고, 보이는 쪽에서 세 쪽 넘게 떨어진 쪽의 이미지는 버립니다.
글꼴은 앱에 함께 싣는 글꼴 폴더(macOS `Contents/Resources/fonts`, Windows 실행 파일 옆 `fonts`)를
먼저 보고, 그다음 운영체제 글꼴 폴더를 봅니다.

## 사용 허가

데스크톱 앱(0.2.0부터)은 소스를 공개하지 않는 무료 앱입니다. 저장소의 MIT·Apache-2.0을 따르지 않고(`license = "LicenseRef-Ttoryeot-Desktop"`),
묶음에는 `packaging/NOTICE.txt`(이용 안내)와 제3자 고지 `THIRD_PARTY_NOTICES.txt`, 글꼴의 OFL 전문만 넣습니다.

## 묶기 (서명하지 않음)

```bash
# macOS: universal(arm64+x86_64) 또렷.app과 ttoryeot-desktop-<판>-macos-universal.dmg
ttoryeot-desktop/packaging/build-macos-dmg.sh <출력 폴더> [글꼴 폴더]
# Windows x64 휴대용 zip: ttoryeot-desktop-<판>-windows-x64.zip
#   (rustup target add x86_64-pc-windows-gnu, brew install mingw-w64)
ttoryeot-desktop/packaging/build-windows-zip.sh <출력 폴더> [글꼴 폴더]
# Windows x64 설치 파일: ttoryeot-desktop-<판>-windows-x64-setup.exe (zip도 함께 생김, brew install makensis)
ttoryeot-desktop/packaging/build-windows-setup.sh <출력 폴더> [글꼴 폴더]
```

출력 폴더는 저장소 밖에 둡니다. 판은 `ttoryeot-desktop/Cargo.toml`의 `version`에서 읽어 `Info.plist`와 설치 파일에 넣습니다.
세 스크립트 모두 `RUSTFLAGS`(이미 있으면 그 뒤에)에 `--remap-path-prefix`로 `$HOME`, 저장소, cargo 대상 폴더를
바꿔 넣어, 실행 파일에 이 컴퓨터의 경로가 남지 않게 합니다.

- `.app`의 `Contents/Resources`와 Windows 폴더에는 `NOTICE.txt`, `THIRD_PARTY_NOTICES.txt`, `fonts/`(글꼴과 `OFL*.txt`)가 들어갑니다.
- 설치 파일(`packaging/windows/ttoryeot-desktop-setup.nsi`)은 관리자 권한 없이 `%LOCALAPPDATA%\Programs\ttoryeot`에 설치하고,
  `NOTICE.txt`를 사용권 쪽에 보여 주고, 시작 메뉴 `또렷`과 바탕 화면 바로 가기(고를 수 있음, 기본 켬)를 만들고,
  HKCU의 앱 및 기능에 제거 프로그램을 등록합니다. 파일 연결과 Path는 건드리지 않습니다.
- 서명·공증은 손으로 합니다. dmg는 만든 뒤 서명·공증하고, Windows 설치 파일은 지금은 서명하지 않습니다.

의존 크레이트나 저장소 `THIRD_PARTY_NOTICES.md`의 "옮겨 쓴 코드"가 바뀌면 제3자 고지를 다시 만듭니다.
GPL·LGPL·AGPL만 허가하는 크레이트가 들어오면 실패합니다.

```bash
ttoryeot-desktop/packaging/third-party-notices.sh   # packaging/THIRD_PARTY_NOTICES.md를 다시 만든다 (cargo-about 필요)
```

글꼴 폴더에는 `NotoSerifKR-Regular.otf`, `OFL.txt`(앱인토스 묶음과 같은 고정판)와
`tools/bundle-fonts.py <글꼴 폴더>`가 만드는 `NotoSansKR-Regular-subset.otf`, `NotoSansKR-Bold-subset.otf`,
`TtoryeotHand-Regular.ttf`(손글씨 대체 글꼴, 나눔손글씨 펜을 줄이고 이름을 바꾼 것), `OFL-*.txt`를 둡니다.
모두 SIL OFL 1.1입니다. Windows 실행 파일은 Windows 10 이상에 기본으로 있는
DLL만 씁니다.

### HWP 5에서 편집 시작하기

파일 메뉴에서 **본문 글자를 편집용 HWPX로 저장**을 고르면 새 파일로 저장하고 편집 탭으로 엽니다.
본문과 표 칸의 글은 편집할 수 있는 문단이 됩니다. 사본에는 기본 서식이 적용되며 표 구조와 그림은 빠집니다.
암호·배포용 문서와 변경 추적 문서는 이 방식으로 사본을 만들 수 없습니다.

## 아직 하지 않은 것

- Windows 코드 서명: 설치 파일과 실행 파일은 서명하지 않아 SmartScreen 경고가 뜹니다.
- macOS Finder에서 문서를 두 번 눌러 여는 것(Apple 이벤트 `odoc`)은 아직 받지 않습니다. 열기 단추와
  끌어다 놓기, `open -a 또렷 --args 문서.hwp`는 됩니다.
- Windows 실기기 확인: 교차 빌드만 했고 실제 Windows에서 앱과 설치 파일을 띄워 보지 않았습니다.
