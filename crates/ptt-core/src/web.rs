//! 讀 www.ptt.cc 網頁版（不用登入、唯讀）。解析改寫自 PinTT 爬蟲（同一作者）。
//!
//! - 解析（`parse_index`、`parse_article`）是純函式，用錄下的網頁測試
//! - 抓取（`Fetcher`，功能 `web`）：User-Agent 照實由呼叫端給（品牌設定）；兩次請求至少間隔 1 秒；
//!   18 禁看板不會自動假裝已滿 18 歲，回 `Error::Over18`，由使用者自己確認後再帶 `over18 = true`
//!
//! 輸出沿用 BBS 的資料型別（`ArticleList`、`Article`），介面同一套畫面兩邊都能用：
//! 網頁版的文章沒有編號，用 `ListItem::pid`（文章代碼，例如 M.1796717231.A.489）。

use crate::article::{Article, Header, Line, Reply};
use crate::list::{ArticleList, ListItem};
use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("selector")
}

static S_CONTAINER: LazyLock<Selector> = LazyLock::new(|| sel("div.r-list-container"));
static S_TITLE: LazyLock<Selector> = LazyLock::new(|| sel("div.title"));
static S_TITLE_A: LazyLock<Selector> = LazyLock::new(|| sel("div.title > a"));
static S_AUTHOR: LazyLock<Selector> = LazyLock::new(|| sel("div.meta > div.author"));
static S_DATE: LazyLock<Selector> = LazyLock::new(|| sel("div.meta > div.date"));
static S_MARK: LazyLock<Selector> = LazyLock::new(|| sel("div.meta > div.mark"));
static S_NREC: LazyLock<Selector> = LazyLock::new(|| sel("div.nrec"));
static S_PAGING: LazyLock<Selector> = LazyLock::new(|| sel("div.btn-group-paging > a"));
static S_MAIN: LazyLock<Selector> = LazyLock::new(|| sel("#main-content"));
static S_META_TAG: LazyLock<Selector> = LazyLock::new(|| sel("span.article-meta-tag"));
static S_META_VAL: LazyLock<Selector> = LazyLock::new(|| sel("span.article-meta-value"));
static S_PUSH_TAG: LazyLock<Selector> = LazyLock::new(|| sel("span.push-tag"));
static S_PUSH_USER: LazyLock<Selector> = LazyLock::new(|| sel("span.push-userid"));
static S_PUSH_CONTENT: LazyLock<Selector> = LazyLock::new(|| sel("span.push-content"));
static S_PUSH_IPDT: LazyLock<Selector> = LazyLock::new(|| sel("span.push-ipdatetime"));
static S_BOARD_NAME: LazyLock<Selector> = LazyLock::new(|| sel("a.board"));

static RE_ARTICLE_HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/bbs/([A-Za-z0-9_-]+)/(M\.\d{9,11}\.A\.[0-9A-F]{3})\.html$").unwrap());
static RE_PAGE_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/index(\d+)\.html$").unwrap());
static RE_PUSH_IPDT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:(\d{1,3}(?:\.\d{1,3}){3})\s+)?(.*?)\s*$").unwrap());
static RE_AUTHOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\S+)\s*(?:\((.*)\))?\s*$").unwrap());
static RE_BOARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,32}$").unwrap());
static RE_PID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^M\.\d{9,11}\.A\.[0-9A-F]{3}$").unwrap());

fn text_of(e: ElementRef) -> String {
    e.text().collect::<String>().trim().to_string()
}

pub fn valid_board(name: &str) -> bool {
    RE_BOARD.is_match(name)
}

pub fn valid_pid(pid: &str) -> bool {
    RE_PID.is_match(pid)
}

/// 網址查詢字串的編碼（中文標題放進 ?q=）
pub fn query_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// 網頁版看板搜尋的查詢：同標題（thread:）、同作者（author:）、關鍵字
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebQuery {
    Thread(String),
    Author(String),
    Keyword(String),
}

