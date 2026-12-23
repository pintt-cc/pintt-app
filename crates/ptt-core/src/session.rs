//! 與 PTT 的一段連線：登入、進看板、讀文章。App 與命令列工具都用這裡，不自己操作畫面。
//!
//! 安全規則（docs/design.md）：
//! - 登入只試一次；密碼錯、被擋、系統過載就停，不自動重試
//! - 遇到認不得的畫面就停（Error::Unexpected），呼叫端可改顯示終端機畫面（`screen()`）
//! - 兩次送鍵至少間隔 MIN_GAP，不在背景自動操作
//!
//! 每次送鍵後，要等到「送鍵之後有收到新資料、而且安靜下來」才看畫面，避免把舊畫面當成結果。
//!
//! 推文（`push`）：只在使用者明確按下送出後呼叫；送出前比對 PTT 收到的內容，不符就取消。
//! PTT 自己把推／噓改成 →（時間太近、作者本人、看板不能噓）時也取消，交給使用者決定，不自己改。

use crate::article::{self, Article};
use crate::boards::{self, BoardRow};
use crate::mail::{self, MailItem};
use crate::list::{self, ArticleList};
use crate::screen::{Page, Prompt, Recognized, Rules};
use crate::term::{Encoding, Term, COLS, TALL_ROWS};
use std::collections::VecDeque;
use std::time::Duration;
use tokio::time::Instant;

/// 兩次送鍵的最小間隔
pub const MIN_GAP: Duration = Duration::from_millis(250);
/// 純閱讀翻頁（文章內按空白鍵、離開文章）的送鍵間隔：只讀不寫，縮短無謂空等
const READ_PAGE_GAP: Duration = Duration::from_millis(60);
/// 收到資料後安靜多久算畫完
const QUIET: Duration = Duration::from_millis(400);
/// 畫面看起來已經畫完（見 `looks_complete`）時只再等這麼久，收尾端的零星位元組
const FAST_QUIET: Duration = Duration::from_millis(15);
/// 等一個畫面最久多久
const WAIT: Duration = Duration::from_secs(15);
/// 一篇文章最多讀幾頁（防呆）
const MAX_PAGES: usize = 300;
/// 推文一行最多幾欄（中文字 2 欄）。PTT 舊版是「60 − 帳號長度」，看板顯示 IP 時再少 15 欄；
/// 超過時 PTT 會截斷，送出前的比對會發現並取消
pub const PUSH_COLS: usize = 60;

/// 發文的內文一行最多幾欄（中文字 2 欄）：超過就自動換行，編輯器畫面才看得到整行、送出前才能核對
pub const POST_LINE_COLS: usize = 78;
/// 發文最多幾行
pub const POST_MAX_LINES: usize = 300;
/// 標題最多幾欄（PTT 的 DISP_TTLEN）
pub const TITLE_COLS: usize = 46;

fn cols_of(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

fn big5_ok(s: &str) -> bool {
    !encoding_rs::BIG5.encode(s).2
}

/// 檢查標題
pub fn check_title(title: &str) -> Result<String> {
    let t = title.trim();
    if t.is_empty() {
        return Err(Error::BadPost("沒有標題".into()));
    }
    if t.chars().any(char::is_control) {
        return Err(Error::BadPost("標題不能換行或有控制字元".into()));
    }
    if cols_of(t) > TITLE_COLS {
        return Err(Error::BadPost(format!("標題太長（{} 欄，最多 {TITLE_COLS} 欄；中文字算 2 欄）", cols_of(t))));
    }
    if !big5_ok(t) {
        return Err(Error::BadPost("標題有 PTT 不支援的字（例如表情符號）".into()));
    }
    Ok(t.to_string())
}

/// 整理內文成一行行：統一換行、Tab 換成空白、太長的行自動換行；拒絕控制字元與 PTT 不支援的字
pub fn prepare_body(body: &str) -> Result<Vec<String>> {
    let body = body.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
    if body.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Error::BadPost("內文有控制字元".into()));
    }
    if !big5_ok(&body) {
        return Err(Error::BadPost("內文有 PTT 不支援的字（例如表情符號）".into()));
    }
    let mut lines = Vec::new();
    for raw in body.split('\n') {
        let raw = raw.trim_end();
        let mut cur = String::new();
        for ch in raw.chars() {
            if cols_of(&cur) + cols_of(&ch.to_string()) > POST_LINE_COLS {
                lines.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
        }
        lines.push(cur);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    while lines.first().is_some_and(|l| l.is_empty()) {
        lines.remove(0);
    }
    if lines.is_empty() {
        return Err(Error::BadPost("沒有內文".into()));
    }
    if lines.len() > POST_MAX_LINES {
        return Err(Error::BadPost(format!("內文太長（{} 行，最多 {POST_MAX_LINES} 行）", lines.len())));
    }
    Ok(lines)
}

/// 發文流程中的畫面
#[derive(Clone, Debug, PartialEq)]
enum PostStep {
    Category,
    Title,
    Editor,
    Save,
    Signature,
    /// 「順利貼出佈告」
    Done,
    /// PTT 的訊息（按任意鍵繼續）
    Message(String),
    List,
    /// 回文：回應到哪裡（內容是那一列）、要不要用原標題、要不要引用原文
    ReplyTo(String),
    KeepTitle,
    Quote,
    /// 寄信：收件人、主題、超過免費額度要付 Ptt 幣（內容是那一列）、要不要自存底稿、「信件已寄出」
    Recipient,
    MailTitle,
    Quota(String),
    Backup,
    Sent,
    /// 修文：選擇編輯文章或留言、修標題要扣稿費（內容是那一列）
    EditChoice,
    EditTitleFee(String),
}

/// 停在列表或信箱選單、沒有提示：流程結束（成功或放棄）後回到的地方
fn at_rest(r: &Recognized) -> bool {
    matches!(r.page, Page::ArticleList | Page::MailList | Page::MailBox) && r.prompt.is_none()
}

/// 編輯器裡「內文結束、下面是簽名／發信站／推文」的起始列：刪舊內文時停在這裡，不動後面的簽名與推文
fn is_edit_footer(line: &str) -> bool {
    let t = line.trim();
    t == "--"
        || t.starts_with("※ 發信站:")
        || t.starts_with("※ 編輯:")
        || t.starts_with("※ 轉錄者:")
        || matches!(article::parse_line(line), article::Line::Comment(_))
}

/// 信箱選單的「(S)end 站內寄信」那一列（mbbsd/menu.c 的 mailmenu）
fn is_send_item(line: &str) -> bool {
    line.contains("(S)end") || (line.contains("(S)") && line.contains("站內寄信"))
}

/// 選單游標（「>」或「●」）在這一列
fn cursor_on(line: &str) -> bool {
    line.split("(S)").next().is_some_and(|before| before.trim_end().ends_with(['>', '●']))
}

/// 檢查 PTT 帳號（寄信的收件人）：2～12 個英數字、英文字母開頭
pub fn check_user_id(id: &str) -> Result<String> {
    let id = id.trim();
    let ok = (2..=12).contains(&id.len()) && id.starts_with(|c: char| c.is_ascii_alphabetic()) && id.chars().all(|c| c.is_ascii_alphanumeric());
    if !ok {
        return Err(Error::BadPost(format!("收件人「{id}」不是 PTT 帳號的格式（2～12 個英文字母或數字，英文字母開頭）")));
    }
    Ok(id.to_string())
}

/// 推、噓、→
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushKind {
    Push,
    Boo,
    Arrow,
}

impl PushKind {
    fn mark(self) -> &'static str {
        match self {
            PushKind::Push => "推",
            PushKind::Boo => "噓",
            PushKind::Arrow => "→",
        }
    }
}

/// 評分（PTT2 的新功能，和留言分開；一篇一人一次，可以取消）
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Up,
    Down,
    Clear,
}

/// 要操作哪一篇：一般文章用編號，置底文章用標題，從搜尋結果打開的文章用文章代碼（AID）。
/// 搜尋模式下的編號是「搜尋結果裡的第幾篇」，所以搜尋模式下不接受編號（見 Error::SearchMode）
#[derive(Clone, Debug)]
pub enum Target {
    Number(u32),
    Pinned(String),
    Aid(String),
}

/// 看板內搜尋（mbbsd/read.c）：標題關鍵字（/）、作者帳號（a）、推文數（Z，負數是噓文數）
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Search {
    Title(String),
    Author(String),
    Pushes(i32),
}

/// 這個帳號一則推文最多幾欄
pub fn push_room(user: &str) -> usize {
    PUSH_COLS.saturating_sub(user.len())
}

/// 推文內容是否能送：不能空、不能有控制字元、要在欄數內、要是 PTT 有的字（Big5）
pub fn check_push_text(user: &str, text: &str) -> Result<()> {
    let t = text.trim();
    if t.is_empty() {
        return Err(Error::BadText("沒有內容".into()));
    }
    if t.chars().any(char::is_control) {
        return Err(Error::BadText("不能換行或有控制字元".into()));
    }
    let cols: usize = t.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    if cols > push_room(user) {
        return Err(Error::BadText(format!("太長（{cols} 欄，最多 {} 欄；中文字算 2 欄）", push_room(user))));
    }
    if encoding_rs::BIG5.encode(t).2 {
        return Err(Error::BadText("有 PTT 不支援的字（例如表情符號）".into()));
    }
    Ok(())
}

/// 推文流程中的畫面
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// 選推／噓／→（內容是那一列）
    Choose(String),
    /// 輸入列；舊版看得出這次是推／噓／→，新版留言框不分
    Input(Option<PushKind>),
    Area,
    Confirm,
    GiveUp,
    Force,
    Angel,
    /// PTT 的訊息（按任意鍵繼續）
    Message(String),
    /// 回到列表
    List,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("帳號或密碼不對")]
    WrongPassword,
    #[error("需要兩步驟驗證碼")]
    NeedOtp,
    #[error("兩步驟驗證失敗")]
    OtpFailed,
    #[error("PTT 表示資源耗用過多，請稍後再試")]
    Overloaded,
    #[error("重複登入的連線太多，PTT 拒絕再登入")]
    TooManyLogins,
    #[error("找不到看板：{0}")]
    NoSuchBoard(String),
    #[error("畫面跟預期不同，已停止操作（可切到終端機畫面查看）")]
    Unexpected,
    #[error("等太久沒有回應（{0}）")]
    Timeout(&'static str),
    #[error("還沒登入")]
    NotLoggedIn,
    #[error("連線已中斷")]
    Closed,
    #[error("主機金鑰不符（{0}），可能有人攔截連線，已中止")]
    HostKey(String),
    #[error("連線失敗：{0}")]
    Connect(String),
    /// 連不上 SSH 的埠（訊息裡有建議怎麼辦）
    #[error("{0}")]
    Unreachable(String),
    #[error("PTT 目前不在主選單或文章列表，App 不會在這裡自動按鍵（請到終端機回到主選單）")]
    NotHere,
    #[error("推文內容不行：{0}")]
    BadText(String),
    #[error("PTT 沒有接受這則推文：{0}")]
    PushRefused(String),
    #[error("這次只能用 → 註解（{0}），沒有送出")]
    ArrowOnly(String),
    #[error("這個看板不能噓，沒有送出")]
    BooNotAllowed,
    #[error("沒有評分：{0}")]
    RateRefused(String),
    #[error("這個站沒有評分功能（只有留言），已取消")]
    NoRating,
    #[error("PTT 收到的內容和要送出的不同（可能太長被截斷），已取消，沒有送出")]
    TextMismatch,
    #[error("文章內容不行：{0}")]
    BadPost(String),
    #[error("PTT 沒有接受這篇文章：{0}")]
    PostRefused(String),
    #[error("這個看板有預先填好的發文範本，App 還不支援；已放棄，沒有發出（可以用終端機模式發文）")]
    PostTemplate,
    #[error("PTT 沒有寄出這封信：{0}")]
    MailRefused(String),
    #[error("無法變更我的最愛：{0}")]
    FavoriteRefused(String),
    #[error("無法修改文章：{0}")]
    EditRefused(String),
    #[error("無法刪除文章：{0}")]
    DeleteRefused(String),
    #[error("目前在搜尋結果裡，編號指的是搜尋結果的第幾篇，App 不會用編號操作，以免指到別篇")]
    SearchMode,
    #[error("找不到這篇文章：{0}")]
    NoSuchArticle(String),
    #[error("搜尋失敗：{0}")]
    SearchFailed(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// 錯誤的種類（固定的英文名稱），給介面決定怎麼顯示，例如要不要提供「重試」
    pub fn kind(&self) -> &'static str {
        match self {
            Error::WrongPassword => "wrong_password",
            Error::NeedOtp => "need_otp",
            Error::OtpFailed => "otp_failed",
            Error::Overloaded => "overloaded",
            Error::TooManyLogins => "too_many_logins",
            Error::NoSuchBoard(_) => "no_such_board",
            Error::Unexpected => "unexpected",
            Error::Timeout(_) => "timeout",
            Error::NotLoggedIn => "not_logged_in",
            Error::Closed => "closed",
            Error::HostKey(_) => "host_key",
            Error::Connect(_) => "connect",
            Error::Unreachable(_) => "unreachable",
            Error::NotHere => "not_here",
            Error::BadText(_) => "bad_text",
            Error::PushRefused(_) => "push_refused",
            Error::ArrowOnly(_) => "arrow_only",
            Error::BooNotAllowed => "boo_not_allowed",
            Error::RateRefused(_) => "rate_refused",
            Error::NoRating => "no_rating",
            Error::TextMismatch => "text_mismatch",
            Error::BadPost(_) => "bad_post",
            Error::PostRefused(_) => "post_refused",
            Error::PostTemplate => "post_template",
            Error::MailRefused(_) => "mail_refused",
            Error::FavoriteRefused(_) => "favorite_refused",
            Error::EditRefused(_) => "edit_refused",
            Error::DeleteRefused(_) => "delete_refused",
            Error::SearchMode => "search_mode",
            Error::NoSuchArticle(_) => "no_such_article",
            Error::SearchFailed(_) => "search_failed",
        }
    }

    /// 逾時時標明是哪一步
    fn at(self, step: &'static str) -> Error {
        match self {
            Error::Timeout(_) => Error::Timeout(step),
            e => e,
        }
    }
}

/// 底層連線：真正的 SSH、WebSocket 443 備援，或測試用的劇本
pub enum Conn {
    #[cfg(feature = "ssh")]
    Ssh(crate::ssh::Session),
    #[cfg(feature = "ssh")]
    Ws(crate::ws::Session),
    Script(Script),
}

impl Conn {
    async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        match self {
            #[cfg(feature = "ssh")]
            Conn::Ssh(s) => s.send(bytes).await.map_err(ssh_err),
            #[cfg(feature = "ssh")]
            Conn::Ws(s) => s.send(bytes).await.map_err(ws_err),
            Conn::Script(s) => s.send(bytes),
        }
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>> {
        match self {
            #[cfg(feature = "ssh")]
            Conn::Ssh(s) => s.recv(wait).await.map_err(ssh_err),
            #[cfg(feature = "ssh")]
            Conn::Ws(s) => s.recv(wait).await.map_err(ws_err),
            Conn::Script(s) => Ok(s.recv()),
        }
    }
}

#[cfg(feature = "ssh")]
fn ssh_err(e: crate::ssh::Error) -> Error {
    match e {
        crate::ssh::Error::HostKey(fp) => Error::HostKey(fp),
        crate::ssh::Error::Closed => Error::Closed,
        e @ crate::ssh::Error::Unreachable(..) => Error::Unreachable(e.to_string()),
        other => Error::Connect(other.to_string()),
    }
}

#[cfg(feature = "ssh")]
fn ws_err(e: crate::ws::Error) -> Error {
    match e {
        crate::ws::Error::Closed => Error::Closed,
        e @ crate::ws::Error::Unreachable(..) => Error::Unreachable(e.to_string()),
        other => Error::Connect(other.to_string()),
    }
}

/// 測試用：照劇本回應。每一步是「預期收到的按鍵 → 回傳的畫面位元組」；按鍵不符就 panic。
pub struct Script {
    pending: VecDeque<Vec<u8>>,
    steps: VecDeque<(Vec<u8>, Vec<u8>)>,
}

impl Script {
    pub fn new(first_screen: Vec<u8>, steps: Vec<(Vec<u8>, Vec<u8>)>) -> Script {
        Script { pending: VecDeque::from([first_screen]), steps: steps.into() }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        // 終端機回覆（例如游標位置）不算按鍵
        if bytes.starts_with(b"\x1b[") && bytes.ends_with(b"R") {
            return Ok(());
        }
        let (expect, out) = self.steps.pop_front().unwrap_or_else(|| panic!("劇本已經結束，卻又收到 {:?}", String::from_utf8_lossy(bytes)));
        assert_eq!(String::from_utf8_lossy(bytes), String::from_utf8_lossy(&expect), "按鍵和劇本不符");
        self.pending.push_back(out);
        // 預期按鍵是空的步驟：伺服器自己接著送來的下一個畫面（例如「請稍候」之後）
        while self.steps.front().is_some_and(|(k, _)| k.is_empty()) {
            let (_, next) = self.steps.pop_front().expect("剛看過");
            self.pending.push_back(next);
        }
        Ok(())
    }

    fn recv(&mut self) -> Option<Vec<u8>> {
        self.pending.pop_front()
    }

    /// 劇本是不是都演完了
    pub fn done(&self) -> bool {
        self.steps.is_empty()
    }
}

pub struct Client {
    conn: Conn,
    term: Term,
    rules: Rules,
    logged_in: bool,
    awaiting_otp: bool,
    last_send: Option<Instant>,
    /// 每收到一段資料就加一：用來確認「送鍵之後真的有新畫面」
    generation: u64,
    /// 已送出「帳號,」：PTT 改送 UTF-8（PTT2 實測：連密碼提示都是 UTF-8）；登入失敗時 PTT 退回 Big5。
    /// 之前一律當 Big5，避免歡迎畫面裡一小段 Big5 碰巧像 UTF-8 而誤切換
    utf8_allowed: bool,
    gap: Duration,
    /// 登入的帳號（認舊版推文輸入列「推 帳號: 」用）
    user: Option<String>,
    /// 最下面一列被水球蓋掉之前的樣子，以及當時其他 23 列的雜湊（畫面沒變才拿來認畫面）
    bottom_before_ball: Option<(u64, String)>,
    /// 已經處理過（按鍵關掉）的那顆水球那一列，避免重複按
    ball_handled: Option<String>,
    /// 收到、還沒被拿走的水球
    water_balls: Vec<WaterBall>,
}

