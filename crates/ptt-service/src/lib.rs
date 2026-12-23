//! ptt-service：PTT 連線 actor。
//!
//! 一條專用執行緒跑 tokio，持有 ptt-core 的連線（`Client`）與本機快取（`Store`）。介面（GPUI、命令列、測試）
//! 透過 [`Service`] 送指令並等回覆；PTT 主動送來的東西（水球、新信）從 [`Service::events`] 推出來。
//!
//! - 回覆用 tokio 的 oneshot：不需要 tokio runtime 也能 await，GPUI 等任何 executor 都能直接用
//! - 指令一個一個處理（PTT 的畫面是有狀態的，不能同時做兩件事）；空閒時每 2 秒收一次畫面，接水球與新信
//! - 主機金鑰：已知站台用固定指紋，其他站台第一次連線時記住（TOFU），之後不符就中止

use ptt_core::article::Article;
use ptt_core::boards::BoardRow;
use ptt_core::list::{ArticleList, pinned_key};
use ptt_core::mail::MailItem;
use ptt_core::screen::Rules;
use ptt_core::session::{Client, Error as SessionError, PushKind, Rating, Search, Target};
use ptt_core::term::CellView;
use ptt_core::web::{Fetcher, IndexPage};
use ptt_core::store::Store;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// 已知的主機金鑰（ED25519）。PTT 沒有公布官方指紋；這兩個是 2026-12-12 從兩個不同的網路
/// 用 ssh-keyscan 看到的，結果一致。不符就中止連線。
pub const KNOWN_HOST_KEYS: &[(&str, &str)] = &[
    ("ptt.cc", "SHA256:oTf7wY7klc9gi0FHhYQNHQu7aJfYGz/bFLSpdOxhbxg"),
    ("ptt2.cc", "SHA256:DhJ2aNRkA3deP3Ua/bVvcDrGF6ORxfLcGpco8CbaIsc"),
];

/// 介面看得懂的錯誤：kind 是分類（同 ptt-core 的 `Error::kind()`，另加 not_connected、other），message 給人看
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: &'static str,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<SessionError> for Error {
    fn from(e: SessionError) -> Self {
        Error { kind: e.kind(), message: e.to_string() }
    }
}

fn other(message: impl ToString) -> Error {
    Error { kind: "other", message: message.to_string() }
}

fn not_connected() -> Error {
    Error { kind: "not_connected", message: "還沒登入".into() }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    Ok,
    /// 帳號開了兩步驟驗證，接著呼叫 [`Service::submit_otp`]
    NeedOtp,
}

/// PTT 主動送來的東西
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// 別人丟來的水球（核心已經按鍵關掉，這裡只是給人看）
    WaterBall { from: String, text: String },
    /// 第一列出現「你有新信件」（同一批新信只通知一次）
    NewMail,
    /// 連線斷了
    Disconnected { message: String },
    /// 連線斷了，正在用記住的帳密重新登入
    Reconnecting,
    /// 自動重新登入成功（停在我的最愛；之後的操作照常）
    Reconnected,
    /// 自動重新登入失敗（網路還沒好、密碼改了、需要驗證碼…）：等使用者再試
    ReconnectFailed { message: String },
    /// 終端機畫面變了（只在 `watch_screen(true)` 時送）
    Screen(TermView),
}

/// 終端機畫面：80×24 格，每格含字與顏色，加游標位置
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TermView {
    pub rows: Vec<Vec<CellView>>,
    pub cursor: (usize, usize),
}

/// 網頁版（www.ptt.cc，不用登入）在快取裡的站台名稱
pub const WEB_SITE: &str = "www.ptt.cc";

pub struct Config {
    /// 本機快取（文章列表、文章、主機金鑰）；None = 只放記憶體
    pub store: Option<PathBuf>,
    pub rules: Rules,
    /// 網頁版請求的 User-Agent（標明是哪個 App）
    pub user_agent: String,
}

impl Default for Config {
    fn default() -> Self {
        Config { store: None, rules: Rules::builtin(), user_agent: "ptt-service".into() }
    }
}

/// 串流讀文章的進度事件：翻頁途中先送 `Partial`（`more = true` 還在翻頁、`false` 已讀完最後一頁），最後送一次 `Done`
#[derive(Clone, Debug)]
pub enum ReadEvent {
    Partial { article: Article, more: bool },
    Done(Result<Article>),
}

type Reply<T> = oneshot::Sender<Result<T>>;

