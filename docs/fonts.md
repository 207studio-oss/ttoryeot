# 글꼴

## 왜 중요한가

HWP/HWPX는 글꼴을 이름으로 가리키고, 한/글은 그 이름의 글꼴을 찾아 글자 폭과 줄 높이를
정합니다. 같은 문서라도 글꼴이 없으면 또렷이 다른 글꼴로 대신 그리므로 줄이 밀리거나 쪽이
달라질 수 있습니다.

한/글 문서는 보통 **함초롬바탕**, **함초롬돋움**, **함초롬돋움 LVT**를 씁니다. 이 글꼴은
한/글과 함께 배포되며, 또렷은 글꼴 파일을 저장소에 넣지 않습니다. 각자 정당하게 설치한
글꼴을 쓰세요.

## 찾는 곳

`--font`를 주지 않으면 운영체제 기본 글꼴 폴더를 봅니다.

| 운영체제 | 보는 폴더 |
|---|---|
| macOS | `/System/Library/Fonts`, `/System/Library/Fonts/Supplemental`, `/Library/Fonts`, `~/Library/Fonts` |
| Linux | `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts`, `~/.fonts` |
| Windows | `%WINDIR%\Fonts`, `%LOCALAPPDATA%\Microsoft\Windows\Fonts` |

`--font`는 여러 번 쓸 수 있고, 폴더와 파일을 모두 받습니다. 하위 폴더까지 봅니다.
같은 이름의 글꼴이 여럿이면 먼저 지정한 경로의 것을 씁니다.

```bash
ttoryeot render 문서.hwp --font ~/Library/Fonts --font /Volumes/글꼴/함초롬
```

### 한/글 HFT 영문 글꼴

한/글은 글꼴 종류가 HFT인 영문 글꼴(예: HCI Poppy)을 자기 HFT 파일의 폭으로 배치합니다.
`--font`에 한/글의 `hftinfo.dat`이 있는 폴더(macOS는
`/Applications/Hancom Office HWP.app/Contents/Resources/Hnc/Shared/Fonts`)를 주면, 또렷은
그 HFT 파일에서 ASCII 글자 폭만 읽어 배치에 쓰고 모양은 대체 TrueType 글꼴로 그립니다.
HFT 파일은 설치된 것을 읽기만 하고 저장소나 앱에 넣지 않습니다.

## 설치 상태 확인

```bash
ttoryeot fonts
ttoryeot fonts --json
```

`fonts`는 색인한 얼굴 수와 함께 함초롬바탕·함초롬돋움·함초롬돋움 LVT·바탕·돋움·굴림·맑은 고딕·HY신명조가
있는지 보여 줍니다. `--json`은 기계가 읽기 좋습니다.

## 없을 때

문서가 가리키는 글꼴이 없으면 또렷은 `ttoryeot-fonts/data/font-subst.tsv`의 대체 규칙을 씁니다. 이 표는
rhwp의 한/글 글꼴 치환 규칙을 옮긴 것이며(MIT, [고지](../THIRD_PARTY_NOTICES.md)), 계열이
같은 글꼴을 찾고, 그래도 없으면 그 계열의 기본 글꼴로 그립니다.
명조·궁서 계열 사슬의 끝은 `Noto Serif KR`, 고딕 계열 사슬의 끝은 `Noto Sans KR`입니다. 한컴 글꼴이
없는 앱(앱인토스 묶음 등)은 이 두 글꼴을 함께 실어, 바탕·명조 이름은 명조로, 돋움·굴림·맑은 고딕
같은 그 밖의 이름은 고딕으로 그립니다. 설치된 한컴 글꼴이 있으면 그 글꼴이 먼저입니다.
이 이름들도 찾지 못하면 PDF 포함이 허용된 색인 얼굴 중 첫 얼굴을 씁니다. 그 얼굴에 없는
글자는 이름이 정해진 글자 대체 얼굴을 먼저 찾은 뒤 나머지 포함 가능한 얼굴도 살펴봅니다.
글리프가 어느 얼굴에도 없으면 빈 칸으로 남습니다.
이 마지막 대체는 글꼴을 전달한 순서에 따라 배치 치수가 달라질 수 있습니다. 선택한 얼굴에
글리프가 없어 다른 얼굴로 그릴 때도 음영과 밑줄 등의 세로 위치는 처음 고른 얼굴의 치수를
쓸 수 있습니다. 이 치수와 줄 사이의 기준선 간격은 서로 다른 값입니다.

대체는 **같은 모양을 보장하지 않습니다.** 쪽 나눔이 중요한 문서는 함초롬체를 설치하세요.

### 글꼴 순서에 따른 쪽 나눔 시험

