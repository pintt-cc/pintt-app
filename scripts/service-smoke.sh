#!/bin/sh
# ptt-service 的實機冒煙測試（會連到 PTT；只讀）。用 root 執行。
#   PTT_ENV_FILE=local/ptt2-test.env sh scripts/service-smoke.sh
# 帳密來源同 scripts/cli.sh：PTT_ENV_FILE（兩行 PTT_USER=、PTT_PASS=，逐行讀、不當 shell 執行）或環境變數。
# 帳密只以環境變數交給容器，不寫進其他檔案，也不印出來。
set -eu
cd "$(dirname "$0")/.."
if [ -n "${PTT_ENV_FILE:-}" ]; then
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      PTT_USER=*) PTT_USER=${line#PTT_USER=} ;;
      PTT_PASS=*) PTT_PASS=${line#PTT_PASS=} ;;
    esac
  done < "$PTT_ENV_FILE"
fi
: "${PTT_USER:?需要 PTT_USER 或 PTT_ENV_FILE}"
: "${PTT_PASS:?需要 PTT_PASS 或 PTT_ENV_FILE}"
export PTT_USER PTT_PASS
exec docker run --rm -e PTT_USER -e PTT_PASS -e PTT_SITE="${PTT_SITE:-ptt2.cc}" -e PTT_BOARD="${PTT_BOARD:-Test}" \
  -v "$PWD":/src -v pintt-app-cargo:/usr/local/cargo/registry -v pintt-app-target:/src/target \
  -w /src rust:1.100.1-bookworm cargo run -q -p ptt-service --example smoke
