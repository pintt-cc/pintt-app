#!/bin/sh
# 產生 Tauri 的 Android 專案（app/src-tauri/gen/android，不進版本控制），換上自己的 Kotlin 檔：
#   MainActivity.kt  內容避開狀態列、導覽列、鍵盤
#   SecretPlugin.kt  記住密碼（Android Keystore）
# 套件名稱跟著 brand/brand.json 的 identifier。需要 Android SDK／NDK 與 tauri-cli
# （scripts/app-android.sh 在 docker 裡呼叫；GitHub Actions 也用這支）。
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root/app/src-tauri"
rm -rf gen/android
cargo tauri android init --ci > /tmp/android-init.log 2>&1 || { tail -30 /tmp/android-init.log; exit 1; }
id=$(sed -n 's/.*"identifier": *"\([^"]*\)".*/\1/p' "$root/brand/brand.json" | head -1)
main=$(find gen/android -name MainActivity.kt | head -1)
[ -n "$id" ] && [ -n "$main" ] || { echo "找不到套件名稱或 MainActivity.kt"; exit 1; }
for f in "$root"/app/android/*.kt; do
  sed "1,/^package /s/^package .*/package $id/" "$f" > "$(dirname "$main")/$(basename "$f")"
done
echo "已產生 Android 專案（套件 $id）"