impl WebQuery {
    pub fn q(&self) -> String {
        match self {
            WebQuery::Thread(t) => format!("thread:{}", base_title(t)),
            WebQuery::Author(a) => format!("author:{}", a.split_whitespace().next().unwrap_or("")),
            WebQuery::Keyword(k) => k.clone(),
        }
    }
}

/// 同主題串的標題：拿掉開頭的「Re: 」「Fw: 」（可能有好幾個）
pub fn base_title(t: &str) -> &str {
    let mut t = t.trim();
    loop {
        let lower = t.get(..3).map(|p| p.to_ascii_lowercase());
        match lower.as_deref() {
            Some("re:") | Some("fw:") => t = t[3..].trim_start(),
            _ => return t,
        }
    }
}

/// 熱門看板（www.ptt.cc/bbs/hotboards.html）的一列
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotBoard {
    pub name: String,
    /// 正在看板上的人數
    pub users: u32,
    /// 分類（綜合、閒談…）
    pub class: String,
    /// 看板標題（◎[八卦] …）
    pub title: String,
}

static S_HOT_ENT: LazyLock<Selector> = LazyLock::new(|| sel("div.b-ent"));
static S_HOT_NAME: LazyLock<Selector> = LazyLock::new(|| sel("div.board-name"));
static S_HOT_NUSER: LazyLock<Selector> = LazyLock::new(|| sel("div.board-nuser"));
static S_HOT_CLASS: LazyLock<Selector> = LazyLock::new(|| sel("div.board-class"));
static S_HOT_TITLE: LazyLock<Selector> = LazyLock::new(|| sel("div.board-title"));

/// 熱門看板頁 → 看板（依網頁順序，人多的在前）
pub fn parse_hotboards(html: &str) -> Vec<HotBoard> {
    let doc = Html::parse_document(html);
    let text = |e: ElementRef, s: &Selector| e.select(s).next().map(text_of).unwrap_or_default();
    doc.select(&S_HOT_ENT)
        .filter_map(|e| {
            let name = text(e, &S_HOT_NAME);
            valid_board(&name).then(|| HotBoard {
                users: text(e, &S_HOT_NUSER).trim().parse().unwrap_or(0),
                class: text(e, &S_HOT_CLASS),
                title: text(e, &S_HOT_TITLE),
                name,
            })
        })
        .collect()
}

/// 一頁看板列表與「上頁」的頁碼
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexPage {
    pub list: ArticleList,
    pub prev_page: Option<u32>,
}

/// 「Re: 」「Fw: 」開頭的標題：拆成類型與標題（與 BBS 列表一致）
fn split_kind(title: &str) -> (String, String) {
    if let Some(t) = title.strip_prefix("Re: ") {
        ("R:".into(), t.to_string())
    } else if let Some(t) = title.strip_prefix("Fw: ") {
        ("轉".into(), t.to_string())
    } else {
        ("□".into(), title.to_string())
    }
}

