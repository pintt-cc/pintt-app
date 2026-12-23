#!/usr/bin/env bash
# 於 MacBook Air 上建置真機簽章 PinTT-iOS.ipa（需設定環境變數 IOS_SIGN_IDENTITY 與 IOS_MOBILEPROVISION）
set -euo pipefail

TARGET="aarch64-apple-ios"
rustup target add "$TARGET" >/dev/null 2>&1 || true

echo "==> 編譯 libpintt_ui.a ($TARGET)..."
cargo rustc --release --target "$TARGET" --lib --crate-type staticlib

TARGET_DIR="${CARGO_TARGET_DIR:-target}"
LIB="$TARGET_DIR/$TARGET/release/libpintt_ui.a"
SDK=$(xcrun --sdk iphoneos --show-sdk-path)
OUT_DIR="${IOS_OUT_DIR:-$PWD/ios-out}"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
APP_DIR="$STAGE/Payload/PinTT.app"
mkdir -p "$APP_DIR" "$OUT_DIR"
cp ios/Info.plist "$APP_DIR/Info.plist"

echo "==> 使用 iPhoneOS SDK 連結真機執行檔..."
clang -arch arm64 \
  -isysroot "$SDK" \
  -miphoneos-version-min=16.0 \
  ios/main.m "$LIB" \
  -o "$APP_DIR/PinTT" \
  -framework UIKit -framework SafariServices -framework Foundation -framework CoreText -framework CoreGraphics \
  -framework Metal -framework QuartzCore -framework Security -framework CoreFoundation \
  -framework UniformTypeIdentifiers -framework SystemConfiguration -framework CoreVideo \
  -framework AudioToolbox -framework CoreServices \
  -lobjc -lc++ -lz -liconv -lm

SIGN_ID="${IOS_SIGN_IDENTITY:-}"
if [ -n "${IOS_MOBILEPROVISION:-}" ] && [ -f "$IOS_MOBILEPROVISION" ]; then
  cp "$IOS_MOBILEPROVISION" "$APP_DIR/embedded.mobileprovision"
fi

if [ -n "$SIGN_ID" ]; then
  echo "==> 使用憑證簽章：$SIGN_ID"
  codesign --force --sign "$SIGN_ID" "$APP_DIR"
else
  echo "提醒：未設定 IOS_SIGN_IDENTITY，將產出未簽章/ad-hoc .ipa（可用 AltStore / Sideloadly 簽章安裝）。"
  codesign --force --sign - "$APP_DIR" || true
fi

(cd "$STAGE" && zip -qry "$OUT_DIR/PinTT-iOS.ipa" Payload)
echo "==> 已產出：$OUT_DIR/PinTT-iOS.ipa"
