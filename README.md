# pintt-app

開放原始碼的 PTT 客戶端。用 SSH 直接連 PTT，在手機和電腦上用一般 App 的介面讀文、推文、發文、收發站內信；
不登入也能透過 www.ptt.cc 唯讀瀏覽。和 [PinTT](https://pintt.cc)（PTT 文章備份站）互相配合。

這個專案刻意只做基本功能、沒有特別的風格：它是一個乾淨、好讀、好審查的基礎，
任何人都可以在上面做自己的 App（見 [docs/extending.md](docs/extending.md)）。授權為 [Apache-2.0](LICENSE)。

只想看熱門文章、不需要登入的話，用瀏覽 App [pintt-viewer](https://github.com/pintt-cc/pintt-viewer)（<https://viewer.pintt.cc>）就好。

## 現況

介面正在從網頁技術（Tauri + React）換成 [GPUI](https://www.gpui.rs/)（Rust 寫的 GPU 介面，不經過網頁引擎），
因為記憶體用量與捲動順暢度差很多。兩套目前都在這個 repo：

| 介面 | 位置 | 狀態 |
| --- | --- | --- |
| GPUI | `app/gpui/` | 開發重心，新功能都加在這裡 |
| Tauri + React | `ui/`、`app/src-tauri/` | 功能較少但自動測試完整；GPUI 版補齊後移除 |

GitHub Actions 目前建置的是 Tauri 版；GPUI 版還沒有接上自動建置。

## 功能

| | |
| --- | --- |
| 登入 | SSH 連 `ptt.cc:22`（也支援 PTT2），兩步驟驗證、重複登入處理；可以記住多組帳號 |
| 看板 | 我的最愛、搜尋看板（中文或英文板名）、文章列表（往前翻頁）、置底文章 |
| 讀文 | 本文、推文、引文分開顯示；同一人連續的推文併成一塊；讀過的文章存在本機，離線也能看 |
| 圖片與連結 | 文章裡的圖片直接顯示、全螢幕看圖（縮放、拖曳）；連結預覽卡片 |
| 搜尋 | 看板內搜尋（標題、作者、推文數可以一起篩選），或用文章代碼直接開啟 |
| 推文 | 推／噓／→，送出前核對 PTT 收到的字，不符就取消 |
| 評分 | PTT2 的新評分功能（推、噓、取消） |
| 發文、回文 | 存檔前核對標題與內文；邊打邊存草稿；看板有發文範本時放棄，不會發出半成品 |
| 站內信 | 信箱、讀信、寫信、回信；要付 Ptt 幣時一律取消 |
| 終端機 | 隨時切到原本的 PTT 畫面，自己按鍵 |
| 不登入瀏覽 | 透過 www.ptt.cc 唯讀看板與文章 |
| 網路擋了 SSH | 學校、公司或公共 Wi-Fi 擋 22 埠時，自動改走 PTT 的 WebSocket（443 埠，見下方說明）；還是連不上就說明原因 |
| 封面故事 | PinTT 整理的熱門文章（不用登入） |
| 本機記錄 | 瀏覽記錄、收藏文章、最後看到哪裡；都只存在這台裝置 |
| 設定 | 主題（跟系統／淺色／深色／純黑）、字級、精簡列表、關鍵字過濾 |
| 記住密碼 | 存在這台裝置的系統鑰匙圈（桌面版）或 Android Keystore，不經過任何伺服器 |

以上是 GPUI 版；Tauri 版沒有圖片、搜尋、封面故事與設定這幾項。

## 平台

| 平台 | GPUI 版 | Tauri 版 |
| --- | --- | --- |
| Windows、macOS、Linux | 可以建置、執行；寬螢幕是多欄版面 | 可以建置（GitHub Actions） |
| Android | 可以建置 APK（用 [gpui-mobile](https://github.com/itsbalamurali/gpui-mobile)） | 可以建置 APK，在模擬器上自動測試 |
| iOS | 實驗中：有建置腳本（`app/gpui/ios/`），還沒有發布版本 | 沒有 |
| 瀏覽器（WebAssembly） | 實驗中：`app/gpui-web/`，只能唯讀瀏覽 | 沒有 |

## 安全與禮貌

- **主機金鑰一定比對**：連線時核對 PTT 的 SSH 主機金鑰，不符就中止（防止有人攔截帳密）。
- **照實標示**：User-Agent 標明是這個 App，不偽裝成瀏覽器。
- **一個例外，在這裡講清楚**：SSH 連不上時的備援連線，用的是 PTT 官方網頁版（term.ptt.cc）連線用的 WebSocket。
  那個入口只接受帶有 `Origin: https://term.ptt.cc` 的連線，所以 App 走備援時會帶這個標頭。
  這條路只在 SSH 被網路擋住時才用；連線有 TLS 憑證驗證，登入後的行為和 SSH 完全相同。不想要的話，拿掉 `crates/ptt-core/src/ws.rs` 的備援即可。
- **不可收回的動作一定要明確確認**：推文、發文、寄信都要按兩次才送出；送出前核對 PTT 畫面上的內容，對不上就放棄。
- **不替使用者花錢**：任何要付 Ptt 幣的步驟都回答「否」。
- **自動操作只在認得的畫面**：認不出畫面就停下來，請使用者切到終端機自己看，不會亂按。
- **密碼只在你的裝置上**：App 不會把帳密送到 PTT 以外的地方。
- **不回傳使用資料**：這個版本沒有任何統計或效能回報；閃退記錄與診斷記錄只存在裝置上，由使用者自己決定要不要複製給開發者。

## 架構

```
crates/ptt-core/      核心（Rust）：SSH、終端機畫面、畫面辨識、登入／推文／發文等流程；不含任何介面
  rules/default.toml  畫面辨識規則：只描述「畫面上有什麼字」，PTT 改版時只要改這個檔
crates/ptt-service/   連線服務：一條背景執行緒管 PTT 連線，介面送指令、收事件
crates/ptt-cli/       開發用的命令列工具
app/gpui/             GPUI 介面（桌面與手機共用一份畫面程式碼）
  android/、ios/      各平台的外殼與建置腳本
app/gpui-web/         GPUI 介面的瀏覽器版（WebAssembly，實驗中）
ui/                   Tauri 版的介面（React + TypeScript）
app/src-tauri/        Tauri 版的 App 外殼
brand/brand.json      名稱、套件 ID、網址等品牌設定（換品牌只改這裡）
```

設計原則見 [docs/design.md](docs/design.md)，介面規則見 [docs/ui.md](docs/ui.md)，
畫面辨識規則的線上更新（Ed25519 簽章）見 [docs/rules-update.md](docs/rules-update.md)，
PTT 各功能的行為整理見 [docs/pttbbs-reference.md](docs/pttbbs-reference.md)。

## 建置與測試

核心的測試不連 PTT，用錄下來的畫面：

```sh
cargo test --workspace
```

GPUI 版（需要 Rust，以及各平台的圖形與字型函式庫）：

```sh
cd app/gpui
cargo run --release              # 桌面版
cargo run --release -- --demo    # 不連線，用範例資料看畫面
```

Android 版在 `app/gpui/android/`（Gradle 專案），iOS 版見 `app/gpui/ios/` 裡的腳本。

Tauri 版的腳本都在 Docker 容器裡建置，不會在主機上安裝東西（用 root 執行）：

```sh
sh scripts/test.sh                       # 核心的單元測試
sh scripts/ui-check.sh                   # 建置介面，並在 5 種寬度 × 2 種字級下檢查每個畫面有沒有爆版
sh scripts/app-linux.sh                  # 建置 Linux 版並啟動、截圖
sh scripts/app-android.sh                # 建置 Android APK（local/pintt-app-*.apk）
APP_E2E=1 sh scripts/app-android.sh      # 另外在模擬器上安裝、操作、截圖（需要 /dev/kvm）
```

正式版 APK 的建置、簽章與簽章憑證的指紋見 [docs/release.md](docs/release.md)。

## 參與

歡迎回報問題和送 Pull Request。PTT 改了畫面、App 認不出來時，通常只要改
`crates/ptt-core/rules/default.toml`，並附上那個畫面的文字（請先遮掉帳號、IP 等個人資料）。
