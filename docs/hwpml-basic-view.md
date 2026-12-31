# HWPML 보기와 편집

2026-11-17 사용자가 보고한 `HwpmlUnsupported` 열기 실패의 첫 지원 범위.

공식 근거: 한컴 「한글 문서 파일 형식 3.0 / HWPML」 revision1.2 (2014-11-05), II장. https://cdn.hancom.com/link/docs/%ED%95%9C%EA%B8%80%EB%AC%B8%EC%84%9C%ED%8C%8C%EC%9D%BC%ED%98%95%EC%8B%9D3.0_HWPML_revision1.2.pdf

## 열리는 문서

HWPML XML은 HWP5 바이너리·HWPX ZIP과 별개다. 확장자가 .hwp/.hwpx여도 실제 XML 뿌리 요소가 HWPML이면 이 reader로 연다. .hml/.hwpml도 파일 선택과 macOS 문서 형식에 추가했다. UTF-8(선택적 BOM), BOM이 있는 UTF-16 LE/BE를 읽는다. 뿌리만 확인하므로 일반 XML의 주석/하위 요소 속 HWPML 문자열을 한글 문서로 오인하지 않는다.

본문의 구역·문단·텍스트 run·빈칸·탭·강제 줄바꿈, 글자/문단의 서식(여백·들여쓰기 1/2 HWPUNIT 변환 포함)과 언어별 글꼴 참조(소문자 언어 키), 용지 크기·가로 방향·여백·단 설정(`COLDEF`)·쪽 테두리(`PAGEBORDERFILL`), 표/병합 칸·셀 여백 상속·`LineWrap="Squeeze"`·테두리/단색·그러데이션 채움, 내장 이진 자료(`BINDATASTORAGE` Base64/압축)·그림(`PICTURE`), 수식(`EQUATION`), 도형(`RECTANGLE`, `LINE`, `POLYGON`, `ELLIPSE`, `ARC`, `CURVE`, `CONTAINER` 및 텍스트 상자 `DRAWTEXT`)이 공통 문서 모델과 기존 PDF 렌더러로 이어진다. 데스크톱에서 본문과 표 칸의 글·글꼴을 고치고 .hml 또는 .hwpml로 저장할 수 있다. 파일 이름 끝이 형식과 다르면 다른 이름으로 저장한다.

## 명세를 따르는 해석 (HWPML 1.2)

- 생략한 속성은 명세 기본값으로 읽는다. `BINDATA Compress`=true, `SEGMENT Type`=Curve, `IMAGEBRUSH Mode`=Tile, `COLDEF SameSize`=false·`SameGap`=0, `PAGENUM Pos`=TopLeft, `CELL HasMargin`=false, `PARAHEAD AutoIndent`·`UseInstWidth`=true, `BreakNonLatinWord`=true(글자 단위), `OUTLINE Type`=Solid, `COLUMNLINE Type`=Solid, `AUTONUMFORMAT SuffixChar`=`)`.
- `AUTONUM`·`NEWNUM`은 `Number`·`NumberType`을 읽는다. 쪽·전체 쪽·각주·미주 번호는 자동 번호로 남기고, 그림·표·수식 번호는 저장된 값을 서식과 앞뒤 장식 문자로 적는다. `NEWNUM`은 쪽 번호만 바꾼다.
- 각주와 미주 번호는 주석 안의 `AUTONUM`을 따른다. 없으면 각주·미주를 따로 세며 `NOTENUMBERING`의 `Continuous`(기본)와 `OnSection`(`NewNumber`부터)을 따른다. `OnPage`는 경고를 남기고 `Continuous`로 처리한다.
- 단은 `COLUMNLINE`과 `COLUMNTABLE/COLUMN`을 읽는다. `NOTELINE Length`는 `0`(구분선 없음), `5cm`, `2cm`, `Column/3`, `Column`(용지·여백·단 설정으로 계산)과 HWPUNIT 값을 받는다.
- 형광펜(`MARKPENBEGIN`/`MARKPENEND`)은 문단의 형광펜 범위가 된다. 찾아보기 표식과 숨은 설명은 본문에 보이지 않는다.
- 바탕쪽(`MASTERPAGE`)은 구역에 담아 그린다. 확장 바탕쪽, 기본값이 아닌 `STARTNUMBER`, 켜진 `HIDE` 항목은 적용하지 않고 경고를 남긴다.
- 글꼴·글자·문단·탭·번호·글머리표·테두리·스타일 정의는 선언한 것만 담는다. `Id`가 없거나 0~4095를 벗어난 정의는 경고를 남기고 건너뛴다.

## 정직한 한계

OLE 개체나 지원 범위 밖의 확장 개체는 자리표시자와 경고로 표시한다. 묶음 개체 안의 지원하지 않는 개체와 중첩 깊이를 넘긴 도형은 자리표시자 없이 빠지며 경고를 남긴다. 본문을 고쳐 저장하면 이런 개체와 나머지 서식도 파일에 남는다.

입력과 UTF-16 해제 후 XML 각각64MiB, 요소10만, 전체 속성20만/요소당64개, XML 깊이256, 스타일ID4096미만, 표256행/256열·1만셀·설정된 중첩 깊이 이내로 제한한다. 과도한 숫자 기하(절댓값1천만 초과 또는 비유한)는 DOM 전에 거절한다. 부호 없는 32비트로 적힌 음수(예: `4294967093`=-203)는 음수로 되돌린 뒤 검사한다. 내장 이진 자료는 항목당32MiB, 문서 전체64MiB까지이며, 해제에 실패한 시도의 출력도 전체 한도에서 빼고 한도를 다 쓰면 나머지를 읽지 않는다. HWPX와 함께 쓰는 DOM 읽개는 동시에 보유하는 노드200만·속성400만을 넘으면 읽기를 거절한다. XML 외부 엔티티/네트워크 자료를 읽지 않는다. 표/스타일 제한으로 생략하면 경고를 남긴다.

## 오류 안내

데스크톱은 모든 Fatal 종류와 PDF 실패를 사용자용 한 문장으로 바꾼다. `HwpmlUnsupported` 같은 기계용 종류와 디버그 상세는 화면에 노출하지 않는다. 원래 기계용 kind/detail 직렬화와 Display는 라이브러리 호환성을 위해 유지한다. 실패 이유를 두 번 둘러싸던 `문서를 열지 못했습니다: 문서를 읽지 못했습니다:` 경로는 제거했다.

## 검증

합성 synthetic.hml은 직접 작성했으며 실제 문서나 개인정보가 없다. 기존 공개 CLI0.3.2는 이 합성 파일을 HWPML 미지원 오류로 거절하는 것을 확인했다. 추가 검사는 내용·서식·색(BGR→RGB)·용지·표·UTF16·허위 루트·잘못된 XML·자원 제한, PDF/컴포넌트 렌더링, 데스크톱 미리 보기, 중복 글이 있는 표 칸 편집, 원래 형식으로 저장, 바깥에서 바뀐 파일 보호, 전체 Fatal 종류의 한국어 안내를 대상으로 한다. 실행한 최종 커밋과 결과는 PR/검증 기록에 따로 남긴다.

인쇄 기능 변경은 포함하지 않는다.
