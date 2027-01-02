# 변경 기록

## 0.3.6 / 데스크톱 0.2.13

- **DOCX · RTF · DOC · HWP 3.0 정밀 파서 확장**:
  - `ttoryeot-docx`: OMML 수식(`<m:oMath>`/`<m:oMathPara>` -> `ttoryeot-equation` 및 자동 수식 크기·기준선 측정), 그림 자르기(`<a:srcRect>`), 쪽 테두리(`<w:pgBorders>`), 동적 쪽 필드(`PAGE`·`NUMPAGES`·`SECTIONPAGES`)를 지원합니다.
  - `ttoryeot-rtf`: 표 셀·문단 테두리 및 음영, 각주(`\footnote`), 번호·글머리표 목록(`\listtable`/`\listoverridetable`/`\ls`/`\ilvl` 및 구형 `\listtext`/`\pntext`), 필드(`\field` `PAGE`/`NUMPAGES`/`HYPERLINK`)를 지원합니다.
  - `ttoryeot-doc`: 각주(`PlcffndRef`/`PlcffndTxt`), 표 테두리(`TAPX` `0xD605`/`0xD613`/`0xD608`), 셀 음영(`0xD609`/`0xD612`/`0xD616`/`0xD61C`), `PAGE`/`NUMPAGES` 필드를 지원합니다.
  - `hwp-hwp3`: 문단 모양 187바이트 오프셋 정합화, 다단(`ColumnDef`), 제어 코드 10 수식 개체(`box_type == 2`)를 지원합니다.
- **메모리 구조 경량화 및 정밀 시각 보정**:
  - `hwp-model`: `RunItem` 대형 배리언트(`Table`/`Picture`/`Shape`/`Note`/`Compose`)를 박싱해 열거형 크기를 1,100B+에서 80B 이하로 줄였습니다(JSON 출력 동일).
  - `ttoryeot-layout`: `scene::Item` 박싱 및 `Item::FillRect` 무할당 사각형 도입으로 장면 항목 크기를 128B에서 40B 이하로 줄이고, 그림 자르기 1px 부동소수점 경계 번짐을 수정했습니다.
  - `ttoryeot-fonts`: `ink_of` 수직 경계 초기값 역전 버그를 수정해 근호·적분·괄호 등 대형 수식 기호의 잉크 경계가 정확히 계산되도록 고쳤습니다.
- **CLI · 앱인토스 오류 문구 정합화**: `Hwp3Unsupported`·`HwpmlUnsupported` 안내 문구를 현재 지원 상태에 맞게 정리했습니다.

## 0.3.5 / 데스크톱 0.2.12

- **문서 형식 확장 (6개 파서 크레이트 추가)**: HWP 3.0(`hwp-hwp3`), HWT·HWTX 서식, MS Word `DOCX`/`DOCM`/`DOTX`(`ttoryeot-docx`), 바이너리 `DOC`(`ttoryeot-doc`), `RTF`(`ttoryeot-rtf`)를 통합 엔진에서 바로 파싱·조판·PDF/PNG 렌더·추출합니다.
- **한컴·MS Word 정밀 충실도 보강 (23건)**:
  - `ttoryeot-metafile`: WMF/EMF 문자셋(`encoding_rs`) 및 DBCS `dx` 배열 보정.
  - `hwp-hwp3`: 그림 헤더 치수, 벡터 도형, 32바이트 WMF/래스터 스트림 처리.
  - `hwp-hwp5`: 머리말·꼬리말 `PAPER` 기준 부동 좌표 정규화 및 `HWPTAG_PAGE_BORDER_FILL` bit 0(`PAPER`/`CONTENT`) 명세 정합화.
  - `ttoryeot-layout`: 다중 행 표 쪽 분할, `SQUARE` 부동 감싸기, 장식 탭 측정, 음수 오프셋 비밀어내기 `PARA` 도형 기준 보정, `AT_LEAST`/`FIXED` 셀 문단 뒤 간격 반영.
  - `ttoryeot-docx`: 문단/런 속성 격리, 음수 `tblInd`, 대형 제목 줄 간격 유지, 자동 표 폭 계산, `<w:pBdr w:space>` 여백, 균등 `tblGrid` 대신 명시 `tcW` 우선, 표 셀 `AT_LEAST` 줄 상자 높이 반영.
  - `ttoryeot-doc` · `ttoryeot-rtf`: 대용량 PAPX·`PlcfLst` 번호·STSH 상속·DOP 변경 추적·하이퍼링크 및 RTF 120% 단줄 보정·`af`/`lin`/`rin` 제어어 지원.
