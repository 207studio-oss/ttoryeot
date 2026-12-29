# 라이선스 구성 (Community vs Commercial)

또렷의 저작권은 207studio에 있습니다. 제3자 의존 크레이트는 전원 허용 라이선스(Apache-2.0, MIT, BSD 등)로 구성되어 있습니다([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).

## 에디션 경계

| 구분 | Community Edition (공개 저장소) | Commercial Edition (기업·OEM용) |
|---|---|---|
| 라이선스 | **AGPL-3.0-only** | **또렷 상용 라이선스** ([COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md)) |
| 포함 구성요소 | 코어 파서·레이아웃·PDF 렌더(`hwp-*`, `ttoryeot`), PDF→PNG 변환(`ttoryeot-raster`), 기본 CLI(PDF·PNG·평문), 읽기 MCP, C ABI v0와 iOS XCFramework(`ttoryeot-ffi`), 채점기 | Community 전 구성요소의 AGPL 면제 + **RAG 구조화 JSON/Markdown 추출(`ttoryeot-extract`)**, **폐쇄망 Linux Docker 서버(`ttoryeot-server`)**, **상용 라이선스 오프라인 검증(`ttoryeot-license`)**, **Python/Node SDK**, **C ABI v1(`ttoryeot-capi`)**, **HWP 5·HWPX·HWPML 치환 API**, **LTS·에스크로·기술지원** |
| 제3자/공용 크레이트 | `ttoryeot-alloc`, `vendor/krilla` (MIT OR Apache-2.0) | 동일 (원 라이선스 고지 유지) |

키 생성과 발급은 사내 전용 `ttoryeot-license-issuer`에서 수행합니다. 고객 이미지에는 발급기를 포함하지 않습니다.

## 선택 기준

- **Community Edition (AGPL-3.0-only)**: 공개 저장소의 코드는 AGPL-3.0-only 조건 그대로 제공됩니다. 자사 제품·서비스에 결합, 재배포 또는 네트워크로 제공하는 경우의 AGPL-3.0 의무 해당 여부는 이용자 측 법무의 판단 사항입니다.
- **Commercial Edition (상용 라이선스)**: AGPL-3.0 의무 없이 사내 운영·SaaS·온프레미스 서버·OEM 제품에 또렷을 도입하거나, 구조화 추출·Docker 서버·SDK·기술지원·에스크로가 필요한 조직은 상용 라이선스를 이용하세요. 모든 구성요소(CLI·MCP 포함)를 상용 라이선스로 계약할 수 있습니다.
- **기여(Contribution)**: 공개 저장소에 제출된 기여물은 [CLA.md](CLA.md)에 따라 AGPL-3.0과 상용 라이선스로 함께 배포될 수 있습니다.

**상용 평가판(30일 무료) 및 도입 문의:** https://207studio.dev/ttoryeot/ · support@207studio.dev
