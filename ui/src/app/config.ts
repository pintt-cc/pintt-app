// App 的擴充點。下游專案引用這個套件，用自己的設定呼叫 <App config={…} />，不必改這裡的檔案：
//   brand      名稱、網址等（預設取自 brand/brand.json）
//   features   整組關掉的功能：網頁版、推文、終端機按鍵、PinTT 會員功能
//   source     資料來源；可以包一層、換掉其中幾個方法，或加新的方法給自己的畫面用
//   screens    新增的畫面，用 nav.go({ name: "custom", id, params }) 打開
//   articleActions  文章頁的動作按鈕（顯示在標題下方）
// 主題不在這裡：在 theme.css 之後載入自己的 CSS 變數即可（見 docs/extending.md）。
import type { ReactNode } from "react";
import brand, { type Brand, type Features } from "../brand";
import { api } from "../data/source";
import type { TermView } from "../screens/TerminalScreen";
import type { Article } from "../types";

export type DataSource = typeof api;

export type View =
  | { name: "login" }
  | { name: "boards" }
  | { name: "list"; board: string }
  /** from：從搜尋結果（number 是結果裡的第幾篇）或用文章代碼（aid）打開；這種文章推文、回文都用文章代碼指定 */
  | { name: "article"; board: string; number: number | null; title: string; pid: string | null; from?: "search" | "aid"; aid?: string }
  | { name: "search"; board: string }
  | { name: "compose"; board: string; reply?: { number: number | null; title: string; pid?: string | null } }
  | { name: "mail" }
  | { name: "mailRead"; number: number; title: string }
  /** 寫信；回信時帶入收件人與主題 */
  | { name: "mailCompose"; to?: string; title?: string; back: View }
  | { name: "terminal"; back: View; term: TermView | null }
  | { name: "custom"; id: string; params?: unknown; back: View };

export type Nav = {
  /** 目前的畫面 */
  view: View;
  go: (v: View) => void;
};

export type ScreenProps = { nav: Nav; params: unknown; source: DataSource; back: () => void };
export type ScreenDef = (props: ScreenProps) => ReactNode;

export type ArticleAction = {
  id: string;
  label: string;
  run: (ctx: { article: Article; board: string; nav: Nav; source: DataSource }) => void;
};

export type AppConfig = {
  brand: Brand;
  features: Features;
  source: DataSource;
  screens: Record<string, ScreenDef>;
  articleActions: ArticleAction[];
};

export const defaultConfig: AppConfig = {
  brand,
  features: brand.features,
  source: api,
  screens: {},
  articleActions: [],
};