- **데스크톱 0.2.12**: 파일 열기 대화상자, 드롭 안내, macOS `Info.plist`에 `.hwp`/`.hwpx`/`.hml`/`.hwpml`/`.hwt`/`.hwtx`/`.docx`/`.docm`/`.dotx`/`.doc`/`.rtf` 11개 확장자를 등록했습니다.

## 아직 배포하지 않음

### 손상·악성 입력 견고성과 공개 API 변경

- `ttoryeot::files`를 더했습니다: `create_new_file`, `replace_file`, `replace_file_if_unchanged`.
- `ttoryeot::notes::update`를 더하고 `notes::save`는 비공개로 바꿨습니다. `NoteBook::add`는 `Result<u32, String>`을
  돌려주고, `notes::load`는 문서 키가 다르거나 번호가 겹치거나 `next_id`가 잘못된 주석 파일을 거절합니다.
- `view::inspect`는 지원하지 않는 암호 방식을 `opened: false` 보고 대신 이유가 담긴 오류로 돌려줍니다.
- PDF를 쓸 때 문서 하나에서 동시에 푸는 BMP 화소를 512MiB로 제한하고, 넘으면 오류를 돌려줍니다.
- `Fatal::UnsupportedEncryption`과 `UnsupportedEncryptionDetail`을 `UnsupportedEncryption(String)` 하나로
  합쳤습니다. 종류 이름과 JSON은 같습니다.
- `FormatHint`와 `ParseOptions::hint`를 없앴고, `frame::parse_frame`은 바이트만 받습니다.
- `WarningKind`의 `PictureWithoutRef`, `ExtensionMismatch`, `UnknownControl`과 저장 필드 `BorderFill::gradient`를
  없앴습니다. 버전 1 JSON의 `gradient` 키는 `gradation`에서 만들어 그대로 냅니다.
- `normalize_grid`는 문서 전체가 나눠 쓰는 `GridBudget`, 구역 번호, 경고 목록을 받습니다.
- `hwp-model`에 `Section::paragraph_lists`·`paragraph_lists_mut`, `column_count`, `gradient_step`, `millimetres`,
  `note_line_type`, `note_width`, `compose_matrix`(`MatrixStep`)를 더했습니다.
- `edit::find_text`는 `limit`를 받고 전체 개수와 그만큼의 일치 항목을 담은 `Found`를 돌려줍니다.
- `scene::Page::content_scale`을 더하고 수식 조판 결과의 `hs` 필드를 없앴습니다.
- WMF·EMF 처리를 `ttoryeot-metafile`로, 글꼴 색인·폭 표·대체 규칙을 `ttoryeot-fonts`로 나눴습니다.
  `hwp_model::metafile`, `hwp_model::wmf`, `ttoryeot_layout::fonts`·`profile`·`subst` 같은 기존 경로는 그대로 씁니다.

### 데스크톱 0.2.1: macOS 메뉴 막대와 단축키

- 한글을 조합하는 중에 누른 ⌘Z·⌘S·⌘C 같은 첫 단축키가 먹히지 않던 것을 고쳤습니다(창 층 winit이 조합을 마치는 ⌘키를
  앱에 넘기지 않음). macOS 메뉴 막대(또렷·파일·편집·보기·윈도우)를 더해, 단축키를 입력기보다 먼저 메뉴가 받습니다.
- 확대 ⌘=(또는 ⌘+), 축소 ⌘-, 폭 맞춤 ⌘0을 더했습니다(Windows는 Ctrl). 고치는 중의 ⌘⇧Z는 다시 실행입니다.
- 메뉴에 `muda`를 macOS에서만 씁니다. 제3자 고지를 다시 만들었습니다.

### 데스크톱: 줄 바꿈, 빈 문단에 글 넣기, 빠른 미리 보기

