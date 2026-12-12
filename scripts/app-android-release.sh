#!/bin/sh
# 建置正式版 Android APK 並簽章，放到 local/pintt-app-<版本>.apk（arm64、armv7、x86_64 三種 CPU 合在一個檔）。
# 簽章金鑰不在 repo 裡：KEYSTORE_DIR（預設 /root/pintt/pintt-app-release）裡要有
#   release.keystore（PKCS12，金鑰別名 pintt）與 password（金鑰密碼，一行）。怎麼產生見 docs/release.md。
# 需要先建好介面：ui/dist（sh scripts/ui-check.sh 會建）。用 root 執行。
set -eu
cd "$(dirname "$0")/.."
ks=${KEYSTORE_DIR:-/root/pintt/pintt-app-release}
test -f "$ks/release.keystore" && test -f "$ks/password" || { echo "找不到簽章金鑰（$ks/release.keystore、$ks/password）"; exit 1; }
test -f ui/dist/index.html || { echo "請先建置介面（ui/dist）"; exit 1; }
ver=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' app/src-tauri/tauri.conf.json | head -1)
mkdir -p local
docker build -q -t pintt-app-android -f app/android-builder.Dockerfile app >/dev/null
# 金鑰唯讀掛進去，只在簽章那一步用
exec docker run --rm -v "$PWD":/src -v "$ks":/keys:ro -v pintt-app-cargo:/usr/local/cargo/registry \
  -v pintt-app-android-target:/src/app/src-tauri/target -v pintt-app-gradle:/root/.gradle \
  -e VER="$ver" -w /src/app/src-tauri pintt-app-android sh -c '
    set -e
    sh /src/scripts/android-gen.sh
    if ! cargo tauri android build --apk --target aarch64 --target armv7 --target x86_64 > /tmp/build.log 2>&1; then
      grep -E -B2 -A20 "^error|FAILED|What went wrong" /tmp/build.log | head -60 || true
      echo "（建置記錄最後 30 行）"; tail -30 /tmp/build.log; exit 1
    fi
    apk=$(find gen/android -name "*release-unsigned.apk" | head -1)
    [ -n "$apk" ] || { echo "找不到未簽章的 APK"; exit 1; }
    bt=$ANDROID_HOME/build-tools/34.0.0
    out=/src/local/pintt-app-$VER.apk
    $bt/zipalign -f -p 4 "$apk" /tmp/aligned.apk
    # PKCS12 的金鑰密碼就是金鑰庫密碼，只給 --ks-pass（同一個檔給兩次，apksigner 會當成兩行讀）
    $bt/apksigner sign --ks /keys/release.keystore --ks-key-alias pintt \
      --ks-pass file:/keys/password --out "$out" /tmp/aligned.apk
    rm -f "$out.idsig"
    $bt/apksigner verify --print-certs "$out" | grep -E "certificate DN|SHA-256"
    echo "已建置 local/pintt-app-$VER.apk（$(du -h "$out" | cut -f1)）"
    echo "SHA-256：$(sha256sum "$out" | cut -d" " -f1)"
  '
