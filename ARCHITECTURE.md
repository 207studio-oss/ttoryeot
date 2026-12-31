# 구조

## 한눈에

```
HWP/HWPX 바이트
      │
      ▼
 hwp-core          파일 형식 감지 → CFB/HWPX 해제 → 암호 해제 → 구역·문단·표·도형 파싱
      │            → 공통 문서 모델(Document) + 경고(Warning)
      ▼
 ttoryeot          글꼴 색인 → 쪽 나눔 → 글자·표·그림 배치 → 장면(Page[]) → krilla PDF
      │
      ▼
   PDF 바이트
```

채점기는 이 출력을 한/글이 내보낸 기준 PDF와 같은 경로로 래스터화해 비교합니다.

## 크레이트

| 크레이트 | 종류 | 책임 |
|---|---|---|
| `hwp-core` (패키지 `ttoryeot-hwp-core`) | 엔진 라이브러리 | 형식 판별, 파서 선택, 응답 프레임 API |
| `ttoryeot-metafile` | 엔진 라이브러리 | WMF·EMF 읽기, SVG 내보내기, DIB→BMP (의존 없음) |
| `hwp-model` | 엔진 라이브러리 | 문서 모델, 정규화, 프레임 직렬화 |
| `hwp-hwp5` | 엔진 라이브러리 | HWP5 읽기 |
| `hwp-hwpml` | 엔진 라이브러리 | HWPML 읽기, XML 트리 |
| `hwp-hwpx` | 엔진 라이브러리 | HWPX 읽기, HWPX·HWPML 편집 |
| `ttoryeot-equation` | 엔진 라이브러리 | 수식 스크립트와 글자 치수에 따른 수식 배치 |
| `ttoryeot-fonts` | 엔진 라이브러리 | 글꼴 색인, 글자 치수, 폭 표, 대체 규칙, HFT 폭 |
| `ttoryeot-layout` | 엔진 라이브러리 | 쪽 배치, 장면과 구성 요소 |
| `ttoryeot` | 엔진 라이브러리 | 변환 API, PDF 쓰기 |
| `ttoryeot-raster` | 엔진 라이브러리 | PDF 쪽 전체 또는 일부를 PNG로 변환 |
| `ttoryeot-cli` | OSS 실행 파일 | 명령줄 인터페이스, 운영체제 글꼴 폴더, `hwp-dump` |
| `ttoryeot-mcp` | 실행 파일 | stdio MCP 서버, 운영체제 글꼴 폴더 |
| `ttoryeot-ffi` | `staticlib` + 라이브러리 | C ABI v0, Swift 다리, iOS XCFramework |
| `ttoryeot-score` | 실행 파일 | 기준/후보 비교, 수치 집계 |
| `ttoryeot-alloc` | 라이브러리 | 플랫폼 모듈이 함께 쓰는 전역 할당자 |
| `ttoryeot-extract` | 상용 라이브러리 | JSON v1, Markdown, HWPX 치환, 표 채점 |
| `ttoryeot-license` | 상용 라이브러리 | 오프라인 토큰 검증과 기능 확인 |
| `ttoryeot-capi` | 상용 동적·정적 라이브러리와 rlib | C ABI v1, Python 네이티브 SDK |
| `ttoryeot-server` | 상용 실행 파일 | HTTP API와 오프라인 라이선스 검증 |
| `ttoryeot-license-issuer` | 사내 전용 실행 파일 | 키 생성, 라이선스 발급과 자체 검증 |
| `ttoryeot-desktop-core` | 비공개 라이브러리 | 데스크톱 문서 작업, 편집, 주석, 저장 |
| `ttoryeot-desktop` | 비공개 실행 파일 | macOS·Windows 데스크톱 앱(탭, HWPX 글 고치기, 주석), 운영체제 글꼴 폴더 |
| `ttoryeot-toss` | 비공개 `cdylib` + 라이브러리, 웹 앱 | 앱인토스 문서 앱, wasm 내보내기, 쪽 그리기 |

## 모듈 경계

플랫폼 모듈은 엔진을 쓰고, 엔진은 플랫폼 모듈을 쓰지 않습니다. `hwp-core`와 `ttoryeot`이 기존 공개 API를 내보냅니다.
`hwp-hwpx`의 편집기는 두 XML 형식을 모두 지원하므로 `hwp-hwpml`도 씁니다. 수식 배치는 글꼴을 직접 찾지 않고
`ttoryeot-layout`이 구현하는 `Metrics`로 글자 폭과 잉크 영역을 구합니다. 잉크 영역 `Ink`는 `hwp-model`에 두어
`ttoryeot-equation`과 `ttoryeot-fonts`가 서로 의존하지 않습니다.
`ttoryeot-metafile`은 문서 모델을 모릅니다. 그림 경고는 `hwp_model::wmf`가 만듭니다.

