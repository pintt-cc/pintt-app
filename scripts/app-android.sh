#!/bin/sh
# 建置 Android 版 App（除錯簽章的 APK），放到 local/pintt-app-<cpu>.apk。
#   sh scripts/app-android.sh            建 arm64（手機）與 x86_64（模擬器）
#   APP_E2E=1 sh scripts/app-android.sh  另外開模擬器安裝、啟動、操作、截圖（local/android-*.png；需要 /dev/kvm）
#   APP_E2E=1 APP_SKIP_BUILD=1 …         不重建，用上次的 APK 只跑模擬器測試
#   APP_APK=local/pintt-app-0.1.0.apk …  模擬器測試改裝這個 APK（例如正式版）
# 需要先建好介面：ui/dist（sh scripts/ui-check.sh 會建）。用 root 執行。第一次建環境要下載約 5 GB。
# app/src-tauri/gen/ 是 Tauri 產生的 Android 專案，不進版本控制，每次重新產生。
# 不產生除錯符號（CARGO_PROFILE_DEV_DEBUG=0）：編譯快取和 APK 都小很多。
set -eu
cd "$(dirname "$0")/.."
test -f ui/dist/index.html || { echo "請先建置介面（ui/dist）"; exit 1; }
mkdir -p local
docker build -q -t pintt-app-android -f app/android-builder.Dockerfile app >/dev/null
KVM=""
[ "${APP_E2E:-}" = 1 ] && KVM="--device /dev/kvm"
exec docker run --rm $KVM -v "$PWD":/src -v pintt-app-cargo:/usr/local/cargo/registry \
  -v pintt-app-android-target:/src/app/src-tauri/target -v pintt-app-gradle:/root/.gradle \
  -e APP_E2E -e APP_SKIP_BUILD -e APP_APK -e CARGO_PROFILE_DEV_DEBUG=0 -w /src/app/src-tauri pintt-app-android sh -c '
    set -e
    if [ "${APP_SKIP_BUILD:-}" != 1 ]; then
    sh /src/scripts/android-gen.sh
    for t in aarch64 x86_64; do
      if ! cargo tauri android build --debug --apk --target $t > /tmp/build-$t.log 2>&1; then
        grep -E -B2 -A20 "^error|FAILED|What went wrong" /tmp/build-$t.log | head -60 || true
        echo "（建置記錄最後 30 行）"; tail -30 /tmp/build-$t.log; exit 1
      fi
      apk=$(find gen/android -name "*.apk" -path "*$( [ $t = aarch64 ] && echo arm64 || echo x86_64)*" | head -1)
      [ -n "$apk" ] || apk=$(find gen/android -name "*debug*.apk" -newer /tmp/android-init.log | head -1)
      cp "$apk" /src/local/pintt-app-$t.apk
      echo "已建置 local/pintt-app-$t.apk（$(du -h /src/local/pintt-app-$t.apk | cut -f1)）"
    done
    fi
    if [ "${APP_E2E:-}" = 1 ]; then
      echo no | avdmanager -s create avd -n test -k "system-images;android-34;google_apis;x86_64" -f >/dev/null
      emulator -avd test -no-window -no-audio -no-boot-anim -gpu swiftshader_indirect -no-snapshot > /tmp/emu.log 2>&1 &
      # 模擬器開不起來（例如硬碟不夠）時，5 分鐘內停下來並印出原因，不要一直等
      emu_failed() { echo "模擬器沒有開起來：$1"; tail -20 /tmp/emu.log; df -h / | tail -1; exit 1; }
      timeout 300 adb wait-for-device || emu_failed "等不到裝置"
      n=0
      until [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d "\r")" = 1 ]; do
        n=$((n+1)); [ $n -le 60 ] || emu_failed "開機超過 5 分鐘"; sleep 5
      done
      adb install -r "/src/${APP_APK:-local/pintt-app-x86_64.apk}"
      pkg=$(adb shell pm list packages | tr -d "\r" | grep -i pintt | head -1 | cut -d: -f2)
      adb shell monkey -p "$pkg" -c android.intent.category.LAUNCHER 1 >/dev/null
      sleep 20
      adb exec-out screencap -p > /src/local/android-start.png
      # 除錯版開機時會自我測試 Android Keystore（app/src-tauri/src/secret.rs）
      sf=$(adb shell run-as "$pkg" find . -name secret-selftest.txt | tr -d "\r" | head -1)
      if [ -n "$sf" ]; then echo "記住密碼（Keystore）自我測試：$(adb shell run-as "$pkg" cat "$sf")"; else echo "記住密碼（Keystore）自我測試：沒有結果"; fi
      # 不登入瀏覽 ptt.cc（實際連 www.ptt.cc）：點按鈕 → 輸入 Test → 讀第一篇。
      # WebView 裡的文字不會交給 uiautomator，所以照畫面比例點（版面見 local/android-start.png）
      size=$(adb shell wm size | tr -d "\r" | sed "s/.*: //"); w=${size%x*}; h=${size#*x}
      adb shell input tap $((w/2)) $((h*963/1000)); sleep 4
      adb exec-out screencap -p > /src/local/android-web-1.png
      adb shell input tap $((w/2)) $((h*200/1000)); sleep 1
      adb shell input text Test; adb shell input keyevent 66; sleep 12
      adb exec-out screencap -p > /src/local/android-web-2.png
      adb shell input tap $((w/2)) $((h*200/1000)); sleep 12
      adb exec-out screencap -p > /src/local/android-web-3.png
      pid=$(adb shell pidof cc.pintt.app | tr -d "\r")
      echo "App 程序：${pid:-（已結束）}"
      if [ -n "$pid" ]; then adb logcat -d --pid="$pid" > /src/local/android-log.txt; else adb logcat -d | grep -iE "panic|FATAL|pintt|AndroidRuntime" > /src/local/android-log.txt || true; fi
      echo "已截圖 local/android-start.png、android-web-1..3.png（套件 $pkg，螢幕 $size）；日誌 local/android-log.txt"
    fi
  '
