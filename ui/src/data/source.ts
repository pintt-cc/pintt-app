import type { TermView } from "../screens/TerminalScreen";
// 資料來源：在 App（Tauri）裡呼叫 Rust 外殼的指令；在一般瀏覽器裡（開發、爆版檢查）用範例資料模擬。
// 介面只透過這裡拿資料，不直接碰核心或檔案。
//
// 用法：先 cached*() 立刻顯示快取，再 open*() 向 PTT 取最新的。
import type { Article, ArticleList, BoardRow, Cell, MailItem } from "../types";

/** web = 不登入、讀 www.ptt.cc 網頁版（唯讀） */
export type Site = "ptt.cc" | "ptt2.cc" | "web";
/** 一篇文章的指定方式：BBS 用編號（置底用標題），網頁版用代碼 */
export type ArticleRef = { number: number | null; title: string; pid: string | null };
export type WebPage = { list: ArticleList; prev_page: number | null };
export type DataSet = "ptt2" | "extreme";
export type LoginResult = "ok" | "need_otp";
/** App 外殼推來的事件（Rust 的 AppEvent） */
export type AppEvent = { type: "water_ball"; from: string; text: string } | { type: "new_mail" } | { type: "screen"; view: TermView };
/** 看板內搜尋：標題關鍵字、作者帳號、推文數（負數是噓文數） */
export type SearchQuery = { kind: "title"; value: string } | { kind: "author"; value: string } | { kind: "pushes"; value: number };

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

// ── 瀏覽器模擬（不連 PTT） ──
const q = typeof location !== "undefined" ? new URLSearchParams(location.search) : new URLSearchParams();
const dataset: DataSet = q.get("data") === "extreme" ? "extreme" : "ptt2";
const sampleList = async () =>
  ((dataset === "extreme" ? await import("./extreme-list.json") : await import("./ptt2-list.json")).default as ArticleList);
const sampleArticle = async () =>
  ((dataset === "extreme" ? await import("./extreme-article.json") : await import("./ptt2-article.json")).default as Article);
