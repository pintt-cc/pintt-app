// App 本體：畫面切換與資料流程。設定與擴充點見 ./config.ts。
import { useEffect, useState } from "react";
import ArticleListScreen from "../screens/ArticleListScreen";
import ArticleScreen from "../screens/ArticleScreen";
import BoardsScreen, { rememberBoard, type Favorites } from "../screens/BoardsScreen";
import LoginScreen from "../screens/LoginScreen";
import MailScreen from "../screens/MailScreen";
import PostScreen, { type Limits } from "../screens/PostScreen";
import { columns } from "../screens/Composer";
import TerminalScreen from "../screens/TerminalScreen";
import type { Site } from "../data/source";
import type { Status } from "../ui/Notice";
import type { Article, ArticleList, ListItem, MailItem } from "../types";
import { defaultConfig, type AppConfig, type Nav, type View } from "./config";

// 網址參數（給爆版檢查與開發用，App 裡不會用到）：
//   ?screen=login|boards|list|article|terminal   直接打開某個畫面（&otp=1：登入的驗證碼步驟）
//   ?data=ptt2|extreme     範例資料或極端內容
//   ?site=web              網頁版（不登入、唯讀）
//   ?compose=confirm|error 推文欄的確認／錯誤狀態
const q = new URLSearchParams(location.search);

function initialView(): View {
  switch (q.get("screen")) {
    case "boards":
      return { name: "boards" };
    case "list":
      return { name: "list", board: "Test" };
    case "article":
      return { name: "article", board: "Test", number: 20020, title: "", pid: null };
    case "terminal":
      return { name: "terminal", back: { name: "boards" }, term: null };
    case "mail":
      return { name: "mail" };
    case "mailCompose":
      return { name: "mailCompose", to: "ptt000001", title: "Re: 回覆：關於看板申請的一些問題，以及這封信的標題非常非常長的時候", back: { name: "mail" } };
    case "compose":
      return q.get("reply")
        ? { name: "compose", board: "Test", reply: { number: 20020, title: "[么吉] 推文管理測試，這是一個很長很長的原文標題" } }
        : { name: "compose", board: "Test" };
    default:
      return { name: "login" };
  }
}

const idle: Status = { kind: "idle" };

/** 爆版檢查用：推文欄直接顯示確認或錯誤狀態 */
/** 爆版檢查用：發文畫面直接顯示確認或錯誤狀態（?post=confirm|error） */
function postInitial() {
  const p = q.get("post");
  const title = "[閒聊] 這是一個很長很長的標題用來測試";
  const body = "第一段內文。\n\n" + "很長的一行內文".repeat(20) + "\n最後一行";
  if (p === "confirm") return { stage: "confirm" as const, title, body };
  if (p === "error") return { title, body, error: "PTT 沒有接受這篇文章：無法發文: 無發文權限" };
  return undefined;
}

/** 截短到 max 欄以內（中文字 2 欄）：回信帶入的「Re: 原主題」不要一打開就超過標題長度 */
function fitColumns(s: string, max: number): string {
  let out = "";
  for (const ch of s) {
    if (columns(out + ch) > max) break;
    out += ch;
  }
  return out;
}

/** 爆版檢查用：寫信畫面直接顯示確認或錯誤狀態（?post=confirm|error 搭配 ?screen=mailCompose） */
function mailInitial() {
  const p = q.get("post");
  const to = "ptt000001";
  const title = "Re: 回覆：關於看板申請的一些問題，以及這封信的標題非常非常長的時候";
  const body = "你好，\n\n" + "很長的一行信件內容".repeat(15) + "\n謝謝";
  if (p === "confirm") return { stage: "confirm" as const, to, title, body };
  if (p === "error") return { to, title, body, error: "PTT 沒有寄出這封信：今日免費額度(5封)已滿，寄此封信需 10 Ptt幣，確定繼續（App 不會替你付 Ptt 幣，已取消）" };
  return undefined;
}

function composeInitial() {
  const c = q.get("compose");
  const text = "這是一則很長的推文用來測試確認畫面會不會爆版 OK";
  if (c === "confirm") return { stage: "confirm" as const, text };
  if (c === "error") return { text, error: "PTT 沒有接受這則推文：本板禁止快速連續推文，請再等 25 秒" };
  return undefined;
}

