# 릴리스

공개 CLI·MCP 릴리스는 비공개 저장소의 이력을 공개하지 않는
[공개 저장소](https://github.com/207studio-oss/ttoryeot)에서 준비합니다. 데스크톱 앱은
[데스크톱 저장소](https://github.com/207studio-oss/ttoryeot-desktop)의 별도 릴리스입니다.
릴리스·태그·공개 배포와 crates.io 게시는 릴리스 책임자의 확인 뒤에만 합니다.

## 검사와 묶음

공개할 내용과 라이선스·제3자 고지를 확인하고, 공개 저장소에서 로컬 검사와 빌드를 합니다.
작업공간 판과 데스크톱 앱 판은 별도입니다.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
python3 tools/check-boundaries.py
```

공개 저장소의 `tools/release-local.sh`는 macOS 두 아키텍처, Windows x64, Linux x64의
CLI·MCP 묶음을 로컬에서 만들고 체크섬을 씁니다. 빌드에는 해당 Rust 타깃과 크로스 컴파일
도구가 필요합니다. macOS 묶음은 별도로 Developer ID 서명과 공증을 하고, Windows·Linux는
현재 서명하지 않습니다. 파일을 올린 뒤 내려받아 체크섬과 서명을 다시 확인합니다.

릴리스 구성·플랫폼별 안내는 [공개 릴리스](https://github.com/207studio-oss/ttoryeot/releases)를
참고합니다. 이 비공개 저장소의 옛 `tools/release-local.sh`는 공개용 파일 이름·라이선스 및
개인 경로 제거 설정과 다르므로 공개 배포에 그대로 쓰지 않습니다.

GitHub Actions는 쓰지 않습니다. 실패한 공개 릴리스를 같은 버전으로 덮어쓰지 않고 원인을
확인한 뒤 새 패치 판을 준비합니다. 삭제·태그 변경은 별도 확인이 필요합니다.