const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export const api = {
  /** 開 PTT 官方網頁版 term.ptt.cc（網路擋了 SSH 時用）：電腦版在 App 的新視窗、手機版用系統瀏覽器 */
  openTermPtt: async (): Promise<void> => {
    if (inTauri) return invoke("open_term_ptt");
    window.open("https://term.ptt.cc/", "_blank", "noopener,noreferrer");
  },

  /** 這個平台能不能記住密碼（手機版暫時不行） */
  canRemember: (): Promise<boolean> => (inTauri ? invoke("can_remember") : Promise.resolve(true)),

  savedAccount: (site: Site): Promise<string | null> => (inTauri ? invoke("saved_account", { site }) : Promise.resolve(null)),

  login: async (site: Site, user: string, pass: string, kick: boolean, remember: boolean): Promise<LoginResult> => {
    if (inTauri) return invoke("login", { site, user, pass, kick, remember });
    await wait(200);
    if (!user) throw "請輸入帳號";
    return user === "otp" ? "need_otp" : "ok";
  },

  submitOtp: (code: string): Promise<void> => (inTauri ? invoke("submit_otp", { code }) : wait(200)),

  logout: (): Promise<void> => (inTauri ? invoke("logout") : Promise.resolve()),

  cachedList: async (site: Site, board: string): Promise<ArticleList | null> =>
    inTauri ? invoke("cached_list", { site: site === "web" ? "www.ptt.cc" : site, board }) : sampleList(),

  openBoard: async (board: string): Promise<ArticleList> => (inTauri ? invoke("open_board", { board }) : sampleList()),

  cachedArticle: async (site: Site, board: string, ref: ArticleRef): Promise<Article | null> =>
    inTauri ? invoke("cached_article", { site: site === "web" ? "www.ptt.cc" : site, board, ...ref }) : sampleArticle(),

  openArticle: async (board: string, number: number | null, title: string): Promise<Article> =>
    inTauri ? invoke("open_article", { board, number, title }) : sampleArticle(),

  /** 網頁版看板列表；page = null 是最新一頁 */
  webBoard: async (board: string, page: number | null, over18: boolean): Promise<WebPage> => {
    if (inTauri) return invoke("web_board", { board, page, over18 });
    const l = await sampleList();
    return { list: { ...l, items: l.items.map((i) => ({ ...i, pid: `M.${1796000000 + (i.number ?? 0)}.A.000`, number: null })) }, prev_page: page === null ? 22 : page > 1 ? page - 1 : null };
  },

  webArticle: async (board: string, pid: string, over18: boolean): Promise<Article> =>
    inTauri ? invoke("web_article", { board, pid, over18 }) : sampleArticle(),

  /** 第 before 篇之前的那一頁（會和現有的重疊，呼叫端去重） */
  olderList: async (board: string, before: number): Promise<ArticleList> => {
    if (inTauri) return invoke("older_list", { board, before });
    const l = await sampleList();
    return { ...l, items: l.items.filter((i) => !i.pinned).map((i) => ({ ...i, number: (i.number ?? 0) - 17, cursor: false })) };
  },

  /** 訂閱 App 外殼推來的事件（水球、新信、終端機畫面）。瀏覽器裡 ?ball=1 時模擬一顆水球和新信 */
  subscribe: async (onEvent: (e: AppEvent) => void): Promise<void> => {
    if (!inTauri) {
      if (q.get("ball")) {
        setTimeout(() => onEvent({ type: "water_ball", from: "ptt000002", text: "晚上吃什麼？這是一則比較長的水球，用來看會不會擠爆畫面" }), 50);
        setTimeout(() => onEvent({ type: "new_mail" }), 80);
      }
      return;
    }
    const { Channel } = await import("@tauri-apps/api/core");
    const channel = new Channel<AppEvent>();
    channel.onmessage = onEvent;
    await invoke("subscribe", { channel });
  },

  /** 終端機畫面打開時，請 App 外殼在畫面一變就推過來 */
  watchScreen: (on: boolean): Promise<void> => (inTauri ? invoke("watch_screen", { on }) : Promise.resolve()),

  /** 看板內搜尋（標題、作者、推文數）；回傳搜尋結果。結果的編號只能拿來 openSearchResult */
  search: async (board: string, query: SearchQuery): Promise<ArticleList> => {
    if (inTauri) return invoke("search", { board, query });
    await wait(300);
    const l = await sampleList();
    return q.get("search") === "empty" ? { ...l, items: [] } : { ...l, items: l.items.filter((i) => !i.pinned).slice(-6) };
  },

  /** 打開搜尋結果的第 number 篇（PTT 必須還在搜尋模式） */
  openSearchResult: async (board: string, number: number): Promise<Article> =>
    inTauri ? invoke("open_search_result", { board, number }) : sampleArticle(),

  /** 用文章代碼（例如 1h6HI5wa）打開文章 */
  openByAid: async (board: string, aid: string): Promise<Article> => (inTauri ? invoke("open_by_aid", { board, aid }) : sampleArticle()),

  /** 推文（使用者按下確定送出後）；回傳重讀的文章。pid：從搜尋結果打開的文章用文章代碼指定 */
  push: async (board: string, number: number | null, title: string, kind: "push" | "boo" | "arrow", text: string, pid: string | null = null): Promise<Article> => {
    if (inTauri) return invoke("push", { board, number, title, pid, kind, text });
    await wait(500);
    const a = await sampleArticle();
    return { ...a, replies: [...a.replies, { kind, user: "you", text, time: "12/12 12:00", ip: null, floor: null, removed: false }] } as Article;
  },

  /** 我的最愛（只有看板） */
  favorites: async (): Promise<BoardRow[]> => {
    if (inTauri) return invoke("favorites");
    await wait(300);
    return SAMPLE_FAVORITES;
  },

  /** 信箱：信件列表（最新的在後面）；沒有信是空清單 */
  mailbox: async (): Promise<MailItem[]> => {
    if (inTauri) return invoke("mailbox");
    await wait(300);
    if (new URLSearchParams(location.search).get("mail") === "empty") return [];
    return [
      { number: 1, mark: " ", date: "12/01", author: "SYSOP", kind: "◇", title: "歡迎來到批踢踢兔", cursor: false },
      { number: 2, mark: "+", date: "12/12", author: "ptt000001", kind: "R:", title: "回覆：關於看板申請的一些問題，以及這封信的標題非常非常長的時候", cursor: true },
    ];
  },

  readMail: async (number: number): Promise<Article> => (inTauri ? invoke("read_mail", { number }) : sampleArticle()),

  /** 寄站內信（使用者按下確定寄出後） */
  sendMail: async (to: string, title: string, body: string): Promise<void> => {
    if (inTauri) return invoke("send_mail", { to, title, body });
    await wait(500);
  },

  /** 發文（使用者按下確定發文後）；回傳發出的文章編號（列表上找得到時） */
  post: async (board: string, title: string, body: string): Promise<number | null> => {
    if (inTauri) return invoke("post", { board, title, body });
    await wait(500);
    return 20026;
  },

  /** 回文到看板（不引用原文、用原標題）；number 為 null 是置底文章，用 title 找 */
  reply: async (board: string, number: number | null, title: string, body: string, pid: string | null = null): Promise<number | null> => {
    if (inTauri) return invoke("reply", { board, number, title, pid, body });
    await wait(500);
    return 20026;
  },

  /** 評分（PTT2）：回傳 PTT 的結果訊息 */
  rate: async (board: string, number: number | null, title: string, rating: "up" | "down" | "clear", pid: string | null = null): Promise<string> => {
    if (inTauri) return invoke("rate", { board, number, title, pid, rating });
    await wait(300);
    return { up: "已推", down: "已噓", clear: "已取消評分" }[rating];
  },

  /** 發文的長度限制（欄數：中文字 2 欄） */
  postLimits: async (): Promise<{ titleCols: number; lineCols: number; maxLines: number }> =>
    inTauri ? invoke("post_limits") : { titleCols: 46, lineCols: 78, maxLines: 300 },

  /** 一則推文最多幾欄 */
  pushRoom: (): Promise<number> => (inTauri ? invoke("push_room") : Promise.resolve(48)),

  /** 目前的 PTT 畫面（先收下 PTT 主動送來的資料） */
  screen: (): Promise<TermView> =>
    inTauri ? invoke("screen") : Promise.resolve({ rows: SAMPLE_SCREEN.map(toCells), cursor: [SAMPLE_SCREEN.length - 1, 0] as [number, number] }),

  /** 終端機模式：送鍵，回傳新畫面 */
  terminalKeys: async (keys: string): Promise<TermView> => {
    if (inTauri) return invoke("terminal_keys", { keys });
    await wait(100);
    return api.screen();
  },
};