/// 別人丟來的水球
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct WaterBall {
    pub from: String,
    pub text: String,
}

/// 關掉水球用的鍵：PTT 畫出水球後等一個鍵、而且會吃掉它（mbbsd/chat.c chat_on_write_deliver()）。
/// Ctrl-L 會被全站的重繪熱鍵攔走、關不掉；Ctrl-] 在編輯器以外沒有任何作用（docs/tech/cmd_keys.md：保留給 telnet）
const DISMISS_BALL: &[u8] = b"\x1d";

/// 畫面幾列文字的雜湊（判斷「其他列有沒有變」用）
fn rows_hash(rows: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    rows.hash(&mut h);
    h.finish()
}

/// 「★寄件人 訊息」拆成寄件人與訊息
fn parse_water_ball(line: &str) -> WaterBall {
    let t = line.trim().trim_start_matches('★');
    let (from, text) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
    WaterBall { from: from.to_string(), text: text.trim().to_string() }
}

impl Client {
    pub fn new(conn: Conn, rules: Rules) -> Client {
        Self::with_rows(conn, rules, crate::term::ROWS)
    }

    pub fn with_rows(conn: Conn, rules: Rules, rows: usize) -> Client {
        Client {
            conn,
            term: Term::with_rows(rows),
            rules,
            logged_in: false,
            awaiting_otp: false,
            last_send: None,
            generation: 0,
            utf8_allowed: false,
            gap: MIN_GAP,
            user: None,
            bottom_before_ball: None,
            ball_handled: None,
            water_balls: Vec::new(),
        }
    }

    /// 連 SSH；若 22 埠被網路封鎖（Unreachable）且該站台支援官方 WebSocket 443，自動切換至 `wss://ws.ptt.cc/bbs` 備援。
    /// `pins` 是已知的主機金鑰指紋；空的代表第一次連線（呼叫端要把回傳的指紋存起來，之後比對）
    #[cfg(feature = "ssh")]
    pub async fn connect(host: &str, pins: &[String], rules: Rules) -> Result<(Client, String)> {
        match crate::ssh::Session::connect(host, crate::ssh::PORT, pins, COLS as u32, TALL_ROWS as u32).await {
            Ok(s) => {
                let fp = s.fingerprint.clone();
                Ok((Client::with_rows(Conn::Ssh(s), rules, TALL_ROWS), fp))
            }
            Err(ssh_e @ crate::ssh::Error::Unreachable(..)) if crate::ws::endpoint(host).is_some() => {
                match crate::ws::Session::connect(host, COLS as u16, TALL_ROWS as u16).await {
                    Ok(ws) => Ok((Client::with_rows(Conn::Ws(ws), rules, TALL_ROWS), String::new())),
                    Err(_) => Err(ssh_err(ssh_e)),
                }
            }
            Err(e) => Err(ssh_err(e)),
        }
    }

    /// 測試用：不等間隔
    pub fn without_pacing(mut self) -> Client {
        self.gap = Duration::ZERO;
        self
    }

    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    pub fn is_logged_in(&self) -> bool {
        self.logged_in
    }

    /// 登入的帳號
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    /// 目前的畫面文字（除錯用）
    pub fn screen(&self) -> Vec<String> {
        self.term.text()
    }

    /// 目前的畫面，每一格含顏色（給終端機模式畫）
    pub fn snapshot(&self) -> Vec<Vec<crate::term::CellView>> {
        self.term.snapshot()
    }

    /// 游標位置（列、欄）
    pub fn cursor(&self) -> (usize, usize) {
        self.term.cursor()
    }

