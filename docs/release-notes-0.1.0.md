# 또렷 0.1.0

HWP/HWPX 문서를 한/글에서 연 것과 같은 모양으로 PDF로 그리는 Rust 엔진의 첫 배포입니다.

## 받은 뒤

```bash
tar -xzf ttoryeot-v0.1.0-aarch64-apple-darwin.tar.gz
cd ttoryeot-v0.1.0-aarch64-apple-darwin
./ttoryeot --help
./ttoryeot render 문서.hwp
```

`--font`로 함초롬체가 든 폴더를 지정하면 한/글과 더 가까운 결과가 나옵니다.
`ttoryeot fonts`로 이 컴퓨터의 글꼴 상태를 먼저 확인하세요.

## 들어 있는 것

- `hwp-core` — HWP5·HWPX 파서, 암호·배포용 문서, 공통 문서 모델, C ABI
- `ttoryeot` — 쪽 배치, 글꼴 색인·대체, PDF 쓰기
- `ttoryeot-cli` — `ttoryeot render`, `ttoryeot fonts`
- `ttoryeot-score` — 한/글 기준 PDF와 비교하는 채점기 (소스에서 빌드)
- 문서, 제3자 고지, 의존 크레이트 라이선스

## 검증

- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`: 통과
- 시험 320개 통과 (macOS arm64)
- 합성 HWPX를 11쪽 PDF로 만들고 `%PDF-1.7` 머리와 쪽 수를 확인
- 정확도 수치와 측정 조건은 [README의 정확도](https://github.com/207studio-founder/ttoryeot#정확도)와
  [docs/accuracy.md](https://github.com/207studio-founder/ttoryeot/blob/main/docs/accuracy.md)에 있습니다

## 알려진 한계

- 이번 묶음은 macOS arm64와 x86_64입니다. x86_64는 교차 빌드만 했고 Intel 기기에서 실행해
  보지 않았습니다. Linux·Windows는 소스에서 빌드하세요.
- HWP5 EncryptVersion 0 암호는 지원하지 않습니다.
- 문서에 내장된 글꼴로 그리지 않습니다.
- 일부 문서(276개 중 7개, 254개 중 5개)의 쪽 수가 한/글과 다릅니다.
- macOS 실행 파일에는 코드 서명과 공증이 없습니다. 경고가 나오면
  `xattr -d com.apple.quarantine ttoryeot`로 격리 표시를 지울 수 있습니다.

## 라이선스

MIT OR Apache-2.0입니다. 조건은 `LICENSE-MIT`, `LICENSE-APACHE`, 제3자 고지는 `THIRD_PARTY_NOTICES.md`에
있습니다. 의존 크레이트 라이선스 전문은 `third-party/dependencies.md`에 있습니다.