- Ctrl+Enter(맥은 ⌘·Control+Enter도)와 Shift+Enter로 문단 안에서 줄을 바꿉니다. HWPX에는 `hp:lineBreak`로 들어갑니다.
- 빈 문단을 누르면 커서가 서고 글을 넣을 수 있습니다. 엔진에 `hwp_core::hwpx::edit::fill_empty_paragraph`를 더했고,
  파서는 HWPX 문단마다 구역 XML에서의 자리 `Paragraph::origin`(`ParagraphOrigin`: 구역, 문단 요소 차례)을, 구성 요소는
  `Component::origin`을 적습니다.
- 글 고치기 엔진은 글 안의 줄 바꿈을 글자 `\n`으로 다룹니다. 찾을 글·바꿀 글에 `\n`을 넣어 줄 바꿈을 찾고, 넣고, 지웁니다
  (MCP `replace_text`도 같습니다). 문단 구성 요소의 `content`와 글자 자리도 줄 바꿈을 `\n` 한 글자로 셉니다.
- 큰 문서 미리 보기: 문서를 한 번만 읽어 찾고 바꾸는 `edit::Editor`와 다시 읽어 확인하지 않는 `Check::Skip`(미리 보기용,
  반영할 때는 확인합니다)을 더했고, 미리 보기는 화면에 보이는 쪽만 PDF로 만듭니다. 시험 문서에서 미리 보기 한 번이
  36쪽 문서 353→157ms, 그림이 많은 15쪽 문서 107→20ms로 줄었습니다.
- 엔진 `scene::Page`와 그 항목을 복제할 수 있게 했습니다.

### 데스크톱: 보이는 그대로 고치기

- 따로 뜨던 고칠 칸을 없애고, 한/글처럼 쪽 위 글자를 눌러 그 자리에서 고칩니다. 치는 대로 실제 글꼴·간격·줄
  나눔으로 다시 그리고(미리 보기, 아직 반영하지 않음), 다른 문단을 누르거나 Enter·Esc로 반영합니다. 끌어서
  고르기, 두 번 눌러 낱말 고르기, 화면 줄을 따르는 ↑↓·Home·End, 한글 조합, 복사·붙여넣기를 지원합니다.
- 엔진의 문단 구성 요소에 글자마다의 자리 `chars`(`CharBox`: 글자 차례, 칸)를 더했습니다. 그리는 결과는
  바뀌지 않습니다(시험 문서 161개 PDF 바이트 동일).
- 나란히 놓인 좁은 칸에서 누른 자리가 옆 칸 문단으로 잡히던 것을 고쳤습니다.

### 데스크톱 앱 아이콘

- 데스크톱 앱에 또렷 로고(앱인토스 앱과 같은 디더 T) 아이콘을 넣었습니다. macOS 번들 아이콘(`AppIcon.icns`), 실행 중 Dock
  아이콘, Windows 실행 파일·설치 파일 아이콘, 창 아이콘입니다. 전에는 실행 중에 egui 로고가 떴습니다.
- 아이콘은 `ttoryeot-desktop/packaging/icon/make-icons.swift`가 2400px 원본에서 만듭니다. Windows 실행 파일에는
  `build.rs`가 mingw `windres`로 리소스를 넣습니다.

### 에이전트와 대화하며 고치기

- MCP에 `open_in_viewer`를 더했습니다. 문서를 또렷 데스크톱에 띄웁니다. 앱이 꺼져 있으면 켜고, 켜져 있으면
  새 탭으로 열어 창을 앞으로 가져옵니다(`page`로 쪽도 고릅니다).
- MCP `replace_text`에 `in_place`를 더했습니다. 새 파일 대신 그 문서를 바로 고치고, 고치기 전 사본을 주석 폴더의
  `backups`에 남깁니다. `output`은 `in_place`가 아닐 때만 줍니다.
- 데스크톱 앱은 에이전트의 열기 요청을 받아 탭으로 열고, 열린 문서가 밖에서 바뀌면 다시 읽어 보여 줍니다.
  ⌘Z로 바뀌기 전으로 돌아가며, 저장하지 않고 고친 것이 있으면 덮지 않고 알립니다.
- 글자 수를 바꾸면 그 문단의 줄을 다시 나눕니다. 여러 줄 문단에서 글자 수를 바꾸지 못하던 제한
  (`LayoutBound`, "줄 나눔 위치가 글자 수에 묶여 있어")을 없앴습니다. 고친 문단의 저장된 줄 배치만 지우고,
  또렷 배치기는 그 뒤 문단을 실제 아래에 쌓습니다. 시험 문서 161개 가운데 그림이 바뀐 것은 한 문서의
  0.016pt 이동뿐입니다.
