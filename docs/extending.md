# 在 pintt-app 之上做自己的 App

pintt-app 只做每個 PTT 客戶端都需要的基本功能，外觀樸素。要做功能更多、外觀不同的 App，
建議**引用** pintt-app，而不是複製後直接改：PTT 改畫面時，pintt-app 的修正（畫面辨識規則、核心）
就能直接拿到，不用每次手動合併。

授權是 Apache-2.0：可以用在商業或不開源的 App，但要保留 LICENSE 與著作權聲明，並註明改了什麼。

## 五個擴充點

| 擴充點 | 在哪裡 | 用途 |
| --- | --- | --- |
| 品牌設定 | `brand/brand.json` | 名稱、套件 ID、網址、User-Agent、鑰匙圈服務名稱、PinTT API 的公開識別碼。Rust 外殼與介面都讀這一份；`tauri.conf.json` 裡重複的名稱與 ID 由 `scripts/brand-check.py` 檢查一致 |
| 功能開關 | `brand/brand.json` 的 `features` | `web`（不登入讀 www.ptt.cc）、`push`（推文）、`post`（發文）、`terminal`（終端機模式）、`pinttMember`（PinTT 會員功能）。關掉的功能介面不顯示入口，Rust 指令也會拒絕 |
| 主題 | `ui/src/theme.css` | 所有顏色、字型、間距都是 CSS 變數。在它之後載入自己的變數即可換主題；元件的 CSS 不能寫顏色值（爆版檢查會擋） |
| 畫面與動作 | `AppConfig.screens`、`AppConfig.articleActions` | 新增畫面（用 `nav.go({ name: "custom", id, params, back })` 打開）；文章頁標題下方加動作按鈕 |
| 資料來源 | `AppConfig.source` | 介面只透過它取資料。可以包一層、換掉幾個方法，或加新方法給自己的畫面用 |

## 範例

```tsx
import { App, defaultConfig, type AppConfig } from "pintt-app-ui";
import "pintt-app-ui/src/theme.css";
import "pintt-app-ui/src/styles.css";
import "./my-theme.css"; // 只覆寫變數，例如 :root { --accent: #6b4eff; }

const config: AppConfig = {
  ...defaultConfig,
  screens: { history: ({ params, back }) => <MyHistoryScreen pid={params as string} onBack={back} /> },
  articleActions: [
    { id: "history", label: "看改了什麼", run: ({ article, nav }) => nav.go({ name: "custom", id: "history", params: article.header?.title, back: nav.view }) },
  ],
};

export default () => <App config={config} />;
```

## 不要做的

- 不要改 `crates/ptt-core` 與 `crates/ptt-core/rules/`：需要新的 PTT 操作時，先加進 pintt-app。
- 不要在元件裡寫死顏色或品牌名稱：改用主題變數與 `brand`。
- 不要把機密金鑰打包進 App：App 可以被拆開，打包進去的金鑰等於公開。