줄 위치가 저장되지 않은 합성 HWPX에서 나눔고딕과 Liberation Sans의 순서만 바꿨을 때,
줄 바꿈이 달라져 각각 14쪽과 9쪽이 되는 사례를 확인했습니다. 이 문서는 36개의 합성 문단과
폭 195pt·높이 150pt인 쪽, 상하좌우 10pt 여백을 씁니다. 두 결과의 기준선 간격은 16pt였고,
PDFKit이 계산한 줄 상자의 높이 중앙값은 각각 10pt와 10.6645pt였습니다. 줄 상자는 글리프를
감싸는 범위이므로 기준선 간격과 다릅니다.

나눔고딕 우선에서는 한글과 영문 모두 나눔고딕을 썼고, Liberation Sans 우선에서는 영문은
Liberation Sans, 한글은 나눔고딕으로 그렸습니다. 영문 글자의 진행 폭이 달라 첫 합성 문단의
줄 수가 각각 3줄과 2줄이 됐습니다. 이 사례의 쪽 수 차이는 그 대체 글꼴의 선택과 줄바꿈에서
생겼으며, 측정한 기준선 간격 자체가 달라진 것은 아닙니다. 대체 글리프에 대한 음영·밑줄의
세로 위치가 한/글과 맞는지는 같은 글꼴의 기준 자료가 없어 판정하지 못했습니다.