- 엔진 `ttoryeot::notes`에 앱과 에이전트 도구가 주고받는 열기 요청(`OpenRequest`)과 앱 알림(`Presence`)을
  더했습니다.

### 주석 댓글과 에이전트 연결

- 데스크톱 주석 모드에서 요소를 누르거나 영역을 끌어 고르면 그 옆에 댓글 칸이 뜨고, 저장하면 쪽 위에
  번호 핀이 남습니다. 핀과 목록에서 고치고 지우며, `에이전트에게 보내기`로 에이전트에게 붙여 넣을 요청을
  복사합니다. 주석 모드에서는 두 번 눌러 글을 고치지 않습니다.
- MCP에 `list_annotations`, `resolve_annotation`, `find_components`를 더했습니다. 에이전트가 사람이 남긴
  댓글과 고른 자리를 읽고(고른 부분 그림 포함), 처리한 뒤 해결로 표시하며, 쪽의 요소를 직접 찾습니다.
- 엔진에 주석 저장 형식 `ttoryeot::notes`를 더했습니다. 문서 파일은 건드리지 않고 앱 데이터 폴더에
  문서마다 JSON 하나를 둡니다. 데스크톱과 MCP 서버가 같은 폴더 규칙(`TTORYEOT_NOTES_DIR`)을 씁니다.
- 데스크톱 앱에 클립보드 기능을 켰고, 제3자 고지를 다시 만들었습니다.

### 데스크톱: 문서 화면에서 바로 글 고치기

- HWPX 문단을 두 번 누르면 그 자리에서 글을 고칩니다. Enter로 반영하면 바뀐 부분만 HWPX에서 바꾸고
  쪽을 바로 다시 그립니다. Esc는 취소, ⌘Z / Ctrl+Z는 되돌리기, ⌘S / Ctrl+S는 저장입니다.
  같은 글이 문서 다른 곳에 있어도 누른 문단의 그 자리만 바꿉니다.
- 주석 모드 아래에 따로 뜨던 `찾을 글`·`바꿀 글` 칸과 `HWPX로 저장…` 단추를 없앴습니다.
- 고친 탭은 이름 앞에 `●`가 붙고, 저장하지 않고 닫거나 끝내면 저장할지 묻습니다.
- 엔진의 문단 구성 요소에 글 전체 `content`를 더했습니다. `text`는 지금처럼 앞부분 요약입니다.

### 데스크톱 앱 무료 배포 준비 (0.2.0)

- 데스크톱 앱 `ttoryeot-desktop`을 소스를 공개하지 않는 무료 앱으로 냅니다. 사용 허가를 저장소의
  MIT OR Apache-2.0에서 `LicenseRef-Ttoryeot-Desktop`으로, 판을 0.2.0으로 바꿨습니다. 다른 크레이트는 그대로입니다.
- 묶음에 `LICENSE-MIT`, `LICENSE-APACHE` 대신 `NOTICE.txt`(이용 안내)와 앱에 실제로 들어간 것만 담은
  제3자 고지 `THIRD_PARTY_NOTICES.txt`, 글꼴의 OFL 전문을 넣습니다.
- Windows 설치 파일(NSIS, 사용자별 설치, 서명 안 함)을 더했습니다. 결과 이름은
  `ttoryeot-desktop-<판>-macos-universal.dmg`, `-windows-x64.zip`, `-windows-x64-setup.exe`입니다.
- 묶기 스크립트가 `--remap-path-prefix`로 실행 파일에서 이 컴퓨터의 경로를 지웁니다.

### 오픈소스 공개 준비

- 라이선스를 MIT OR Apache-2.0으로 바꿨습니다.
- 명령줄에 `png`, `text`, `info`를 더했습니다. 모든 명령이 `--json`을 받습니다.
- stdio MCP 서버 `ttoryeot-mcp`를 더했습니다. 도구는 `read_document_info`, `extract_text`,
  `render_pdf`, `render_page_png`, `list_fonts`, `replace_text`입니다.