    /// 終端機模式：使用者自己按的鍵，原樣送出（一樣遵守送鍵間隔），等畫面畫完。
    /// 之後 App 的自動流程都會先確認畫面在哪裡，不在預期的地方就停（Error::NotHere／Unexpected）
    pub async fn terminal_keys(&mut self, keys: &[u8]) -> Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        self.press_quiet(keys, Duration::from_millis(1500)).await
    }

    /// 收下已經送來、還沒處理的資料（例如水球），不送任何鍵
    pub async fn pump(&mut self) -> Result<()> {
        match self.settle(self.generation, Instant::now() + Duration::from_millis(15)).await {
            Ok(()) | Err(Error::Timeout(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn recognize(&self) -> Recognized {
        self.rules.recognize_lines(&self.lines())
    }

    /// 畫面每收到一段資料就加一：數字變了代表畫面可能變了
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 有沒有新信：第一列是選單或列表的標題列（【…】開頭）時才看得出來，其他畫面（例如文章裡）是 None
    pub fn has_new_mail(&self) -> Option<bool> {
        let top = self.term.row_text(0);
        top.trim_start().starts_with('【').then(|| self.rules.says_new_mail(&top))
    }

    /// 收到、還沒被拿走的水球（拿走後清空）
    pub fn take_water_balls(&mut self) -> Vec<WaterBall> {
        std::mem::take(&mut self.water_balls)
    }

    /// 畫面文字。最下面一列被水球蓋住、而且其他列都沒變時，用被蓋掉之前的那一列（PTT 要等下次重畫才會蓋回去）
    fn lines(&self) -> Vec<String> {
        let rows = self.term.rows();
        let mut lines: Vec<String> = (0..rows).map(|r| self.term.row_text(r)).collect();
        if self.rules.is_water_ball(&lines[rows - 1]) {
            if let Some((hash, bottom)) = &self.bottom_before_ball {
                if *hash == rows_hash(&lines[..rows - 1]) {
                    lines[rows - 1] = bottom.clone();
                }
            }
        }
        lines
    }

    /// 最下面一列是水球、而且還沒處理：記下來，不在編輯器時按一個沒有作用的鍵把它關掉（PTT 正在等這個鍵）。
    /// 編輯中 PTT 不會等（mbbsd/chat.c can_pop_wmsg_ui()），而且 Ctrl-] 在編輯器是「到檔首」，不按。回傳有沒有按鍵
    async fn handle_water_ball(&mut self) -> Result<bool> {
        let bottom = self.term.row_text(self.term.rows() - 1);
        if !self.rules.is_water_ball(&bottom) {
            self.ball_handled = None;
            return Ok(false);
        }
        if self.ball_handled.as_deref() == Some(bottom.as_str()) {
            return Ok(false);
        }
        self.water_balls.push(parse_water_ball(&bottom));
        self.ball_handled = Some(bottom);
        if self.recognize().page == Page::Editor {
            return Ok(false);
        }
        self.send(DISMISS_BALL).await?;
        Ok(true)
    }

    async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        if let Some(t) = self.last_send {
            let next = t + self.gap;
            if Instant::now() < next {
                tokio::time::sleep_until(next).await;
            }
        }
        self.last_send = Some(Instant::now());
        self.conn.send(bytes).await
    }

    fn feed(&mut self, bytes: &[u8]) {
        // 送出「帳號,」之後到登入完成之前，PTT 可能在 UTF-8 與 Big5 之間切換（登入失敗會退回 Big5）：
        // 每段資料判斷一次。至少要有 9 個非 ASCII 位元組（約 3 個中文字）才判斷，一兩個字的 Big5 可能碰巧像 UTF-8。
        // 登入成功後固定 UTF-8。
        if self.utf8_allowed && !self.logged_in && bytes.iter().filter(|&&b| b >= 0x80).count() >= 9 {
            let want = if std::str::from_utf8(bytes).is_ok() { Encoding::Utf8 } else { Encoding::Big5 };
            if self.term.encoding() != want {
                self.term.set_encoding(want);
            }
        }
        self.term.feed(bytes);
        self.generation += 1;
        // 記下最下面一列「還不是水球」時的樣子
        let rows = self.term.rows();
        let bottom = self.term.row_text(rows - 1);
        if !self.rules.is_water_ball(&bottom) {
            let rest: Vec<String> = (0..rows - 1).map(|r| self.term.row_text(r)).collect();
            self.bottom_before_ball = Some((rows_hash(&rest), bottom));
        }
    }

    /// 收資料直到「比 `since` 新、而且安靜下來」，或超過期限
    async fn settle(&mut self, since: u64, deadline: Instant) -> Result<()> {
        loop {
            let now = Instant::now();
            if now >= deadline {
                return if self.generation > since { Ok(()) } else { Err(Error::Timeout("等畫面")) };
            }
            // PTT 由上往下畫，最下面一列（狀態列、說明列、提示）最後畫：那一列完整了，畫面通常就畫完了，
            // 不必再等整整 QUIET（每按一個鍵、文章每翻一頁都省下約 0.3 秒）
            let quiet = if self.generation > since && self.looks_complete() { FAST_QUIET } else { QUIET };
            match self.conn.recv(quiet.min(deadline - now)).await? {
                Some(chunk) => {
                    self.feed(&chunk);
                    let replies = self.term.take_replies();
                    if !replies.is_empty() {
                        self.conn.send(&replies).await?;
                    }
                }
                None if self.generation > since => {
                    // 安靜下來了：最下面若是水球就先關掉，再等一下（PTT 可能接著重畫）
                    if self.handle_water_ball().await? {
                        continue;
                    }
                    return Ok(());
                }
                None => {}
            }
        }
    }

    /// 畫面是否看起來已經畫完：認得出是哪種畫面（或提示），而且最下面一列已經出現；
    /// 文章畫面還要狀態列完整（「瀏覽 第 x/y 頁 … 目前顯示: 第 a~b 行」畫到「行」）
    fn looks_complete(&self) -> bool {
        let bottom = self.term.row_text(self.term.rows() - 1);
        let bottom = bottom.trim();
        if bottom.is_empty() {
            return false;
        }
        let r = self.recognize();
        match r.page {
            Page::Article => bottom.starts_with("瀏覽") && bottom.contains('行'),
            Page::Unknown => r.prompt.is_some(),
            _ => true,
        }
    }

    /// 送鍵並等畫面變成符合條件的樣子
    async fn press_until(&mut self, keys: &[u8], ok: impl Fn(&Recognized) -> bool) -> Result<Recognized> {
        self.press_for(keys, |c| {
            let r = c.recognize();
            ok(&r).then_some(r)
        })
        .await
    }

    /// 送鍵並等到 `look` 從畫面上認出結果
    async fn press_for<T>(&mut self, keys: &[u8], look: impl Fn(&Client) -> Option<T>) -> Result<T> {
        let since = self.generation;
        if !keys.is_empty() {
            self.send(keys).await?;
        }
        let deadline = Instant::now() + WAIT;
        let mut seen = since;
        loop {
            self.settle(seen, deadline).await?;
            seen = self.generation;
            if let Some(r) = look(self) {
                return Ok(r);
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout("等畫面"));
            }
        }
    }

    /// 送鍵、等新畫面出現（不檢查是什麼畫面）
    async fn press(&mut self, keys: &[u8]) -> Result<Recognized> {
        self.press_until(keys, |_| true).await
    }

    /// 送鍵；PTT 可能完全不重畫（例如游標已經在那裡），所以沒有新資料也不算錯，最多等 `max`
    async fn press_quiet(&mut self, keys: &[u8], max: Duration) -> Result<()> {
        let since = self.generation;
        self.send(keys).await?;
        match self.settle(since, Instant::now() + max).await {
            Ok(()) | Err(Error::Timeout(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// 列表（文章列表或信件列表）上游標所在的編號
    fn cursor_number(&self) -> Option<u32> {
        let lines = self.lines();
        if self.recognize().page == Page::MailList {
            return mail::parse(&lines)?.into_iter().find(|m| m.cursor).map(|m| m.number);
        }
        list::parse(&lines).and_then(|l| l.cursor().and_then(|c| c.number))
    }

    /// 連線後的第一個畫面
    pub async fn wait_welcome(&mut self) -> Result<()> {
        self.press_until(b"", |r| r.prompt.map(|p| p.0) == Some(Prompt::Account)).await.map(|_| ())
    }

    /// 登入。帳號後加「,」讓 PTT 登入後改送 UTF-8。只試一次。
    /// 需要兩步驟驗證時回 Error::NeedOtp，之後呼叫 `submit_otp`。
    pub async fn login(&mut self, user: &str, pass: &str, kick_others: bool) -> Result<()> {
        if self.recognize().prompt.map(|p| p.0) != Some(Prompt::Account) {
            self.wait_welcome().await?;
        }
        self.utf8_allowed = true;
        self.user = Some(user.to_string());
        let r = self.press(format!("{user},\r").as_bytes()).await.map_err(|e| e.at("送出帳號"))?;
        self.finish_login(r, Some(pass), kick_others).await
    }

    pub async fn submit_otp(&mut self, code: &str, kick_others: bool) -> Result<()> {
        if !self.awaiting_otp {
            return Err(Error::Unexpected);
        }
        self.awaiting_otp = false;
        let r = self.press(format!("{code}\r").as_bytes()).await?;
        self.finish_login(r, None, kick_others).await.map_err(|e| if matches!(e, Error::NeedOtp) { Error::OtpFailed } else { e })
    }

    async fn finish_login(&mut self, mut r: Recognized, mut pass: Option<&str>, kick: bool) -> Result<()> {
        let mut waits = 0;
        for _ in 0..12 {
            if r.page == Page::MainMenu {
                self.logged_in = true;
                return Ok(());
            }
            let keys: Vec<u8> = match r.prompt.map(|p| p.0) {
                Some(Prompt::Password) => match pass.take() {
                    Some(p) => format!("{p}\r").into_bytes(),
                    None => return Err(Error::WrongPassword),
                },
                Some(Prompt::WrongPassword | Prompt::NoSuchUser | Prompt::Account) => return Err(Error::WrongPassword),
                Some(Prompt::TwoFactor) => {
                    self.awaiting_otp = true;
                    return Err(Error::NeedOtp);
                }
                Some(Prompt::DuplicateLogin) => if kick { b"y\r".to_vec() } else { b"n\r".to_vec() },
                Some(Prompt::DeleteFailedLogins) => b"n\r".to_vec(),
                Some(Prompt::Overloaded) => return Err(Error::Overloaded),
                // 過渡畫面：不按鍵，等下一個畫面
                Some(Prompt::PleaseWait) => {
                    waits += 1;
                    if waits > 3 {
                        return Err(Error::Timeout("登入中，請稍候"));
                    }
                    Vec::new()
                }
                Some(Prompt::PressAnyKey) => b" ".to_vec(),
                _ => return Err(Error::Unexpected),
            };
            r = match self.press(&keys).await.map_err(|e| e.at("登入")) {
                Err(Error::Closed) if !kick => return Err(Error::TooManyLogins),
                other => other?,
            };
        }
        Err(Error::Unexpected)
    }

    /// 文章頁 → 回到列表；其他畫面不動
    async fn leave_article(&mut self) -> Result<()> {
        if self.recognize().page == Page::Article {
            self.press_until(b"q", |r| r.page != Page::Article).await.map_err(|e| e.at("離開文章"))?;
        }
        Ok(())
    }

    /// 進看板，回傳畫面上的文章列表（最新的一頁）
    pub async fn enter_board(&mut self, board: &str) -> Result<ArticleList> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        if !board.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) || board.is_empty() {
            return Err(Error::NoSuchBoard(board.into()));
        }
        self.leave_article().await?;
        self.leave_search().await?;
        // 看板列表（含我的最愛）裡的「s」只是移動游標找看板（2026-12-12 PTT2 實測）；信箱裡也不是選看板。先回主選單
        if matches!(self.recognize().page, Page::BoardList | Page::BoardClass | Page::MailBox | Page::MailList) {
            self.to_main_menu().await?;
        }
        // 「s」只在主選單、文章列表是選看板；在別的地方（例如使用者在終端機開了編輯器）會變成打字
        if !matches!(self.recognize().page, Page::MainMenu | Page::ArticleList) || self.recognize().prompt.is_some() {
            return Err(Error::NotHere);
        }
        // 「s」、看板名稱、Enter 一次送出：PTT 依序讀輸入，省一來一回（約 0.3–0.5 秒）。
        // 注意：PTT 可能先回顯「請輸入看板名稱: xxx」而頂列還是主功能表或舊看板，不能在輸入回顯還沒結束時提前判斷
        let mut r = self
            .press_for(format!("s{board}\r").as_bytes(), |c| {
                let lines = c.lines();
                let r = c.recognize();
                if lines.iter().any(|ln| ln.contains("請輸入看板名稱")) || r.prompt.map(|p| p.0) == Some(Prompt::PleaseWait) {
                    return None;
                }
                if r.page == Page::ArticleList {
                    if let Some(l) = list::parse(&lines)
                        && l.board.eq_ignore_ascii_case(board)
                    {
                        return Some(r);
                    }
                    // 還停在舊看板（可能是回顯剛到、PTT 還沒切板）或真的無此板：由外層補等一次再決定
                    return Some(r);
                }
                if r.prompt.is_some() || r.page == Page::MainMenu || r.page == Page::Unknown {
                    return Some(r);
                }
                None
            })
            .await
            .map_err(|e| e.at("進入看板"))?;
        // 若剛回來的畫面還是主功能表或舊看板，再靜待一小段（避免低延遲 FAST_QUIET 在切板前就結束）
        let is_target = |c: &Client| {
            let lines = c.lines();
            c.recognize().page == Page::ArticleList
                && list::parse(&lines).is_some_and(|l| l.board.eq_ignore_ascii_case(board))
        };
        if !is_target(self) && matches!(r.page, Page::MainMenu | Page::ArticleList) && r.prompt.is_none() {
            let deadline = Instant::now() + QUIET + Duration::from_millis(200);
            let _ = self.settle(self.generation, deadline).await;
            r = self.recognize();
        }
        // 進板畫面／投票通知／公告等過渡頁（可能不只一頁，或不含精確「按任意鍵繼續」字樣）：按空白鍵略過，最多 6 頁
        for _ in 0..6 {
            if is_target(self) {
                break;
            }
            if r.prompt.map(|p| p.0) == Some(Prompt::PleaseWait) {
                let deadline = Instant::now() + WAIT;
                self.settle(self.generation, deadline).await.map_err(|e| e.at("進入看板"))?;
                r = self.recognize();
                continue;
            }
            if r.prompt.map(|p| p.0) == Some(Prompt::PressAnyKey) || (r.page == Page::Unknown && r.prompt.is_none()) {
                r = self
                    .press_for(b" ", |c| {
                        let r = c.recognize();
                        if r.prompt.map(|p| p.0) == Some(Prompt::PleaseWait) {
                            return None;
                        }
                        Some(r)
                    })
                    .await
                    .map_err(|e| e.at("略過進板畫面"))?;
                continue;
            }
            break;
        }
        if r.page != Page::ArticleList {
            return Err(Error::NoSuchBoard(board.into()));
        }
        let l = list::parse(&self.lines()).ok_or(Error::Unexpected)?;
        if !l.board.eq_ignore_ascii_case(board) {
            return Err(Error::NoSuchBoard(board.into()));
        }
        Ok(l)
    }

    /// 安全復原到主選單（給上層在畫面卡在進板畫面、水球、殘留提示或未知畫面時自動復原用；
    /// 絕不觸碰編輯器畫面，也不送出任何會寫入或刪除的按鍵）
    pub async fn recover_to_main_menu(&mut self) -> Result<()> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        for step in 0..10 {
            let r = self.recognize();
            if r.page == Page::Editor {
                return Err(Error::NotHere);
            }
            if r.page == Page::MainMenu && r.prompt.is_none() {
                return Ok(());
            }
            if r.prompt.map(|p| p.0) == Some(Prompt::PleaseWait) {
                let deadline = Instant::now() + Duration::from_secs(3);
                let _ = self.settle(self.generation, deadline).await;
                continue;
            }
            let key: &[u8] = match (r.page, r.prompt.map(|p| p.0)) {
                (_, Some(Prompt::PressAnyKey | Prompt::NoMail | Prompt::Overloaded)) => b" ",
                (_, Some(Prompt::SearchInput | Prompt::AddFavorite)) => b"\r",
                (_, Some(_)) => b"\x1b[D",
                (Page::Article, None) => b"q",
                (Page::ArticleList | Page::BoardList | Page::BoardClass | Page::MailBox | Page::MailList, None) => b"\x1b[D",
                (Page::Unknown, None) => if step % 2 == 0 { b" " } else { b"\x1b[D" },
                (Page::MainMenu, None) => return Ok(()),
                (Page::Editor, None) => return Err(Error::NotHere),
            };
            let _ = self.press_quiet(key, Duration::from_millis(600)).await;
        }
        if self.recognize().page == Page::MainMenu && self.recognize().prompt.is_none() {
            Ok(())
        } else {
            Err(Error::Unexpected)
        }
    }

    /// 回到主選單：在看得懂的畫面（文章、列表、看板列表、信箱）一路按 ← 往上一層；其他畫面就停
    async fn to_main_menu(&mut self) -> Result<()> {
        for _ in 0..6 {
            let r = self.recognize();
            if r.prompt.is_some() {
                return Err(Error::NotHere);
            }
            match r.page {
                Page::MainMenu => return Ok(()),
                Page::Article | Page::ArticleList | Page::BoardList | Page::BoardClass | Page::MailBox | Page::MailList => {
                    let from = r.page;
                    self.press_until(b"\x1b[D", |r| r.page != from).await.map_err(|e| e.at("回到主選單"))?;
                }
                _ => return Err(Error::NotHere),
            }
        }
        Err(Error::Unexpected)
    }

    /// 我的最愛：回主選單、按 F 再 Enter，讀完所有頁（PgDn）。之後停在我的最愛的畫面
    pub async fn favorites(&mut self) -> Result<Vec<BoardRow>> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        self.to_main_menu().await?;
        // F 只移動選單游標（畫面可能幾乎不變），Enter 才進入
        self.press_quiet(b"F", Duration::from_secs(2)).await?;
        self.press_until(b"\r", |r| r.page == Page::BoardList).await.map_err(|e| e.at("我的最愛"))?;
        let mut all: Vec<BoardRow> = Vec::new();
        for _ in 0..MAX_PAGES {
            let page = boards::parse(&self.lines()).ok_or(Error::Unexpected)?;
            if !page.favorites {
                return Err(Error::Unexpected);
            }
            let before = all.len();
            let page_count = page.rows.len();
            for row in page.rows {
                if !all.iter().any(|r| r.number == row.number) {
                    all.push(row);
                }
            }
            // 這頁沒滿（高度扣掉 3 列標頭與 1 列底列）或沒有新的：讀完了
            let per_page = self.term.rows().saturating_sub(4);
            if all.len() == before || page_count < per_page {
                break;
            }
            self.press_quiet(b"\x1b[6~", Duration::from_secs(3)).await?;
        }
        for r in &mut all {
            r.cursor = false;
        }
        Ok(all)
    }

    /// 把看板加入我的最愛（mbbsd/fav.c：在我的最愛按 a → 輸入板名 → Enter）。
    /// 已在我的最愛裡就不重複按鍵；回傳更新後的我的最愛列表
    pub async fn add_favorite(&mut self, board: &str) -> Result<Vec<BoardRow>> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        if !board.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) || board.is_empty() {
            return Err(Error::NoSuchBoard(board.into()));
        }
        let favs = self.favorites().await?;
        if favs.iter().any(|r| r.is_board() && r.name.eq_ignore_ascii_case(board)) {
            return Ok(favs);
        }
        // 2026-12-14 PTT2 實測：按 a 後出現「【 增加我的最愛 】／請輸入欲加入的看板名稱(按空白鍵自動搜尋)：」
        self.press_quiet(b"a", Duration::from_secs(3)).await?;
        if self.rules.find_prompt(&self.lines(), Prompt::AddFavorite).is_none() {
            return Err(Error::Unexpected);
        }
        self.press_quiet(board.as_bytes(), Duration::from_secs(3)).await?;
        let prompt_line = self.rules.find_prompt(&self.lines(), Prompt::AddFavorite).map(|i| self.lines()[i].clone()).unwrap_or_default();
        if !prompt_line.to_ascii_lowercase().contains(&board.to_ascii_lowercase()) {
            let erase = vec![0x08u8; 20];
            let _ = self.press_quiet(&erase, Duration::from_secs(2)).await;
            let _ = self.press_until(b"\r", |r| r.page == Page::BoardList && r.prompt.is_none()).await;
            return Err(Error::TextMismatch);
        }
        let r = self
            .press_until(b"\r", |r| (r.page == Page::BoardList && r.prompt.is_none()) || r.prompt.map(|p| p.0) == Some(Prompt::PressAnyKey))
            .await
            .map_err(|e| e.at("加入我的最愛"))?;
        if r.prompt.is_some() {
            let msg = self.message_text();
            self.press_until(b" ", |r| r.page == Page::BoardList && r.prompt.is_none()).await?;
            return Err(Error::FavoriteRefused(msg));
        }
        let updated = self.favorites().await?;
        if !updated.iter().any(|r| r.is_board() && r.name.eq_ignore_ascii_case(board)) {
            return Err(Error::NoSuchBoard(board.into()));
        }
        Ok(updated)
    }

    /// 把看板移出我的最愛（mbbsd/fav.c：在我的最愛跳到該板編號 → 核對游標 → d →「你確定刪除嗎? [N/y]」→ y）。
    /// 不在我的最愛裡就不按鍵；回傳更新後的我的最愛列表
    pub async fn remove_favorite(&mut self, board: &str) -> Result<Vec<BoardRow>> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        if !board.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) || board.is_empty() {
            return Err(Error::NoSuchBoard(board.into()));
        }
        let favs = self.favorites().await?;
        let Some(row) = favs.iter().find(|r| r.is_board() && r.name.eq_ignore_ascii_case(board)) else {
            return Ok(favs);
        };
        let number = row.number;
        // 跳到該看板編號並核對游標就在這個看板上，不符絕不按 d
        let on_row = |lines: &[String]| {
            boards::parse(lines)
                .and_then(|p| p.rows.into_iter().find(|r| r.cursor))
                .is_some_and(|r| r.is_board() && r.name.eq_ignore_ascii_case(board))
        };
        if !on_row(&self.lines()) {
            self.press_quiet(format!("{number}\r").as_bytes(), Duration::from_secs(3)).await?;
        }
        if !on_row(&self.lines()) {
            return Err(Error::Unexpected);
        }
        self.press_quiet(b"d", Duration::from_secs(3)).await?;
        if self.recognize().prompt.map(|p| p.0) != Some(Prompt::ConfirmDelete) {
            return Err(Error::Unexpected);
        }
        let r = self
            .press_until(b"y\r", |r| (r.page == Page::BoardList && r.prompt.is_none()) || r.prompt.map(|p| p.0) == Some(Prompt::PressAnyKey))
            .await
            .map_err(|e| e.at("移出我的最愛"))?;
        if r.prompt.is_some() {
            let msg = self.message_text();
            self.press_until(b" ", |r| r.page == Page::BoardList && r.prompt.is_none()).await?;
            return Err(Error::FavoriteRefused(msg));
        }
        self.favorites().await
    }

    /// 信箱：回主選單、M、Enter 到【私人信件區】、再 Enter 讀信（(R)ead）。
    /// 沒有信時 PTT 顯示「您沒有來信」（2026-12-12 PTT2 實測），回傳空清單。回傳畫面上的一頁（最新的在下面）
    pub async fn mailbox(&mut self) -> Result<Vec<MailItem>> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        self.leave_article().await?;
        if self.recognize().page != Page::MailList {
            self.to_main_menu().await?;
            self.press_quiet(b"M", Duration::from_secs(2)).await?;
            self.press_until(b"\r", |r| r.page == Page::MailBox).await.map_err(|e| e.at("信箱"))?;
            let r = self
                .press_until(b"\r", |r| r.page == Page::MailList || r.prompt.map(|p| p.0) == Some(Prompt::NoMail))
                .await
                .map_err(|e| e.at("讀信"))?;
            if r.page != Page::MailList {
                self.press_until(b" ", |r| r.page == Page::MailBox && r.prompt.is_none()).await?;
                return Ok(Vec::new());
            }
        }
        mail::parse(&self.lines()).ok_or(Error::Unexpected)
    }

    /// 讀第 `number` 封信（讀信和讀文章是同一個閱讀器），讀完回到信件列表
    pub async fn read_mail(&mut self, number: u32) -> Result<Article> {
        self.leave_article().await?;
        if self.recognize().page != Page::MailList && self.mailbox().await?.is_empty() {
            return Err(Error::Unexpected);
        }
        self.goto_number(number).await?;
        self.read_at_cursor().await
    }

    /// 把游標移到第 `number` 篇：已經在那裡就不動（PTT 不會重畫）；移完確認游標真的到了
    async fn goto_number(&mut self, number: u32) -> Result<()> {
        if self.cursor_number() != Some(number) {
            self.press_quiet(format!("{number}\r").as_bytes(), Duration::from_secs(3)).await?;
            if self.cursor_number() != Some(number) {
                return Err(Error::Unexpected);
            }
        }
        Ok(())
    }

    /// 列表往前翻：跳到第 `before - 1` 篇，回傳那一頁的列表（呼叫端自己合併、去重）
    pub async fn older(&mut self, before: u32) -> Result<ArticleList> {
        self.leave_article().await?;
        self.leave_search().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        if before <= 1 {
            let board = list::parse(&self.lines()).map(|l| l.board).unwrap_or_default();
            return Ok(ArticleList { board, items: vec![] });
        }
        self.goto_number(before - 1).await?;
        list::parse(&self.lines()).ok_or(Error::Unexpected)
    }

    /// 打開目前看板的第 `number` 篇，讀完所有頁，回到列表，回傳組合好的文章
    pub async fn read_article(&mut self, number: u32) -> Result<Article> {
        self.read_article_with(number, |_, _| {}).await
    }

    /// 同 `read_article`，但在翻頁途中會把已讀到的內容（第 1 頁、中間進度）透過 `on_progress` 先送出來
    pub async fn read_article_with(&mut self, number: u32, on_progress: impl FnMut(Article, bool)) -> Result<Article> {
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_number(number).await?;
        self.read_at_cursor_with(on_progress).await
    }

    /// 現在是不是在搜尋模式（列表第一列是「系列《板名》」）
    pub fn searching(&self) -> bool {
        self.recognize().page == Page::ArticleList && list::searching(&self.lines())
    }

    /// 回到看板的完整列表：開著文章先關掉，在搜尋結果裡就離開搜尋。
    /// 之後用編號（Target::Number）指的就是完整列表的編號
    pub async fn back_to_full_list(&mut self) -> Result<()> {
        self.leave_article().await?;
        self.leave_search().await
    }

    /// 離開搜尋模式：搜尋模式下按 ← 回到完整列表（一般列表的 ← 會離開看板，所以只在搜尋模式按）
    async fn leave_search(&mut self) -> Result<()> {
        for _ in 0..3 {
            if !self.searching() {
                return Ok(());
            }
            self.press_until(b"\x1b[D", |r| r.page != Page::ArticleList || r.prompt.is_none()).await.map_err(|e| e.at("離開搜尋"))?;
        }
        if self.searching() { Err(Error::Unexpected) } else { Ok(()) }
    }

    /// 把游標移到要操作的那篇
    async fn goto_target(&mut self, target: &Target) -> Result<()> {
        match target {
            Target::Number(_) if self.searching() => Err(Error::SearchMode),
            Target::Number(n) => self.goto_number(*n).await,
            Target::Pinned(t) => {
                self.leave_search().await?;
                self.goto_pinned(t).await
            }
            Target::Aid(aid) => self.goto_aid(aid).await,
        }
    }

    /// 用文章代碼把游標移到那篇（mbbsd/read.c：# →「搜尋文章代碼(AID): #」）。
    /// 搜尋模式下不能用，先離開。PTT 會記錄這種查詢的頻率（太頻繁會被當成爬蟲），所以只在需要時用
    async fn goto_aid(&mut self, aid: &str) -> Result<()> {
        if !crate::aid::is_aid(aid) {
            return Err(Error::NoSuchArticle(format!("「{aid}」不是文章代碼")));
        }
        self.leave_article().await?;
        self.leave_search().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.press_quiet(b"#", Duration::from_secs(3)).await?;
        if self.rules.find_prompt(&self.lines(), Prompt::SearchInput).is_none() {
            return Err(Error::Unexpected);
        }
        self.press_quiet(aid.as_bytes(), Duration::from_secs(3)).await?;
        if !self.search_input_shows(aid) {
            return Err(self.cancel_search_input().await);
        }
        let r = self
            .press_until(b"\r", |r| (r.page == Page::ArticleList && r.prompt.is_none()) || r.prompt.map(|p| p.0) == Some(Prompt::PressAnyKey))
            .await
            .map_err(|e| e.at("搜尋文章代碼"))?;
        if r.prompt.is_some() {
            let msg = self.message_text();
            self.close_messages().await?;
            return Err(Error::NoSuchArticle(msg));
        }
        if list::parse(&self.lines()).and_then(|l| l.cursor().cloned()).is_none() {
            return Err(Error::Unexpected);
        }
        Ok(())
    }

    /// 用文章代碼打開文章（搜尋「文章代碼」、從搜尋結果重新打開）
    pub async fn read_aid(&mut self, aid: &str) -> Result<Article> {
        self.read_aid_with(aid, |_, _| {}).await
    }

    pub async fn read_aid_with(&mut self, aid: &str, on_progress: impl FnMut(Article, bool)) -> Result<Article> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        self.goto_aid(aid).await?;
        self.read_at_cursor_with(on_progress).await
    }

    /// 看板內搜尋，回傳搜尋結果的列表（第一列變成「系列《板名》」，PTT 停在搜尋模式）。
    /// 找不到時回傳空列表（PTT 回到一般列表）。每次都從完整列表開始搜（不疊加條件）。
    /// 搜尋結果的編號只在搜尋模式下有意義：要操作某篇時用 `Target::Aid`
    pub async fn search(&mut self, query: &Search) -> Result<ArticleList> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        let (key, text): (&[u8], String) = match query {
            Search::Title(t) => {
                let t = t.trim();
                if t.is_empty() || t.chars().any(char::is_control) || !big5_ok(t) || cols_of(t) > 40 {
                    return Err(Error::BadText("標題關鍵字不能空白、太長或有 PTT 不支援的字".into()));
                }
                (b"/", t.to_string())
            }
            Search::Author(a) => (b"a", check_user_id(a)?),
            Search::Pushes(n) if (-100..=100).contains(n) => (b"Z", n.to_string()),
            Search::Pushes(_) => return Err(Error::BadText("推文數要在 -100 到 100 之間".into())),
        };
        self.leave_article().await?;
        self.leave_search().await?;
        let board = match list::parse(&self.lines()) {
            Some(l) if self.recognize().page == Page::ArticleList => l.board,
            _ => return Err(Error::Unexpected),
        };
        self.press_quiet(key, Duration::from_secs(3)).await?;
        if self.rules.find_prompt(&self.lines(), Prompt::SearchInput).is_none() {
            return Err(Error::Unexpected);
        }
        self.press_quiet(text.as_bytes(), Duration::from_secs(3)).await?;
        if !self.search_input_shows(&text) {
            return Err(self.cancel_search_input().await);
        }
        let r = self
            .press_until(b"\r", |r| (r.page == Page::ArticleList && r.prompt.is_none()) || r.prompt.map(|p| p.0) == Some(Prompt::PressAnyKey))
            .await
            .map_err(|e| e.at("搜尋"))?;
        if r.prompt.is_some() {
            let msg = self.message_text();
            self.close_messages().await?;
            if msg.contains("找不到符合") {
                return Ok(ArticleList { board, items: vec![] });
            }
            return Err(Error::SearchFailed(msg));
        }
        list::parse(&self.lines()).ok_or(Error::Unexpected)
    }

    /// 搜尋的輸入列上看得到打的字
    fn search_input_shows(&self, text: &str) -> bool {
        let lines = self.lines();
        self.rules.find_prompt(&lines, Prompt::SearchInput).is_some_and(|i| lines[i].contains(text))
    }

    /// 輸入列上不是要打的字：刪掉，空白按 Enter（= 取消，不搜尋）
    async fn cancel_search_input(&mut self) -> Error {
        if let Err(e) = self.press_quiet(&[0x08u8; 48], Duration::from_secs(2)).await {
            return e;
        }
        match self.press_until(b"\r", |r| r.page == Page::ArticleList && r.prompt.is_none()).await {
            Ok(_) => Error::TextMismatch,
            Err(e) => e,
        }
    }

    /// 最下面那個「按任意鍵繼續」訊息的文字
    fn message_text(&self) -> String {
        let lines = self.lines();
        // 訊息可能在提示列上方（例如「找不到這個文章代碼…」在倒數第二列，按任意鍵在最後一列）
        let start = lines.len().saturating_sub(3);
        let text: Vec<String> = lines[start..]
            .iter()
            .map(|l| l.replace("請按任意鍵繼續", "").replace("按任意鍵繼續", ""))
            .map(|l| l.trim_matches(|c: char| c.is_whitespace() || "[]【】★◆▲:：".contains(c)).to_string())
            .filter(|l| !l.is_empty())
            .collect();
        text.join(" ")
    }

    /// 打開置底文章（沒有編號）：按 $ 到列表最底（置底都在那裡），往上找標題相符的那一列
    pub async fn read_pinned(&mut self, title: &str) -> Result<Article> {
        self.read_pinned_with(title, |_, _| {}).await
    }

    pub async fn read_pinned_with(&mut self, title: &str, on_progress: impl FnMut(Article, bool)) -> Result<Article> {
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_pinned(title).await?;
        self.read_at_cursor_with(on_progress).await
    }

    /// 把游標移到標題相符的置底文章
    async fn goto_pinned(&mut self, title: &str) -> Result<()> {
        self.press_quiet(b"$", Duration::from_secs(3)).await?;
        for _ in 0..12 {
            let cur = list::parse(&self.lines()).and_then(|l| l.cursor().cloned());
            match cur {
                Some(c) if c.pinned && c.title == title => return Ok(()),
                // 已經離開置底區還沒找到：沒有這篇
                Some(c) if !c.pinned => return Err(Error::Unexpected),
                Some(_) => self.press_quiet(b"\x1b[A", Duration::from_secs(3)).await?,
                None => return Err(Error::Unexpected),
            }
        }
        Err(Error::Unexpected)
    }

    /// 推文。只在使用者明確按下送出後呼叫。流程（mbbsd/bbs.c comment()）：
    /// 列表上按 X →（選推／噓／→）→ 輸入列打字、Enter →「確定」→ y。
    /// 送出前比對 PTT 收到的內容；PTT 把推／噓改成 → 時取消。任何不認得的畫面都停下來。
    pub async fn push(&mut self, target: &Target, kind: PushKind, text: &str) -> Result<()> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        let user = self.user.clone().unwrap_or_default();
        check_push_text(&user, text)?;
        let text = text.trim();
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_target(target).await?;
        let mut chose = false;
        let mut step = self.press_for(b"X", Client::push_step).await.map_err(|e| e.at("推文"))?;
        for _ in 0..6 {
            step = match step {
                Step::Message(m) => return Err(self.dismiss(m).await),
                Step::Force => {
                    self.press_for(b"n\r", |c| (Client::push_step(c)? == Step::List).then_some(())).await?;
                    return Err(Error::PushRefused("此板目前禁止推文".into()));
                }
                Step::Angel => self.press_for(b"n\r", |c| Client::push_step(c).filter(|s| *s != Step::Angel)).await?,
                Step::Choose(line) => {
                    if kind == PushKind::Boo && !line.contains("2.") {
                        self.press_for(b"3", |c| matches!(Client::push_step(c)?, Step::Input(_)).then_some(())).await?;
                        self.cancel_input().await?;
                        return Err(Error::BooNotAllowed);
                    }
                    chose = true;
                    let key: &[u8] = match kind {
                        PushKind::Push => b"1",
                        PushKind::Boo => b"2",
                        PushKind::Arrow => b"3",
                    };
                    // 畫面還停在選項時繼續等
                    self.press_for(key, |c| Client::push_step(c).filter(|s| !matches!(s, Step::Choose(_)))).await?
                }
                Step::Input(shown) => {
                    // PTT 實際用的種類和要的不同（舊版看得出來），或新版沒讓我們選：取消
                    let wrong = match shown {
                        Some(k) => k != kind,
                        None => kind != PushKind::Arrow && !chose,
                    };
                    if wrong {
                        let why = self.arrow_reason();
                        self.cancel_input().await?;
                        return Err(if kind == PushKind::Boo && chose { Error::BooNotAllowed } else { Error::ArrowOnly(why) });
                    }
                    // 字還在回顯時（輸入列）繼續等，直到出現確認
                    let typed = self
                        .press_for(format!("{text}\r").as_bytes(), |c| Client::push_step(c).filter(|s| !matches!(s, Step::Input(_))))
                        .await
                        .map_err(|e| e.at("輸入推文"))?;
                    return self.confirm(typed, text).await;
                }
                _ => return Err(Error::Unexpected),
            };
        }
        Err(Error::Unexpected)
    }

    /// 評分（PTT2：列表上按 %）。流程（mbbsd/bbs.c vote_post_prompt()）：
    /// 「您覺得這篇文章 1.值得推薦(推) 2.不喜歡(噓) 0.取消評分」按數字就生效（沒有確認，但可以取消）→ PTT 的結果訊息。
    /// 在沒有評分的站（ptt.cc），% 是一般推文：看不到「取消評分」就照推文的方式取消，不按數字。回傳 PTT 的結果訊息
    pub async fn rate(&mut self, target: &Target, rating: Rating) -> Result<String> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_target(target).await?;
        match self.press_for(b"%", Client::push_step).await.map_err(|e| e.at("評分"))? {
            Step::Choose(line) if line.contains("取消評分") => {
                let key: &[u8] = match rating {
                    Rating::Up => b"1",
                    Rating::Down => b"2",
                    Rating::Clear => b"0",
                };
                if rating == Rating::Down && !line.contains("2.") {
                    // 不能噓：按 0 以外的非選項鍵會直接取消（vote_post_prompt 對其他鍵 return）
                    self.press_for(b"q", |c| (Client::push_step(c)? == Step::List).then_some(())).await?;
                    return Err(Error::BooNotAllowed);
                }
                match self.press_for(key, |c| Client::push_step(c).filter(|s| !matches!(s, Step::Choose(_)))).await? {
                    Step::Message(m) => {
                        let ok = ["已推", "已噓", "已取消評分", "已評分過"].iter().any(|w| m.contains(w));
                        self.press_until(b" ", |r| r.page == Page::ArticleList && r.prompt.is_none()).await?;
                        if ok { Ok(m) } else { Err(Error::RateRefused(m)) }
                    }
                    _ => Err(Error::Unexpected),
                }
            }
            // ptt.cc 等沒有評分的站：% 是推文。選 → 再在輸入列空白 Enter 取消
            Step::Choose(_) => {
                self.press_for(b"3", |c| matches!(Client::push_step(c)?, Step::Input(_)).then_some(())).await?;
                self.cancel_input().await?;
                Err(Error::NoRating)
            }
            Step::Input(_) => {
                self.cancel_input().await?;
                Err(Error::NoRating)
            }
            Step::Message(m) => match self.dismiss(m).await {
                Error::PushRefused(m) => Err(Error::RateRefused(m)),
                e => Err(e),
            },
            _ => Err(Error::Unexpected),
        }
    }

    /// 開發用：看推文會出現哪些畫面。按 X、（有選項時選 →）、在輸入列按空白 Enter 取消；
    /// 不打任何字，所以不會送出。回傳途中每個畫面
    pub async fn look_at_push(&mut self, target: &Target) -> Result<Vec<Vec<String>>> {
        self.leave_article().await?;
        if !self.logged_in || self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_target(target).await?;
        let mut seen = Vec::new();
        let mut step = self.press_for(b"X", Client::push_step).await?;
        seen.push(self.screen());
        if let Step::Choose(_) = step {
            step = self.press_for(b"3", |c| Client::push_step(c).filter(|s| !matches!(s, Step::Choose(_)))).await?;
            seen.push(self.screen());
        }
        match step {
            Step::Input(_) => self.cancel_input().await?,
            Step::Message(m) => {
                let _ = self.dismiss(m).await;
            }
            _ => return Err(Error::Unexpected),
        }
        seen.push(self.screen());
        Ok(seen)
    }

    /// 打完字之後：比對 PTT 收到的內容，相同才按 y
    async fn confirm(&mut self, step: Step, text: &str) -> Result<()> {
        match step {
            Step::Confirm => {
                let lines = self.lines();
                let start = lines.len().saturating_sub(3);
                let ok = lines[start..].iter().any(|l| l.contains(text));
                if !ok {
                    self.press_for(b"n\r", |c| matches!(Client::push_step(c)?, Step::List | Step::Message(_)).then_some(())).await?;
                    return Err(Error::TextMismatch);
                }
                let done = |c: &Client| Client::push_step(c).filter(|s| matches!(s, Step::List | Step::Message(_)));
                match self.press_for(b"y\r", done).await.map_err(|e| e.at("送出推文"))? {
                    Step::Message(m) => Err(self.dismiss(m).await),
                    _ => Ok(()),
                }
            }
            // 太長，新版留言框自動換成多行模式：放棄
            Step::Area => {
                let s = self.press_for(b"\x03", |c| Client::push_step(c).filter(|s| *s != Step::Area)).await?;
                if s == Step::GiveUp {
                    self.press_for(b"y\r", |c| (Client::push_step(c)? == Step::List).then_some(())).await?;
                }
                Err(Error::TextMismatch)
            }
            Step::Message(m) => Err(self.dismiss(m).await),
            _ => Err(Error::Unexpected),
        }
    }

    /// 在輸入列直接按 Enter（沒有內容）＝取消
    async fn cancel_input(&mut self) -> Result<()> {
        self.press_for(b"\r", |c| (Client::push_step(c)? == Step::List).then_some(())).await.map_err(|e| e.at("取消推文"))
    }

    /// 關掉 PTT 的訊息，回傳對應的錯誤
    async fn dismiss(&mut self, msg: String) -> Error {
        match self.press_until(b" ", |r| r.page == Page::ArticleList && r.prompt.is_none()).await {
            Ok(_) => Error::PushRefused(msg),
            Err(e) => e,
        }
    }

    /// 為什麼只能用 →（畫面上的說明）
    fn arrow_reason(&self) -> String {
        let lines = self.lines();
        match self.rules.find_prompt(&lines, Prompt::ArrowOnly) {
            Some(i) => lines[i].trim().trim_end_matches(['，', ',']).to_string(),
            // 新版（PTT2 2026-12 實測：列表下方是「(X)留言 (%)評分」）：留言不分推噓，推／噓改用評分
            None => "這個站的留言不分推、噓".into(),
        }
    }

    /// 舊版輸入列「推 帳號: 」：回傳這次的種類
    fn classic_input(&self, bottom: &str) -> Option<PushKind> {
        let user = self.user.as_deref()?;
        let t = bottom.trim_start();
        [PushKind::Push, PushKind::Boo, PushKind::Arrow].into_iter().find(|k| {
            t.strip_prefix(k.mark()).map(str::trim_start).is_some_and(|rest| {
                rest.get(..user.len()).is_some_and(|u| u.eq_ignore_ascii_case(user)) && rest[user.len()..].trim_start().starts_with(':')
            })
        })
    }

    /// 推文流程走到哪一步；認不出來（還在畫）就是 None
    fn push_step(&self) -> Option<Step> {
        let r = self.recognize();
        let lines = self.lines();
        let row = |i: usize| lines[i].trim().to_string();
        match r.prompt {
            Some((Prompt::ConfirmSend, _)) => return Some(Step::Confirm),
            Some((Prompt::GiveUp, _)) => return Some(Step::GiveUp),
            Some((Prompt::PressAnyKey, i)) => {
                let m = row(i).replace("請按任意鍵繼續", "").replace("按任意鍵繼續", "");
                return Some(Step::Message(m.trim_matches(|c: char| c.is_whitespace() || "[]【】★◆▲:：".contains(c)).to_string()));
            }
            Some((Prompt::Push, i)) => return Some(Step::Choose(row(i))),
            Some((Prompt::ForceComment, _)) => return Some(Step::Force),
            Some((Prompt::AngelAnonymous, _)) => return Some(Step::Angel),
            Some((Prompt::CommentArea, _)) => return Some(Step::Area),
            Some((Prompt::CommentInput, _)) => return Some(Step::Input(None)),
            _ => {}
        }
        if let Some(k) = self.classic_input(lines.last().map(String::as_str).unwrap_or("")) {
            return Some(Step::Input(Some(k)));
        }
        (r.page == Page::ArticleList && r.prompt.is_none()).then_some(Step::List)
    }

    /// 發文。只在使用者明確按下送出後呼叫。流程（mbbsd/bbs.c do_post_article()、edit.c write_file()）：
    /// 列表上按 Ctrl-P → 類別按 Enter（不選；分類寫在標題裡）→ 打標題、核對畫面、Enter → 編輯器打內文、
    /// 核對畫面上最後幾行 → Ctrl-X → 存檔（s）→ 簽名檔選 0 →「順利貼出佈告」。
    /// 存檔前任何一步不對就放棄（a），PTT 不會存入任何東西。回傳發出的文章編號（列表上找得到時）
    pub async fn post(&mut self, board: &str, title: &str, body: &str) -> Result<Option<u32>> {
        let title = check_title(title)?;
        let lines = prepare_body(body)?;
        self.leave_article().await?;
        self.leave_search().await?;
        let here = self.recognize().page == Page::ArticleList && list::parse(&self.lines()).is_some_and(|l| l.board.eq_ignore_ascii_case(board));
        if !here {
            self.enter_board(board).await?;
        }
        let step = self.press_for(b"\x10", Client::post_step).await.map_err(|e| e.at("發文"))?;
        let step = match step {
            PostStep::Category => self.press_for(b"\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Category)).await?,
            PostStep::Message(m) => return Err(self.dismiss_post(m).await),
            _ => return Err(Error::Unexpected),
        };
        if step != PostStep::Title {
            return match step {
                PostStep::Message(m) => Err(self.dismiss_post(m).await),
                _ => Err(Error::Unexpected),
            };
        }
        // 打標題但先不按 Enter：核對畫面上的標題列；不符也要先按 Enter 才能離開這一步，之後在編輯器放棄
        self.press_quiet(title.as_bytes(), Duration::from_secs(3)).await?;
        let shown = self.lines().iter().any(|l| l.trim_start().starts_with("標題：") && l.contains(&title));
        let step = self.press_for(b"\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Title)).await.map_err(|e| e.at("輸入標題"))?;
        if !shown {
            match step {
                PostStep::Editor => self.abort_editor().await?,
                PostStep::Message(_) => {
                    self.press_until(b" ", |r| r.page == Page::ArticleList && r.prompt.is_none()).await?;
                }
                _ => {}
            }
            return Err(Error::TextMismatch);
        }
        if step != PostStep::Editor {
            return match step {
                PostStep::Message(m) => Err(self.dismiss_post(m).await),
                _ => Err(Error::Unexpected),
            };
        }
        self.write_and_save(&lines).await?;
        // 找剛發的文章：列表上自己發的、標題相同的最新一篇
        let user = self.user.clone().unwrap_or_default();
        Ok(list::parse(&self.lines())
            .and_then(|l| l.items.iter().filter(|i| !i.pinned && i.author.eq_ignore_ascii_case(&user) && i.title == title).filter_map(|i| i.number).max()))
    }

    /// 修改自己的文章內文（保留檔頭、簽名分隔線 `--`、發信站與推文）。只在使用者明確按下送出後呼叫。
    /// 流程（mbbsd/bbs.c edit_post()）：核對游標上是自己的文章 → E →（若有自己的留言選「1 文章內文」）→
    /// 編輯器跳過檔頭 → 刪掉舊內文（停在 `--`／`※ 發信站:`／推文前）→ 打新內文、核對 → Ctrl-X → s 存檔。
    /// 任何一步不符或遇到需扣稿費提示就放棄，不損壞原文
    pub async fn edit_article(&mut self, target: &Target, body: &str) -> Result<()> {
        let lines = prepare_body(body)?;
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        let user = self.user.clone().ok_or(Error::NotLoggedIn)?;
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_target(target).await?;
        // 核對游標就在自己的未刪文章上，避免誤改別人的文或進錯畫面
        let cur = list::parse(&self.lines()).and_then(|l| l.cursor().cloned()).ok_or(Error::Unexpected)?;
        if cur.deleted() || !cur.author.eq_ignore_ascii_case(&user) {
            return Err(Error::EditRefused("只能修改自己的文章".into()));
        }
        self.press_quiet(b"E", Duration::from_secs(3)).await?;
        let mut step = match Client::post_step(self) {
            Some(PostStep::List) => return Err(Error::EditRefused("PTT 沒有讓這個帳號修改這篇文章".into())),
            Some(s) => s,
            None => return Err(Error::Unexpected),
        };
        if step == PostStep::EditChoice {
            step = self
                .press_for(b"1\r", |c| Client::post_step(c).filter(|s| *s != PostStep::EditChoice))
                .await
                .map_err(|e| e.at("選擇修改文章"))?;
        }
        match step {
            PostStep::Editor => {}
            PostStep::Message(m) => {
                self.close_messages().await?;
                return Err(Error::EditRefused(m));
            }
            PostStep::List => return Err(Error::EditRefused("PTT 沒有讓這個帳號修改這篇文章".into())),
            _ => return Err(Error::Unexpected),
        }
        // 編輯器一開始停在檔頭（作者／標題／時間 + 空行）：核對後才往下移
        let head = self.lines();
        let has_header = head.first().is_some_and(|l| l.trim_start().starts_with("作者"))
            && head.get(1).is_some_and(|l| l.trim_start().starts_with("標題"))
            && head.get(2).is_some_and(|l| l.trim_start().starts_with("時間"));
        if !has_header {
            self.abort_editor().await?;
            return Err(Error::Unexpected);
        }
        let body_start = if head.get(3).is_some_and(|l| l.trim().is_empty()) { 4 } else { 3 };
        while self.term.cursor().0 < body_start {
            self.press_quiet(b"\x1b[B", Duration::from_secs(2)).await?;
            if self.recognize().page != Page::Editor {
                return Err(Error::Unexpected);
            }
        }
        // 刪掉舊內文：停在 `--`、發信站／編輯紀錄、推文，或檔尾空白處
        let rows = self.term.rows();
        let mut reached_footer = false;
        for _ in 0..(POST_MAX_LINES + 50) {
            let r = self.term.cursor().0;
            if r >= rows - 1 {
                break;
            }
            let screen = self.lines();
            if is_edit_footer(&screen[r]) || screen[r..rows - 1].iter().all(|l| l.trim().is_empty()) {
                reached_footer = true;
                break;
            }
            self.press_quiet(b"\x19", Duration::from_secs(2)).await?;
            if self.recognize().page != Page::Editor {
                return Err(Error::Unexpected);
            }
        }
        if !reached_footer {
            self.abort_editor().await?;
            return Err(Error::EditRefused("原文章太長，請改用終端機模式修改".into()));
        }
        // 在游標位置（`--`／發信站上方）逐行插入新內文
        for line in &lines {
            let keys = format!("{line}\r");
            self.press_quiet(keys.as_bytes(), Duration::from_secs(2)).await?;
        }
        if !self.editor_shows_tail(&lines) {
            self.abort_editor().await?;
            return Err(Error::TextMismatch);
        }
        let step = self.press_for(b"\x18", |c| Client::post_step(c).filter(|s| *s != PostStep::Editor)).await.map_err(|e| e.at("存檔"))?;
        if step != PostStep::Save {
            return Err(Error::Unexpected);
        }
        let step = self
            .press_for(b"s\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Save))
            .await
            .map_err(|e| e.at("儲存修改"))?;
        match step {
            PostStep::List => Ok(()),
            PostStep::EditTitleFee(line) => {
                let _ = self.press_for(b"n\r", |c| Client::post_step(c).filter(|s| !matches!(s, PostStep::EditTitleFee(_)))).await;
                let _ = self.close_messages().await;
                Err(Error::EditRefused(format!(
                    "{}（App 不會自動扣稿費，已取消）",
                    line.trim_end_matches(|c: char| c.is_whitespace() || "[]()yYnN/？?:：".contains(c))
                )))
            }
            PostStep::Message(m) => {
                self.close_messages().await?;
                Err(Error::EditRefused(m))
            }
            _ => Err(Error::Unexpected),
        }
    }

    /// 刪除自己的文章（mbbsd/bbs.c del_post()）。只在使用者明確確認後呼叫。
    /// 核對游標上是自己的文章 → d →「請確定移除」→ y。遇到需付清潔費或禁止自刪一律拒絕並取消
    pub async fn delete_article(&mut self, target: &Target) -> Result<()> {
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        let user = self.user.clone().ok_or(Error::NotLoggedIn)?;
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_target(target).await?;
        let cur = list::parse(&self.lines()).and_then(|l| l.cursor().cloned()).ok_or(Error::Unexpected)?;
        if cur.deleted() || !cur.author.eq_ignore_ascii_case(&user) {
            return Err(Error::DeleteRefused("只能刪除自己的文章".into()));
        }
        self.press_quiet(b"d", Duration::from_secs(3)).await?;
        match self.recognize().prompt {
            None if self.recognize().page == Page::ArticleList => {
                return Err(Error::DeleteRefused("PTT 沒有讓這個帳號刪除這篇文章".into()));
            }
            Some((Prompt::DeleteFee, i)) => {
                let line = self.lines()[i].trim().to_string();
                self.decline_delete_fee(&line).await?;
                return Err(Error::DeleteRefused(format!("{line}（App 不會自動付清潔費，已取消）")));
            }
            Some((Prompt::PressAnyKey, _)) => {
                let msg = self.message_text();
                self.close_messages().await?;
                return Err(Error::DeleteRefused(msg));
            }
            Some((Prompt::ConfirmDelete, _)) => {}
            _ => return Err(Error::Unexpected),
        }
        let r = self
            .press_until(b"y\r", |r| {
                (r.page == Page::ArticleList && r.prompt.is_none())
                    || matches!(r.prompt.map(|p| p.0), Some(Prompt::DeleteFee | Prompt::PressAnyKey))
            })
            .await
            .map_err(|e| e.at("刪除文章"))?;
        match r.prompt {
            None => Ok(()),
            Some((Prompt::DeleteFee, i)) => {
                let line = self.lines()[i].trim().to_string();
                self.decline_delete_fee(&line).await?;
                Err(Error::DeleteRefused(format!("{line}（App 不會自動付清潔費，已取消）")))
            }
            Some((Prompt::PressAnyKey, _)) => {
                let msg = self.message_text();
                self.close_messages().await?;
                Err(Error::DeleteRefused(msg))
            }
            _ => Err(Error::Unexpected),
        }
    }

    async fn decline_delete_fee(&mut self, line: &str) -> Result<()> {
        if line.contains("[y/N]") || line.contains("[Y/n]") || line.contains("(Y/N)") || line.contains("[N]") || line.contains("[n]") {
            let _ = self.press_until(b"n\r", |r| at_rest(r) || r.prompt.map(|p| p.0) == Some(Prompt::PressAnyKey)).await;
        }
        self.close_messages().await
    }

    /// 回文到看板（不引用原文、用原標題）。只在使用者明確按下送出後呼叫。流程（mbbsd/bbs.c do_generalboardreply()）：
    /// 列表上按 y →「回應至 (F)看板」選 f →「採用原標題」y →「要引用原文嗎」n → 編輯器（同發文：核對後才存檔）。
    /// 回傳發出的文章編號（列表上找得到時）
    pub async fn reply(&mut self, target: &Target, body: &str) -> Result<Option<u32>> {
        let lines = prepare_body(body)?;
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        self.leave_article().await?;
        if self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        self.goto_target(target).await?;
        // 沒有發文也沒有寄信權限時，PTT 對 y 完全沒有反應（2026-12-12 PTT2 實測；mbbsd/bbs.c 直接 return）
        self.press_quiet(b"y", Duration::from_secs(3)).await?;
        let mut step = match Client::post_step(self) {
            Some(PostStep::List) => return Err(Error::PostRefused("PTT 沒有讓這個帳號回文（可能沒有發文權限）".into())),
            Some(s) => s,
            None => return Err(Error::Unexpected),
        };
        for _ in 0..6 {
            step = match step {
                PostStep::ReplyTo(line) if line.contains("無法回應") => {
                    self.press_for(b"q\r", |c| Client::post_step(c).filter(|s| *s == PostStep::List)).await?;
                    return Err(Error::PostRefused("無法回應至看板".into()));
                }
                PostStep::ReplyTo(_) => self.press_for(b"f\r", |c| Client::post_step(c).filter(|s| !matches!(s, PostStep::ReplyTo(_)))).await?,
                PostStep::KeepTitle => self.press_for(b"y\r", |c| Client::post_step(c).filter(|s| *s != PostStep::KeepTitle)).await?,
                PostStep::Quote => self.press_for(b"n\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Quote)).await?,
                PostStep::Message(m) => return Err(self.dismiss_post(m).await),
                PostStep::Editor => {
                    self.write_and_save(&lines).await?;
                    let user = self.user.clone().unwrap_or_default();
                    return Ok(list::parse(&self.lines())
                        .and_then(|l| l.items.iter().filter(|i| !i.pinned && i.author.eq_ignore_ascii_case(&user)).filter_map(|i| i.number).max()));
                }
                _ => return Err(Error::Unexpected),
            };
        }
        Err(Error::Unexpected)
    }

    /// 寄站內信。只在使用者明確按下送出後呼叫。流程（mbbsd/mail.c m_send()、mail_ui_send()、hold_mail_prompt()）：
    /// 主選單 M → Enter 到【私人信件區】→ S 把游標移到 (S)end 站內寄信 → Enter →
    /// 打收件人、核對、Enter → 打主題、核對、Enter → 編輯器（同發文：核對後才存檔）→
    /// 「是否自存底稿」照帳號的預設（Enter）→「信件已寄出」。
    /// 今日免費額度用完、要付 Ptt 幣時回答 N（App 不替使用者花錢）。存檔前任何一步不對就放棄，不會寄出
    pub async fn send_mail(&mut self, to: &str, title: &str, body: &str) -> Result<()> {
        let to = check_user_id(to)?;
        let title = check_title(title)?;
        let lines = prepare_body(body)?;
        if !self.logged_in {
            return Err(Error::NotLoggedIn);
        }
        self.leave_article().await?;
        if self.recognize().page != Page::MailBox {
            self.to_main_menu().await?;
            self.press_quiet(b"M", Duration::from_secs(2)).await?;
            self.press_until(b"\r", |r| r.page == Page::MailBox).await.map_err(|e| e.at("信箱"))?;
        }
        // 沒有寄信權限的帳號，選單裡根本沒有 (S)end（2026-12-12 PTT2 實測只有 (R)ead）。
        // 游標不在 (S)end 上就不按 Enter，免得打開別的功能
        if !self.lines().iter().any(|l| is_send_item(l)) {
            return Err(Error::MailRefused("這個帳號還不能寄信（PTT 的信箱選單裡沒有「站內寄信」）".into()));
        }
        self.press_quiet(b"S", Duration::from_secs(2)).await?;
        if !self.lines().iter().any(|l| is_send_item(l) && cursor_on(l)) {
            return Err(Error::Unexpected);
        }
        let step = self
            .press_for(b"\r", |c| Client::post_step(c).filter(|s| *s != PostStep::List))
            .await
            .map_err(|e| e.at("寄信"))?;
        match step {
            PostStep::Recipient => {}
            PostStep::Message(m) => return Err(self.dismiss_mail(m).await),
            _ => return Err(Error::Unexpected),
        }
        // 收件人：打完先核對畫面上的代號，Enter 之後再核對一次（PTT 會自動補完帳號，不能讓它補成別人）
        self.press_quiet(to.as_bytes(), Duration::from_secs(3)).await?;
        if !self.shows_recipient(&to) {
            return Err(self.cancel_recipient().await);
        }
        let step = self
            .press_for(b"\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Recipient))
            .await
            .map_err(|e| e.at("輸入收件人"))?;
        match step {
            PostStep::MailTitle if self.shows_recipient(&to) => {}
            // 補完成別的帳號：主題留空 → 編輯器放棄
            PostStep::MailTitle => {
                self.press_for(b"\r", |c| Client::post_step(c).filter(|s| *s == PostStep::Editor)).await?;
                self.abort_editor().await?;
                return Err(Error::TextMismatch);
            }
            PostStep::Quota(line) => {
                self.press_for(b"n\r", |c| Client::post_step(c).filter(|s| !matches!(s, PostStep::Quota(_)))).await?;
                self.close_messages().await?;
                return Err(Error::MailRefused(format!("{}（App 不會替你付 Ptt 幣，已取消）", line.trim_end_matches(|c: char| c.is_whitespace() || "[]yN/？?".contains(c)))));
            }
            PostStep::Message(m) => return Err(self.dismiss_mail(m).await),
            // 代號不存在時 PTT 直接清掉、回到選單
            PostStep::List => return Err(Error::MailRefused(format!("PTT 上沒有 {to} 這個帳號"))),
            _ => return Err(Error::Unexpected),
        }
        // 主題：同發文的標題，打完核對再 Enter
        self.press_quiet(title.as_bytes(), Duration::from_secs(3)).await?;
        let shown = self.lines().iter().any(|l| l.trim_start().starts_with("主題：") && l.contains(&title));
        let step = self
            .press_for(b"\r", |c| Client::post_step(c).filter(|s| *s != PostStep::MailTitle))
            .await
            .map_err(|e| e.at("輸入主題"))?;
        if !shown || step != PostStep::Editor {
            match step {
                PostStep::Editor => self.abort_editor().await?,
                PostStep::Message(m) => return Err(self.dismiss_mail(m).await),
                _ => return Err(Error::Unexpected),
            }
            return Err(Error::TextMismatch);
        }
        let mut step = self.type_and_save(&lines).await?;
        for _ in 0..4 {
            step = match step {
                // 自存底稿：照帳號設定的預設
                PostStep::Backup => self.press_for(b"\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Backup)).await?,
                PostStep::Sent => {
                    self.press_until(b" ", |r| at_rest(r)).await.map_err(|e| e.at("寄信之後"))?;
                    return Ok(());
                }
                PostStep::Message(m) => return Err(self.dismiss_mail(m).await),
                _ => return Err(Error::Unexpected),
            };
        }
        Err(Error::Unexpected)
    }

    /// 收件人輸入列上的代號就是 `to`（不分大小寫，整個字相同）
    fn shows_recipient(&self, to: &str) -> bool {
        let lines = self.lines();
        let Some(i) = self.rules.find_prompt(&lines, Prompt::MailRecipient) else {
            return false;
        };
        let after = lines[i].rsplit([':', '：']).next().unwrap_or("");
        after.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case(to))
    }

    /// 收件人輸入列上不是要寄的人：刪掉打的字（Backspace），空的收件人按 Enter，PTT 就回到選單、不會寄信
    async fn cancel_recipient(&mut self) -> Error {
        let erase = vec![0x08u8; 16];
        if let Err(e) = self.press_quiet(&erase, Duration::from_secs(2)).await {
            return e;
        }
        match self.press_until(b"\r", |r| at_rest(r)).await {
            Ok(_) => Error::TextMismatch,
            Err(e) => e,
        }
    }

    /// 一路按任意鍵關掉 PTT 的訊息，直到回到列表或選單（最多 3 個）
    async fn close_messages(&mut self) -> Result<()> {
        for _ in 0..3 {
            if at_rest(&self.recognize()) {
                return Ok(());
            }
            match Client::post_step(self) {
                Some(PostStep::Message(_) | PostStep::Sent | PostStep::Done) => {
                    self.press(b" ").await?;
                }
                _ => return Err(Error::Unexpected),
            }
        }
        if at_rest(&self.recognize()) {
            Ok(())
        } else {
            Err(Error::Unexpected)
        }
    }

    /// 關掉 PTT 的訊息，回傳寄信失敗的錯誤
    async fn dismiss_mail(&mut self, msg: String) -> Error {
        match self.close_messages().await {
            Ok(()) => Error::MailRefused(msg),
            Err(e) => e,
        }
    }

    /// 編輯器：確認是空的、打內文、核對、存檔、等到「順利貼出佈告」回到列表。存檔前不對就放棄
    async fn write_and_save(&mut self, lines: &[String]) -> Result<()> {
        match self.type_and_save(lines).await? {
            PostStep::Done => {
                self.press_until(b" ", |r| at_rest(r)).await.map_err(|e| e.at("發文之後"))?;
            }
            PostStep::Message(m) => return Err(self.dismiss_post(m).await),
            _ => return Err(Error::Unexpected),
        }
        Ok(())
    }

    /// 編輯器：確認是空的、打內文、核對、存檔（s）、簽名檔選 0。回傳存檔之後的畫面。存檔前不對就放棄
    async fn type_and_save(&mut self, lines: &[String]) -> Result<PostStep> {
        // 看板有發文範本（編輯器一開始就有字）：放棄
        let rows = self.term.rows();
        if self.lines()[..rows - 1].iter().any(|l| !l.trim().is_empty()) {
            self.abort_editor().await?;
            return Err(Error::PostTemplate);
        }
        // 一行一行打（每段之間照樣有送鍵間隔）
        for (i, line) in lines.iter().enumerate() {
            let mut keys = line.clone();
            if i + 1 < lines.len() {
                keys.push('\r');
            }
            self.press_quiet(keys.as_bytes(), Duration::from_secs(2)).await?;
        }
        // 核對：畫面上要看得到內文最後幾行，而且順序相同
        if !self.editor_shows_tail(lines) {
            self.abort_editor().await?;
            return Err(Error::TextMismatch);
        }
        let step = self.press_for(b"\x18", |c| Client::post_step(c).filter(|s| *s != PostStep::Editor)).await.map_err(|e| e.at("存檔"))?;
        if step != PostStep::Save {
            return Err(Error::Unexpected);
        }
        let mut step = self
            .press_for(b"s\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Save))
            .await
            .map_err(|e| e.at("發文"))?;
        if step == PostStep::Signature {
            step = self.press_for(b"0\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Signature)).await?;
        }
        Ok(step)
    }

    /// 開發用：看發文會出現哪些畫面。按 Ctrl-P；有類別就按 Enter（不選），標題直接按 Enter（空標題 = PTT 不發文）。
    /// 不打任何字，所以不會發出文章。回傳途中每個畫面
    pub async fn look_at_post(&mut self) -> Result<Vec<Vec<String>>> {
        self.leave_article().await?;
        if !self.logged_in || self.recognize().page != Page::ArticleList {
            return Err(Error::Unexpected);
        }
        let mut seen = Vec::new();
        let mut step = self.press_for(b"\x10", Client::post_step).await?;
        seen.push(self.screen());
        for _ in 0..3 {
            step = match step {
                PostStep::Category | PostStep::Title => {
                    let from = step.clone();
                    let s = self.press_for(b"\r", move |c| Client::post_step(c).filter(|s| *s != from)).await?;
                    seen.push(self.screen());
                    s
                }
                PostStep::Message(_) => {
                    self.press_until(b" ", |r| r.page == Page::ArticleList && r.prompt.is_none()).await?;
                    seen.push(self.screen());
                    break;
                }
                PostStep::List => break,
                // 不該進到編輯器（標題是空的）；萬一進了就放棄
                PostStep::Editor => {
                    self.abort_editor().await?;
                    break;
                }
                _ => return Err(Error::Unexpected),
            };
        }
        Ok(seen)
    }

    /// 編輯器畫面上看得到內文的最後幾行（依序、連續）
    fn editor_shows_tail(&self, lines: &[String]) -> bool {
        let rows = self.term.rows();
        let screen: Vec<String> = self.lines()[..rows - 1].iter().map(|l| l.trim_end().to_string()).collect();
        let k = lines.len().min(8);
        let tail: Vec<&str> = lines[lines.len() - k..].iter().map(|l| l.trim_end()).collect();
        screen.windows(k).any(|w| w.iter().map(String::as_str).eq(tail.iter().copied()))
    }

    /// 在編輯器裡放棄：Ctrl-X → a →「文章沒有存入」→ 任意鍵回到列表
    async fn abort_editor(&mut self) -> Result<()> {
        let step = self.press_for(b"\x18", |c| Client::post_step(c).filter(|s| *s != PostStep::Editor)).await?;
        if step != PostStep::Save {
            return Err(Error::Unexpected);
        }
        self.press_for(b"a\r", |c| Client::post_step(c).filter(|s| *s != PostStep::Save)).await?;
        // 「文章沒有存入」；寄信時接著還有「取消」
        self.close_messages().await
    }

    /// 關掉 PTT 的訊息，回傳發文失敗的錯誤
    async fn dismiss_post(&mut self, msg: String) -> Error {
        match self.close_messages().await {
            Ok(()) => Error::PostRefused(msg),
            Err(e) => e,
        }
    }

    /// 發文流程走到哪一步；認不出來（還在畫）就是 None
    fn post_step(&self) -> Option<PostStep> {
        let r = self.recognize();
        let lines = self.lines();
        match r.prompt {
            Some((Prompt::SaveFile, _)) => return Some(PostStep::Save),
            Some((Prompt::Signature, _)) => return Some(PostStep::Signature),
            Some((Prompt::PostTitle, _)) => return Some(PostStep::Title),
            Some((Prompt::PostCategory, _)) => return Some(PostStep::Category),
            Some((Prompt::ReplyTo, i)) => return Some(PostStep::ReplyTo(lines[i].trim().to_string())),
            Some((Prompt::KeepTitle, _)) => return Some(PostStep::KeepTitle),
            Some((Prompt::Quote, _)) => return Some(PostStep::Quote),
            Some((Prompt::MailRecipient, _)) => return Some(PostStep::Recipient),
            Some((Prompt::MailTitle, _)) => return Some(PostStep::MailTitle),
            Some((Prompt::MailQuota, i)) => return Some(PostStep::Quota(lines[i].trim().to_string())),
            Some((Prompt::MailBackup, _)) => return Some(PostStep::Backup),
            Some((Prompt::MailSent, _)) => return Some(PostStep::Sent),
            Some((Prompt::EditChoice, _)) => return Some(PostStep::EditChoice),
            Some((Prompt::EditTitleFee, i)) => return Some(PostStep::EditTitleFee(lines[i].trim().to_string())),
            Some((Prompt::PressAnyKey, i)) => {
                if self.rules.find_prompt(&lines, Prompt::PostDone).is_some() {
                    return Some(PostStep::Done);
                }
                if self.rules.find_prompt(&lines, Prompt::MailSent).is_some() {
                    return Some(PostStep::Sent);
                }
                let m = lines[i].trim().replace("請按任意鍵繼續", "").replace("按任意鍵繼續", "");
                return Some(PostStep::Message(m.trim_matches(|c: char| c.is_whitespace() || "[]【】★◆▲:：".contains(c)).to_string()));
            }
            _ => {}
        }
        if r.page == Page::Editor {
            return Some(PostStep::Editor);
        }
        at_rest(&r).then_some(PostStep::List)
    }

    /// 打開游標所在的文章，讀完所有頁，回到列表
    async fn read_at_cursor(&mut self) -> Result<Article> {
        self.read_at_cursor_with(|_, _| {}).await
    }

    /// 打開游標所在的文章，讀完所有頁，回到列表。
    /// 讀完第 1 頁就先呼叫 `on_progress(article, more)`，`more = true` 表示後面還在翻頁，
    /// `more = false` 表示最後一頁已齊（在送出 `q` 離開前就先送給介面顯示）。
    /// 純閱讀開文／翻頁使用較短的 `READ_PAGE_GAP`，結束後必定還原原本的送鍵間隔
    async fn read_at_cursor_with(&mut self, mut on_progress: impl FnMut(Article, bool)) -> Result<Article> {
        let saved_gap = self.gap;
        self.gap = saved_gap.min(READ_PAGE_GAP);
        let result = async {
            self.press_until(b"r", |r| r.page == Page::Article).await.map_err(|e| e.at("打開文章"))?;
            let mut pages = Vec::new();
            let mut last_emit = Instant::now();
            loop {
                let page = article::parse(&self.lines()).ok_or(Error::Unexpected)?;
                let last = page.position.is_last_page();
                let n = page.position.page;
                pages.push(page);
                if last || pages.len() >= MAX_PAGES {
                    break;
                }
                if pages.len() == 1 || pages.len() % 3 == 0 || last_emit.elapsed() >= Duration::from_millis(250) {
                    on_progress(article::assemble(&pages), true);
                    last_emit = Instant::now();
                }
                // 下一頁（最後一頁再按會離開文章，所以上面先判斷）
                self.press(b" ").await.map_err(|e| e.at("文章翻頁"))?;
                if self.recognize().page != Page::Article {
                    break;
                }
                // 頁碼沒前進代表 PTT 沒翻頁：不再繼續，避免無窮迴圈
                if article::parse(&self.lines()).is_none_or(|p| p.position.page <= n) {
                    break;
                }
            }
            let assembled = article::assemble(&pages);
            // 在退回列表前先送出完整內容，介面不必多等一次 q 的來回
            on_progress(assembled.clone(), false);
            self.leave_article().await?;
            Ok(assembled)
        }
        .await;
        self.gap = saved_gap;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/screens/{name}.txt", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// 把錄下的畫面文字變成「清畫面後一列列畫出來」的位元組（UTF-8，與登入後的 PTT 相同）
    fn draw(text: &str) -> Vec<u8> {
        let mut out = b"\x1b[H\x1b[2J".to_vec();
        for (i, line) in text.lines().enumerate() {
            out.extend_from_slice(format!("\x1b[{};1H{}", i + 1, line).as_bytes());
        }
        out
    }

    fn big5(s: &str) -> Vec<u8> {
        encoding_rs::BIG5.encode(s).0.into_owned()
    }

    fn welcome() -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/ptt2-welcome.raw", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// PTT2 實測：送出「帳號,」之後，密碼提示已經是 UTF-8
    fn password_prompt() -> Vec<u8> {
        let mut b = b"\x1b[22;1H".to_vec();
        b.extend("請輸入您的密碼: ".as_bytes());
        b
    }

    fn client(steps: Vec<(&str, Vec<u8>)>) -> Client {
        let steps = steps.into_iter().map(|(k, v)| (k.as_bytes().to_vec(), v)).collect();
        Client::new(Conn::Script(Script::new(welcome(), steps)), Rules::builtin()).without_pacing()
    }

    fn done(c: &Client) -> bool {
        matches!(c.conn(), Conn::Script(s) if s.done())
    }

    #[tokio::test]
    async fn login_board_and_article() {
        let list = draw(&fixture("ptt2-article-list"));
        // 跳到第 20020 篇之後：游標移到那一列
        let list_at_20020 = draw(&fixture("ptt2-article-list").replace("> 20024", "  20024").replace("  20020 ", "> 20020 "));
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", {
                // PTT2 實測：送出密碼後先出現過渡畫面，過一會兒才是主選單
                let mut b = b"\x1b[H\x1b[2J\x1b[23;1H".to_vec();
                b.extend("登入中，請稍候...".as_bytes());
                b
            }),
            ("", draw(&fixture("ptt2-main-menu"))),
            // s、看板名稱、Enter 一次送出。看板名稱不分大小寫：用小寫進板，列表上是 Test
            ("stest\r", list.clone()),
            ("20020\r", list_at_20020.clone()),
            ("r", draw(&fixture("ptt2-article-new-comments"))),
            ("q", list_at_20020.clone()),
            // 游標已經在 20020：不再輸入編號，直接打開
            ("r", draw(&fixture("ptt2-article-new-comments"))),
            ("q", list_at_20020.clone()),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        assert!(c.is_logged_in());
        let l = c.enter_board("test").await.unwrap();
        assert_eq!((l.board.as_str(), l.items.len()), ("Test", 20));
        let a = c.read_article(20020).await.unwrap();
        assert_eq!(a.header.unwrap().title, "[么吉] 推文管理測試");
        assert_eq!(a.replies.len(), 4);
        let again = c.read_article(20020).await.unwrap();
        assert_eq!(again.replies.len(), 4);
        assert!(done(&c));
    }

    #[test]
    fn encoding_follows_ptt_during_login() {
        let mut c = client(vec![]);
        // 送出帳號前：一律 Big5（歡迎畫面的一小段 Big5 可能碰巧像 UTF-8）
        c.feed("【主功能表】批踢踢兔".as_bytes());
        assert_eq!(c.term.encoding(), Encoding::Big5);
        c.utf8_allowed = true;
        c.feed("推文".as_bytes()); // 太短，不判斷
        assert_eq!(c.term.encoding(), Encoding::Big5);
        c.feed("請輸入您的密碼: ".as_bytes());
        assert_eq!(c.term.encoding(), Encoding::Utf8);
        // 登入失敗：PTT 退回 Big5
        c.feed(&big5("密碼不對或無此帳號。請檢查大小寫"));
        assert_eq!(c.term.encoding(), Encoding::Big5);
        // 登入成功後固定 UTF-8
        c.feed("【主功能表】批踢踢兔".as_bytes());
        c.logged_in = true;
        c.feed(&big5("密碼不對或無此帳號。請檢查大小寫"));
        assert_eq!(c.term.encoding(), Encoding::Utf8);
    }

    /// 登入並進 Test 板（列表游標在 20024）
    async fn in_board(mut steps: Vec<(&str, Vec<u8>)>) -> Client {
        let list = draw(&fixture("ptt2-article-list"));
        let mut all = vec![("tester00,\r", password_prompt()), ("secret\r", draw(&fixture("ptt2-main-menu"))), ("sTest\r", list)];
        all.append(&mut steps);
        let mut c = client(all);
        c.login("tester00", "secret", false).await.unwrap();
        c.enter_board("Test").await.unwrap();
        c
    }

    #[tokio::test]
    async fn older_page_jumps_to_the_article_before() {
        // 前一頁：編號全部減 17，游標停在 20007，沒有置底文章
        let older: String = fixture("ptt2-article-list")
            .lines()
            .map(|l| match l.get(2..7).and_then(|n| n.parse::<u32>().ok()) {
                Some(n) => l.replacen(&n.to_string(), &(n - 17).to_string(), 1),
                None if l.contains('★') => String::new(),
                None => l.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut c = in_board(vec![("20007\r", draw(&older))]).await;
        let l = c.older(20008).await.unwrap();
        assert_eq!(l.items.iter().filter_map(|i| i.number).max(), Some(20007));
        assert_eq!(l.items.iter().filter(|i| i.pinned).count(), 0);
        assert!(done(&c));
    }

    #[tokio::test]
    async fn pinned_article_is_found_by_title() {
        let at_last = fixture("ptt2-article-list-pinned-cursor");
        // 往上一列：游標移到第二篇置底
        let up = at_last.replace(">   ★  M  12/10", "    ★  M  12/10").replace("    ★  M 312/04", ">   ★  M 312/04");
        let mut c = in_board(vec![
            ("$", draw(&at_last)),
            ("\x1b[A", draw(&up)),
            ("r", draw(&fixture("ptt2-article-new-comments"))),
            ("q", draw(&up)),
        ])
        .await;
        let a = c.read_pinned("[么吉] 評分系統開啟與本板板務回報收集區").await.unwrap();
        assert_eq!(a.replies.len(), 4);
        assert!(done(&c));
    }

    #[tokio::test]
    async fn wrong_password_stops_without_retry() {
        // PTT2 實測：密碼錯誤時退回 Big5，重畫帳號提示，下一列顯示錯誤
        let mut wrong = b"\x1b[21;1H".to_vec();
        wrong.extend(big5("請輸入代號，或以 new 註冊: "));
        wrong.extend(b"\x1b[22;1H");
        wrong.extend(big5("密碼不對或無此帳號。請檢查大小寫及有無輸入錯誤。"));
        let mut c = client(vec![("tester00,\r", password_prompt()), ("bad\r", wrong)]);
        assert!(matches!(c.login("tester00", "bad", false).await, Err(Error::WrongPassword)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn two_factor_then_duplicate_login_without_kicking() {
        let mut otp = b"\x1b[22;1H".to_vec();
        otp.extend("請輸入兩階段(2FA)驗證碼: ".as_bytes());
        let mut dup = b"\x1b[H\x1b[2J\x1b[22;1H".to_vec();
        dup.extend("您想刪除其他重複登入的連線嗎？[Y/n] ".as_bytes());
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", otp),
            ("123456\r", dup),
            ("n\r", draw(&fixture("ptt2-main-menu"))),
        ]);
        assert!(matches!(c.login("tester00", "secret", false).await, Err(Error::NeedOtp)));
        c.submit_otp("123456", false).await.unwrap();
        assert!(c.is_logged_in());
        assert!(done(&c));
    }

    /// 列表畫面，最下面幾列換成指定文字（推文提示都畫在最下方）
    fn list_with(rows: &[(usize, &str)]) -> Vec<u8> {
        let mut b = draw(&fixture("ptt2-article-list"));
        for (r, t) in rows {
            b.extend(format!("\x1b[{r};1H\x1b[K{t}").as_bytes());
        }
        b
    }

    fn list() -> Vec<u8> {
        draw(&fixture("ptt2-article-list"))
    }

    const CHOOSE: &str = "您覺得這篇文章 1.值得推薦 2.給它噓聲 3.只加→註解 [1]? ";

    #[tokio::test]
    async fn classic_push_is_confirmed_after_checking_the_text() {
        let mut c = in_board(vec![
            ("X", list_with(&[(24, CHOOSE)])),
            ("1", list_with(&[(24, "推 tester00: ")])),
            ("測試推文 ok\r", list_with(&[(24, "推 tester00: 測試推文 ok                  確定[y/N]:")])),
            ("y\r", list()),
        ])
        .await;
        c.push(&Target::Number(20024), PushKind::Push, " 測試推文 ok ").await.unwrap();
        assert!(done(&c));
    }

    #[tokio::test]
    async fn too_soon_for_a_push_is_cancelled_not_turned_into_an_arrow() {
        let mut c = in_board(vec![("X", list_with(&[(23, "時間太近, 使用 → 加註方式"), (24, "→ tester00: ")])), ("\r", list())]).await;
        match c.push(&Target::Number(20024), PushKind::Push, "推").await {
            Err(Error::ArrowOnly(why)) => assert!(why.contains("時間太近"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[tokio::test]
    async fn boo_on_a_board_without_boos_is_cancelled() {
        let mut c = in_board(vec![
            ("X", list_with(&[(24, "您覺得這篇文章 1.值得推薦 3.只加→註解 [1]? ")])),
            ("3", list_with(&[(24, "→ tester00: ")])),
            ("\r", list()),
        ])
        .await;
        assert!(matches!(c.push(&Target::Number(20024), PushKind::Boo, "噓").await, Err(Error::BooNotAllowed)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn truncated_text_is_not_sent() {
        let mut c = in_board(vec![
            ("X", list_with(&[(24, CHOOSE)])),
            ("3", list_with(&[(24, "→ tester00: ")])),
            ("一二三四五六七八九十\r", list_with(&[(24, "→ tester00: 一二三四五六七 確定[y/N]:")])),
            ("n\r", list()),
        ])
        .await;
        assert!(matches!(c.push(&Target::Number(20024), PushKind::Arrow, "一二三四五六七八九十").await, Err(Error::TextMismatch)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn new_comment_box() {
        let mut c = in_board(vec![
            ("X", list_with(&[(22, "請輸入留言 (Tab/Ctrl-I 改為多行)"), (23, "tester00:  "), (24, "")])),
            ("hello PinTT\r", list_with(&[(22, "確定要送出嗎？[y/N]: "), (23, "tester00:  hello PinTT")])),
            ("y\r", list()),
        ])
        .await;
        c.push(&Target::Number(20024), PushKind::Arrow, "hello PinTT").await.unwrap();
        assert!(done(&c));
    }

    #[tokio::test]
    async fn new_comment_box_has_no_push_or_boo() {
        let mut c = in_board(vec![("X", list_with(&[(22, "請輸入留言 (Tab/Ctrl-I 改為多行)"), (23, "tester00:  ")])), ("\r", list())]).await;
        assert!(matches!(c.push(&Target::Number(20024), PushKind::Push, "推").await, Err(Error::ArrowOnly(_))));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn no_permission_on_ptt2() {
        // 2026-12-12 PTT2 實測：還沒有發文權限的帳號按 X
        let mut c = in_board(vec![("X", list_with(&[(24, " ◆ 無法留言: 無發文權限                                        [按任意鍵繼續]")])), (" ", list())]).await;
        match c.push(&Target::Number(20024), PushKind::Arrow, "hi").await {
            Err(Error::PushRefused(m)) => assert_eq!(m, "無法留言: 無發文權限"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[tokio::test]
    async fn refusal_message_is_reported() {
        let mut c = in_board(vec![("X", list_with(&[(24, "  本板禁止快速連續推文，請再等 5 秒        [請按任意鍵繼續]")])), (" ", list())]).await;
        match c.push(&Target::Number(20024), PushKind::Arrow, "hi").await {
            Err(Error::PushRefused(m)) => assert_eq!(m, "本板禁止快速連續推文，請再等 5 秒"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[test]
    fn push_text_rules() {
        assert!(check_push_text("tester00", "好文").is_ok());
        assert!(matches!(check_push_text("tester00", "  "), Err(Error::BadText(_))));
        assert!(matches!(check_push_text("tester00", "a\nb"), Err(Error::BadText(_))));
        assert!(matches!(check_push_text("tester00", "讚😀"), Err(Error::BadText(_))));
        // 60 − 8 = 52 欄：26 個中文字可以，27 個不行
        assert!(check_push_text("tester00", &"字".repeat(26)).is_ok());
        assert!(matches!(check_push_text("tester00", &"字".repeat(27)), Err(Error::BadText(_))));
    }

    #[tokio::test]
    async fn terminal_keys_then_board_needs_a_known_place() {
        let mut editor = b"\x1b[H\x1b[2J\x1b[24;1H".to_vec();
        editor.extend("  編輯文章  (^Z/F1)說明 (^P/^G)插入符號/範本".as_bytes());
        let mut c = in_board(vec![("\x10", editor)]).await;
        // 使用者在終端機按 Ctrl-P 開了編輯器：App 不能再自動按「s」
        c.terminal_keys(b"\x10").await.unwrap();
        assert!(matches!(c.enter_board("Test").await, Err(Error::NotHere)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn favorites_from_a_board_go_back_to_the_main_menu_first() {
        let mut c = in_board(vec![
            // 文章列表按 ← 到看板列表（分類），再按 ← 到主選單
            ("\x1b[D", draw(&fixture("ptt2-favorites").replace("我的最愛", "分類看板"))),
            ("\x1b[D", draw(&fixture("ptt2-main-menu"))),
            ("F", draw(&fixture("ptt2-main-menu"))),
            ("\r", draw(&fixture("ptt2-favorites"))),
            // 從我的最愛進看板：先按 ← 回主選單，再一次送出 s、看板名稱、Enter
            ("\x1b[D", draw(&fixture("ptt2-main-menu"))),
            ("sTest\r", draw(&fixture("ptt2-article-list"))),
        ])
        .await;
        let favs = c.favorites().await.unwrap();
        assert_eq!(favs.len(), 9);
        assert!(favs.iter().all(|r| !r.cursor));
        assert_eq!(c.enter_board("Test").await.unwrap().board, "Test");
        assert!(done(&c));
    }

    fn mail_list(cursor_on: u32) -> Vec<u8> {
        let rows = [(1, ' ', "12/01", "SYSOP", "◇ 歡迎來到批踢踢兔"), (2, '+', "12/12", "ptt000001", "R: 測試信件")];
        let mut text = String::from("【郵件選單】                       批踢踢兔\n  編號   日 期  作 者          信  件  標  題\n");
        for (n, m, d, a, t) in rows {
            let cur = if n == cursor_on { '>' } else { ' ' };
            text.push_str(&format!("{cur}{n:>5} {m} {d:<6} {a:<15} {t}\n"));
        }
        draw(&text)
    }

    #[tokio::test]
    async fn empty_mailbox_on_ptt2() {
        // 2026-12-12 PTT2 實測：信箱是空的時候，按 Enter 讀信會跳出「您沒有來信」
        let mut no_mail = draw(&fixture("ptt2-mail-menu"));
        no_mail.extend("\x1b[24;1H\x1b[K ◆ 您沒有來信                                                  [按任意鍵繼續]".as_bytes());
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", draw(&fixture("ptt2-main-menu"))),
            ("M", draw(&fixture("ptt2-main-menu"))),
            ("\r", draw(&fixture("ptt2-mail-menu"))),
            ("\r", no_mail),
            (" ", draw(&fixture("ptt2-mail-menu"))),
            ("\x1b[D", draw(&fixture("ptt2-main-menu"))),
            ("sTest\r", draw(&fixture("ptt2-article-list"))),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        assert!(c.mailbox().await.unwrap().is_empty());
        // 從信箱進看板：先按 ← 回主選單
        assert_eq!(c.enter_board("Test").await.unwrap().board, "Test");
        assert!(done(&c));
    }

    #[tokio::test]
    async fn read_a_mail() {
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", draw(&fixture("ptt2-main-menu"))),
            ("M", draw(&fixture("ptt2-main-menu"))),
            ("\r", draw(&fixture("ptt2-mail-menu"))),
            ("\r", mail_list(2)),
            ("1\r", mail_list(1)),
            ("r", draw(&fixture("ptt2-article-new-comments"))),
            ("q", mail_list(1)),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        let box_ = c.mailbox().await.unwrap();
        assert_eq!(box_.len(), 2);
        assert!(box_[1].unread() && box_[1].cursor);
        let a = c.read_mail(1).await.unwrap();
        assert!(a.header.is_some());
        assert!(done(&c));
    }


    // ── 發文 ──
    fn category_prompt() -> Vec<u8> {
        list_with(&[(20, "發表文章於【 Test 】 測試吧 看板"), (22, "種類：1.問題 2.建議 3.討論 4.心得 5.閒聊 6.請益 7.情報 8.公告 (1-8或不選)")])
    }
    fn title_prompt(typed: &str) -> Vec<u8> {
        let mut b = category_prompt();
        b.extend(format!("\x1b[23;1H\x1b[K標題：{typed}").as_bytes());
        b
    }
    fn editor(lines: &[&str]) -> Vec<u8> {
        let mut t: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        t.resize(23, String::new());
        t.push("  編輯文章  (^Z/F1)說明 (^P/^G)插入符號/範本 (^X/^Q)離開║插入│aipr║".into());
        draw(&t.join("\n"))
    }
    fn save_prompt() -> Vec<u8> {
        draw("【檔案處理】                       批踢踢兔\n[S/V]發文 (T)改標題 (A)放棄 (E)繼續 (R/W/D)讀寫刪暫存檔\n確定要儲存檔案嗎？ ")
    }
    fn list_after_post() -> Vec<u8> {
        draw(&fixture("ptt2-article-list").replace("> 20024 +  12/11 p002         □ 愛玩暴力電玩又有變裝癖的教授", "> 20026 +  12/12 tester00     □ [測試] 發文測試"))
    }

    fn done_screen() -> Vec<u8> {
        let mut b = draw("\n\n\n順利貼出佈告，這是您的第 1 篇有效文章。");
        b.extend("\x1b[24;1H                              請按任意鍵繼續".as_bytes());
        b
    }

    #[tokio::test]
    async fn post_is_saved_only_after_checking_title_and_body() {
        let mut c = in_board(vec![
            ("\x10", category_prompt()),
            ("\r", title_prompt("")),
            ("[測試] 發文測試", title_prompt("[測試] 發文測試")),
            ("\r", editor(&[])),
            ("第一行\r", editor(&["第一行"])),
            ("\r", editor(&["第一行", ""])),
            ("第三行 ok", editor(&["第一行", "", "第三行 ok"])),
            ("\x18", save_prompt()),
            ("s\r", done_screen()),
            (" ", list_after_post()),
        ])
        .await;
        let n = c.post("Test", " [測試] 發文測試 ", "第一行\r\n\n第三行 ok\n\n").await.unwrap();
        assert_eq!(n, Some(20026));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn body_not_shown_as_typed_is_abandoned() {
        // 編輯器上的字和要送的不同（例如 PTT 換掉了某個字）：Ctrl-X → a 放棄，PTT 不存入
        let mut abandoned = draw("\n文章 沒有 存入");
        abandoned.extend("\x1b[24;1H                              請按任意鍵繼續".as_bytes());
        let mut c = in_board(vec![
            ("\x10", category_prompt()),
            ("\r", title_prompt("")),
            ("標題", title_prompt("標題")),
            ("\r", editor(&[])),
            ("內文", editor(&["內?"])),
            ("\x18", save_prompt()),
            ("a\r", abandoned),
            (" ", list()),
        ])
        .await;
        assert!(matches!(c.post("Test", "標題", "內文").await, Err(Error::TextMismatch)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn board_template_is_not_posted() {
        let mut abandoned = draw("\n文章 沒有 存入");
        abandoned.extend("\x1b[24;1H                              請按任意鍵繼續".as_bytes());
        let mut c = in_board(vec![
            ("\x10", category_prompt()),
            ("\r", title_prompt("")),
            ("標題", title_prompt("標題")),
            ("\r", editor(&["[範本] 請依格式填寫：", "1. 姓名："])),
            ("\x18", save_prompt()),
            ("a\r", abandoned),
            (" ", list()),
        ])
        .await;
        assert!(matches!(c.post("Test", "標題", "內文").await, Err(Error::PostTemplate)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn post_refused_by_ptt() {
        // PTT2 實測過推文的同一種拒絕：沒有發文權限
        let mut c = in_board(vec![("\x10", list_with(&[(24, " ◆ 無法發文: 無發文權限                                        [按任意鍵繼續]")])), (" ", list())]).await;
        match c.post("Test", "標題", "內文").await {
            Err(Error::PostRefused(m)) => assert_eq!(m, "無法發文: 無發文權限"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }


    #[tokio::test]
    async fn reply_to_board_without_quoting() {
        let mut c = in_board(vec![
            ("y", list_with(&[(24, "▲ 回應至 (F)看板 (M)作者信箱 (B)二者皆是 (Q)取消？[F] ")])),
            ("f\r", list_with(&[(22, "原標題: Re: 愛玩暴力電玩又有變裝癖的教授"), (23, "採用原標題[Y/n]? ")])),
            ("y\r", list_with(&[(24, "請問要引用原文嗎(Y/N/All/Repost)？[Y] ")])),
            ("n\r", editor(&[])),
            ("回覆內容", editor(&["回覆內容"])),
            ("\x18", save_prompt()),
            ("s\r", done_screen()),
            (" ", list_after_post()),
        ])
        .await;
        assert_eq!(c.reply(&Target::Number(20024), "回覆內容").await.unwrap(), Some(20026));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn reply_ignored_without_permission() {
        // PTT2 實測：沒有發文權限的帳號按 y，畫面完全不變
        let mut c = in_board(vec![("y", list())]).await;
        match c.reply(&Target::Number(20024), "內容").await {
            Err(Error::PostRefused(m)) => assert!(m.contains("沒有讓這個帳號回文"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[tokio::test]
    async fn reply_not_allowed_on_board() {
        let mut c = in_board(vec![
            ("y", list_with(&[(24, "▲ 無法回應至看板。 改回應至 (M)作者信箱 (Q)取消？[Q] ")])),
            ("q\r", list()),
        ])
        .await;
        assert!(matches!(c.reply(&Target::Number(20024), "內容").await, Err(Error::PostRefused(_))));
        assert!(done(&c));
    }

    // ── 寄信 ──
    /// 有寄信權限的帳號：信箱選單多一列 (S)end（游標在 Read 或 Send 上）
    fn mail_menu_with_send(on_send: bool) -> Vec<u8> {
        let (r, s) = if on_send { (' ', '>') } else { ('>', ' ') };
        let menu = fixture("ptt2-mail-menu");
        assert!(menu.contains("> (R)ead          我的信箱\n\n"));
        draw(&menu.replace(
            "> (R)ead          我的信箱\n\n",
            &format!("{r} (R)ead          我的信箱\n                    {s} (S)end          站內寄信\n"),
        ))
    }
    fn send_screen(lines: &[&str]) -> Vec<u8> {
        let mut t = vec!["【站內寄信】                       批踢踢兔".to_string()];
        t.extend(lines.iter().map(|l| l.to_string()));
        draw(&t.join("\n"))
    }
    fn bottom(text: &str) -> Vec<u8> {
        let mut b = draw("");
        b.extend(format!("\x1b[24;1H\x1b[K{text}").as_bytes());
        b
    }
    fn to_mail_menu(menu: Vec<u8>, mut rest: Vec<(&'static str, Vec<u8>)>) -> Client {
        let mut steps = vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", draw(&fixture("ptt2-main-menu"))),
            ("M", draw(&fixture("ptt2-main-menu"))),
            ("\r", menu),
        ];
        steps.append(&mut rest);
        client(steps)
    }

    #[tokio::test]
    async fn mail_is_sent_after_checking_recipient_title_and_body() {
        let mut c = to_mail_menu(
            mail_menu_with_send(false),
            vec![
                ("S", mail_menu_with_send(true)),
                ("\r", send_screen(&["請輸入使用者代號: "])),
                ("ptt000002", send_screen(&["請輸入使用者代號: ptt000002"])),
                ("\r", send_screen(&["請輸入使用者代號: ptt000002", "主題："])),
                ("你好", send_screen(&["請輸入使用者代號: ptt000002", "主題：你好"])),
                ("\r", editor(&[])),
                ("第一行\r", editor(&["第一行"])),
                ("第二行", editor(&["第一行", "第二行"])),
                ("\x18", save_prompt()),
                ("s\r", bottom("已順利寄出，是否自存底稿(Y/N)？[N] ")),
                ("\r", bottom(" ◆ 信件已寄出                                               [按任意鍵繼續]")),
                (" ", mail_menu_with_send(true)),
            ],
        );
        c.login("tester00", "secret", false).await.unwrap();
        c.send_mail("ptt000002", "你好", "第一行\n第二行").await.unwrap();
        assert!(done(&c));
    }

    #[tokio::test]
    async fn no_send_item_means_no_permission() {
        // 2026-12-12 PTT2 實測：還不能寄信的帳號，信箱選單只有 (R)ead。不按 S 也不按 Enter
        let mut c = to_mail_menu(draw(&fixture("ptt2-mail-menu")), vec![]);
        c.login("tester00", "secret", false).await.unwrap();
        match c.send_mail("ptt000002", "你好", "內容").await {
            Err(Error::MailRefused(m)) => assert!(m.contains("還不能寄信"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[tokio::test]
    async fn recipient_completed_to_someone_else_is_abandoned() {
        // PTT 自動補完成別的帳號：主題留空進編輯器，再放棄
        let mut abandoned = draw("\n文章 沒有 存入");
        abandoned.extend("\x1b[24;1H                              請按任意鍵繼續".as_bytes());
        let mut c = to_mail_menu(
            mail_menu_with_send(true),
            vec![
                ("S", mail_menu_with_send(true)),
                ("\r", send_screen(&["請輸入使用者代號: "])),
                ("ptt00", send_screen(&["請輸入使用者代號: ptt00"])),
                ("\r", send_screen(&["請輸入使用者代號: ptt000009", "主題："])),
                ("\r", editor(&[])),
                ("\x18", save_prompt()),
                ("a\r", abandoned),
                (" ", bottom(" ◆ 取消                                                     [按任意鍵繼續]")),
                (" ", mail_menu_with_send(true)),
            ],
        );
        c.login("tester00", "secret", false).await.unwrap();
        assert!(matches!(c.send_mail("ptt00", "你好", "內容").await, Err(Error::TextMismatch)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn paid_mail_is_declined() {
        let quota = "今日免費額度(5封)已滿，寄此封信需 10 Ptt幣，確定繼續？[y/N] ";
        let mut c = to_mail_menu(
            mail_menu_with_send(true),
            vec![
                ("S", mail_menu_with_send(true)),
                ("\r", send_screen(&["請輸入使用者代號: "])),
                ("ptt000002", send_screen(&["請輸入使用者代號: ptt000002"])),
                ("\r", { let mut b = send_screen(&["請輸入使用者代號: ptt000002"]); b.extend(format!("\x1b[23;1H{quota}").as_bytes()); b }),
                ("n\r", bottom(" ◆ 取消                                                     [按任意鍵繼續]")),
                (" ", mail_menu_with_send(true)),
            ],
        );
        c.login("tester00", "secret", false).await.unwrap();
        match c.send_mail("ptt000002", "你好", "內容").await {
            Err(Error::MailRefused(m)) => assert!(m.contains("10 Ptt幣") && m.contains("不會替你付"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[tokio::test]
    async fn unknown_recipient() {
        let mut c = to_mail_menu(
            mail_menu_with_send(true),
            vec![
                ("S", mail_menu_with_send(true)),
                ("\r", send_screen(&["請輸入使用者代號: "])),
                ("nobody99", send_screen(&["請輸入使用者代號: nobody99"])),
                ("\r", bottom(" ◆ 這裡沒有這個人啦！                                       [按任意鍵繼續]")),
                (" ", mail_menu_with_send(true)),
            ],
        );
        c.login("tester00", "secret", false).await.unwrap();
        match c.send_mail("nobody99", "你好", "內容").await {
            Err(Error::MailRefused(m)) => assert!(m.contains("這裡沒有這個人啦"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[test]
    fn recipient_ids() {
        assert_eq!(check_user_id(" Ptt000002 ").unwrap(), "Ptt000002");
        for bad in ["a", "1abc", "abc_d", "abcdefghijklm", "王小明", ""] {
            assert!(check_user_id(bad).is_err(), "{bad}");
        }
    }

    const RATE_PROMPT: &str = "您覺得這篇文章 1.值得推薦(推) 2.不喜歡(噓) 0.取消評分 V.評分明細 [1]? ";

    #[tokio::test]
    async fn rate_up_on_ptt2() {
        let mut c = in_board(vec![
            ("%", list_with(&[(24, RATE_PROMPT)])),
            ("1", list_with(&[(24, " ◆ 已推                                                      [按任意鍵繼續]")])),
            (" ", list()),
        ])
        .await;
        assert_eq!(c.rate(&Target::Number(20024), Rating::Up).await.unwrap(), "已推");
        assert!(done(&c));
    }

    #[tokio::test]
    async fn water_ball_over_a_prompt_is_dismissed_and_kept() {
        // 評分提示出現後，水球蓋掉最下面那一列（PTT 另外送來）。PTT 等一個鍵：按 Ctrl-] 關掉，
        // 認畫面時用被蓋掉之前的那一列（提示還在），照常評分；水球留給介面顯示
        let ball = "\x1b[24;1H\x1b[K★ptt000002 晚上吃什麼？".as_bytes().to_vec();
        let mut c = in_board(vec![
            ("%", list_with(&[(24, RATE_PROMPT)])),
            ("", ball),
            ("\x1d", Vec::new()),
            ("1", list_with(&[(24, " ◆ 已推                                                      [按任意鍵繼續]")])),
            (" ", list()),
        ])
        .await;
        assert_eq!(c.rate(&Target::Number(20024), Rating::Up).await.unwrap(), "已推");
        assert_eq!(c.take_water_balls(), vec![WaterBall { from: "ptt000002".into(), text: "晚上吃什麼？".into() }]);
        assert!(c.take_water_balls().is_empty());
        assert!(done(&c));
    }

    #[tokio::test]
    async fn new_mail_notice_in_the_title_does_not_matter() {
        // 有新信時第一列中間換成「你有新信件」（mbbsd/menu.c redraw_title()），左右兩段不變
        let list = fixture("ptt2-article-list");
        assert!(list.contains("[測試] 測試吧 Test bar"));
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", draw(&fixture("ptt2-main-menu"))),
            ("sTest\r", draw(&list.replace("[測試] 測試吧 Test bar", "    你有新信件         "))),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        let l = c.enter_board("Test").await.unwrap();
        assert_eq!(l.board, "Test");
        assert!(!l.items.is_empty());
        assert_eq!(c.has_new_mail(), Some(true));
        assert!(done(&c));
    }

    #[test]
    fn search_mode_list_still_parses() {
        let lines: Vec<String> = fixture("ptt2-article-list").replace("看板《Test》", "系列《Test》").lines().map(String::from).collect();
        let l = list::parse(&lines).expect("系列《》也是文章列表");
        assert_eq!(l.board, "Test");
        assert!(list::searching(&lines));
        assert_eq!(Rules::builtin().recognize_lines(&lines).page, Page::ArticleList);
    }

    // ── 搜尋與文章代碼 ──
    fn search_results() -> Vec<u8> {
        draw(&fixture("ptt2-article-list").replace("看板《Test》", "系列《Test》"))
    }

    #[tokio::test]
    async fn title_search_returns_the_result_list() {
        let mut c = in_board(vec![
            ("/", list_with(&[(24, "搜尋標題: ")])),
            ("測試", list_with(&[(24, "搜尋標題: 測試")])),
            ("\r", search_results()),
        ])
        .await;
        let l = c.search(&Search::Title(" 測試 ".into())).await.unwrap();
        assert_eq!(l.board, "Test");
        assert!(!l.items.is_empty());
        assert!(c.searching());
        assert!(done(&c));
    }

    #[tokio::test]
    async fn search_without_results_is_an_empty_list() {
        let mut c = in_board(vec![
            ("a", list_with(&[(24, "搜尋作者: ")])),
            ("nobody99", list_with(&[(24, "搜尋作者: nobody99")])),
            ("\r", list_with(&[(24, " ◆ 找不到符合條件的文章。                                   [按任意鍵繼續]")])),
            (" ", list()),
        ])
        .await;
        let l = c.search(&Search::Author("nobody99".into())).await.unwrap();
        assert!(l.items.is_empty());
        assert!(!c.searching());
        assert!(done(&c));
    }

    #[tokio::test]
    async fn numbers_are_refused_in_search_results() {
        // 搜尋模式的編號是「搜尋結果的第幾篇」：用編號推文可能推到別篇，一律拒絕，不按任何鍵
        let mut c = in_board(vec![
            ("/", list_with(&[(24, "搜尋標題: ")])),
            ("測試", list_with(&[(24, "搜尋標題: 測試")])),
            ("\r", search_results()),
        ])
        .await;
        c.search(&Search::Title("測試".into())).await.unwrap();
        assert!(matches!(c.push(&Target::Number(20024), PushKind::Push, "推").await, Err(Error::SearchMode)));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn back_to_full_list_leaves_article_and_search() {
        // 在搜尋結果裡開著文章：q 關文章、← 離開搜尋；已經在完整列表就不按任何鍵
        let mut c = in_board(vec![
            ("/", list_with(&[(24, "搜尋標題: ")])),
            ("測試", list_with(&[(24, "搜尋標題: 測試")])),
            ("\r", search_results()),
            ("r", draw(&fixture("ptt2-article-new-comments"))),
            ("q", search_results()),
            ("\x1b[D", list()),
        ])
        .await;
        c.search(&Search::Title("測試".into())).await.unwrap();
        c.read_at_cursor().await.unwrap();
        c.back_to_full_list().await.unwrap();
        assert!(!c.searching());
        c.back_to_full_list().await.unwrap();
        assert!(done(&c));
    }

    #[tokio::test]
    async fn article_from_search_is_reopened_by_aid() {
        // 搜尋結果裡的文章用文章代碼指定：先 ← 離開搜尋，再 # 輸入代碼，游標跳到那篇
        let mut c = in_board(vec![
            ("/", list_with(&[(24, "搜尋標題: ")])),
            ("測試", list_with(&[(24, "搜尋標題: 測試")])),
            ("\r", search_results()),
            ("\x1b[D", list()),
            ("#", list_with(&[(24, "搜尋文章代碼(AID): #")])),
            ("1h6HI5wa", list_with(&[(24, "搜尋文章代碼(AID): #1h6HI5wa")])),
            ("\r", list()),
            ("r", draw(&fixture("ptt2-article-new-comments"))),
            ("q", list()),
        ])
        .await;
        c.search(&Search::Title("測試".into())).await.unwrap();
        let a = c.read_aid("1h6HI5wa").await.unwrap();
        assert!(a.header.is_some());
        assert!(done(&c));
    }

    #[tokio::test]
    async fn unknown_aid() {
        let mut c = in_board(vec![
            ("#", list_with(&[(24, "搜尋文章代碼(AID): #")])),
            ("1h6HI5wa", list_with(&[(24, "搜尋文章代碼(AID): #1h6HI5wa")])),
            ("\r", list_with(&[(23, "找不到這個文章代碼(AID)，可能是文章已消失，或是你找錯看板了"), (24, "                              請按任意鍵繼續")])),
            (" ", list()),
        ])
        .await;
        match c.read_aid("1h6HI5wa").await {
            Err(Error::NoSuchArticle(m)) => assert!(m.contains("找不到這個文章代碼"), "{m}"),
            other => panic!("{other:?}"),
        }
        // 不像代碼的字串：不按任何鍵
        assert!(matches!(c.read_aid("abc").await, Err(Error::NoSuchArticle(_))));
        assert!(done(&c));
    }

    #[test]
    #[cfg(feature = "store")]
    fn search_query_from_json() {
        let q: Search = serde_json::from_str(r#"{"kind":"pushes","value":-10}"#).unwrap();
        assert_eq!(q, Search::Pushes(-10));
    }

    #[tokio::test]
    async fn rate_is_refused_when_board_has_no_rating() {
        let mut c = in_board(vec![("%", list_with(&[(24, " ◆ 本板未開放評分                                           [按任意鍵繼續]")])), (" ", list())]).await;
        assert!(matches!(c.rate(&Target::Number(20024), Rating::Up).await, Err(Error::RateRefused(m)) if m == "本板未開放評分"));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn percent_on_classic_ptt_is_a_comment_and_is_cancelled() {
        // ptt.cc 沒有評分：% 會打開推文選單，不能按 1（那會變成推文）
        let mut c = in_board(vec![
            ("%", list_with(&[(24, CHOOSE)])),
            ("3", list_with(&[(24, "→ tester00: ")])),
            ("\r", list()),
        ])
        .await;
        assert!(matches!(c.rate(&Target::Number(20024), Rating::Up).await, Err(Error::NoRating)));
        assert!(done(&c));
    }

    #[test]
    fn post_text_rules() {
        assert_eq!(prepare_body("a\r\nb\tc\n\n").unwrap(), vec!["a", "b    c"]);
        // 太長自動換行（78 欄；中文字 2 欄）
        let long = "字".repeat(50);
        let l = prepare_body(&long).unwrap();
        assert_eq!((l.len(), l[0].chars().count(), l[1].chars().count()), (2, 39, 11));
        assert!(matches!(prepare_body("  \n "), Err(Error::BadPost(_))));
        assert!(matches!(prepare_body("讚😀"), Err(Error::BadPost(_))));
        assert!(matches!(prepare_body("a\x1b[31m"), Err(Error::BadPost(_))));
        assert!(check_title(&"字".repeat(23)).is_ok());
        assert!(matches!(check_title(&"字".repeat(24)), Err(Error::BadPost(_))));
        assert!(matches!(check_title(" "), Err(Error::BadPost(_))));
    }

    #[tokio::test]
    async fn needs_login_and_rejects_odd_board_names() {
        let mut c = client(vec![]);
        assert!(matches!(c.enter_board("Test").await, Err(Error::NotLoggedIn)));
        c.logged_in = true;
        assert!(matches!(c.enter_board("Te st;").await, Err(Error::NoSuchBoard(_))));
    }

    /// 畫一個帶有游標位置的編輯器畫面（row/col 從 1 起）
    fn draw_editor(lines: &[&str], row: usize, col: usize) -> Vec<u8> {
        let mut out = b"\x1b[H\x1b[2J".to_vec();
        for (i, line) in lines.iter().enumerate() {
            out.extend_from_slice(format!("\x1b[{};1H{}", i + 1, line).as_bytes());
        }
        out.extend_from_slice(format!("\x1b[24;1H 編輯文章  ({row},{col})  [插入]  (^X)存檔離開").as_bytes());
        out.extend_from_slice(format!("\x1b[{row};{col}H").as_bytes());
        out
    }

    /// 列表裡游標停在 tester00 自己發的第 20024 篇
    fn own_list() -> Vec<u8> {
        draw(&fixture("ptt2-article-list").replace("p002         □", "tester00     □"))
    }

    #[tokio::test]
    async fn add_and_remove_favorite() {
        let favs_base = fixture("ptt2-favorites");
        let favs_with_bug = favs_base
            .replace(">     1 ˇSYSOP", "      1 ˇSYSOP")
            .replace(
                "      9   Ptt2NewBoard 嘰哩 Σ[初　診]批踢踢兔看板連署、申請       看板總管\n",
                "      9   Ptt2NewBoard 嘰哩 Σ[初　診]批踢踢兔看板連署、申請       看板總管\n>    10 ˇPttBug       嘰哩 ◎Ptt的臭蟲回報區\n",
            );
        let fav_prompt = favs_base
            .replace("【看板列表】                       批踢踢兔", "【 增加我的最愛 】")
            .replace(
                "[y]列出全部 [→]進入 [s]找看板 [/]搜尋 [c]新文章 [S]排序 [PgUp]上頁 [PgDn]下頁",
                "請輸入欲加入的看板名稱(按空白鍵自動搜尋)：",
            );
        let fav_prompt_typed = fav_prompt.replace(
            "請輸入欲加入的看板名稱(按空白鍵自動搜尋)：",
            "請輸入欲加入的看板名稱(按空白鍵自動搜尋)：PttBug",
        );
        let fav_del_confirm = favs_with_bug.replace(
            " 我的最愛  (a)增加看板 (d)刪除 (g)新增目錄 (M)移動位置      (←)回上層 (h)說明",
            "你確定刪除嗎? [N/y]",
        );
        let main = draw(&fixture("ptt2-main-menu"));
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", main.clone()),
            // add_favorite("PttBug")
            ("F", main.clone()),
            ("\r", draw(&favs_base)),
            ("a", draw(&fav_prompt)),
            ("PttBug", draw(&fav_prompt_typed)),
            ("\r", draw(&favs_with_bug)),
            ("\x1b[D", main.clone()),
            ("F", main.clone()),
            ("\r", draw(&favs_with_bug)),
            // remove_favorite("PttBug")
            ("\x1b[D", main.clone()),
            ("F", main.clone()),
            ("\r", draw(&favs_with_bug)),
            ("d", draw(&fav_del_confirm)),
            ("y\r", draw(&favs_base)),
            ("\x1b[D", main.clone()),
            ("F", main.clone()),
            ("\r", draw(&favs_base)),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        let after_add = c.add_favorite("PttBug").await.unwrap();
        assert_eq!(after_add.len(), 10);
        assert!(after_add.iter().any(|r| r.name == "PttBug"));
        let after_rm = c.remove_favorite("PttBug").await.unwrap();
        assert_eq!(after_rm.len(), 9);
        assert!(!after_rm.iter().any(|r| r.name == "PttBug"));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn edit_own_article_preserves_header_and_footer_and_handles_choice() {
        let ed_initial = draw_editor(
            &[
                "作者: tester00 (測試) 看板: Test",
                "標題: [測試] 原文",
                "時間: Mon Dec 14 17:00:00 2026",
                "",
                "舊內文第一行",
                "舊內文第二行",
                "--",
                "※ 發信站: 批踢踢兔(ptt2.cc)",
                "推 other: 留言保留",
            ],
            1,
            1,
        );
        let ed_row2 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "舊內文第一行", "舊內文第二行", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            2,
            1,
        );
        let ed_row3 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "舊內文第一行", "舊內文第二行", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            3,
            1,
        );
        let ed_row4 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "舊內文第一行", "舊內文第二行", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            4,
            1,
        );
        let ed_row5 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "舊內文第一行", "舊內文第二行", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            5,
            1,
        );
        let ed_del1 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "舊內文第二行", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            5,
            1,
        );
        let ed_del2 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            5,
            1,
        );
        let ed_ins1 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "新內文一", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            6,
            1,
        );
        let ed_ins2 = draw_editor(
            &["作者: tester00 (測試) 看板: Test", "標題: [測試] 原文", "時間: Mon Dec 14 17:00:00 2026", "", "新內文一", "新內文二", "--", "※ 發信站: 批踢踢兔(ptt2.cc)"],
            7,
            1,
        );
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", draw(&fixture("ptt2-main-menu"))),
            ("sTest\r", own_list()),
            ("E", list_with(&[(24, "編輯: [1] 文章內文 [2] 我的留言 [q] 取消: ")])),
            ("1\r", ed_initial),
            ("\x1b[B", ed_row2),
            ("\x1b[B", ed_row3),
            ("\x1b[B", ed_row4),
            ("\x1b[B", ed_row5),
            ("\x19", ed_del1),
            ("\x19", ed_del2),
            ("新內文一\r", ed_ins1),
            ("新內文二\r", ed_ins2),
            ("\x18", draw("確定要儲存檔案嗎？[S]儲存 (A)放棄")),
            ("s\r", own_list()),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        c.enter_board("Test").await.unwrap();
        c.edit_article(&Target::Number(20024), "新內文一\n新內文二").await.unwrap();
        assert!(done(&c));
    }

    #[tokio::test]
    async fn edit_and_delete_refuse_others_articles_without_sending_keys() {
        let mut c = in_board(vec![]).await;
        // 第 20024 篇的作者是 ooqq，不是 tester00：不按 E 也不按 d
        assert!(matches!(c.edit_article(&Target::Number(20024), "改別人").await, Err(Error::EditRefused(_))));
        assert!(matches!(c.delete_article(&Target::Number(20024)).await, Err(Error::DeleteRefused(_))));
        assert!(done(&c));
    }

    #[tokio::test]
    async fn delete_own_article_and_refuse_cleaning_fee_or_forbidden() {
        let mut c = client(vec![
            ("tester00,\r", password_prompt()),
            ("secret\r", draw(&fixture("ptt2-main-menu"))),
            ("sTest\r", own_list()),
            // 1. 正常刪除
            ("d", list_with(&[(24, "請確定移除(Y/N/R修改標題)?[N]")])),
            ("y\r", own_list()),
            // 2. 看板禁止自刪
            ("d", list_with(&[(24, " ◆ 抱歉，本看板目前禁止自刪文章。                      [按任意鍵繼續]")])),
            (" ", own_list()),
            // 3. 遇到清潔費：自動選 n 拒絕
            ("d", list_with(&[(24, "請確定移除(Y/N/R修改標題)?[N]")])),
            ("y\r", list_with(&[(24, "刪除此文要 10 Ptt幣，確定(Y/N)?[N]")])),
            ("n\r", own_list()),
        ]);
        c.login("tester00", "secret", false).await.unwrap();
        c.enter_board("Test").await.unwrap();
        c.delete_article(&Target::Number(20024)).await.unwrap();
        match c.delete_article(&Target::Number(20024)).await {
            Err(Error::DeleteRefused(m)) => assert!(m.contains("禁止自刪"), "{m}"),
            other => panic!("{other:?}"),
        }
        match c.delete_article(&Target::Number(20024)).await {
            Err(Error::DeleteRefused(m)) => assert!(m.contains("清潔費"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(done(&c));
    }

    #[tokio::test]
    async fn streaming_read_emits_first_page_before_finishing() {
        let p1 = draw(
            " 作者  tester00 (測試)                                        看板  Test\n\
             標題  [測試] 多頁串流\n\
             時間  Mon Dec 14 22:00:00 2026\n\
             ───────────────────────────────────────\n\
             第一頁內文\n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
              瀏覽 第 1/2 頁 ( 50%)  目前顯示: 第 01~22 行 (y)回應(X)留言  (←)離開(h)說明",
        );
        let p2 = draw(
            "第二頁內文\n\
             推 friend: 推推                                               12/14 22:01\n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
             \n\
              瀏覽 第 2/2 頁 (100%)  目前顯示: 第 23~25 行 (y)回應(X)留言  (←)離開(h)說明",
        );
        let mut c = in_board(vec![("r", p1), (" ", p2), ("q", list())]).await;
        let mut updates: Vec<(usize, usize, bool)> = Vec::new();
        let full = c
            .read_article_with(20024, |a, more| {
                updates.push((a.body.len(), a.replies.len(), more));
            })
            .await
            .unwrap();
        assert!(updates.len() >= 2, "expected first page + final progress, got {updates:?}");
        assert_eq!((updates[0].1, updates[0].2), (0, true), "first page should arrive before page 2 pushes");
        assert_eq!(updates.last().unwrap().2, false, "final progress before leave_article should set more=false");
        assert_eq!(full.replies.len(), 1);
        assert!(done(&c));
    }

    #[tokio::test]
    async fn tall_terminal_parses_80_row_article() {
        let mut screen = b"\x1b[H\x1b[2J".to_vec();
        screen.extend_from_slice("\x1b[1;1H 作者  tester00 (測試)                                        看板  Test".as_bytes());
        screen.extend_from_slice("\x1b[2;1H 標題  [測試] 80列終端機".as_bytes());
        screen.extend_from_slice("\x1b[3;1H 時間  Mon Dec 14 22:00:00 2026".as_bytes());
        screen.extend_from_slice("\x1b[4;1H───────────────────────────────────────".as_bytes());
        for row in 5..=60 {
            screen.extend_from_slice(format!("\x1b[{row};1H第 {row} 列內文").as_bytes());
        }
        screen.extend_from_slice(
            format!("\x1b[{TALL_ROWS};1H  瀏覽 第 1/1 頁 (100%)  目前顯示: 第 01~60 行 (y)回應(X)留言  (←)離開(h)說明").as_bytes(),
        );
        let mut list80 = b"\x1b[H\x1b[2J".to_vec();
        for (i, line) in fixture("ptt2-article-list").lines().enumerate() {
            let r = if i == 23 { TALL_ROWS } else { i + 1 };
            list80.extend_from_slice(format!("\x1b[{r};1H{line}").as_bytes());
        }
        let steps: Vec<(Vec<u8>, Vec<u8>)> = vec![
            (b"tester00,\r".to_vec(), password_prompt()),
            (b"secret\r".to_vec(), draw(&fixture("ptt2-main-menu"))),
            (b"sTest\r".to_vec(), list80.clone()),
            (b"r".to_vec(), screen),
            (b"q".to_vec(), list80),
        ];
        let mut c = Client::with_rows(Conn::Script(Script::new(welcome(), steps)), Rules::builtin(), TALL_ROWS).without_pacing();
        c.login("tester00", "secret", false).await.unwrap();
        c.enter_board("Test").await.unwrap();
        let a = c.read_article(20024).await.unwrap();
        assert_eq!(a.header.unwrap().title, "[測試] 80列終端機");
        assert!(a.body.len() >= 56, "expected 80-row single page to contain all 56 body lines, got {}", a.body.len());
        assert!(done(&c));
    }

    #[tokio::test]
    async fn enter_board_handles_multi_page_welcome_and_recover() {
        let mut welcome1 = "\x1b[H\x1b[2J\x1b[5;1H=== 看板進板畫面 ===".as_bytes().to_vec();
        welcome1.extend_from_slice("\x1b[24;1H請按任意鍵繼續".as_bytes());
        let welcome2 = "\x1b[H\x1b[2J\x1b[10;1H  [板主公告：投票進行中]".as_bytes().to_vec();
        let steps: Vec<(Vec<u8>, Vec<u8>)> = vec![
            (b"tester00,\r".to_vec(), password_prompt()),
            (b"secret\r".to_vec(), draw(&fixture("ptt2-main-menu"))),
            (b"sTest\r".to_vec(), welcome1),
            (b" ".to_vec(), welcome2),
            (b" ".to_vec(), draw(&fixture("ptt2-article-list"))),
            // recover_to_main_menu 從文章列表退回主選單
            (b"\x1b[D".to_vec(), draw(&fixture("ptt2-main-menu"))),
        ];
        let mut c = Client::new(Conn::Script(Script::new(welcome(), steps)), Rules::builtin()).without_pacing();
        c.login("tester00", "secret", false).await.unwrap();
        let list = c.enter_board("Test").await.unwrap();
        assert_eq!(list.board, "Test");
        c.recover_to_main_menu().await.unwrap();
        assert_eq!(c.recognize().page, Page::MainMenu);
        assert!(done(&c));
    }
}