다음 명령은 같은 자료를 만듭니다. 시험에는 저장소의 Liberation Sans와
[나눔고딕 Regular](https://github.com/google/fonts/blob/16680f8688ffcd467d2eb2146a9ce0343404581d/ofl/nanumgothic/NanumGothic-Regular.ttf)를
썼습니다. 나눔고딕의 [OFL 허가서](https://github.com/google/fonts/blob/16680f8688ffcd467d2eb2146a9ce0343404581d/ofl/nanumgothic/OFL.txt)를
확인하고 글꼴 파일을 준비한 다음 경로를 지정하세요.

```bash
python3 tools/font-order-fixture.py /tmp/font-order.hwpx
ttoryeot render /tmp/font-order.hwpx -o /tmp/nanum-first.pdf \
  --font /path/to/NanumGothic-Regular.ttf --font assets/fonts/LiberationSans-Regular.ttf --json
ttoryeot render /tmp/font-order.hwpx -o /tmp/latin-first.pdf \
  --font assets/fonts/LiberationSans-Regular.ttf --font /path/to/NanumGothic-Regular.ttf --json
```

확인한 나눔고딕 파일의 SHA-256은 `76f45ef4a6bcff344c837c95a7dcc26e017e38b5846d5ae0cdcb5b86be2e2d31`,
Liberation Sans는 `f8ace1f892b2bd9dc1792ba7f097fa7588f84fed48321480e04de5390828221f`입니다.
150–300pt를 5pt 간격으로 살핀 31개 폭 중 쪽 수가 달라진 폭을 선택한 **합성 사례**입니다.
특정 사용자의 문서에서도 같은 차이가 생긴다는 뜻이나 한/글 기준과의 일치 판정이 아닙니다.

## 문서에 내장된 글꼴

HWP5의 `BinData`와 HWPX의 `isEmbedded` 글꼴은 문서를 읽을 때 메모리에만 올립니다. 글꼴
파일을 디스크에 풀어 놓지 않으며, 문서마다 새로 붙이는 메모리 색인을 씁니다.

- HWP5: `BinData`의 이름이 `.ttf`·`.otf`·`.ttc`·`.otc`이면(대소문자 무관) 그림이 아니라
  글꼴로 읽습니다. 문서가 적은 글꼴 이름은 글꼴 파일 안의 이름표와 맞춰 찾습니다.
- HWPX: `isEmbedded`인 얼굴의 `binaryItemIDRef`가 가리키는 `BinData` 항목만 글꼴로 읽습니다.
  `isEmbedded="0"`인 얼굴의 `binaryItemIDRef`는 글꼴 포함 선언이 아니므로 글꼴로 쓰지 않습니다.
  manifest에 없는 ZIP `BinData`는 글꼴 얼굴 선언이 하나라도 있으면 그 선언이 가리키는
  항목만 글꼴로 보고, 확장자만으로 글꼴로 올리지 않습니다. 선언이 전혀 없을 때만 확장자를
  씁니다. 파일 안의 이름표와 문서가 적은 이름이 달라도 찾도록 그 얼굴 이름도 함께 붙입니다.
- 찾는 차례: 먼저 후보 이름(문서가 적은 이름과 그 치환)을 모두 훑어 그 문서에 내장된 얼굴을
  고르고, 같은 후보 이름을 다시 훑어 설치된 얼굴을 고릅니다. 후보 이름에서 모두 실패하면
  `ttoryeot-fonts/data/font-subst.tsv`의 계열 대체·글자 대체 이름을 같은 차례로 훑습니다. 그래도 찾지 못하면
  포함 가능한 색인 얼굴을 순서대로 씁니다. 대체 이름의 내장 얼굴이 설치된 정확한 후보를
  이기지 않게 하기 위해서입니다.
- 내장 글꼴을 읽지 못하면 설치된 글꼴, 대체 글꼴 차례로 넘어갑니다. 대체 글꼴도 없으면 그
  글자는 빈 칸으로 남습니다.
- 앞 문서의 내장 글꼴은 다음 문서를 그리거나 `FontBook::add_bytes`를 부를 때 지웁니다.
  얼굴 번호는 다시 쓰지 않으므로 앞 문서의 `Page`는 그 전에 `pdf::write`로 다 써야 합니다.
  지운 얼굴을 가리키는 쪽을 나중에 쓰면 새 얼굴로 조용히 그리지 않고 오류를 냅니다.

### PDF 포함 제한

글꼴 파일의 OS/2 `fsType`은 **PDF에 글꼴 자료를 넣을 수 있는지** 정합니다. 넣을 수 없는
얼굴은 글자 배치에도 쓰지 않고, 글꼴이 없을 때와 같은 대체 사슬로 넘어갑니다. 윤곽선을
벡터 path로 그리는 것도 글꼴 자료를 넣는 일이므로 포함 금지 얼굴에서는 하지 않습니다.
대체 사슬은 `ttoryeot-fonts/data/font-subst.tsv`의 계열 대체·글자 대체 이름을 먼저 쓰며, 이 컴퓨터에서는 보통
HCR Dotum(굵게는 HCR Dotum Bold)이 됩니다. 대체 글꼴로 그린 글자도 PDF 텍스트 층에 남아
검색·복사할 수 있습니다.

| `fsType` | 뜻 | PDF에 넣기 |
|---|---|---|
| `0x0000` | 설치 가능 | 부분 집합으로 넣는다 |
| `0x0002`만 | 포함 금지(Restricted License) | 넣지 않는다. 윤곽선도 쓰지 않고 대체 사슬로 그린다 |
| `0x0004` | 보기·인쇄용 포함 허가 | 부분 집합으로 넣는다 |
| `0x0008` | 편집용 포함 허가 | 부분 집합으로 넣는다 |
| `0x0100` | 부분 집합 포함 금지 | 부분 집합을 넣지 않는다. 전체 글꼴 포함은 지원하지 않으므로 대체 사슬로 그린다 |
| `0x0200` | 비트맵만 포함 허가 | 윤곽선을 넣지 않는다. 쓸 수 있는 내장 비트맵이 없으므로 대체 사슬로 그린다 |
| 그 밖 | 알 수 없는 허가 | 넣지 않는다. 윤곽선도 쓰지 않고 대체 사슬로 그린다 |

- 유효한 허가 값은 `0x0000`, `0x0002`, `0x0004`, `0x0008`입니다. 허가 비트가 여럿이면 가장
  너그러운 쪽을 따릅니다. `0x000A`(포함 금지+편집)는 편집용으로 봅니다.
- `0x0001`은 폐기·예약 비트입니다. 다른 허가 비트와 함께 선 `0x0009`·`0x000B`·`0x000D`·
  `0x000F`도 유효한 허가 값이 아니므로 넣지 않습니다. 버전 2 이상에서 예약 비트(4-7, 10-15)가
  서 있어도 마찬가지입니다.
- OS/2 버전 0·1에서는 비트 4-15를 무시합니다. 그래서 그 버전의 `0x0100`·`0x0200`은 부분
  집합·비트맵 제한으로 읽지 않습니다.
- `0x0004`는 PDF를 읽기 전용으로 열어야 하는 허가이지만, 이 PDF는 글꼴을 부분 집합으로 넣고
  글자를 그대로 남깁니다.
- OS/2 표가 없으면 포함 허가를 알 수 없으므로 넣지 않고 대체 사슬로 그립니다.
- 이 판단은 `FontBook::embedding`으로 확인할 수 있습니다.

## 시험용 글꼴

`assets/fonts/LiberationSans-Regular.ttf`는 시험에서 글자 폭을 재현하기 위해 넣었습니다.
SIL Open Font License 1.1이며 전문은 같은 폴더의 `LICENSE_LIBERATION`에 있습니다.
제품 렌더링에 쓰려고 넣은 글꼴이 아닙니다.
