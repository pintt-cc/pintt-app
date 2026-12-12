// 與 Rust 核心 ptt-core 的 list.rs 對應（核心直接輸出這個 JSON）
export type ListItem = {
  number: number | null;
  /** 文章代碼（網頁版用）；BBS 列表沒有 */
  pid?: string | null;
  pinned: boolean;
  cursor: boolean;
  mark: string;
  /** 淨推文數：爆 = 100、X1 = -10、XX = -100 */
  net: number;
  date: string;
  author: string;
  kind: string;
  title: string;
};

export type ArticleList = { board: string; items: ListItem[] };

// 與 ptt-core 的 article.rs 對應（assemble 的結果）
export type Header = { author: string; nick: string; board: string; title: string; time: string };
export type BodyLine = { kind: "body" | "meta"; value: string };
export type Reply = {
  /** push 推、boo 噓、arrow →、reply 新格式留言、note 作者夾在推文間的文字、meta ※ 系統訊息 */
  kind: "push" | "boo" | "arrow" | "reply" | "note" | "meta";
  user: string;
  text: string;
  time: string;
  ip: string | null;
  floor: number | null;
  removed: boolean;
};
/** pid：文章檔名（M.1645588921.A.70E），從內文的「※ 文章網址」取得 */
export type Article = { header: Header | null; body: BodyLine[]; replies: Reply[]; pid?: string | null };

// 終端機畫面的一格（ptt-core term::CellView）：c 字元、w 寬 1 或 2 欄、fg／bg 顏色 0～7、b 粗體（亮色）、r 反白
export type Cell = { c: string; w: 1 | 2; fg: number; bg: number; b: boolean; r: boolean };

/** 看板列表（我的最愛）的一列 */
export type BoardRow = {
  number: number;
  name: string;
  class: string;
  /** 種類符號加中文敘述 */
  title: string;
  unread: boolean;
  popularity: string;
  moderators: string;
  cursor: boolean;
};

/** 信件列表的一列 */
export type MailItem = {
  number: number;
  /** + 未讀、空白 已讀、M／m 標記、R／r 已回覆 */
  mark: string;
  date: string;
  author: string;
  /** ◇、R:、轉 */
  kind: string;
  title: string;
  cursor: boolean;
};