enum Cmd {
    Login { site: String, user: String, pass: String, kick: bool, reply: Reply<Login> },
    Otp { code: String, reply: Reply<()> },
    Logout { reply: Reply<()> },
    Reconnect { reply: Reply<bool> },
    EnsureConnected,
    HotBoards { reply: Reply<Vec<ptt_core::web::HotBoard>> },
    WebSearch { board: String, query: ptt_core::web::WebQuery, page: u32, over18: bool, reply: Reply<IndexPage> },
    Favorites { reply: Reply<Vec<BoardRow>> },
    AddFavorite { board: String, reply: Reply<Vec<BoardRow>> },
    RemoveFavorite { board: String, reply: Reply<Vec<BoardRow>> },
    OpenBoard { board: String, reply: Reply<ArticleList> },
    Older { board: String, before: u32, reply: Reply<ArticleList> },
    Read { board: String, target: Target, reply: Reply<Article> },
    ReadStream { board: String, target: Target, tx: mpsc::UnboundedSender<ReadEvent> },
    Prune { keep: usize, reply: Reply<()> },
    Push { board: String, target: Target, kind: PushKind, text: String, reply: Reply<Article> },
    Rate { board: String, target: Target, rating: Rating, reply: Reply<String> },
    Post { board: String, title: String, body: String, reply: Reply<Option<u32>> },
    EditArticle { board: String, target: Target, body: String, reply: Reply<Article> },
    DeleteArticle { board: String, target: Target, reply: Reply<ArticleList> },
    ReplyTo { board: String, target: Target, body: String, reply: Reply<Option<u32>> },
    PushRoom { reply: Reply<usize> },
    Mailbox { reply: Reply<Vec<MailItem>> },
    ReadMail { number: u32, reply: Reply<Article> },
    SendMail { to: String, title: String, body: String, reply: Reply<()> },
    Search { board: String, query: Search, reply: Reply<ArticleList> },
    OpenSearchResult { board: String, number: u32, reply: Reply<Article> },
    OpenSearchResultStream { board: String, number: u32, tx: mpsc::UnboundedSender<ReadEvent> },
    Screen { reply: Reply<TermView> },
    TerminalKeys { keys: Vec<u8>, reply: Reply<TermView> },
    WatchScreen { on: bool },
    WebBoard { board: String, page: Option<u32>, over18: bool, reply: Reply<IndexPage> },
    WebArticle { board: String, pid: String, over18: bool, reply: Reply<Article> },
}

/// 連線 actor 的把手；可以複製，丟掉最後一個時 actor 結束、連線關閉
#[derive(Clone)]
pub struct Service {
    tx: mpsc::UnboundedSender<Cmd>,
    /// 本機快取：讀取直接在呼叫端做，不排在 PTT 操作後面（actor 在等 PTT 時，快取照樣秒回）
    store: Arc<Mutex<Store>>,
}

/// 快取鍵：一般文章用編號；置頂文章用標題算（ptt-core 的 pinned_key，和 Tauri 版相同）；
/// 用文章代碼開的文章用代碼算
pub fn cache_key(target: &Target) -> Option<u32> {
    match target {
        Target::Number(n) => Some(*n),
        Target::Pinned(title) => Some(pinned_key(title)),
        Target::Aid(aid) => Some(pinned_key(&format!("aid:{aid}"))),
    }
}

/// 有文章檔名（pid）的文章：用檔名算的快取鍵（網頁版、搜尋結果共用）
pub fn pid_key(pid: &str) -> u32 {
    pinned_key(&format!("pid:{pid}"))
}

