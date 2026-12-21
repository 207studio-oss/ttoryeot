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
| `hwp-model` | 엔진 라이브러리 | 공통 문서 모델, 기하, 정규화, 응답 프레임 |
| `hwp-hwp5` | 엔진 라이브러리 | HWP5 파서 |
| `hwp-hwpx` | 엔진 라이브러리 | HWPX 파서와 편집기 |
| `hwp-hwpml` | 엔진 라이브러리 | HWPML 형식 감지 (파싱은 미지원) |
| `hwp-core` (패키지 `ttoryeot-hwp-core`) | 엔진 라이브러리 | 형식 감지, 파서 선택, 구조 탐색과 공개 API |
| `ttoryeot-equation` | 엔진 라이브러리 | 수식 스크립트 해석과 배치 |
| `ttoryeot-layout` | 엔진 라이브러리 | 글꼴 색인·대체, 쪽 배치와 그리기 명령 |
| `ttoryeot` | 엔진 라이브러리 | 공개 API, 문서 보기와 krilla PDF 쓰기 |
| `ttoryeot-cli` | 실행 파일 | 명령줄 인터페이스, 운영체제 글꼴 폴더, `hwp-dump` |
| `ttoryeot-mcp` | 실행 파일 | stdio MCP 서버, 운영체제 글꼴 폴더 |
| `ttoryeot-ffi` | `staticlib` + 라이브러리 | C ABI, Swift 다리, iOS XCFramework |
| `ttoryeot-score` | 실행 파일 | 기준/후보 비교, 수치 집계 |
| `ttoryeot-alloc` | 라이브러리 | 플랫폼 모듈이 함께 쓰는 전역 할당자 |

## 모듈 경계

플랫폼 모듈은 `hwp-core`와 `ttoryeot`의 공개 API를 씁니다. 두 라이브러리는 아래 엔진을 조합합니다.
화살표는 직접 의존하는 방향입니다.

```text
hwp-core ──▶ hwp-model, hwp-hwp5, hwp-hwpx, hwp-hwpml
hwp-hwp5, hwp-hwpx, hwp-hwpml ──▶ hwp-model

ttoryeot ──▶ hwp-core, ttoryeot-layout
ttoryeot-layout ──▶ hwp-model, ttoryeot-equation
ttoryeot-equation ──▶ hwp-model

ttoryeot-cli, ttoryeot-mcp, ttoryeot-ffi ──▶ ttoryeot-alloc
```

수식 엔진은 `Metrics`로 글자 폭과 잉크 상자를 받아 수식의 상대 위치를 계산합니다.
`ttoryeot-layout`이 글꼴을 고르고 치수를 제공하며, 계산된 결과를 장면에 그립니다.

규칙은 다음과 같습니다.

- 엔진은 플랫폼 모듈에 의존하지 않습니다. 엔진 크레이트와 `vendor/`만 작업공간 의존으로 둡니다.
- 엔진은 대상별 의존을 두지 않고, `cfg`는 `test`만 씁니다. `unsafe`, 실행 파일, `staticlib`,
  빌드 스크립트, 내보내는 C 심볼, 전역 할당자, 환경 변수, 운영체제 글꼴 경로도 두지 않습니다.
- 플랫폼 모듈은 엔진과 `ttoryeot-alloc`에만 의존합니다. 플랫폼 모듈끼리는 의존하지 않습니다.
- `ttoryeot-alloc`은 작업공간의 다른 크레이트에 의존하지 않습니다. 엔진은 이 크레이트를 쓰지 않습니다.

`tools/check-boundaries.py`가 이 규칙을 검사합니다. `tools/test-check-boundaries.sh`는 위반을
일부러 넣어 검사가 실제로 실패하는지 봅니다. `tools/check-module-removal.sh`는 모듈을 하나씩 지운
트리가 빌드되는지 봅니다. `hwp-*`와 `ttoryeot*` 디렉터리는 작업공간에 자동으로 들어오므로 새 모듈은 위 표를
고치지 않아도 같은 규칙을 받습니다.

| 모듈 | 디렉터리 | 지우는 법 |
|---|---|---|
| CLI | `ttoryeot-cli/` | 디렉터리를 지우고 `tools/release-local.sh`와 `tools/windows/ttoryeot-setup.nsi`에서 CLI를 뺍니다 |
| MCP | `ttoryeot-mcp/` | 디렉터리를 지우고 `tools/release-local.sh`와 `tools/windows/ttoryeot-setup.nsi`에서 MCP를 뺍니다 |
| FFI·iOS | `ttoryeot-ffi/` | 디렉터리를 지웁니다 |
| 채점기 | `ttoryeot-score/` | 디렉터리를 지웁니다 |
| 할당자 | `ttoryeot-alloc/` | CLI, MCP, FFI의 등록을 뺀 뒤 디렉터리를 지웁니다 |

작업공간 의존 선언은 `[workspace.dependencies]`에 남아도 쓰는 크레이트가 없으면 빌드에 영향을 주지
않습니다. `Cargo.lock`은 다음 빌드 때 저절로 줄어듭니다.

`hayro-syntax`는 `flate2`의 `zlib-rs` 기능을 켭니다. PDF 쓰기는 `flate2`를 거치지 않고 `miniz_oxide`를
직접 부르므로, `hayro`를 함께 빌드해도 PDF 바이트는 그대로입니다.

데스크톱·모바일 앱은 이 저장소에 두지 않습니다. 엔진을 쓰는 앱은 같은 경계 규칙을 따르는
플랫폼 모듈로 만듭니다.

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
플랫폼 코드도 없습니다. MCP `replace_text`와 또렷 데스크톱 앱이 이 함수를 부릅니다. 화면에서 고치는 쪽은 문단 구성
요소의 글 전체(`content`)와 고친 글을 견줘 바뀐 가운데만 찾을 글로 삼고, `find_text`가 돌려준 앞뒤 글과 문단 머리로
누른 문단의 그 자리 하나를 골라 `occurrence`로 넘깁니다. 미리 보기는 `edit::Editor`로 문서를 한 번만 읽고
`Check::Skip`으로 다시 읽어 확인하지 않으며, 저장할 바이트는 `Check::Full`로 만듭니다.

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
봅니다. 쓰기는 임시 파일에 쓴 뒤 이름을 바꾸고, 데스크톱은 쓰기 직전에 파일을 다시 읽어 MCP 서버가 해결
표시한 것을 덮어쓰지 않습니다. 주석마다 문서 바이트의 지문을 남겨 문서가 그 뒤에 바뀌었는지 알립니다.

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
   차례로 찾고, 후보에서 모두 실패할 때만 `data/font-subst.tsv`의 대체 규칙을 같은 차례로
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
   기록은 하지 않고 PDF 출력은 그대로입니다. `ttoryeot::components`의 `at`, `in_rect`, `path`로
   점, 영역, 경로를 묻습니다.

## 채점기

`ttoryeot-score`는 세 가지 일을 합니다.

- `opens` — 문서를 열 수 있는지, 어떤 경고가 나오는지 셉니다.
- `score` — 기준 PDF와 후보 PDF를 72dpi로 래스터화하고 글자를 뽑아 화소·잉크·글자 지표를 냅니다.
- `need-refs` — 기준 PDF가 없는 문서 목록을 만듭니다.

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
