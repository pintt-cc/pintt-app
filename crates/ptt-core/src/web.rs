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
pub fn parse_article(html: &str) -> Option<Article> {
    let doc = Html::parse_document(html);
    let main = doc.select(&S_MAIN).next()?;
    let (mut author, mut nick, mut board, mut title, mut time) = (String::new(), String::new(), String::new(), String::new(), String::new());
    let mut body_text = String::new();
    let mut replies: Vec<Reply> = Vec::new();
    let plain = |kind: &str, text: &str| Reply { kind: kind.into(), user: String::new(), text: text.into(), time: String::new(), ip: None, floor: None, removed: false };
    let add_text = |replies: &mut Vec<Reply>, body: &mut String, t: &str| {
        if replies.is_empty() {
            body.push_str(t);
        } else {
            for l in t.split('\n').map(str::trim_end).filter(|l| !l.trim().is_empty()) {
                replies.push(plain(if l.starts_with('※') { "meta" } else { "note" }, l));
            }
        }
    };
    for node in main.children() {
        match node.value() {
            Node::Text(t) => add_text(&mut replies, &mut body_text, t),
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
                    add_text(&mut replies, &mut body_text, &t);
                }
            }
            _ => {}
        }
    }
    let mut body: Vec<Line> = body_text
        .trim_start_matches('\n')
        .split('\n')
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

    pub struct Fetcher {
        http: reqwest::Client,
        last: tokio::sync::Mutex<Option<Instant>>,
    }

    impl Fetcher {
        /// `user_agent`：照實標示（品牌設定），例如「PinTT/0.1 (+https://pintt.cc)」
        pub fn new(user_agent: &str) -> Result<Fetcher, Error> {
            let builder = reqwest::Client::builder().user_agent(user_agent).timeout(Duration::from_secs(20));
            #[cfg(target_os = "android")]
            let builder = builder.use_preconfigured_tls(android_tls()?);
            let http = builder.build().map_err(|e| Error::Http(e.to_string()))?;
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
