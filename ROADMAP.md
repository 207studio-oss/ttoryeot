# 또렷 v1.0 상용 출하 로드맵 (Scope Lock)

> **원칙:** v1.0 이후의 신규 기능은 유료 고객 문서에서 재현된 실패에만 착수한다.

## v1.0 Commercial Ready 완료 범위 (Build)

1. **`ttoryeot-extract` (상용 추출 라이브러리)**
   - RAG용 Document JSON Schema v1 (`ttoryeot.doc/v1`): `fast` / `layout` 2모드, 문단·제목·병합셀 보존 표(`row_span`/`col_span` + HTML/GFM Markdown)·수식 원문·그림·머리말·꼬리말·각주·쪽 번호·bbox·글꼴 대체 보고.
   - HWPX·HML·비암호화 HWP 5 서식 유지 일괄 치환(`fill_document`, 기존 `fill_hwpx` 호환) 및 입력 크기·쪽 수·표 셀 상한 가드.
   - 표 단위 정확도(셀 F1·병합 구조 일치) 채점기.
2. **`ttoryeot-license` (상용 오프라인 라이선스 검증 라이브러리)**
   - Ed25519 오프라인 서명 키 검증(외부 통신 0, 망분리 대응), 만료 후 30일 유예 기간 경고(운영 중단 없음).
   - 사내 전용 `ttoryeot-license-issuer`에서 키 생성과 발급 후 자체 검증.
3. **`ttoryeot-capi` v1 C ABI**
   - `ttoryeot-ffi`가 v0 `ttoryeot_render`·`hwp_core_parse` 호환과 iOS를 담당. v1은 불투명 핸들 기반 `tt_doc_open`, `tt_doc_info`, `tt_doc_extract_json`, `tt_doc_extract_markdown`, `tt_doc_to_pdf`, `tt_doc_to_png`, `tt_hwpx_replace`, `tt_last_error`.
4. **`ttoryeot-server` (폐쇄망 Linux Docker HTTP 서버)**
   - `POST /v1/extract`, `/v1/render/pdf`, `/v1/render/png`, `/v1/info`, `/v1/fill`, `/healthz`, `/version`, `/metrics`, `/openapi.json`.
   - 외부 송신 0, 본문 무로깅, 동시성·타임아웃·업로드 상한, BYOF 글꼴 마운트, 오프라인 `docker save` 배포 스크립트.
5. **SDK & 벤치마크 & 무전송 데모**
   - `sdk/python` (HTTP Client + `ctypes` NativeEngine + LangChain/LlamaIndex 로더), `sdk/node` (TypeScript HTTP Client).
   - Linux Docker 실측(`docs/accuracy-linux.md`, `docs/performance-linux.md`), 공공문서 공개 벤치마크 러너, WASM 브라우저 무전송 데모.

## 동결 목록 (Freeze — 유료 고객 티켓 없이 착수 금지)

- `ttoryeot-desktop` / `ttoryeot-desktop-core`: 보안·서명 유지 외 신기능 금지.
- `ttoryeot-toss`: 플랫폼 필수 대응 외 신기능 금지 (WASM 빌드는 무전송 웹 데모로 재활용).
- iOS XCFramework·Swift 래퍼: 모바일 OEM 유료 계약 전까지 동결.
- HWP5 EncryptVersion 1~3과 남은 2/276 미세 쪽 나눔 보정(0.18pt 글상자 등)은 유료 고객 문서 요청 시에만 착수.
- 자체 클라우드 SaaS 대시보드·결제 시스템·OCR·벡터DB: v1.0 범위 밖.