impl Service {
    /// 起一條執行緒跑 actor；回傳把手與事件接收端
    pub fn start(config: Config) -> Result<(Service, mpsc::UnboundedReceiver<Event>)> {
        let store = match &config.store {
            Some(p) => Store::open(p),
            None => Store::open_in_memory(),
        }
        .map_err(other)?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (etx, erx) = mpsc::unbounded_channel();
        let rules = config.rules;
        let web = Arc::new(Fetcher::new(&config.user_agent).map_err(other)?);
        let store = Arc::new(Mutex::new(store));
        let actor_store = store.clone();
        std::thread::Builder::new()
            .name("ptt-service".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
                rt.block_on(Actor { store: actor_store, rules, conn: None, events: etx, mail_notified: false, relogin: None, web, watch: false, last_generation: 0, last_search: None, retry_count: 0, next_retry: None }.run(rx));
            })
            .map_err(other)?;
        Ok((Service { tx, store }, erx))
    }

    async fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> Cmd) -> Result<T> {
        let (reply, rx) = oneshot::channel();
        self.tx.send(make(reply)).map_err(|_| other("連線服務已經結束"))?;
        rx.await.map_err(|_| other("連線服務已經結束"))?
    }

    pub async fn login(&self, site: &str, user: &str, pass: &str, kick: bool) -> Result<Login> {
        let (site, user, pass) = (site.to_string(), user.to_string(), pass.to_string());
        self.ask(|reply| Cmd::Login { site, user, pass, kick, reply }).await
    }

    pub async fn submit_otp(&self, code: &str) -> Result<()> {
        let code = code.to_string();
        self.ask(|reply| Cmd::Otp { code, reply }).await
    }

    pub async fn logout(&self) -> Result<()> {
        self.ask(|reply| Cmd::Logout { reply }).await
    }

    /// 連線斷了的話用登入時的帳密重新登入；回傳現在是否已連線
    pub async fn reconnect(&self) -> Result<bool> {
        self.ask(|reply| Cmd::Reconnect { reply }).await
    }

    /// App 從背景回到前景時呼叫：若連線已斷或過期，在背景靜默重連，不打擾畫面
    pub fn ensure_connected(&self) {
        let _ = self.tx.send(Cmd::EnsureConnected);
    }

    pub async fn favorites(&self) -> Result<Vec<BoardRow>> {
        self.ask(|reply| Cmd::Favorites { reply }).await
    }

    /// 把看板加入我的最愛，回傳更新後的列表
    pub async fn add_favorite(&self, board: &str) -> Result<Vec<BoardRow>> {
        let board = board.to_string();
        self.ask(|reply| Cmd::AddFavorite { board, reply }).await
    }

    /// 把看板移出我的最愛，回傳更新後的列表
    pub async fn remove_favorite(&self, board: &str) -> Result<Vec<BoardRow>> {
        let board = board.to_string();
        self.ask(|reply| Cmd::RemoveFavorite { board, reply }).await
    }

    pub async fn open_board(&self, board: &str) -> Result<ArticleList> {
        let board = board.to_string();
        self.ask(|reply| Cmd::OpenBoard { board, reply }).await
    }

    /// 第 before 篇之前的那一頁（介面自己合併、去重）
    pub async fn older(&self, board: &str, before: u32) -> Result<ArticleList> {
        let board = board.to_string();
        self.ask(|reply| Cmd::Older { board, before, reply }).await
    }

    pub async fn read(&self, board: &str, target: Target) -> Result<Article> {
        let board = board.to_string();
        self.ask(|reply| Cmd::Read { board, target, reply }).await
    }

    /// 漸進式讀文章：讀完第 1 頁就先送 `ReadEvent::Partial`，最後送 `ReadEvent::Done`
    pub fn read_stream(&self, board: &str, target: Target) -> mpsc::UnboundedReceiver<ReadEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        if self.tx.send(Cmd::ReadStream { board: board.to_string(), target, tx: tx.clone() }).is_err() {
            let _ = tx.send(ReadEvent::Done(Err(other("背景連線已結束"))));
        }
        rx
    }

    /// 推文（使用者確認後才呼叫）。成功後重讀文章回傳（含剛推的那則）並更新快取
    pub async fn push(&self, board: &str, target: Target, kind: PushKind, text: &str) -> Result<Article> {
        let (board, text) = (board.to_string(), text.to_string());
        self.ask(|reply| Cmd::Push { board, target, kind, text, reply }).await
    }

    /// 評分（PTT2）。回傳 PTT 的結果訊息
    pub async fn rate(&self, board: &str, target: Target, rating: Rating) -> Result<String> {
        let board = board.to_string();
        self.ask(|reply| Cmd::Rate { board, target, rating, reply }).await
    }

    /// 發文（使用者確認後才呼叫）。回傳發出的文章編號（列表上找得到時）
    pub async fn post(&self, board: &str, title: &str, body: &str) -> Result<Option<u32>> {
        let (board, title, body) = (board.to_string(), title.to_string(), body.to_string());
        self.ask(|reply| Cmd::Post { board, title, body, reply }).await
    }

    /// 修改自己的文章內文（使用者確認後才呼叫）。成功後重讀文章並更新快取
    pub async fn edit_article(&self, board: &str, target: Target, body: &str) -> Result<Article> {
        let (board, body) = (board.to_string(), body.to_string());
        self.ask(|reply| Cmd::EditArticle { board, target, body, reply }).await
    }

    /// 刪除自己的文章（使用者確認後才呼叫）。成功後重新載入並快取看板列表
    pub async fn delete_article(&self, board: &str, target: Target) -> Result<ArticleList> {
        let board = board.to_string();
        self.ask(|reply| Cmd::DeleteArticle { board, target, reply }).await
    }

    /// 回文到看板（不引用原文、用原標題）
    pub async fn reply(&self, board: &str, target: Target, body: &str) -> Result<Option<u32>> {
        let (board, body) = (board.to_string(), body.to_string());
        self.ask(|reply| Cmd::ReplyTo { board, target, body, reply }).await
    }

    /// 推文一行最多幾欄（依登入的帳號；中文字 2 欄）
    pub async fn push_room(&self) -> Result<usize> {
        self.ask(|reply| Cmd::PushRoom { reply }).await
    }

    /// 信箱：信件列表的一頁（最新的在後面）
    pub async fn mailbox(&self) -> Result<Vec<MailItem>> {
        self.ask(|reply| Cmd::Mailbox { reply }).await
    }

    /// 讀一封信（信不存進快取）
    pub async fn read_mail(&self, number: u32) -> Result<Article> {
        self.ask(|reply| Cmd::ReadMail { number, reply }).await
    }

    /// 寄站內信（使用者確認後才呼叫）
    pub async fn send_mail(&self, to: &str, title: &str, body: &str) -> Result<()> {
        let (to, title, body) = (to.to_string(), title.to_string(), body.to_string());
        self.ask(|reply| Cmd::SendMail { to, title, body, reply }).await
    }

    /// 看板內搜尋。PTT 停在搜尋模式；結果的編號只能用 `open_search_result` 打開
    pub async fn search(&self, board: &str, query: Search) -> Result<ArticleList> {
        let board = board.to_string();
        self.ask(|reply| Cmd::Search { board, query, reply }).await
    }

    /// 打開搜尋結果的第 number 篇（必須還在搜尋模式）
    pub async fn open_search_result(&self, board: &str, number: u32) -> Result<Article> {
        let board = board.to_string();
        self.ask(|reply| Cmd::OpenSearchResult { board, number, reply }).await
    }

    /// 同 `open_search_result`，但讀完第 1 頁先送出進度
    pub fn open_search_result_stream(&self, board: &str, number: u32) -> mpsc::UnboundedReceiver<ReadEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        if self.tx.send(Cmd::OpenSearchResultStream { board: board.to_string(), number, tx: tx.clone() }).is_err() {
            let _ = tx.send(ReadEvent::Done(Err(other("背景連線已結束"))));
        }
        rx
    }

    /// 目前的 PTT 畫面（先收一次新資料）
    pub async fn screen(&self) -> Result<TermView> {
        self.ask(|reply| Cmd::Screen { reply }).await
    }

    /// 終端機模式：送出按鍵，回傳新畫面
    pub async fn terminal_keys(&self, keys: &[u8]) -> Result<TermView> {
        let keys = keys.to_vec();
        self.ask(|reply| Cmd::TerminalKeys { keys, reply }).await
    }

    /// 開關終端機畫面的推送（開著時常常收畫面，變了就送 `Event::Screen`）
    pub fn watch_screen(&self, on: bool) {
        let _ = self.tx.send(Cmd::WatchScreen { on });
    }

    /// 網頁版看板（不用登入）；page = None 是最新一頁，也只有最新一頁存進快取
    pub async fn web_board(&self, board: &str, page: Option<u32>, over18: bool) -> Result<IndexPage> {
        let board = board.to_string();
        self.ask(|reply| Cmd::WebBoard { board, page, over18, reply }).await
    }

    /// 看板裡搜尋（網頁版，不用登入）：同標題、同作者、關鍵字
    pub async fn web_search(&self, board: &str, query: ptt_core::web::WebQuery, page: u32, over18: bool) -> Result<IndexPage> {
        let board = board.to_string();
        self.ask(|reply| Cmd::WebSearch { board, query, page, over18, reply }).await
    }

    /// 熱門看板（網頁版，不用登入）
    pub async fn hot_boards(&self) -> Result<Vec<ptt_core::web::HotBoard>> {
        self.ask(|reply| Cmd::HotBoards { reply }).await
    }

    /// 網頁版文章（不用登入）
    pub async fn web_article(&self, board: &str, pid: &str, over18: bool) -> Result<Article> {
        let (board, pid) = (board.to_string(), pid.to_string());
        self.ask(|reply| Cmd::WebArticle { board, pid, over18, reply }).await
    }

    /// 上次看過的網頁版文章
    pub fn cached_web_article(&self, board: &str, pid: &str) -> Result<Option<Article>> {
        let st = self.store.lock().map_err(other)?;
        st.article(WEB_SITE, board, pid_key(pid), Some(now())).map(|c| c.map(|c| c.value)).map_err(other)
    }

    /// 上次看過的列表（先顯示快取，連上之後再換新的）。直接讀本機資料庫，幾毫秒
    pub fn cached_list(&self, site: &str, board: &str) -> Result<Option<ArticleList>> {
        let st = self.store.lock().map_err(other)?;
        st.list(site, board).map(|c| c.map(|c| c.value)).map_err(other)
    }

    /// 上次讀過的文章（含置頂文章）。直接讀本機資料庫，幾毫秒
    pub fn cached_article(&self, site: &str, board: &str, target: &Target) -> Result<Option<Article>> {
        let Some(key) = cache_key(target) else { return Ok(None) };
        let st = self.store.lock().map_err(other)?;
        st.article(site, board, key, Some(now())).map(|c| c.map(|c| c.value)).map_err(other)
    }

    /// 快取只留最近讀過的 keep 篇文章
    pub async fn prune(&self, keep: usize) -> Result<()> {
        self.ask(|reply| Cmd::Prune { keep, reply }).await
    }
}

