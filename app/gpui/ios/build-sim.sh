#!/usr/bin/env bash
# 於 MacBook Air 上建置 PinTT iOS Simulator 版本並自動開模擬器截圖
set -euo pipefail

ARCH=$(uname -m)
TARGET="aarch64-apple-ios-sim"
if [ "$ARCH" = "x86_64" ]; then
  TARGET="x86_64-apple-ios"
fi

echo "==> 確保 Rust target $TARGET 已安裝..."
rustup target add "$TARGET" >/dev/null 2>&1 || true

echo "==> 編譯 libpintt_ui.a ($TARGET)..."
cargo rustc --release --target "$TARGET" --lib --crate-type staticlib

TARGET_DIR="${CARGO_TARGET_DIR:-target}"
LIB="$TARGET_DIR/$TARGET/release/libpintt_ui.a"
if [ ! -f "$LIB" ]; then
  echo "錯誤：找不到靜態庫 $LIB"
  exit 1
fi

SDK=$(xcrun --sdk iphonesimulator --show-sdk-path)
OUT_DIR="${IOS_OUT_DIR:-$PWD/ios-out}"
APP_DIR="$OUT_DIR/PinTT.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR"
cp ios/Info.plist "$APP_DIR/Info.plist"

echo "==> 使用 iPhoneSimulator SDK 連結 PinTT.app..."
clang -arch "$ARCH" \
  -isysroot "$SDK" \
  -mios-simulator-version-min=16.0 \
  ios/main.m "$LIB" \
  -o "$APP_DIR/PinTT" \
  -framework UIKit -framework SafariServices -framework Foundation -framework CoreText -framework CoreGraphics \
  -framework Metal -framework QuartzCore -framework Security -framework CoreFoundation \
  -framework UniformTypeIdentifiers -framework SystemConfiguration -framework CoreVideo \
  -framework AudioToolbox -framework CoreServices \
  -lobjc -lc++ -lz -liconv -lm

codesign --force --sign - "$APP_DIR" || true

# 打包 Simulator .app.zip 產物
(cd "$OUT_DIR" && zip -qry PinTT-iOS-Simulator.app.zip PinTT.app)
echo "==> 已產出：$OUT_DIR/PinTT-iOS-Simulator.app.zip"

# 尋找可用 iPhone 模擬器並啟動截圖
UDID=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
data = json.load(sys.stdin)
booted = None
first = None
for rt, devs in data.get("devices", {}).items():
    if "iOS" not in rt: continue
    for d in devs:
        if not d.get("isAvailable"): continue
        if "iPhone" not in d.get("name", ""): continue
        if d.get("state") == "Booted":
            booted = d["udid"]; break
        if not first:
            first = d["udid"]
print(booted or first or "")
')

if [ -n "$UDID" ]; then
  echo "==> 啟動 iOS Simulator ($UDID) 並安裝測試..."
  xcrun simctl boot "$UDID" 2>/dev/null || true
  xcrun simctl bootstatus "$UDID" -b
  xcrun simctl install "$UDID" "$APP_DIR"
  xcrun simctl terminate "$UDID" cc.pintt.app.gpui 2>/dev/null || true
  xcrun simctl launch "$UDID" cc.pintt.app.gpui
  sleep 5
  xcrun simctl io "$UDID" screenshot "$OUT_DIR/ios-simulator.png" || true
  xcrun simctl terminate "$UDID" cc.pintt.app.gpui 2>/dev/null || true
else
  echo "提醒：尚未安裝 iOS Simulator Runtime，略過模擬器啟動截圖。"
fi