- crates.io용 이름을 정했습니다. 패키지 이름은 `ttoryeot-hwp-core`, `ttoryeot-krilla`이고,
  라이브러리 이름 `hwp_core`는 그대로입니다.
- 릴리스 압축 파일에 `ttoryeot-mcp`를 넣고, Linux와 Windows 대상을 더했습니다.
- `tools/perf/mem.sh`, `cold.sh`는 문서별 글꼴 목록을 `FONTMAP`으로, `same-output.sh`는
  채점 묶음 폴더를 `SCORE`로 받습니다.
- 개인 경로와 내부 문서 ID를 막는 `tools/check-private.sh`를 CI에 넣었습니다.

### 구성 요소 질의와 주석 모드

- 엔진에 `ttoryeot::components`를 더했습니다. `render_with_components`와
  `to_pdf_with_components`가 쪽마다 문단·표·칸·개체·머리말 등의 종류, 이름, 자리(pt)와
  `ink`·`hidden`·`behind`를 돌려줍니다. `at`, `in_rect`, `path`로 점, 영역, 경로를 묻습니다.
  기존 `render`, `to_pdf`의 출력은 그대로입니다.
- 데스크톱 뷰어에 주석 모드를 더했습니다. 도구줄의 `주석`이나 ⌘⇧A(Ctrl+Shift+A)로 켜고 Esc로
  끕니다. 가리키면 이름이, 누르면 `표 > 2행 3열 > 문단` 같은 경로가, 끌면 영역 안 모든
  요소가 아래 목록에 뜹니다. 그리지 않았거나 감췄거나 글 뒤에 깔린 요소는 점선으로 보입니다.

### HWPX 글 바꾸기

- `hwp_core::hwpx::edit`에 `find_text`와 `replace_text`를 더했습니다. HWPX의 짧은 글 한 군데를
  바꿔 HWPX로 다시 씁니다. 글자 속성, 문단 속성, 줄 간격은 바이트 그대로 두고, 고친 구역
  말고는 압축된 바이트를 그대로 복사합니다.
- 같은 글이 여러 군데면 전부 바꾸지 않고 `Ambiguous` 오류로 알립니다. 몇 번째인지(`occurrence`)
  를 주면 그 곳만 바꿉니다. 서식이 나뉜 곳에 같은 글이 더 있을 때, 여러 서식에 걸친 글,
  줄 배치를 옮길 수 없는 글, 암호·변경 추적 문서는 거절합니다.
- MCP에 `replace_text`를 더했습니다. 원본은 고치지 않고 확장자가 `.hwpx`인 새 파일만 만듭니다.
- 데스크톱 뷰어에서도 같은 함수로 HWPX의 짧은 글을 고칩니다(아래 "문서 화면에서 바로 글 고치기").

### 모듈 경계

- 엔진(`hwp-core`, `ttoryeot`)에서 플랫폼 코드를 뺐습니다. C ABI와 Swift 다리, iOS 스크립트는
  `ttoryeot-ffi`로, `hwp-dump`와 운영체제 글꼴 폴더는 `ttoryeot-cli`로, 전역 할당자는 새
  `ttoryeot-alloc`으로 옮겼습니다. C ABI와 XCFramework의 머리글, 심볼은 그대로입니다.
- 라이브러리 사용자가 바뀌는 곳은 세 가지입니다. `ttoryeot::fonts::default_paths`와
  `hwp_core::ffi`, `ttoryeot::allocator`가 없어졌습니다. `tools/build-ios.sh`와
  `tools/verify-ios.sh`는 `ttoryeot-ffi/ios/`로 옮겼습니다.
- 경계 검사(`tools/check-boundaries.py`)와 모듈별 CI를 넣었습니다.

### hwp-core

- HWPX 구역 XML을 문단 단위로 읽고 버려, 본문이 큰 문서의 최대 메모리를 줄였습니다.
- HWP5 EncryptVersion 0(DES) 암호 문서를 엽니다. UTF-16LE 암호 키 유도, DES-ECB, 스트림
  footer CRC 검사, 보호된 DocInfo의 256바이트 앞머리 제거, DEFLATE 뒤의 inner compact
  trailer(CRC32·길이·0 정렬) 검사를 포함합니다.