struct Conn {
    client: Client,
    site: String,
    /// 目前所在的看板（換看板才需要重新進板）
    board: Option<String>,
    kick: bool,
}

struct Actor {
    store: Arc<Mutex<Store>>,
    rules: Rules,
    conn: Option<Conn>,
    events: mpsc::UnboundedSender<Event>,
    mail_notified: bool,
    /// 登入成功的帳密（只在記憶體）：連線斷了（手機切到背景、換網路）時自動重新登入
    relogin: Option<Relogin>,
    web: Arc<Fetcher>,
    /// 介面開著終端機畫面：常常收畫面，變了就推
    watch: bool,
    last_generation: u64,
    /// 最後一次搜尋（看板, 條件）：開過一篇之後 PTT 可能已經離開搜尋模式，再開別篇時用它重新搜尋
    last_search: Option<(String, Search)>,
    /// 背景靜默重連的退避次數與下次重試時間
    retry_count: u32,
    next_retry: Option<std::time::Instant>,
}

#[derive(Clone)]
struct Relogin {
    site: String,
    user: String,
    pass: String,
    kick: bool,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Actor {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Cmd>) {
        loop {
            // 空閒時收畫面：開著終端機畫面時 0.3 秒一次，平常 2 秒
            let idle = Duration::from_millis(if self.watch { 300 } else { 2000 });
            tokio::select! {
                cmd = rx.recv() => match cmd {
                    Some(c) => self.handle(c).await,
                    None => return,
                },
                _ = tokio::time::sleep(idle) => self.pump().await,
            }
        }
    }

    fn term_view(c: &Client) -> TermView {
        TermView { rows: c.snapshot(), cursor: c.cursor() }
    }

    fn cache_article(&self, site: &str, board: &str, key: u32, a: &Article) {
        if let Ok(st) = self.store.lock() {
            let _ = st.put_article(site, board, key, a, now());
        }
    }

    /// 空閒時收畫面：水球、新信；若連線在背景斷了，默默在背景依退避節奏重連（不彈通知列干擾使用者）
    async fn pump(&mut self) {
        if self.conn.is_none() {
            if self.relogin.is_some()
                && self.next_retry.is_none_or(|at| std::time::Instant::now() >= at)
            {
                self.reconnect_silent().await;
            }
            return;
        }
        let Some(c) = self.conn.as_mut().filter(|c| c.client.is_logged_in()) else { return };
        if let Err(e) = c.client.pump().await {
            if matches!(e, SessionError::Closed) {
                log::info!("背景偵測到連線中斷，準備靜默重連");
                self.conn = None;
                self.retry_count = 0;
                self.next_retry = None;
                if self.relogin.is_some() {
                    self.reconnect_silent().await;
                } else {
                    let _ = self.events.send(Event::Disconnected { message: e.to_string() });
                }
            }
            return;
        }
        for b in c.client.take_water_balls() {
            let _ = self.events.send(Event::WaterBall { from: b.from, text: b.text });
        }
        match c.client.has_new_mail() {
            Some(true) if !self.mail_notified => {
                self.mail_notified = true;
                let _ = self.events.send(Event::NewMail);
            }
            Some(false) => self.mail_notified = false,
            _ => {}
        }
        if self.watch && c.client.generation() != self.last_generation {
            self.last_generation = c.client.generation();
            let _ = self.events.send(Event::Screen(Self::term_view(&c.client)));
        }
    }