/// 看板列表頁：一般文章（由新到舊）加上置底文章（放最後，與 BBS 相同）。
/// 已刪除的文章（沒有連結）也列出來，`pid` 是 None，介面不能點。
pub fn parse_index(html: &str, board_hint: &str) -> IndexPage {
    let doc = Html::parse_document(html);
    let board = doc.select(&S_BOARD_NAME).next().map(text_of).map(|b| b.trim_start_matches("看板").trim().to_string()).filter(|b| valid_board(b)).unwrap_or_else(|| board_hint.to_string());
    let mut normal = Vec::new();
    let mut pinned = Vec::new();
    if let Some(container) = doc.select(&S_CONTAINER).next() {
        let mut after_sep = false;
        for child in container.children().filter_map(ElementRef::wrap) {
            let classes: Vec<&str> = child.value().classes().collect();
            if classes.contains(&"r-list-sep") {
                after_sep = true;
                continue;
            }
            if !classes.contains(&"r-ent") {
                continue;
            }
            let pid = child
                .select(&S_TITLE_A)
                .next()
                .and_then(|a| a.value().attr("href"))
                .and_then(|h| RE_ARTICLE_HREF.captures(h))
                .map(|c| c[2].to_string());
            let raw_title = child.select(&S_TITLE).next().map(text_of).unwrap_or_default();
            let (kind, title) = split_kind(&raw_title);
            let item = ListItem {
                number: None,
                pid,
                pinned: after_sep,
                cursor: false,
                mark: child.select(&S_MARK).next().map(text_of).and_then(|m| m.chars().next()).unwrap_or(' '),
                net: child.select(&S_NREC).next().map(text_of).and_then(|t| crate::list::parse_net(&t)).unwrap_or(0),
                date: child.select(&S_DATE).next().map(text_of).unwrap_or_default(),
                author: child.select(&S_AUTHOR).next().map(text_of).unwrap_or_default(),
                kind,
                title,
            };
            if after_sep { pinned.push(item) } else { normal.push(item) }
        }
    }
    normal.reverse();
    normal.extend(pinned);
    let prev_page = doc
        .select(&S_PAGING)
        .find(|a| text_of(*a).contains("上頁"))
        .and_then(|a| a.value().attr("href"))
        .and_then(|h| RE_PAGE_NUM.captures(h))
        .and_then(|c| c[1].parse().ok());
    IndexPage { list: ArticleList { board, items: normal }, prev_page }
}

/// 文章頁：標頭、內文（※ 開頭為系統訊息）、推文；作者夾在推文之間的文字依順序放在推文裡
/// 解析裸露的文字形式推文行（「推 帳號: 內容 [IP] MM/DD HH:MM」）。
/// 作者編輯文章或替推文加上底色標記（如發錢文）時，PTT 網頁版會把受影響的推文
/// 脫離 `div.push` 直接輸出成純文字／裸露 `<span>` 行。
fn parse_text_push_line(line: &str) -> Option<Reply> {
    let line = line.trim_end();
    let tag = line.chars().next().filter(|c| matches!(c, '推' | '噓' | '→'))?;
    let rest = line[tag.len_utf8()..].strip_prefix(' ')?;
    let (user, rest) = rest.split_once(':')?;
    let user = user.trim();
    if !(2..=12).contains(&user.len()) || !user.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if rest.len() < 11 || !line.is_char_boundary(line.len() - 11) {
        return None;
    }
    let time = &line[line.len() - 11..];
    let tb = time.as_bytes();
    let valid_time = tb.len() == 11
        && tb[2] == b'/'
        && tb[5] == b' '
        && tb[8] == b':'
        && [0, 1, 3, 4, 6, 7, 9, 10].iter().all(|&i| tb[i].is_ascii_digit());
    if !valid_time {
        return None;
    }
    let is_ipv4 = |t: &str| {
        let mut n = 0;
        t.split('.').all(|p| {
            n += 1;
            (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|v| v <= 255)
        }) && n == 4
    };
    let before = rest[..rest.len() - 11].trim_end();
    let (content, ip) = match before.rsplit_once(char::is_whitespace) {
        Some((c, t)) if is_ipv4(t) => (c, Some(t.to_string())),
        None if is_ipv4(before) => ("", Some(before.to_string())),
        _ => (before, None),
    };
    let kind = match tag {
        '推' => "push",
        '噓' => "boo",
        _ => "arrow",
    };
    Some(Reply {
        kind: kind.into(),
        user: user.to_string(),
        text: content.trim().to_string(),
        time: time.to_string(),
        ip,
        floor: None,
        removed: false,
    })
}