- 지원하지 않는 HWP5 EncryptVersion(1~3 등)은 `UnsupportedEncryption` 종류를 유지하면서
  버전과 지원 범위(0 DES, 4 AES)를 상세 문구에 적습니다. FileHeader가 평문이므로 암호를
  요구하기 전에 검사하며, HWPX manifest도 지원하지 않는 방식이면 암호를 요구하기 전에
  알립니다.
- 암호 없음·오답·지원하지 않는 방식은 계속 서로 다른 `Fatal`로 구분합니다. 스트림 footer
  CRC 불일치와 DES 블록 경계가 아닌 잘린 스트림은 `WrongPassword`가 아니라 손상으로
  다룹니다. DocInfo가 아닌 스트림은 `StreamChecksumMismatch` 경고를 남기고 읽을 수 있는
  부분을 계속 읽으며, 읽을 수 있는 구역이 없으면 `CorruptDocument`로 알립니다.
- `Fatal::UnsupportedEncryption`은 단위 variant로 남기고 상세 문구는 새
  `Fatal::UnsupportedEncryptionDetail`에 담습니다. 손상은 새 `Fatal::CorruptDocument`로
  구분합니다.
- HWP5 `BinData`와 HWPX `isEmbedded` 글꼴을 그림이 아니라 글꼴 얼굴로 읽습니다.
  HWPX manifest의 `media-type`도 글꼴 판별에 씁니다.
- HWPX manifest에 이미 읽은 `BinData` 항목을 이름이 다른 항목으로 한 번 더 넣지 않습니다.
- HWPX manifest에 없는 ZIP `BinData`는 글꼴 얼굴 선언이 있으면 `isEmbedded`인 항목만 글꼴로
  보고, 확장자만으로 `isEmbedded="0"` 항목을 글꼴로 올리지 않습니다.
- HWPX 구역의 `outlineShapeIDRef`와 HWP5 구역 정의의 개요 번호 참조를 읽어 개요 문단의
  번호 모양을 고릅니다. 일반 문단 번호는 기존처럼 문단의 번호 참조를 사용합니다.
- HWPX 글자 외곽선과 그림자의 `type="NONE"`은 공통 모델에서도 꺼진 상태로 읽습니다.

### iOS 연결

- PDF 바이트, 쪽 수, 파서 경고, 글꼴 얼굴 상태와 구분된 오류를 반환하는 C ABI와 Swift
  래퍼를 더했습니다. iOS 기기·arm64 시뮬레이터 XCFramework는 파서 C ABI도 함께 제공합니다.

### ttoryeot

- 표 테두리 선을 한/글 12.30.0처럼 쪽 본문 원점과 원점에서 변까지의 거리를 따로 1/600인치 격자에
  반올림해 놓습니다. 겹선 두 선은 격자에 맞춘 선 굵기의 1.5배씩 벌립니다. 변경 추적으로 줄인 쪽은
  배율이 한/글과 약 0.1% 달라 이전 규칙을 그대로 씁니다. 우리 선 자리 중 기준 PDF와 같은 비율이
  홀드아웃에서 59.3%에서 91.1%로 늘었습니다.
- 칸 너비 합이 표 너비보다 짧은 줄이 있는 표도 오른쪽 끝을 한/글처럼 저장된 표 너비에 둡니다. 전에는
  짧은 줄이 열 너비를 정해 오른쪽 테두리가 약 1pt 안쪽에 그려졌습니다.
- 8비트 회색·RGB PNG는 풀고 다시 압축하지 않고 압축 데이터를 그대로 PDF에 넣습니다. 합성
  1200×800 RGB 그림 하나당 시간이 약 2.4ms에서 0.02ms로 줄었습니다. 이를 위해 krilla 0.8.2
  수정본을 `vendor/krilla`에 둡니다.
- 8비트 RGBA·팔레트·투명색 PNG는 풀어서 색과 알파를 나누되, deflate 수준 6 대신 Up 필터와
  `fdeflate`(잘 눌리는 그림은 수준 2)로 압축합니다. 큰 RGBA 그림이 많은 문서는 3~4배 빨라집니다.
- 위 PNG 중 체크섬은 맞고 압축 데이터가 깨진 그림이 있어도 문서 전체의 PDF 쓰기가 실패하지 않습니다.
- macOS에서 문서를 거듭 열어도 최대 메모리가 늘지 않게 하는 `allocator::Allocator`를 더했습니다.
  `ttoryeot-ffi`와 CLI는 등록해 두었고, Rust로 직접 쓰는 앱은 전역 할당자로 등록해야 합니다.
  macOS 밖에서는 시스템 할당자와 같습니다.