    fn conn(&mut self) -> Result<&mut Conn> {
        self.conn.as_mut().ok_or_else(not_connected)
    }

    async fn read_target(client: &mut Client, target: &Target) -> std::result::Result<Article, SessionError> {
        Self::read_target_with(client, target, |_, _| {}).await
    }

    async fn read_target_with(client: &mut Client, target: &Target, on_progress: impl FnMut(Article, bool)) -> std::result::Result<Article, SessionError> {
        match target {
            Target::Number(n) => client.read_article_with(*n, on_progress).await,
            Target::Pinned(t) => client.read_pinned_with(t, on_progress).await,
            Target::Aid(a) => client.read_aid_with(a, on_progress).await,
        }
    }

    /// 進入看板並自帶復原：若遇到畫面錯位／殘留提示／斷線，自動退回主選單或靜默重連後再試一次，
    /// 避免對使用者顯示「畫面跟預期不同」
    async fn enter_board_recovered(&mut self, board: &str) -> Result<ArticleList> {
        let first = {
            let c = self.conn.as_mut().ok_or_else(not_connected)?;
            c.client.enter_board(board).await
        };
        match first {
            Ok(list) => {
                if let Some(c) = self.conn.as_mut() {
                    c.board = Some(list.board.clone());
                }
                return Ok(list);
            }
            Err(e @ (SessionError::NoSuchBoard(_) | SessionError::NotLoggedIn)) => return Err(e.into()),
            Err(SessionError::Closed) if self.relogin.is_some() => {
                log::info!("進看板 {board} 時連線已關閉，靜默重連後重試");
                self.conn = None;
                self.reconnect_silent().await;
                let c = self.conn.as_mut().ok_or_else(not_connected)?;
                let list = c.client.enter_board(board).await?;
                c.board = Some(list.board.clone());
                return Ok(list);
            }
            Err(e) => {
                log::warn!("進看板 {board} 首次失敗（{e}），嘗試自動復原畫面");
            }
        }
        // 1. 嘗試安全退回主選單後再進一次
        let recovered = match self.conn.as_mut() {
            Some(c) => {
                c.board = None;
                if c.client.recover_to_main_menu().await.is_ok() {
                    c.client.enter_board(board).await
                } else {
                    Err(SessionError::Unexpected)
                }
            }
            None => Err(SessionError::Closed),
        };
        match recovered {
            Ok(list) => {
                if let Some(c) = self.conn.as_mut() {
                    c.board = Some(list.board.clone());
                }
                return Ok(list);
            }
            Err(e @ SessionError::NoSuchBoard(_)) => return Err(e.into()),
            Err(e) if self.relogin.is_some() => {
                // 2. 畫面仍異常（例如殘留未知狀態）：在背景靜默重建連線後再進一次
                log::warn!("復原後進看板 {board} 仍失敗（{e}），靜默重建連線後重試");
                self.conn = None;
                self.reconnect_silent().await;
                let c = self.conn.as_mut().ok_or_else(not_connected)?;
                let list = c.client.enter_board(board).await?;
                c.board = Some(list.board.clone());
                Ok(list)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// 停在這個看板的完整列表（不在就進板；在搜尋結果裡就離開搜尋）。
    /// App 傳來的編號都是完整列表的編號；搜尋結果裡的那篇用 OpenSearchResult 讀
    async fn ensure_board(&mut self, board: &str) -> Result<()> {
        let on_board = self.conn.as_ref().is_some_and(|c| c.board.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(board)));
        if !on_board {
            self.enter_board_recovered(board).await?;
            return Ok(());
        }
        let back_res = {
            let c = self.conn.as_mut().ok_or_else(not_connected)?;
            c.client.back_to_full_list().await
        };
        if let Err(e) = back_res {
            log::warn!("回到完整列表失敗（{e}），重新進板");
            if let Some(c) = self.conn.as_mut() {
                c.board = None;
            }
            self.enter_board_recovered(board).await?;
        }
        Ok(())
    }

    async fn login(&mut self, site: String, user: String, pass: String, kick: bool) -> Result<Login> {
        self.conn = None;
        let pins: Vec<String> = match KNOWN_HOST_KEYS.iter().find(|(s, _)| *s == site) {
            Some((_, fp)) => vec![fp.to_string()],
            None => self.store.lock().map_err(other)?.host_key(&site).map_err(other)?.into_iter().collect(),
        };
        let (mut client, fp) = Client::connect(&site, &pins, self.rules.clone()).await?;
        if !fp.is_empty() {
            self.store.lock().map_err(other)?.remember_host_key(&site, &fp, now()).map_err(other)?;
        }
        let r = match client.login(&user, &pass, kick).await {
            Ok(()) => Login::Ok,
            Err(SessionError::NeedOtp) => Login::NeedOtp,
            Err(e) => return Err(e.into()),
        };
        self.conn = Some(Conn { client, site, board: None, kick });
        self.mail_notified = false;
        Ok(r)
    }

    /// 這個指令要用到 PTT 連線
    fn needs_conn(cmd: &Cmd) -> bool {
        !matches!(cmd, Cmd::Login { .. } | Cmd::Otp { .. } | Cmd::Logout { .. } | Cmd::Reconnect { .. } | Cmd::EnsureConnected | Cmd::WatchScreen { .. } | Cmd::WebBoard { .. } | Cmd::WebArticle { .. } | Cmd::HotBoards { .. } | Cmd::WebSearch { .. } | Cmd::Prune { .. })
    }

    /// 指令的結果是「連線已關閉」：清掉壞掉的連線（若記住帳密則由背景靜默重連，不彈通知列）
    fn note<T>(&mut self, r: &Result<T>) {
        if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.conn.is_some() {
            self.conn = None;
            self.retry_count = 0;
            self.next_retry = None;
            if self.relogin.is_none() {
                let _ = self.events.send(Event::Disconnected { message: "連線中斷".into() });
            }
        }
    }

    /// 背景靜默重新登入：不送出「重新連線中／已重新連線」通知列；只有遇到無法自動處理的驗證失敗（兩步驟驗證、密碼錯誤）才回報
    async fn reconnect_silent(&mut self) -> bool {
        let Some(r) = self.relogin.clone() else { return false };
        match self.login(r.site, r.user, r.pass, r.kick).await {
            Ok(Login::Ok) => {
                self.retry_count = 0;
                self.next_retry = None;
                log::info!("背景靜默重連成功");
                true
            }
            Ok(Login::NeedOtp) => {
                self.conn = None;
                self.relogin = None;
                self.next_retry = None;
                let _ = self.events.send(Event::ReconnectFailed { message: "重新登入需要驗證碼，請回到登入頁".into() });
                false
            }
            Err(e) => {
                if matches!(e.kind, "wrong_password" | "no_such_user") {
                    self.relogin = None;
                    self.next_retry = None;
                    let _ = self.events.send(Event::ReconnectFailed { message: e.message });
                } else {
                    const DELAYS: [u64; 5] = [2, 5, 15, 30, 60];
                    let wait = DELAYS[(self.retry_count as usize).min(DELAYS.len() - 1)];
                    self.retry_count = self.retry_count.saturating_add(1);
                    self.next_retry = Some(std::time::Instant::now() + Duration::from_secs(wait));
                    log::info!("背景靜默重連失敗（{}），{wait} 秒後再試", e.message);
                }
                false
            }
        }
    }

    /// 若連線已斷則嘗試靜默重連（供讀取類指令失敗於 Closed 時透明重試）
    async fn recover_closed(&mut self) -> bool {
        if self.relogin.is_none() {
            return false;
        }
        self.conn = None;
        self.reconnect_silent().await
    }

    async fn handle(&mut self, cmd: Cmd) {
        // 連線斷了、記得帳密：先靜默重新登入再執行
        if self.conn.is_none() && self.relogin.is_some() && Self::needs_conn(&cmd) {
            self.reconnect_silent().await;
        }
        match cmd {
            Cmd::Login { site, user, pass, kick, reply } => {
                let r = self.login(site.clone(), user.clone(), pass.clone(), kick).await;
                // 兩步驟驗證的帳號沒辦法自動重新登入（每次要新的驗證碼）
                self.relogin = matches!(r, Ok(Login::Ok)).then_some(Relogin { site, user, pass, kick });
                self.retry_count = 0;
                self.next_retry = None;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Reconnect { reply } => {
                if self.conn.is_none() {
                    self.reconnect_silent().await;
                }
                let _ = reply.send(Ok(self.conn.is_some()));
            }
            Cmd::EnsureConnected => {
                if let Some(c) = self.conn.as_mut().filter(|c| c.client.is_logged_in())
                    && let Err(SessionError::Closed) = c.client.pump().await
                {
                    log::info!("前景喚醒偵測到連線已關閉，背景靜默重連");
                    self.conn = None;
                }
                if self.conn.is_none() && self.relogin.is_some() {
                    self.retry_count = 0;
                    self.next_retry = None;
                    self.reconnect_silent().await;
                }
            }
            Cmd::Otp { code, reply } => {
                let r = async {
                    let c = self.conn()?;
                    let kick = c.kick;
                    Ok(c.client.submit_otp(&code, kick).await?)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Logout { reply } => {
                self.conn = None;
                self.relogin = None;
                self.retry_count = 0;
                self.next_retry = None;
                let _ = reply.send(Ok(()));
            }
            Cmd::Favorites { reply } => {
                let mut r = self.do_favorites().await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_favorites().await;
                }
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::AddFavorite { board, reply } => {
                let r = async {
                    let c = self.conn()?;
                    c.board = None;
                    Ok(c.client.add_favorite(&board).await?.into_iter().filter(|r| r.is_board()).collect())
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::RemoveFavorite { board, reply } => {
                let r = async {
                    let c = self.conn()?;
                    c.board = None;
                    Ok(c.client.remove_favorite(&board).await?.into_iter().filter(|r| r.is_board()).collect())
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::OpenBoard { board, reply } => {
                let r = async {
                    let list = self.enter_board_recovered(&board).await?;
                    let site = self.conn.as_ref().map(|c| c.site.clone()).unwrap_or_default();
                    self.store.lock().map_err(other)?.put_list(&site, &list, now()).map_err(other)?;
                    Ok(list)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Older { board, before, reply } => {
                let mut r = self.do_older(&board, before).await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_older(&board, before).await;
                }
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Read { board, target, reply } => {
                let mut r = self.do_read(&board, &target).await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_read(&board, &target).await;
                }
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::ReadStream { board, target, tx } => {
                let mut r = self.do_read_stream(&board, &target, &tx).await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_read_stream(&board, &target, &tx).await;
                }
                self.note(&r);
                let _ = tx.send(ReadEvent::Done(r));
            }
            Cmd::Push { board, target, kind, text, reply } => {
                let r = async {
                    self.ensure_board(&board).await?;
                    let c = self.conn.as_mut().ok_or_else(not_connected)?;
                    c.client.push(&target, kind, &text).await?;
                    let a = Self::read_target(&mut c.client, &target).await.map_err(|e| other(format!("推文已送出，但重新讀取文章失敗：{e}")))?;
                    let site = c.site.clone();
                    if let Some(key) = cache_key(&target) {
                        self.cache_article(&site, &board, key, &a);
                    }
                    Ok(a)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Rate { board, target, rating, reply } => {
                let r = async {
                    self.ensure_board(&board).await?;
                    let c = self.conn()?;
                    Ok(c.client.rate(&target, rating).await?)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Post { board, title, body, reply } => {
                let r = async {
                    let c = self.conn()?;
                    c.board = None;
                    let n = c.client.post(&board, &title, &body).await?;
                    c.board = Some(board);
                    Ok(n)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::EditArticle { board, target, body, reply } => {
                let r = async {
                    self.ensure_board(&board).await?;
                    let c = self.conn.as_mut().ok_or_else(not_connected)?;
                    c.client.edit_article(&target, &body).await?;
                    let a = Self::read_target(&mut c.client, &target).await.map_err(|e| other(format!("文章已修改，但重新讀取失敗：{e}")))?;
                    let site = c.site.clone();
                    if let Some(key) = cache_key(&target) {
                        self.cache_article(&site, &board, key, &a);
                    }
                    Ok(a)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::DeleteArticle { board, target, reply } => {
                let r = async {
                    self.ensure_board(&board).await?;
                    {
                        let c = self.conn.as_mut().ok_or_else(not_connected)?;
                        c.client.delete_article(&target).await?;
                    }
                    let list = self.enter_board_recovered(&board).await?;
                    let site = self.conn.as_ref().map(|c| c.site.clone()).unwrap_or_default();
                    self.store.lock().map_err(other)?.put_list(&site, &list, now()).map_err(other)?;
                    Ok(list)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::ReplyTo { board, target, body, reply } => {
                let r = async {
                    self.ensure_board(&board).await?;
                    let c = self.conn()?;
                    Ok(c.client.reply(&target, &body).await?)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::PushRoom { reply } => {
                let r = self.conn().map(|c| ptt_core::session::push_room(c.client.user().unwrap_or_default()));
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Mailbox { reply } => {
                let mut r = self.do_mailbox().await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_mailbox().await;
                }
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::ReadMail { number, reply } => {
                let mut r = self.do_read_mail(number).await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_read_mail(number).await;
                }
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::SendMail { to, title, body, reply } => {
                let r = async {
                    let c = self.conn()?;
                    c.board = None;
                    Ok(c.client.send_mail(&to, &title, &body).await?)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::Search { board, query, reply } => {
                self.last_search = Some((board.clone(), query.clone()));
                let mut r = self.do_search(&board, &query).await;
                if r.as_ref().err().is_some_and(|e| e.kind == "closed") && self.recover_closed().await {
                    r = self.do_search(&board, &query).await;
                }
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::OpenSearchResult { board, number, reply } => {
                let again = self.last_search.clone().filter(|(b, _)| b.eq_ignore_ascii_case(&board)).map(|(_, q)| q);
                let r = async {
                    let need_research = {
                        let c = self.conn.as_ref().ok_or_else(not_connected)?;
                        !c.board.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&board)) || !c.client.searching()
                    };
                    if need_research {
                        let Some(q) = again else {
                            return Err(other("搜尋結果已經不在畫面上，請重新搜尋"));
                        };
                        self.ensure_board(&board).await?;
                        let c = self.conn.as_mut().ok_or_else(not_connected)?;
                        c.client.search(&q).await?;
                    }
                    let c = self.conn.as_mut().ok_or_else(not_connected)?;
                    let a = c.client.read_article(number).await?;
                    let site = c.site.clone();
                    if let Some(pid) = a.pid.clone() {
                        self.cache_article(&site, &board, pid_key(&pid), &a);
                    }
                    Ok(a)
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::OpenSearchResultStream { board, number, tx } => {
                let again = self.last_search.clone().filter(|(b, _)| b.eq_ignore_ascii_case(&board)).map(|(_, q)| q);
                let r = async {
                    let need_research = {
                        let c = self.conn.as_ref().ok_or_else(not_connected)?;
                        !c.board.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&board)) || !c.client.searching()
                    };
                    if need_research {
                        let Some(q) = again else {
                            return Err(other("搜尋結果已經不在畫面上，請重新搜尋"));
                        };
                        self.ensure_board(&board).await?;
                        let c = self.conn.as_mut().ok_or_else(not_connected)?;
                        c.client.search(&q).await?;
                    }
                    let c = self.conn.as_mut().ok_or_else(not_connected)?;
                    let a = c
                        .client
                        .read_article_with(number, |article, more| {
                            let _ = tx.send(ReadEvent::Partial { article, more });
                        })
                        .await?;
                    let site = c.site.clone();
                    if let Some(pid) = a.pid.clone() {
                        self.cache_article(&site, &board, pid_key(&pid), &a);
                    }
                    Ok(a)
                }
                .await;
                self.note(&r);
                let _ = tx.send(ReadEvent::Done(r));
            }
            Cmd::Screen { reply } => {
                let r = async {
                    match self.conn.as_mut() {
                        Some(c) => {
                            c.client.pump().await?;
                            Ok(Self::term_view(&c.client))
                        }
                        None => Ok(TermView { rows: Vec::new(), cursor: (0, 0) }),
                    }
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::TerminalKeys { keys, reply } => {
                let r = async {
                    let c = self.conn()?;
                    // 使用者可能離開了看板：之後讀文章要重新進板
                    c.board = None;
                    c.client.terminal_keys(&keys).await?;
                    Ok(Self::term_view(&c.client))
                }
                .await;
                self.note(&r);
                let _ = reply.send(r);
            }
            Cmd::WatchScreen { on } => {
                self.watch = on;
                self.last_generation = 0;
            }
            Cmd::WebBoard { board, page, over18, reply } => {
                // 網頁版走 HTTP，另外開任務：不卡住 PTT 的操作
                let (web, store) = (self.web.clone(), self.store.clone());
                tokio::spawn(async move {
                    let r = web.board(&board, page, over18).await.map_err(other);
                    if let (Ok(p), None) = (&r, page) {
                        if let Ok(st) = store.lock() {
                            let _ = st.put_list(WEB_SITE, &p.list, now());
                        }
                    }
                    let _ = reply.send(r);
                });
            }
            Cmd::WebSearch { board, query, page, over18, reply } => {
                let web = self.web.clone();
                tokio::spawn(async move {
                    let _ = reply.send(web.search(&board, &query, page, over18).await.map_err(other));
                });
            }
            Cmd::HotBoards { reply } => {
                // 網頁版走 HTTP，另外開任務：不卡住 PTT 的操作
                let web = self.web.clone();
                tokio::spawn(async move {
                    let _ = reply.send(web.hot_boards().await.map_err(other));
                });
            }
            Cmd::WebArticle { board, pid, over18, reply } => {
                let (web, store) = (self.web.clone(), self.store.clone());
                tokio::spawn(async move {
                    let r = web.article(&board, &pid, over18).await.map_err(other);
                    if let Ok(a) = &r {
                        if let Ok(st) = store.lock() {
                            let _ = st.put_article(WEB_SITE, &board, pid_key(&pid), a, now());
                        }
                    }
                    let _ = reply.send(r);
                });
            }
            Cmd::Prune { keep, reply } => {
                let r = self.store.lock().map_err(other).and_then(|st| st.prune(keep).map_err(other));
                self.note(&r);
                let _ = reply.send(r);
            }
        }
    }

    async fn do_favorites(&mut self) -> Result<Vec<BoardRow>> {
        let c = self.conn()?;
        c.board = None;
        Ok(c.client.favorites().await?.into_iter().filter(|r| r.is_board()).collect())
    }

    async fn do_older(&mut self, board: &str, before: u32) -> Result<ArticleList> {
        self.ensure_board(board).await?;
        let c = self.conn()?;
        Ok(c.client.older(before).await?)
    }

    async fn do_read(&mut self, board: &str, target: &Target) -> Result<Article> {
        self.ensure_board(board).await?;
        let c = self.conn.as_mut().ok_or_else(not_connected)?;
        let a = Self::read_target(&mut c.client, target).await?;
        let site = c.site.clone();
        if let Some(key) = cache_key(target) {
            self.cache_article(&site, board, key, &a);
        }
        Ok(a)
    }

    async fn do_read_stream(&mut self, board: &str, target: &Target, tx: &mpsc::UnboundedSender<ReadEvent>) -> Result<Article> {
        self.ensure_board(board).await?;
        let c = self.conn.as_mut().ok_or_else(not_connected)?;
        let a = Self::read_target_with(&mut c.client, target, |article, more| {
            let _ = tx.send(ReadEvent::Partial { article, more });
        })
        .await?;
        let site = c.site.clone();
        if let Some(key) = cache_key(target) {
            self.cache_article(&site, board, key, &a);
        }
        Ok(a)
    }

    async fn do_mailbox(&mut self) -> Result<Vec<MailItem>> {
        let c = self.conn()?;
        c.board = None;
        Ok(c.client.mailbox().await?)
    }

    async fn do_read_mail(&mut self, number: u32) -> Result<Article> {
        let c = self.conn()?;
        c.board = None;
        Ok(c.client.read_mail(number).await?)
    }

    async fn do_search(&mut self, board: &str, query: &Search) -> Result<ArticleList> {
        self.ensure_board(board).await?;
        let c = self.conn()?;
        Ok(c.client.search(query).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_logged_in_and_cache_work_without_tokio_on_caller() {
        let (svc, _events) = Service::start(Config::default()).unwrap();
        // 呼叫端不需要 tokio：用最簡單的 executor 等回覆
        let r = block_on(svc.favorites());
        assert_eq!(r.unwrap_err().kind, "not_connected");
        assert_eq!(svc.cached_list("ptt2.cc", "Test").unwrap(), None);
        assert_eq!(svc.cached_article("ptt2.cc", "Test", &Target::Number(1)).unwrap(), None);
        assert!(block_on(svc.prune(100)).is_ok());
        assert!(block_on(svc.logout()).is_ok());
    }

    /// 不靠任何 runtime 的最小 executor（證明回覆可以在別的 executor 上 await）
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        use std::sync::Arc;
        use std::task::{Context, Poll, Wake, Waker};
        struct T(std::thread::Thread);
        impl Wake for T {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(T(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut f = std::pin::pin!(f);
        loop {
            if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::park();
        }
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn pinned_keys_are_stable_and_apart_from_numbers() {
        let a = cache_key(&Target::Pinned("[公告] 板規".into())).unwrap();
        assert_eq!(a, cache_key(&Target::Pinned("[公告] 板規".into())).unwrap());
        assert!(a >= 0x8000_0000);
        assert_ne!(a, cache_key(&Target::Pinned("[公告] 其他".into())).unwrap());
        assert_eq!(cache_key(&Target::Number(42)), Some(42));
        assert_eq!(cache_key(&Target::Aid("1h6HI5wa".into())), Some(pinned_key("aid:1h6HI5wa")));
    }
}
