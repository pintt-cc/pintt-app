#!/bin/sh
# GitHub Actions 用：執行指令；失敗時把記錄的最後 40 行寫成錯誤註解。
# 註解是公開的，不用登入 GitHub 就看得到失敗原因（完整記錄要登入才能看）。
#   sh scripts/ci-run.sh cargo tauri build
log=$(mktemp)
if "$@" > "$log" 2>&1; then
  cat "$log"
  exit 0
fi
cat "$log"
tail -40 "$log" | tr -d '\r' | awk -v cmd="$*" '
  { gsub(/%/, "%25"); body = body $0 "%0A" }
  END { printf "::error title=失敗：%s::%s\n", cmd, body }'
exit 1