```text
ttoryeot-license-issuer ──▶ ttoryeot-license ◀── ttoryeot-server
ttoryeot-capi ────────────▶ ttoryeot-extract ◀── ttoryeot-server
ttoryeot-extract ─────────▶ ttoryeot, hwp-core

CLI, MCP, FFI v0, 채점기, 데스크톱, 앱인토스, C ABI v1, 서버 ──▶ ttoryeot
CLI, MCP, C ABI v1, 서버 ──▶ ttoryeot-raster
CLI, MCP, FFI v0, C ABI v1, 서버 ──▶ ttoryeot-alloc

ttoryeot ──▶ hwp-core ──▶ hwp-hwp5, hwp-hwpx, hwp-hwpml ──▶ hwp-model
ttoryeot ──▶ ttoryeot-layout ──▶ ttoryeot-equation, ttoryeot-fonts ──▶ hwp-model
hwp-model ──▶ ttoryeot-metafile
```

엔진과 OSS 플랫폼은 AGPL-3.0-only, 공용 할당자는 MIT OR Apache-2.0을 따릅니다.
FFI v0와 채점기, 비공개 앱, 상용 크레이트는 모두 `publish = false`입니다.

- OSS에서 상용으로 향하는 의존과 소스·헤더 참조를 금지합니다. 루트 매니페스트에는 상용 크레이트를 선언하지 않습니다.
- 상용 크레이트는 `COMMERCIAL-LICENSE.md`를 사용합니다. 상용 간 의존은 `tools/workspace.py`의
  `COMMERCIAL_EDGES`에 등록한 방향으로만 각 매니페스트의 상대 경로로 연결합니다. 순환과 플랫폼 의존은 금지합니다.
- 상용 라이브러리에도 엔진과 같은 소스·타깃 제약을 적용합니다. 상용 앱은 공용 할당자도 사용할 수 있습니다.
- `ttoryeot-raster`는 작업공간 의존이 없습니다. 회색조와 글자를 읽는 채점기, RGBA를 쓰는 데스크톱과 앱인토스는 별도 경로를 씁니다.

- 엔진은 플랫폼 모듈에 의존하지 않습니다. 엔진 크레이트와 `vendor/`만 작업공간 의존으로 둡니다.
- 엔진은 대상별 의존을 두지 않고, `cfg`는 `test`만 씁니다. `unsafe`, 실행 파일, `staticlib`,
  빌드 스크립트, 내보내는 C 심볼, 전역 할당자, 환경 변수, 운영체제 글꼴 경로도 두지 않습니다.
- 플랫폼 모듈은 엔진과 `ttoryeot-alloc`에만 의존합니다. 플랫폼 모듈끼리는 의존하지 않습니다.
  `ttoryeot-desktop/core`는 같은 데스크톱 모듈의 비공개 라이브러리로, 앱에서만 직접 씁니다.
  앱과 함께 디렉터리 하나로 제외하며 두 크레이트 모두 `publish = false`입니다.
- `ttoryeot-alloc`은 작업공간의 다른 크레이트에 의존하지 않습니다. 엔진은 이 크레이트를 쓰지 않습니다.

`tools/check-boundaries.py`가 이 규칙을 검사합니다. `tools/test-check-boundaries.sh`는 위반을
일부러 넣어 검사가 실제로 실패하는지 봅니다. `tools/check-module-removal.sh`는 모듈을 하나씩 지운
트리가 빌드되는지 봅니다. `ttoryeot*` 디렉터리는 작업공간에 자동으로 들어오므로 새 모듈은 위 표를
갱신하고 상용 모듈은 허용 목록에도 등록합니다.

CI는 `.github/workflows/ci.yml`에서 운영체제별로 실행합니다. `main` 푸시는 마지막으로 성공한
같은 워크플로의 푸시부터 바뀐 크레이트와 그 크레이트를 사용하는 패키지를 검사합니다.
기준 커밋을 확인할 수 없거나 공용 파일·매니페스트·알 수 없는 경로가 바뀌면 전체 검사를 합니다.
PR과 수동 실행도 전체 검사입니다. 모듈 경계, 모듈 제거, Linux 대상 작업공간 검사는 항상 실행합니다.

