#!/bin/sh
# 로컬에서 작업공간 전체의 서식·정적 검사·시험·빌드와 모듈 경계를 검사한다.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --workspace
python3 tools/check-boundaries.py
tools/test-check-boundaries.sh