/** 範例畫面文字 → 格子（ASCII 1 欄，其他 2 欄） */
function toCells(line: string): Cell[] {
  const cells: Cell[] = [...line].map((c) => ({ c, w: (c.charCodeAt(0) < 128 ? 1 : 2) as 1 | 2, fg: 7, bg: 0, b: false, r: false }));
  let width = cells.reduce((s, c) => s + c.w, 0);
  while (width++ < 80) cells.push({ c: " ", w: 1, fg: 7, bg: 0, b: false, r: false });
  if (cells[0]) cells[0] = { ...cells[0], fg: 3, b: true };
  return cells;
}

const SAMPLE_SCREEN = [
  "【板主:ptt000001】          [測試] 測試吧 Test bar                 看板《Test》",
  "[→]閱讀 [z]精華區 [Tab]文摘 [s]選擇看板 [b]進板 [i]看板設定 [^X]轉錄 [/]搜尋",
  "   編號  推日 期 作  者       文  章  標  題                             人氣:1",
  "  20023 + 212/11 ptt000005    □ [再測] 七七七",
  "> 20024 +  12/11 p002         □ 愛玩暴力電玩又有變裝癖的教授",
  ...Array(18).fill(""),
  " 文章列表  (^P)發表 (y)回應 (X)留言 (%)評分 (d)刪除 (→)閱讀  (←)離開 (h)說明",
];

/** 範例：PTT2 實測的我的最愛（板主帳號已遮蔽） */
const SAMPLE_FAVORITES: BoardRow[] = [
  ["SYSOP", "嘰哩", "◎批兔SYSOP(純圖/OP/無關灌水文刪)", true, "1", "站長"],
  ["PttNewhand", "嘰哩", "◎批踢踢兔新手服務中心", true, "", "p015/站長"],
  ["WhoAmI", "嘰哩", "◎歡迎po慶生文 集氣文 開板連署文", true, "", "ptt0016/pt…"],
  ["Test", "測試", "◎[測試] 測試吧 Test bar", true, "3", "ptt000001"],
  ["PttSuggest", "嘰哩", "◎給Ptt & Ptt2 的建議", false, "", "站長"],
  ["Violation", "嘰哩", "◎違規檢舉中心", false, "", "ptt00017"],
  ["Ptt2Law", "嘰哩", "◎兔子大法院--法務新制正式實施", true, "", ""],
  ["Ptt2Vision", "嘰哩", "◎批踢踢兔視覺系", false, "", "ptt0018"],
  ["Ptt2NewBoard", "嘰哩", "Σ[初　診]批踢踢兔看板連署、申請", false, "", "看板總管"],
].map(([name, cls, title, unread, popularity, moderators], i) => ({
  number: i + 1,
  name: name as string,
  class: cls as string,
  title: title as string,
  unread: unread as boolean,
  popularity: popularity as string,
  moderators: moderators as string,
  cursor: false,
}));
