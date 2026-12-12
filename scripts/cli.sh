#!/bin/sh
# 在容器裡執行 ptt-cli（會連到 PTT）。用 root 執行。
#   sh scripts/cli.sh probe --host ptt2.cc
#   sh scripts/cli.sh login --host ptt2.cc --pin SHA256:... --board 看板 --read
# login 的帳密來源（依序）：
#   1. 環境變數 PTT_ENV_FILE 指定的檔案，內容兩行：PTT_USER=帳號、PTT_PASS=密碼
#      （逐行讀取、從第一個 = 切開，不當成 shell 執行：密碼裡的 $ ` " \ 空白等字元都原樣保留）
#   2. 環境變數 PTT_USER／PTT_PASS
#   3. 互動詢問（密碼不顯示）
# 帳密只以環境變數交給容器，不寫進任何其他檔案，也不印出來。
set -eu
cd "$(dirname "$0")/.."
mkdir -p local
if [ "${1:-}" = "login" ]; then
  if [ -n "${PTT_ENV_FILE:-}" ]; then
    while IFS= read -r line || [ -n "$line" ]; do
      case "$line" in
        PTT_USER=*) PTT_USER=${line#PTT_USER=} ;;
        PTT_PASS=*) PTT_PASS=${line#PTT_PASS=} ;;
      esac
    done < "$PTT_ENV_FILE"
  fi
  if [ -z "${PTT_USER:-}" ]; then
    printf "帳號："; IFS= read -r PTT_USER
  fi
  if [ -z "${PTT_PASS:-}" ]; then
    printf "密碼（不會顯示）："; stty -echo; IFS= read -r PTT_PASS; stty echo; echo
  fi
  export PTT_USER PTT_PASS
fi
exec docker run --rm -i -v "$PWD":/src -v pintt-app-cargo:/usr/local/cargo/registry -v pintt-app-target:/src/target \
  -e PTT_USER -e PTT_PASS -e PTT_KICK -w /src rust:1.100.1-bookworm \
  cargo run -q -p ptt-cli -- "$@"