| 제거할 모듈 | 함께 제거할 의존자 또는 점검할 연동 |
|---|---|
| `ttoryeot-cli`, `ttoryeot-mcp` | 각각 독립 제거 가능. 릴리스 대상과 CLI를 쓰는 웹 PDF 비교 점검 |
| `ttoryeot-ffi`, `ttoryeot-score` | 각각 독립 제거 가능. FFI는 iOS 빌드, 채점기는 Dockerfile 점검 |
| `ttoryeot-capi`, `ttoryeot-server` | 각각 독립 제거 가능. SDK 통합 시험은 둘 다 필요 |
| `ttoryeot-license` | 서버와 사내 발급기 |
| `ttoryeot-extract` | C ABI v1과 서버. fuzz 작업공간은 추출기 디렉터리에 포함 |
| `ttoryeot-alloc` | CLI, MCP, FFI v0, C ABI v1, 서버 |
| `ttoryeot-desktop`, `ttoryeot-toss` | 각각 독립 제거 가능. 데스크톱은 내부 core까지 함께 제거 |

### 공개 미러 만들기

1. 별도 복사본에서 `python3 tools/workspace.py`가 출력하는 `PRIVATE_PATHS`를 제외합니다.
   루트 `Cargo.toml`과 경계 검사 도구는 그대로 둡니다.
2. 복사본에서 `hstn cargo check --workspace --all-targets`로 불필요한 의존을 뺀 `Cargo.lock`을 만듭니다.
   미러에는 이 잠금 파일을 커밋해야 `--locked` 검사가 통과합니다.
3. 미러의 추적 파일에 `tools/check-private.sh --community`를 실행합니다. 이어서
   `python3 tools/check-boundaries.py`, `tools/test-check-boundaries.sh`, `python3 tools/test_ci.py -f`,
   `hstn cargo check --workspace --all-targets --locked`로 확인합니다.

`hayro-syntax`는 `flate2`의 `zlib-rs` 기능을 켭니다. PDF 쓰기는 `flate2`를 거치지 않고 `miniz_oxide`를
직접 부르므로, `hayro`를 함께 빌드해도 PDF 바이트는 그대로입니다.

Mac·Windows 데스크톱 앱은 `ttoryeot-desktop/`에 있습니다. iOS 앱은 이 저장소에 없습니다.

## 파서

1. **형식 감지** — 파일 머리와 컨테이너 구조로 HWP5·HWPX를 가릅니다.
2. **컨테이너** — HWP5는 비표준 CFB, HWPX는 ZIP+XML입니다. HWP5는 압축 구역을 풉니다.
3. **암호** — HWP5 EncryptVersion 0(DES)·4(AES)와 암호 HWPX를 풉니다. 배포용 문서는 ViewText
   구역을 읽습니다. FileHeader와 HWPX manifest는 평문이므로 지원하지 않는 방식은 암호를
   요구하기 전에 알립니다. 암호가 없거나 틀리면 `Fatal`로 구분하고, footer CRC 불일치나
   DES 블록 경계가 아닌 스트림처럼 무결성 검사에 실패한 손상은 `WrongPassword`가 아니라
   `CorruptDocument`와 경고로 다룹니다. HWP5 1~3처럼 지원하지 않는 버전은
   `UnsupportedEncryption` 종류와 상세 문구에 버전·지원 범위를 적습니다.
4. **모델** — DocInfo(글자·문단·테두리·번호·글꼴)와 구역별 본문을 읽어 `Document`로 만듭니다.
   HWP5 태그와 HWPX 요소를 같은 의미로 맞춥니다.
5. **경고** — 읽었지만 해석하지 못한 요소는 `Warning`으로 모아 둡니다. 문서 전체를 버리지
   않습니다.

파서는 16MB 스택을 가진 스레드에서 돌고, 패닉은 `Fatal::Internal`로 바꿉니다.

## 글 바꾸기

`hwp_core::hwpx::edit`은 HWPX의 짧은 글 한 군데를 바꿔 HWPX 바이트로 돌려줍니다. 화면도
플랫폼 코드도 없습니다. MCP `replace_text`는 글로 찾아 바꾸고, 화면은 누른 문단의 주소
(`ParagraphOrigin`)로만 바꿉니다.

화면 편집은 `ttoryeot::inline_edit`의 `apply_at`(저장할 바이트)과 `preview_change`(미리보기)를
씁니다. 문단 구성 요소의 글 전체(`content`)와 고친 글을 견줘 바뀐 가운데만 그 주소의 문단에서
바꾸며, 문서를 검색하지 않습니다. 주소가 없거나, 그 주소의 글이 `content`와 다르거나, 바꿀 자리가
서식 조각 둘에 걸치면 아무것도 바꾸지 않고 까닭을 돌려줍니다. 빈 문단은 주소의 문단을 채웁니다.