fn push_text_line(replies: &mut Vec<Reply>, l: &str) {
    if let Some(r) = parse_text_push_line(l) {
        replies.push(r);
        return;
    }
    let l = l.trim();
    if l.is_empty() {
        return;
    }
    // 「轉錄至看板 X                        12/13 08:41」中間一長串空白縮成兩格
    let mut text = String::new();
    let mut spaces = 0;
    for c in l.chars() {
        if c == ' ' {
            spaces += 1;
            if spaces <= 2 {
                text.push(c);
            }
        } else {
            spaces = 0;
            text.push(c);
        }
    }
    let kind = if text.starts_with('※') { "meta" } else { "note" };
    replies.push(Reply { kind: kind.into(), user: String::new(), text, time: String::new(), ip: None, floor: None, removed: false });
}

pub fn parse_article(html: &str) -> Option<Article> {
    let doc = Html::parse_document(html);
    let main = doc.select(&S_MAIN).next()?;
    let (mut author, mut nick, mut board, mut title, mut time) = (String::new(), String::new(), String::new(), String::new(), String::new());
    let mut body_text = String::new();
    let mut replies: Vec<Reply> = Vec::new();
    // 推文之間的文字（作者的註解、※ 轉錄／編輯紀錄）：一行常由好幾個 <span> 組成，先接起來，遇到換行才算一行
    let mut pending = String::new();
    fn emit_lines(replies: &mut Vec<Reply>, pending: &mut String, all: bool) {
        while let Some(i) = pending.find('\n') {
            let line: String = pending[..i].to_string();
            pending.drain(..=i);
            push_text_line(replies, &line);
        }
        if all {
            push_text_line(replies, pending);
            pending.clear();
        }
    }
    let add_text = |replies: &mut Vec<Reply>, body: &mut String, pending: &mut String, t: &str| {
        if replies.is_empty() {
            body.push_str(t);
        } else {
            pending.push_str(t);
            emit_lines(replies, pending, false);
        }
    };
    for node in main.children() {
        match node.value() {
            Node::Text(t) => add_text(&mut replies, &mut body_text, &mut pending, t),
            Node::Element(_) => {
                let el = ElementRef::wrap(node).expect("element");
                let classes: Vec<&str> = el.value().classes().collect();
                if classes.contains(&"article-metaline") || classes.contains(&"article-metaline-right") {
                    let tag = el.select(&S_META_TAG).next().map(text_of).unwrap_or_default();
                    let val = el.select(&S_META_VAL).next().map(text_of).unwrap_or_default();
                    match tag.as_str() {
                        "作者" => {
                            if let Some(c) = RE_AUTHOR.captures(&val) {
                                author = c[1].to_string();
                                nick = c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
                            }
                        }
                        "看板" => board = val,
                        "標題" => title = val,
                        "時間" => time = val,
                        _ => {}
                    }
                } else if classes.contains(&"push") {
                    emit_lines(&mut replies, &mut pending, true);
                    let Some(user) = el.select(&S_PUSH_USER).next().map(text_of).filter(|u| !u.is_empty()) else { continue };
                    let tag = el.select(&S_PUSH_TAG).next().map(text_of).unwrap_or_default();
                    let content: String = el.select(&S_PUSH_CONTENT).next().map(|c| c.text().collect()).unwrap_or_default();
                    let content = content.strip_prefix(':').unwrap_or(&content).trim().to_string();
                    let ipdt: String = el.select(&S_PUSH_IPDT).next().map(|e| e.text().collect()).unwrap_or_default();
                    let cap = RE_PUSH_IPDT.captures(&ipdt);
                    let kind = match tag.trim() {
                        "推" => "push",
                        "噓" => "boo",
                        _ => "arrow",
                    };
                    replies.push(Reply {
                        kind: kind.into(),
                        user,
                        text: content,
                        time: cap.as_ref().and_then(|c| c.get(2)).map(|m| m.as_str().to_string()).unwrap_or_default(),
                        ip: cap.as_ref().and_then(|c| c.get(1)).map(|m| m.as_str().to_string()),
                        floor: None,
                        removed: false,
                    });
                } else if classes.contains(&"richcontent") {
                    // ptt.cc 自動產生的圖片預覽，不屬於原文
                } else {
                    let t: String = el.text().collect();
                    add_text(&mut replies, &mut body_text, &mut pending, &t);
                }
            }
            _ => {}
        }
    }
    emit_lines(&mut replies, &mut pending, true);
    // 若系統頁尾（最後一行 ※ 發信站:/※ 文章網址:/※ 轉錄者:）之後有裸露推文行（例如發錢文開頭推文被加底色標記，
    // 在第一個 div.push 之前），把它們從內文提到推文區最前面
    let raw_lines: Vec<&str> = body_text.trim_start_matches('\n').split('\n').collect();
    let footer_end = raw_lines
        .iter()
        .rposition(|l| l.starts_with("※ 發信站:") || l.starts_with("※ 文章網址:") || l.starts_with("※ 轉錄者:"));
    let mut leading_replies: Vec<Reply> = Vec::new();
    let mut kept_lines: Vec<&str> = Vec::with_capacity(raw_lines.len());
    let mut in_text_pushes = false;
    for (idx, l) in raw_lines.into_iter().enumerate() {
        if in_text_pushes || footer_end.is_some_and(|fe| idx > fe) {
            if let Some(r) = parse_text_push_line(l) {
                leading_replies.push(r);
                in_text_pushes = true;
                continue;
            }
            if in_text_pushes {
                push_text_line(&mut leading_replies, l);
                continue;
            }
        }
        kept_lines.push(l);
    }
    if !leading_replies.is_empty() {
        leading_replies.extend(replies);
        replies = leading_replies;
    }
    let mut body: Vec<Line> = kept_lines
        .into_iter()
        .map(|l| if l.trim_start().starts_with('※') { Line::Meta(l.trim().to_string()) } else { Line::Body(l.trim_end().to_string()) })
        .collect();
    while matches!(body.last(), Some(Line::Body(s)) if s.trim().is_empty()) {
        body.pop();
    }
    let header = (!author.is_empty() || !title.is_empty()).then(|| Header { author, nick, board, title, time });
    let pid = crate::article::pid_of(&body);
    Some(Article { header, body, replies, pid })
}