- 문단을 기준으로 가로 배치된 떠 있는 개체를 문단 좌우 여백 안에서 정렬합니다. 문서 첫머리의
  두 단을 가로지르는 개체 위로 단 구분선이 잘못 올라가는 경우를 바로잡았습니다.
- 글자색과 별도로 저장된 취소선 색을 사용합니다. 서로 이웃한 취소선도 색이 다르면 나눠
  그립니다. 취소선 모양은 아직 실선만 지원합니다.
- 이름과 대체 규칙에서 얼굴을 찾지 못하면 PDF 포함이 허용된 색인 얼굴도 시도합니다.
  선택한 얼굴에 글리프가 없을 때도 다른 포함 가능한 얼굴을 찾습니다. 같은 글꼴과 같은
  쪽 나눔을 보장하지는 않습니다.
- 문서에 내장된 글꼴을 문서별 메모리 색인으로 붙여 씁니다. 글꼴 파일을 디스크에 쓰지 않습니다.
- 내장 얼굴을 설치된 얼굴보다 먼저 고르고, 앞 문서의 내장 얼굴은 다음 문서 전에 지웁니다.
  얼굴 번호를 다시 쓰지 않아 지난 `Page`가 다음 문서의 얼굴로 조용히 그려지지 않습니다.
- 후보 이름의 내장·설치 얼굴을 먼저 찾고, 실패할 때만 대체 이름을 같은 차례로 찾습니다.
- OS/2 `fsType`을 OpenType 규격대로 풉니다. `0x0000`·`0x0004`·`0x0008`은 부분 집합으로
  넣고, `0x0002`(포함 금지)·`0x0200`(비트맵만 허가)·알 수 없는 값은 윤곽선도 남기지 않고
  글꼴이 없을 때와 같은 대체 사슬로 그립니다. `0x0100`(부분 집합 금지)은 전체 포함을
  지원하지 않으므로 대체 사슬로 그리며 절대 부분 집합으로 넣지 않습니다. 대체는 한 문서
  글꼴마다 하나의 얼굴로 정해지고, 대체 글꼴의 텍스트 층으로 검색·복사를 지킵니다. OS/2
  버전, 예약 비트, 표 없음은 보수적으로 다룹니다.
- `FontBook::attach_document`, `FontBook::document_face_count`, `FontBook::embedding`을 더했습니다.
- 줄 배치가 저장되지 않은 문단에서 컨트롤 바로 뒤의 넓은 표를 둘째 줄로 내리지 않습니다. 빈 첫 줄만큼
  표가 커져 다음 쪽으로 밀리던 문제입니다.
- 나뉘지 않는 표에서 칸 속 문단의 줄 위치가 앞 문단과 겹치게 저장됐으면 한/글처럼 앞 문단 아래에 다시
  쌓고 행을 키웁니다. 그 표 뒤의 본문 문단은 표의 실제 아래부터 쌓고, 본문 아래를 넘으면 다음 쪽으로
  옮깁니다. 비공개 말뭉치 276개(Windows)에서 쪽 수 일치가 270에서 274로 늘었습니다.

### 검증

- 괘선 묶음 경계를 잰 값으로 시험합니다. 양쪽 자리가 허용 오차 안인 겹선을 부동소수 어긋남 때문에 짝
  없는 선으로 세지 않는지 확인합니다. 정확도 문서에 괘선 묶음의 한계를 적었습니다. 렌더러와 점수는
  바뀌지 않습니다.
- 합성 구역별 개요 번호, 문단 기준 개체의 좌우 여백과 여러 단을 가로지르는 개체를
  시험합니다.
- EncryptVersion 0 합성 HWP5를 엔진과 CLI에서 열고, 암호 없음·오답·EncryptVersion 3 오류를
  각각 확인하는 시험을 더했습니다. EncryptVersion 3은 암호 없이도 버전을 알립니다.
