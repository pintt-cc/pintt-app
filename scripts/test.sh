#!/bin/sh
# 跑所有單元測試（不連 PTT）。快取放在具名 volume。用 root 執行。
set -eu
cd "$(dirname "$0")/.."
python3 scripts/brand-check.py
docker run --rm -v "$PWD":/src -v pintt-app-cargo:/usr/local/cargo/registry -v pintt-app-target:/src/target \
  -w /src rust:1.100.1-bookworm cargo test --workspace "$@"