/// 這一頁是不是「您是否已滿 18 歲」的確認頁
pub fn is_over18_gate(html: &str) -> bool {
    html.contains("over18-notice") || (html.contains("/ask/over18") && !html.contains("r-list-container") && !html.contains("main-content"))
}

#[cfg(feature = "web")]
pub use fetch::*;

#[cfg(feature = "web")]
mod fetch {
    use super::*;
    use std::time::Duration;
    use tokio::time::Instant;

    pub const BASE: &str = "https://www.ptt.cc";
    /// 兩次請求至少間隔
    pub const MIN_GAP: Duration = Duration::from_secs(1);

    #[derive(Debug, thiserror::Error)]
    pub enum Error {
        #[error("這個看板需要確認已滿 18 歲")]
        Over18,
        #[error("找不到（可能已刪除，或看板名稱不對）")]
        NotFound,
        #[error("看板或文章代碼格式不對")]
        BadName,
        #[error("網頁格式跟預期不同")]
        Unexpected,
        #[error("連線失敗：{0}")]
        Http(String),
    }

    /// Android 的 TLS 設定：Mozilla 根憑證清單（webpki-roots）＋aws-lc-rs（和 reqwest 用的相同）
    #[cfg(target_os = "android")]
    fn android_tls() -> Result<rustls::ClientConfig, Error> {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Ok(rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Http(e.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth())
    }

    /// HTTP 客戶端（照實標示 User-Agent；Android 用自帶的根憑證）。網頁版與圖片下載共用
    pub fn http_client(user_agent: &str, timeout: Duration) -> Result<reqwest::Client, Error> {
        let builder = reqwest::Client::builder().user_agent(user_agent).timeout(timeout);
        #[cfg(target_os = "android")]
        let builder = builder.use_preconfigured_tls(android_tls()?);
        builder.build().map_err(|e| Error::Http(e.to_string()))
    }

    pub struct Fetcher {
        http: reqwest::Client,
        last: tokio::sync::Mutex<Option<Instant>>,
    }

    impl Fetcher {
        /// `user_agent`：照實標示（品牌設定），例如「PinTT/0.1 (+https://pintt.cc)」
        pub fn new(user_agent: &str) -> Result<Fetcher, Error> {
            let http = http_client(user_agent, Duration::from_secs(20))?;
            Ok(Fetcher { http, last: tokio::sync::Mutex::new(None) })
        }

        async fn get(&self, path: &str, over18: bool) -> Result<String, Error> {
            {
                let mut last = self.last.lock().await;
                if let Some(t) = *last {
                    tokio::time::sleep_until(t + MIN_GAP).await;
                }
                *last = Some(Instant::now());
            }
            let mut req = self.http.get(format!("{BASE}{path}"));
            if over18 {
                req = req.header(reqwest::header::COOKIE, "over18=1");
            }
            let res = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
            if res.status() == reqwest::StatusCode::NOT_FOUND {
                return Err(Error::NotFound);
            }
            if res.url().path().starts_with("/ask/over18") {
                return Err(Error::Over18);
            }
            if !res.status().is_success() {
                return Err(Error::Http(format!("HTTP {}", res.status())));
            }
            let html = res.text().await.map_err(|e| Error::Http(e.to_string()))?;
            if is_over18_gate(&html) {
                return Err(Error::Over18);
            }
            Ok(html)
        }

        /// 抓任意 https 網址的文字（例如線上規則檔），最多 1 MB。和讀 www.ptt.cc 用同一個照實標示的 User-Agent
        pub async fn fetch_text(&self, url: &str) -> Result<String, Error> {
            if !url.starts_with("https://") {
                return Err(Error::BadName);
            }
            let res = self.http.get(url).send().await.map_err(|e| Error::Http(e.to_string()))?;
            if res.status() == reqwest::StatusCode::NOT_FOUND {
                return Err(Error::NotFound);
            }
            if !res.status().is_success() {
                return Err(Error::Http(format!("HTTP {}", res.status())));
            }
            let bytes = res.bytes().await.map_err(|e| Error::Http(e.to_string()))?;
            if bytes.len() > 1 << 20 {
                return Err(Error::Unexpected);
            }
            String::from_utf8(bytes.to_vec()).map_err(|_| Error::Unexpected)
        }

        /// 看板列表；page = None 是最新一頁
        pub async fn board(&self, board: &str, page: Option<u32>, over18: bool) -> Result<IndexPage, Error> {
            if !valid_board(board) {
                return Err(Error::BadName);
            }
            let path = match page {
                Some(p) => format!("/bbs/{board}/index{p}.html"),
                None => format!("/bbs/{board}/index.html"),
            };
            let html = self.get(&path, over18).await?;
            let page = parse_index(&html, board);
            if !html.contains("r-list-container") {
                return Err(Error::Unexpected);
            }
            Ok(page)
        }

        /// 看板裡搜尋（網頁版的 /bbs/板/search）：同標題、同作者、關鍵字；page 從 1 開始
        pub async fn search(&self, board: &str, query: &WebQuery, page: u32, over18: bool) -> Result<IndexPage, Error> {
            if !valid_board(board) {
                return Err(Error::BadName);
            }
            let q = query.q();
            if q.trim().is_empty() || q.ends_with(':') {
                return Err(Error::BadName);
            }
            let path = format!("/bbs/{board}/search?page={}&q={}", page.max(1), query_encode(&q));
            let html = self.get(&path, over18).await?;
            if !html.contains("r-list-container") {
                return Err(Error::Unexpected);
            }
            // 搜尋結果本來就是新的在上面（看板列表是舊的在上面，parse_index 會反過來）：轉回來
            let mut p = parse_index(&html, board);
            p.list.items.reverse();
            Ok(p)
        }

        /// 熱門看板
        pub async fn hot_boards(&self) -> Result<Vec<HotBoard>, Error> {
            let html = self.get("/bbs/hotboards.html", false).await?;
            let list = parse_hotboards(&html);
            if list.is_empty() {
                return Err(Error::Unexpected);
            }
            Ok(list)
        }

        pub async fn article(&self, board: &str, pid: &str, over18: bool) -> Result<Article, Error> {
            if !valid_board(board) || !valid_pid(pid) {
                return Err(Error::BadName);
            }
            let html = self.get(&format!("/bbs/{board}/{pid}.html"), over18).await?;
            parse_article(&html).ok_or(Error::Unexpected)
        }

        /// 原始網頁（只給命令列工具錄測試資料用）
        pub async fn raw(&self, path: &str, over18: bool) -> Result<String, Error> {
            self.get(path, over18).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighted_pushes_before_first_div_push() {
        let html = r#"<div id="main-content"><div class="article-metaline"><span class="article-meta-tag">作者</span><span class="article-meta-value">DKEE (D)</span></div><div class="article-metaline"><span class="article-meta-tag">標題</span><span class="article-meta-value">[閒聊] 發錢</span></div><div class="article-metaline"><span class="article-meta-tag">時間</span><span class="article-meta-value">Mon Dec 14 13:40:00 2026</span></div>發30Px100樓

--
<span class="f2">※ 發信站: 批踢踢實業坊(ptt.cc), 來自: 114.25.223.82 (臺灣)
</span><span class="f2">※ 文章網址: <a href="https://www.ptt.cc/bbs/C_Chat/M.1797226854.A.5C1.html">https://www.ptt.cc/bbs/C_Chat/M.1797226854.A.5C1.html</a>
</span><span class="hl">推 </span><span class="f3 b1 hl">gsock</span><span class="f3">: 賀                                                      </span> 12/14 13:41
<span class="f1 hl">→ </span><span class="f3 b1 hl">igfyv16</span><span class="f3">: 好 但課金系統修好了嗎                                 </span> 12/14 13:41 
<div class="push"><span class="hl push-tag">推 </span><span class="f3 hl push-userid">anumber</span><span class="f3 push-content">: 好好好</span><span class="push-ipdatetime"> 12/14 13:44
</span></div><span class="hl">推 </span><span class="f3 b1 hl">Iamtheking</span><span class="f3">: 讚                                                 </span> 12/14 13:45
<span class="f1 hl">＠ 以上底色標記100位，每人30P(稅前)發送完成!  by PTT Star 4.0.0 Beta 16</span>
<span class="f2">※ 編輯: DKEE (114.25.223.82 臺灣), 12/14/2026 16:42:59
</span></div>"#;
        let a = parse_article(html).unwrap();
        let body_joined: String = a.body.iter().map(|l| match l { Line::Body(s) | Line::Meta(s) => s.as_str(), _ => "" }).collect::<Vec<_>>().join("\n");
        assert!(!body_joined.contains("gsock") && !body_joined.contains("igfyv16"), "{body_joined}");
        assert_eq!(a.replies.len(), 6);
        assert_eq!((a.replies[0].kind.as_str(), a.replies[0].user.as_str(), a.replies[0].text.as_str()), ("push", "gsock", "賀"));
        assert_eq!((a.replies[1].kind.as_str(), a.replies[1].user.as_str(), a.replies[1].text.as_str()), ("arrow", "igfyv16", "好 但課金系統修好了嗎"));
        assert_eq!((a.replies[2].kind.as_str(), a.replies[2].user.as_str()), ("push", "anumber"));
        assert_eq!((a.replies[3].kind.as_str(), a.replies[3].user.as_str(), a.replies[3].text.as_str()), ("push", "Iamtheking", "讚"));
        assert_eq!(a.replies[4].kind.as_str(), "note");
        assert_eq!(a.replies[5].kind.as_str(), "meta");
    }
}
