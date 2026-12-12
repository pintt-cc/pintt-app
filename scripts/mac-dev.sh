#!/bin/sh
# 在 macOS 上建置並打開 App（開發用）。在程式碼資料夾外也可以執行：
#   sh 程式碼資料夾/scripts/mac-dev.sh
#
# 會依序：
#   1. 檢查 Xcode 命令列工具、Rust、Node；缺的話問你要不要安裝（不會自己裝）
#   2. 建置介面（ui/dist）
#   3. 建置 App、用本機開發憑證簽章（第一次會問你要不要建立），然後打開
#      （第一次要編譯幾分鐘，之後只編譯有改的部分）
#
# App 的快取與設定放在系統給 App 的資料夾；記住的密碼放在 macOS 鑰匙圈（服務名稱 cc.pintt.app）。
set -eu
cd "$(dirname "$0")/.."
ROOT=$(pwd)

say() { printf '\n== %s\n' "$*"; }
ask() {
  printf '%s [y/N] ' "$1"
  read -r ans
  [ "$ans" = "y" ] || [ "$ans" = "Y" ]
}

[ "$(uname -s)" = "Darwin" ] || { echo "這支腳本只給 macOS 用"; exit 1; }

say "檢查 Xcode 命令列工具"
if ! xcode-select -p >/dev/null 2>&1; then
  echo "還沒安裝。接下來會跳出系統的安裝視窗；裝完之後請再執行一次這支腳本。"
  xcode-select --install || true
  exit 1
fi
echo "已安裝"

say "檢查 Rust"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if ! command -v cargo >/dev/null 2>&1; then
  if ask "還沒安裝 Rust。要用官方安裝程式（rustup.rs）安裝嗎？"; then
    # 不改 shell 設定檔（.bash_profile、.zshrc 等）：這支腳本自己載入 Rust 的路徑
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path
    . "$HOME/.cargo/env"
  else
    echo "請先安裝 Rust：https://rustup.rs"; exit 1
  fi
fi
# rustup 已裝、但還沒有預設版本（例如上次安裝中途失敗）：補裝 stable
if command -v rustup >/dev/null 2>&1 && ! rustc --version >/dev/null 2>&1; then
  echo "Rust 已安裝但還沒有預設版本，安裝 stable 版"
  rustup default stable
fi
# 程式用到 Rust 2024 版，需要 1.85 以上
if ! rustc --version | awk '{split($2,v,"."); exit !(v[1]>1 || (v[1]==1 && v[2]>=85))}'; then
  if ask "Rust 版本太舊（$(rustc --version)）。要更新嗎？"; then rustup update stable; else exit 1; fi
fi
rustc --version

say "檢查 Node"
if ! command -v npm >/dev/null 2>&1; then
  if command -v brew >/dev/null 2>&1 && ask "還沒安裝 Node。要用 Homebrew 安裝嗎？"; then
    brew install node
  else
    echo "請先安裝 Node（https://nodejs.org 的 LTS 版），再執行一次這支腳本"; exit 1
  fi
fi
node --version

say "建置介面"
cd "$ROOT/ui"
npm ci --no-audit --no-fund
npm run build

say "建置 App（第一次要幾分鐘）"
cd "$ROOT/app/src-tauri"
cargo build --release

# ── 本機開發簽章 ──
# macOS 的鑰匙圈靠程式簽章認 App。沒簽章的開發版每次重新編譯都被當成另一支程式，
# 會再問一次「是否允許存取鑰匙圈」。用一張只存在這台 Mac 的自簽憑證簽名，之後就認得是同一支。
# 任何一步失敗都只是跳過簽章（照舊每次更新問一次），不影響 App 執行。
CERT_NAME="PinTT Dev (local)"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"
OPENSSL=/usr/bin/openssl   # 用系統內建的：conda 等環境的 OpenSSL 3 產生的 .p12，鑰匙圈可能匯入失敗

make_cert() {
  tmp=$(mktemp -d)
  printf '%s\n' '[req]' 'distinguished_name = dn' 'x509_extensions = ext' 'prompt = no' '[dn]' "CN = $CERT_NAME" \
    '[ext]' 'basicConstraints = critical,CA:false' 'keyUsage = critical,digitalSignature' 'extendedKeyUsage = critical,codeSigning' > "$tmp/cfg"
  pass=$(LC_ALL=C tr -dc 'A-Za-z0-9' < /dev/urandom | head -c 24)
  "$OPENSSL" req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$tmp/cfg" -keyout "$tmp/key.pem" -out "$tmp/cert.pem" >/dev/null 2>&1 &&
  "$OPENSSL" pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" -out "$tmp/id.p12" -passout "pass:$pass" >/dev/null 2>&1 &&
  security import "$tmp/id.p12" -k "$KEYCHAIN" -P "$pass" -T /usr/bin/codesign >/dev/null &&
  echo "接下來 macOS 會請你輸入 Mac 密碼，把這張憑證設為「信任用於程式簽章」" &&
  security add-trusted-cert -r trustRoot -p codeSign -k "$KEYCHAIN" "$tmp/cert.pem"
  status=$?
  rm -rf "$tmp"
  return $status
}

say "程式簽章"
if ! security find-identity -v -p codesigning 2>/dev/null | grep -q "$CERT_NAME"; then
  if ask "要建立本機開發簽章憑證「${CERT_NAME}」嗎？（存在登入鑰匙圈，只用來簽這支 App；之後更新就不會一直問鑰匙圈權限）"; then
    make_cert || echo "建立憑證失敗，這次先不簽章"
  fi
fi
if security find-identity -v -p codesigning 2>/dev/null | grep -q "$CERT_NAME"; then
  if codesign --force --sign "$CERT_NAME" ./target/release/pintt-app 2>/dev/null; then
    echo "已用「${CERT_NAME}」簽章"
  else
    echo "簽章失敗，這次先不簽章"
  fi
else
  echo "沒有開發簽章憑證：每次更新後第一次讀取記住的密碼時，macOS 會再問一次"
fi

say "打開 App（關掉視窗就會結束；這個終端機視窗會顯示 App 的訊息）"
exec ./target/release/pintt-app
