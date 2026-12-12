# pintt-app

開放原始碼的 PTT 客戶端。用 SSH 直接連 PTT，在手機和電腦上用一般 App 的介面讀文、推文、發文、收發站內信；
不登入也能透過 www.ptt.cc 唯讀瀏覽。和 [PinTT](https://pintt.cc)（PTT 文章備份站）互相配合。

這個專案刻意只做基本功能、沒有特別的風格：它是一個乾淨、好讀、好審查的基礎，
任何人都可以在上面做自己的 App（見 [docs/extending.md](docs/extending.md)）。授權為 [Apache-2.0](LICENSE)。

## 功能

| | |
| --- | --- |
| 登入 | SSH 連 `ptt.cc:22`（也支援 PTT2），兩步驟驗證、重複登入處理 |
| 看板 | 我的最愛、進板、文章列表（往前翻頁）、置底文章 |
| 讀文 | 本文、推文、引文分開顯示；讀過的文章存在本機，離線也能看 |
| 推文 | 推／噓／→，送出前核對 PTT 收到的字，不符就取消 |
| 評分 | PTT2 的新評分功能（推、噓、取消） |
| 發文、回文 | 存檔前核對標題與內文；看板有發文範本時放棄，不會發出半成品 |
| 站內信 | 信箱、讀信、寫信、回信；要付 Ptt 幣時一律取消 |
| 終端機 | 隨時切到原本的 PTT 畫面，自己按鍵 |
| 不登入瀏覽 | 透過 www.ptt.cc 唯讀看板與文章 |
| 網路擋了 SSH | 說清楚原因；可以改開 PTT 官方的網頁版 term.ptt.cc |
| 記住密碼 | 存在這台裝置的系統鑰匙圈（桌面版）或 Android Keystore，不經過任何伺服器 |

## 平台

| 平台 | 狀態 |
| --- | --- |
| Linux | 可以建置、執行（自動測試有截圖） |
| Android | 可以建置 APK，在模擬器上自動測試 |
| Windows、macOS | 程式支援；建置交給 GitHub Actions（[.github/workflows/build.yml](.github/workflows/build.yml)） |
| iOS | 還沒做 |

## 安全與禮貌

- **主機金鑰一定比對**：連線時核對 PTT 的 SSH 主機金鑰，不符就中止（防止有人攔截帳密）。
- **不偽裝**：不偽造瀏覽器的 Origin 或 User-Agent，不繞過任何網站的防護。
- **不可收回的動作一定要明確確認**：推文、發文、寄信都要按兩次才送出；送出前核對 PTT 畫面上的內容，對不上就放棄。
- **不替使用者花錢**：任何要付 Ptt 幣的步驟都回答「否」。
- **自動操作只在認得的畫面**：認不出畫面就停下來，請使用者切到終端機自己看，不會亂按。
- **密碼只在你的裝置上**：App 不會把帳密送到 PTT 以外的地方。

## 架構

```
ui/                   介面（React + TypeScript），只用幾種版面積木，避免爆版
app/src-tauri/        App 外殼（Tauri 2）：視窗、指令、記住密碼、品牌設定
app/android/          Android 專用的 Kotlin 檔（邊距、Android Keystore）
crates/ptt-core/      核心（Rust）：SSH、終端機畫面、畫面辨識、登入／推文／發文等流程
  rules/default.toml  畫面辨識規則：只描述「畫面上有什麼字」，PTT 改版時只要改這個檔
crates/ptt-cli/       開發用的命令列工具
brand/brand.json      名稱、套件 ID、網址等品牌設定（換品牌只改這裡）
```

設計原則見 [docs/design.md](docs/design.md)，介面規則見 [docs/ui.md](docs/ui.md)，
畫面辨識規則的線上更新（Ed25519 簽章）見 [docs/rules-update.md](docs/rules-update.md)。

## 建置與測試

需要 Docker；腳本都在 Docker 容器裡建置，不會在主機上安裝東西（用 root 執行）。

```sh
sh scripts/test.sh                       # 核心的單元測試（不連 PTT，用錄下來的畫面）
sh scripts/ui-check.sh                   # 建置介面，並在 5 種寬度 × 2 種字級下檢查每個畫面有沒有爆版
sh scripts/app-linux.sh                  # 建置 Linux 版並啟動、截圖
sh scripts/app-android.sh                # 建置 Android APK（local/pintt-app-*.apk）
APP_E2E=1 sh scripts/app-android.sh      # 另外在模擬器上安裝、操作、截圖（需要 /dev/kvm）
```

正式版 APK 的建置、簽章與簽章憑證的指紋見 [docs/release.md](docs/release.md)。

## 參與

歡迎回報問題和送 Pull Request。PTT 改了畫面、App 認不出來時，通常只要改
`crates/ptt-core/rules/default.toml`，並附上那個畫面的文字（請先遮掉帳號、IP 等個人資料）。