export default function App({ config = defaultConfig }: { config?: AppConfig }) {
  const { source: api, features } = config;
  const [site, setSite] = useState<Site>(q.get("site") === "web" ? "web" : "ptt2.cc");
  const [view, setView] = useState<View>(initialView);
  const [list, setList] = useState<ArticleList | null>(null);
  const [article, setArticle] = useState<Article | null>(null);
  const [status, setStatus] = useState<Status>(idle);
  const [olderBusy, setOlderBusy] = useState(false);
  /** 網頁版：「上頁」的頁碼（沒有更舊的就是 null） */
  const [prevPage, setPrevPage] = useState<number | null>(null);
  const web = site === "web";
  const nav: Nav = { view, go: setView };
  const [pushRoom, setPushRoom] = useState(48);
  /** 我的最愛：先顯示這台裝置上次存的，再向 PTT 更新；每次登入只自動讀一次 */
  const [favorites, setFavorites] = useState<Favorites>({ rows: [], loading: false, error: "" });
  const [favLoaded, setFavLoaded] = useState(false);
  const [mail, setMail] = useState<MailItem[] | null>(null);
  const [postLimits, setPostLimits] = useState<Limits>({ titleCols: 46, lineCols: 78, maxLines: 300 });
  useEffect(() => {
    void api.postLimits().then(setPostLimits, () => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const loadMail = async () => {
    setStatus({ kind: "loading", text: "正在讀取信箱…" });
    try {
      setMail(await api.mailbox());
      setStatus(idle);
    } catch (e) {
      setStatus({ kind: "error", text: String(e) });
    }
  };

  const loadMailArticle = async (number: number) => {
    setStatus({ kind: "loading", text: "正在讀信…" });
    try {
      setArticle(await api.readMail(number));
      setStatus(idle);
    } catch (e) {
      setStatus({ kind: "error", text: String(e) });
    }
  };
  const favKey = `favorites:${site}`;

  const loadFavorites = async () => {
    setFavLoaded(true);
    let cached = favorites.rows;
    try {
      if (cached.length === 0) cached = JSON.parse(localStorage.getItem(favKey) || "[]");
    } catch {
      /* 沒有快取就算了 */
    }
    setFavorites({ rows: cached, loading: true, error: "" });
    try {
      const rows = await api.favorites();
      setFavorites({ rows, loading: false, error: "" });
      try {
        localStorage.setItem(favKey, JSON.stringify(rows));
      } catch {
        /* 存不了只是下次慢一點 */
      }
    } catch (e) {
      setFavorites({ rows: cached, loading: false, error: String(e) });
    }
  };

  // 往前翻一頁，和現有的合併（BBS 的前一頁會和目前這頁重疊；網頁版不會，但一樣去重）
  const loadOlder = async (board: string) => {
    if (!list) return;
    setOlderBusy(true);
    try {
      let items;
      if (web) {
        if (prevPage === null) return;
        const p = await api.webBoard(board, prevPage, false);
        setPrevPage(p.prev_page);
        // 舊的頁面沒有置底文章（置底只在最新一頁）
        items = p.list.items.filter((i) => !i.pinned);
      } else {
        const before = Math.min(...list.items.flatMap((i) => (i.number === null ? [] : [i.number])));
        if (!Number.isFinite(before) || before <= 1) return;
        items = (await api.olderList(board, before)).items;
      }
      const key = (i: ListItem) => i.pid ?? i.number;
      setList((cur) => {
        if (!cur) return cur;
        const have = new Set(cur.items.map(key));
        return { ...cur, items: [...cur.items, ...items.filter((i) => key(i) !== null && !have.has(key(i)))] };
      });
    } catch (e) {
      setStatus({ kind: "error", text: String(e) });
    } finally {
      setOlderBusy(false);
    }
  };

  // 先顯示快取，再向 PTT 取最新的
  const loadList = async (board: string) => {
    setStatus({ kind: "loading", text: "讀取中…" });
    const cached = await api.cachedList(site, board).catch(() => null);
    if (cached) setList(cached);
    setStatus({ kind: "loading", text: cached ? "已顯示上次的內容，正在向 PTT 更新…" : "正在向 PTT 讀取…" });
    try {
      if (web) {
        const p = await api.webBoard(board, null, false);
        setPrevPage(p.prev_page);
        setList(p.list);
      } else {
        setList(await api.openBoard(board));
      }
      setStatus(idle);
    } catch (e) {
      setStatus({ kind: "error", text: String(e) });
    }
  };

  const loadArticle = async (board: string, number: number | null, title: string, pid: string | null) => {
    setStatus({ kind: "loading", text: "讀取中…" });
    const cached = await api.cachedArticle(site, board, { number, title, pid }).catch(() => null);
    if (cached) setArticle(cached);
    setStatus({ kind: "loading", text: cached ? "已顯示上次的內容，正在向 PTT 更新…" : "正在向 PTT 讀取文章…" });
    try {
      setArticle(web && pid ? await api.webArticle(board, pid, false) : await api.openArticle(board, number, title));
      setStatus(idle);
    } catch (e) {
      setStatus({ kind: "error", text: String(e) });
    }
  };

  useEffect(() => {
    if (view.name === "boards" && !web && !favLoaded) void loadFavorites();
    if (view.name === "list") void loadList(view.board);
    if (view.name === "mail") void loadMail();
    if (view.name === "mailRead") void loadMailArticle(view.number);
    if (view.name === "article") void loadArticle(view.board, view.number, view.title, view.pid);
    if (view.name === "terminal" && view.term === null) void api.screen().then((term) => setView({ ...view, term }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view.name, view.name === "list" || view.name === "article" ? view.board : "", view.name === "article" ? `${view.number}/${view.title}/${view.pid}` : view.name === "mailRead" ? view.number : ""]);

  const toTerminal = () => setView({ name: "terminal", back: view, term: null });

  switch (view.name) {
    case "login":
      return (
        <LoginScreen
          allowWeb={features.web}
          onDone={(s) => {
            setSite(s);
            setFavLoaded(false);
            setFavorites({ rows: [], loading: false, error: "" });
            if (s !== "web") void api.pushRoom().then(setPushRoom, () => {});
            setView({ name: "boards" });
          }}
        />
      );
    case "boards":
      return (
        <BoardsScreen
          site={site}
          favorites={web ? undefined : favorites}
          onRefreshFavorites={() => void loadFavorites()}
          onMail={web ? undefined : () => setView({ name: "mail" })}
          onTermPtt={web ? () => void api.openTermPtt() : undefined}
          onOpen={(board) => {
            rememberBoard(board);
            setList(null);
            setView({ name: "list", board });
          }}
          onLogout={() => {
            void api.logout();
            setView({ name: "login" });
          }}
        />
      );
    case "list":
      return (
        <ArticleListScreen
          list={list}
          status={status}
          onBack={() => setView({ name: "boards" })}
          onOpen={(i) => {
            // 置底文章沒有編號：用標題找；網頁版用文章代碼；已刪除的（網頁版沒有代碼）不能開
            if (web && !i.pid) return;
            setArticle(null);
            setView({ name: "article", board: view.board, number: i.number, title: i.title, pid: i.pid ?? null });
          }}
          onRetry={() => loadList(view.board)}
          onTerminal={features.terminal ? toTerminal : undefined}
          onOlder={web && prevPage === null ? undefined : () => loadOlder(view.board)}
          onPost={web || !features.post ? undefined : () => setView({ name: "compose", board: view.board })}
          olderBusy={olderBusy}
        />
      );
    case "article":
      return (
        <ArticleScreen
          key={`${view.board}/${view.pid ?? view.number ?? view.title}`}
          readOnly={web || !features.push}
          actions={config.articleActions.map((a) => ({
            id: a.id,
            label: a.label,
            run: () => article && a.run({ article, board: view.board, nav, source: api }),
          }))}
          pushRoom={pushRoom}
          composeInitial={composeInitial()}
          onPush={async (kind, text) => {
            setArticle(await api.push(view.board, view.number, view.title, kind, text));
          }}
          article={article}
          board={view.board}
          status={status}
          onBack={() => setView({ name: "list", board: view.board })}
          onReply={
            web || !features.post
              ? undefined
              : () => setView({ name: "compose", board: view.board, reply: { number: view.number, title: article?.header?.title || view.title } })
          }
          onRate={site === "ptt2.cc" && features.push ? (r) => api.rate(view.board, view.number, view.title, r) : undefined}
          onRetry={() => loadArticle(view.board, view.number, view.title, view.pid)}
          onTerminal={features.terminal ? toTerminal : undefined}
        />
      );
    case "compose":
      return (
        <PostScreen
          board={view.board}
          limits={postLimits}
          initial={postInitial()}
          replyTo={view.reply?.title}
          onBack={() => setView({ name: "list", board: view.board })}
          onSend={async (title, body) => {
            if (view.reply) await api.reply(view.board, view.reply.number, view.reply.title, body);
            else await api.post(view.board, title, body);
            setList(null);
            setView({ name: "list", board: view.board });
          }}
        />
      );
    case "mail":
      return (
        <MailScreen
          items={mail}
          status={status}
          onBack={() => setView({ name: "boards" })}
          onOpen={(m) => {
            setArticle(null);
            setView({ name: "mailRead", number: m.number, title: m.title });
          }}
          onRetry={() => void loadMail()}
          onTerminal={features.terminal ? toTerminal : undefined}
          onWrite={features.post ? () => setView({ name: "mailCompose", back: { name: "mail" } }) : undefined}
        />
      );
    case "mailCompose":
      return (
        <PostScreen
          mail={{ to: view.to ?? "" }}
          limits={postLimits}
          initial={mailInitial() ?? (view.title ? { title: view.title } : undefined)}
          onBack={() => setView(view.back)}
          onSend={async (title, body, to) => {
            await api.sendMail(to, title, body);
            setView({ name: "mail" });
          }}
        />
      );
    case "mailRead":
      return (
        <ArticleScreen
          key={`mail/${view.number}`}
          readOnly
          article={article}
          board="信箱"
          status={status}
          onBack={() => setView({ name: "mail" })}
          replyLabel="回信"
          onReply={
            features.post && article?.header?.author
              ? () =>
                  setView({
                    name: "mailCompose",
                    to: article.header!.author,
                    title: fitColumns(`Re: ${(article.header!.title || view.title).replace(/^(Re|R):\s*/i, "")}`, postLimits.titleCols),
                    back: view,
                  })
              : undefined
          }
          onRetry={() => void loadMailArticle(view.number)}
          onTerminal={features.terminal ? toTerminal : undefined}
        />
      );
    case "terminal":
      return view.term ? (
        <TerminalScreen view={view.term} onKeys={api.terminalKeys} onPoll={api.screen} onBack={() => setView(view.back)} />
      ) : null;
    case "custom": {
      const Screen = config.screens[view.id];
      return Screen ? <Screen nav={nav} params={view.params} source={api} back={() => setView(view.back)} /> : null;
    }
  }
}