1. **찾기** — `find_text`가 구역 XML을 훑어 `hp:t` 하나 안에 이어진 글에서만 일치를 셉니다.
   탭, 줄바꿈 같은 자식 요소가 글을 끊습니다. 일치는 문서 순서로 1번부터 셉니다.
2. **바꾸기** — `replace_text`는 일치가 하나일 때만 바꿉니다. 여럿이면 `Ambiguous`로 멈추고,
   `occurrence`를 주면 그 번째만 바꿉니다. 여러 서식에 걸친 글은 `SpansRuns`로 거절하고,
   한 조각 안에 하나 있으면서 서식이 나뉜 곳에도 같은 글이 있으면 `AlsoSpansRuns`로 멈춥니다.
3. **XML** — 구역 XML을 다시 쓰지 않고 글 바이트 구간만 바꿉니다. 글자 속성, 문단 속성,
   줄 간격 속성은 바이트 그대로입니다. 글자 수가 달라지면 그 문단에 저장된 줄 배치(`linesegarray`)는
   옛 글의 것이라 그 문단의 줄 배치만 지웁니다. 한/글과 또렷은 줄 배치가 없는 문단을 열 때 글자 폭으로
   다시 나눕니다. 또렷 배치기는 그런 문단 뒤의 저장된 문단을 저장된 자리가 아니라 앞 문단의 실제
   아래에 쌓아, 늘어나거나 줄어든 줄만큼 뒤를 밀고 당깁니다. 글을 맞추려고 서식을 고치지 않습니다.
4. **컨테이너** — 고친 구역만 새로 압축하고 나머지 항목은 압축된 바이트 그대로 복사합니다.
   CRC, 크기, 중앙 디렉터리를 다시 쓴 뒤 `parse`로 읽어 보고 통과해야 돌려줍니다.
5. **거절** — 암호 문서, 변경 추적이 있는 문서, 제어 문자가 든 바꿀 글은 고치지 않습니다.
   이진 HWP는 쓰지 않습니다.

## 주석

`ttoryeot::notes`는 사람이 문서에 남긴 댓글의 저장 형식(JSON)과 읽기·쓰기만 맡습니다. 화면도 운영체제
경로도 없습니다. 어느 폴더에 둘지는 부르는 쪽이 정합니다. 데스크톱 뷰어와 MCP 서버는 서로 의존하지 않고,
같은 폴더 규칙(`TTORYEOT_NOTES_DIR`, 없으면 운영체제의 앱 데이터 폴더 아래 `Ttoryeot/notes`)으로 같은 파일을
봅니다.

쓰는 길은 `notes::update` 하나입니다. 문서마다 있는 잠금 파일(`<키>.lock`)을 `std::fs::File::lock`으로 잡은 채
읽고, 고치고, 원자적으로 저장하므로 다른 스레드나 프로세스의 변경을 덮어쓰지 않습니다. 잠그지 못하면 오류입니다.
`notes::load`는 다른 문서의 키, 겹치는 번호, 모든 번호보다 크지 않거나 `u32::MAX`인 `next_id`를 거절하고,
`update`는 그런 묶음을 저장하지 않습니다. 주석마다 문서 바이트의 지문을 남겨 문서가 그 뒤에 바뀌었는지 알립니다.

파일 쓰기는 `ttoryeot::files`에 모읍니다. 같은 폴더에 `create_new`로 만든 임시 파일에 다 쓰고 동기화한 뒤 이름을
바꿔 넣고, 실패하면 임시 파일을 지웁니다. `create_new_file`은 있는 파일을 덮지 않고, `replace_file`은 기존 권한을
유지하며, `replace_file_if_unchanged`는 이름을 바꾸기 직전에 다시 읽은 내용이 다르면 `WouldBlock`을 돌려줍니다.
앱 알림(`viewer.json`)만 동기화 없이 씁니다.

같은 폴더로 문서 열기도 주고받습니다. 데스크톱 앱은 떠 있는 동안 2초마다 `viewer.json`(시각, 프로세스 번호)을
고쳐 쓰고, MCP `open_in_viewer`는 그 시각이 6초 안이면 `open/` 폴더에 열기 요청(JSON)을 둡니다. 앱은 요청을
지우며 가져가 탭으로 열고 창을 앞으로 가져옵니다. 지우기에 성공한 앱만 요청을 가져가므로 앱이 둘 떠 있어도
한 번만 열립니다. 앱이 떠 있지 않으면 MCP 서버가 앱을 띄우고 알림이 올 때까지 기다립니다. 에이전트가
`replace_text`(`in_place`)로 문서를 고치면 앱은 1초마다 보는 파일 시각·크기로 알아채 다시 읽고, 저장하지 않고
고친 것이 있으면 덮지 않고 알립니다.

