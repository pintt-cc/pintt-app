import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./theme.css";
import "./styles.css";
import App from "./app/App";
import { defaultConfig, type AppConfig } from "./app/config";
import SelfTest from "./screens/SelfTest";

// ?scale=2：模擬系統字體放大 200%；?selftest=1：故意寫壞的檢查用畫面；
// ?extend=1：用示範的擴充設定（爆版檢查確認下游加的按鈕不會爆版）
const q = new URLSearchParams(location.search);

const demoConfig: AppConfig = {
  ...defaultConfig,
  articleActions: [
    { id: "demo-short", label: "收藏", run: () => {} },
    { id: "demo-long", label: "一個名稱很長很長的下游專案動作按鈕", run: () => {} },
    { id: "demo-more", label: "分享", run: () => {} },
  ],
};
const scale = Number(q.get("scale") || "1");
if (scale !== 1) document.documentElement.style.fontSize = `${scale * 100}%`;

createRoot(document.getElementById("root")!).render(<StrictMode>{q.get("selftest") ? <SelfTest /> : <App config={q.get("extend") ? demoConfig : defaultConfig} />}</StrictMode>);
