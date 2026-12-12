#!/bin/sh
# 建置 Linux 版 App，並在虛擬螢幕上啟動、截圖（local/app-start.png），再點列表第四篇、截圖文章頁
# （local/app-article.png），確認畫面與資料真的從 Rust 核心出來。
# APP_E2E=web：改成實際操作「不登入瀏覽 ptt.cc」（會連 www.ptt.cc），截圖 local/app-web-*.png。
# APP_E2E=term：點「改用 PTT 官方網頁版」，截圖新開的 term.ptt.cc 視窗（local/app-term.png）。
# 需要先建好介面：ui/dist（sh scripts/ui-check.sh 會建）。用 root 執行。
set -eu
cd "$(dirname "$0")/.."
test -f ui/dist/index.html || { echo "請先建置介面（ui/dist）"; exit 1; }
mkdir -p local
docker build -q -t pintt-app-builder -f app/linux-builder.Dockerfile app >/dev/null
exec docker run --rm -v "$PWD":/src -v pintt-app-cargo:/usr/local/cargo/registry -v pintt-app-tauri-target:/src/app/src-tauri/target \
  -e APP_E2E -w /src/app/src-tauri pintt-app-builder sh -c '
    # 建置失敗就停（不能拿上次留下的舊執行檔去截圖）
    if ! cargo build --release > /tmp/build.log 2>&1; then grep -E -A25 "^error" /tmp/build.log; exit 1; fi
    grep -E "^warning|Finished" /tmp/build.log || true
    xvfb-run -a -s "-screen 0 480x900x24" sh -c "
      dbus-launch target/release/pintt-app > /src/local/app-run.log 2>&1 &
      sleep 10; import -window root /src/local/app-start.png
      if [ \"\${APP_E2E:-}\" = web ]; then
        # 不登入瀏覽 ptt.cc：點按鈕 → 輸入 Test → 讀第一篇（實際連 www.ptt.cc）
        xdotool mousemove 210 587 click 1; sleep 2; import -window root /src/local/app-web-1.png
        xdotool mousemove 210 108 click 1; xdotool type Test; xdotool key Return; sleep 8; import -window root /src/local/app-web-2.png
        xdotool mousemove 150 110 click 1; sleep 8; import -window root /src/local/app-web-3.png
      elif [ \"\${APP_E2E:-}\" = term ]; then
        # 點登入頁的「改用 PTT 官方網頁版」：應該開出載入 term.ptt.cc 的新視窗（實際連線）
        xdotool mousemove 210 525 click 1; sleep 12; import -window root /src/local/app-term.png
        xdotool search --name \"term.ptt.cc\" > /src/local/app-term-windows.txt || true
      else
        xdotool mousemove 120 320 click 1; sleep 3; import -window root /src/local/app-article.png
      fi
      kill %1 2>/dev/null; true"
    echo 已截圖 local/app-start.png、local/app-article.png；執行紀錄 local/app-run.log'