## 렌더러

1. **글꼴** — `FontBook`이 색인할 때 글꼴 파일을 읽어 이름표를 남기고, 실제로 쓰는 얼굴만 보관합니다.
   문서에 내장된 HWP5 `BinData`·HWPX `isEmbedded` 글꼴은 문서별 메모리 색인으로 붙이며
   디스크에 쓰지 않습니다. 문서가 적은 글꼴 이름은 후보 전체에서 내장 얼굴 → 설치된 얼굴
   차례로 찾고, 후보에서 모두 실패할 때만 `ttoryeot-fonts/data/font-subst.tsv`의 대체 규칙을 같은 차례로
   씁니다. 이름을 모두 찾지 못하면 포함 가능한 색인 얼굴을 순서대로 시도합니다. OS/2
   `fsType`이 PDF 글꼴 자료 포함을 막는 얼굴은 배치에도 쓰지 않고, 글꼴이 없을
   때와 같은 대체 사슬로 그립니다. 윤곽선도 글꼴 자료이므로 포함 금지 얼굴에서는 그리지
   않습니다. `0x0004`·`0x0008`은 `0x0000`처럼 부분 집합으로 넣고, `0x0100`(부분 집합 금지)과
   `0x0200`(비트맵만 허가)은 전체 포함·내장 비트맵을 지원하지 않으므로 대체 사슬로 넘깁니다.
2. **쪽 나눔** — 한/글이 저장한 쪽 크기·여백·머리말 높이·줄 배치를 기준으로 쪽을 나눕니다.
   저장된 배치가 있으면 다시 계산하지 않습니다.
3. **배치** — 문단·표·그림·도형·수식·각주·머리말·꼬리말·단을 문서 순서대로 놓습니다.
   표가 쪽 아래로 넘치면 다음 쪽 조각을 만들고, 제목 행을 반복합니다.
4. **장면** — `Page`마다 그릴 것(`Glyphs`, `Fill`, `Stroke`, `Image`, `Clip`, `Transform`)을
   순서대로 담습니다. 좌표 단위는 pt입니다.
5. **PDF** — krilla로 장면을 씁니다. 글꼴은 쓰인 글자만 부분 집합으로 넣습니다.
6. **구성 요소** — 요청할 때만(`render_with_components`, `to_pdf_with_components`) 배치가 그리면서
   쪽마다 문단·표·칸·그림·도형·수식·머리말·꼬리말·바탕쪽·쪽 번호·각주·캡션의 자리를 함께
   적습니다. 쪽 배율을 곱한 pt 좌표이고 원점은 `Page`와 같습니다. 그리지 않은 요소와 감춘 머리말,
   글 뒤 개체, 쪽 밖 개체, 자리 없는 컨트롤(문단 왼쪽 바깥의 작은 표식)도 `ink`, `hidden`,
   `behind`로 가려 담습니다. 이름은 문서 모델에서 오며 그린 그림을 읽지 않습니다. 켜지 않으면
   기록은 하지 않고 PDF 출력은 그대로입니다.

## 채점기

`ttoryeot-score`는 다섯 가지 일을 합니다.

- `opens` — 문서를 열 수 있는지, 어떤 경고가 나오는지 셉니다.
- `score` — 기준 PDF와 후보 PDF를 72dpi로 래스터화하고 글자를 뽑아 화소·잉크·글자 지표를 냅니다.
- `need-refs` — 기준 PDF가 없는 문서 목록을 만듭니다.
- `text-baseline` — 문서 모델의 글과 기준 PDF의 글을 비교합니다.
- `bench` — 저장소 안 문서의 파싱부터 PDF 래스터화까지 성능을 잽니다.

기준과 후보는 같은 hayro 경로로 처리합니다. 후보 PDF는 메모리에서만 다루고, 결과에는 문서
이름·원문·그림을 쓰지 않습니다.

## 시험

- 단위 시험은 문서 모델과 배치 계산을 직접 확인합니다.
- 통합 시험은 합성 HWPX(`hwp-core/tests/fixtures/synthetic.hwpx`)와 시험용 글꼴로 PDF까지 냅니다.
- 골든 시험은 `HWP_GOLDEN_DIR`이 있을 때만 돕니다. 말뭉치는 저장소에 없습니다.
- 버그 수정에는 수정 전에 실패하는 시험이 붙습니다.

## 정하지 않은 것

- 글 바꾸기 밖의 편집(서식, 줄 간격, 표, 도형)과 PDF 저장
- 이진 HWP 쓰기
- HWP 3.0과 HWPML
- 앱 UI