- 커밋한 v0 fixture와 합성 스트림에 inner compact trailer를 넣어 CRC32·길이·정렬 검사를
  확인하고, v4 fixture에 outer footer와 CRC 불일치 시험을 더했습니다. 올바른 암호에서
  footer CRC나 암호문 1바이트가 손상돼도 `WrongPassword`가 아니라 경고·손상으로 끝나는지
  시험합니다.
- `.gitattributes`에 `*.hwp binary`를 더해 Windows 체크아웃에서도 HWP fixture가 텍스트로
  정규화되지 않게 했습니다.
- 공개 실제 표본(pyhwp, rhwp)으로 EncryptVersion 0·4, 암호 HWPX, 배포용 HWP5를 확인했습니다.
  수치와 고정 커밋·SHA-256·내려받기 명령은 [정확도 문서](docs/accuracy.md#암호배포용-문서)에
  적었습니다.
- 합성 HWPX로 내장 글꼴이 디스크 없이 PDF에 들어가는지, `fsType` 제한과 문서별 색인 분리를
  시험합니다.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace --locked` 전체 시험이 통과합니다.
- 함초롬체를 뺀 채점 결과는 [정확도 문서](docs/accuracy.md)에 숫자로 적었습니다.

## 0.1.0 — 2026-10-27

첫 배포입니다. 다른 저장소에 있던 엔진과 채점기를
독립 저장소로 옮기고, 명령줄 도구·문서·CI·릴리스 구성을 더했습니다.

### hwp-core

- HWP 5.x의 비표준 CFB 컨테이너와 HWPX를 읽어 하나의 문서 모델로 만듭니다.
- 문단·탭 단위, 표·그림·도형·수식·각주·머리말·꼬리말·단·쪽 번호를 모델에 담습니다.
- 알려진 암호로 HWP5 EncryptVersion 4와 암호 HWPX를 엽니다. 배포용 문서도 읽습니다.
- 암호 없음·오답·지원하지 않는 방식·HWP 3.0·HWPML을 구별된 오류로 알립니다.
- C ABI(`staticlib`)와 JSON 프레임, `hwp-dump` 디버그 도구가 있습니다.

### ttoryeot

- 문서 모델을 쪽별 장면으로 배치하고 krilla로 PDF를 씁니다.
- 글꼴 색인, 한/글 글꼴 이름 대체 규칙, 글자 폭·잉크 상자 계산을 합니다.
- 병합 셀, 제목 행 반복, 이어지는 표 조각, 그림 자르기, 글상자, 음수 좌표를 다룹니다.
- `to_pdf`가 PDF 바이트·쪽 수·경고를 함께 돌려줍니다. `Error`로 파싱 실패와 PDF 실패를 나눕니다.
- `fonts::default_paths`가 운영체제 기본 글꼴 폴더를 찾습니다.

### ttoryeot-cli

- `ttoryeot render`로 HWP/HWPX를 PDF로 바꿉니다. 출력 기본값은 입력과 같은 이름의 `.pdf`입니다.
- `--font`로 글꼴 폴더·파일을 지정하고, `--password-env`로 암호를 환경 변수에서 읽습니다.
- `--json` 결과, `ttoryeot fonts` 글꼴 진단을 제공합니다.
- PDF는 임시 파일에 쓴 뒤 이름을 바꿔, 중간에 끊겨도 반쯤 쓴 파일이 남지 않습니다.

### ttoryeot-score

- 여러 기준 목록을 합치고 문서 묶음·형식별로 집계합니다.
- 기준 PDF와 후보를 같은 hayro 경로로 래스터화·글자 추출합니다.
- 문서 이름·원문·그림을 결과에 쓰지 않습니다.

### 검증

- 단위·통합 시험 320개가 통과합니다(`cargo test --workspace`).
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`가 통과합니다.
- 비공개 말뭉치 기준 수치는 [README](README.md#정확도)와 [정확도 문서](docs/accuracy.md)에 적었습니다.

### 알려진 한계

- HWP5 EncryptVersion 0 암호는 지원하지 않습니다.
- 문서에 내장된 글꼴로 그리지 않습니다.
- 276개 중 7개, 254개 중 5개 문서의 쪽 수가 한/글과 다릅니다.
- macOS에서 주로 검증했습니다. Linux·Windows는 빌드와 단위 시험만 확인했습니다.
- 앱·GUI는 이 저장소에 없습니다. 엔진과 명령줄 도구만 있습니다.
