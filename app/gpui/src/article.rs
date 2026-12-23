//! 文章頁：標題、作者、內文，下面接推文串（Threads 式）。同一人連續的推／噓／→ 併成一塊，只顯示一次帳號。
//! 用 gpui 的 list：每列高度不同，只排版看得到的部分，幾千則推文也一樣順。
//!
//! 內文依 `ptt_core::rich` 分成段落、引述框、結尾的簽名檔與發信站（規則同 PinTT 網站）：
//! - 網址可以點（PTT 文章網址在 App 裡開，其他交給系統瀏覽器）；文章代碼（#1h5uvh1m）可以點
//! - 圖片網址在段落下面預覽、YouTube 顯示預覽圖卡片；推文裡的圖片顯示小縮圖。引述裡只顯示連結
//! - 時間一律「2026-12-09 Wed 23:39」（推文補上年份）
//! - 圖片、影片、網頁預覽緊接在自己那一行網址下面（同一個網址只預覽第一次）
//! - 點一則推文：同一個帳號在這篇的推文都標出來（同 pttweb），再點一次取消
//! - 右上角「收藏」；打開的文章記進瀏覽記錄（見 library.rs，存在這台裝置）
//!
//! 看板文章下面有推文列（推／噓／→、內容、送出要再按一次確認）與回文按鈕；信件與網頁版文章只能看。

use crate::theme::Theme;
use gpui::{
    AnyElement, Bounds, Context, ElementId, Entity, HighlightStyle, Hsla, ListAlignment, ListState, ObjectFit, Pixels, Role, SharedString, StyledText, UnderlineStyle, WeakEntity, Window, div, img, list,
    prelude::*, px, relative,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use ptt_core::article::{Article, Line, Reply};
use ptt_core::rich::{self, Block, Media, Span};
use ptt_core::session::PushKind;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// 內文裡可以點的東西
#[derive(Clone, Debug)]
pub enum Link {
    /// 一般網址：系統瀏覽器
    Url(String),
    /// PTT 文章網址：在 App 裡開
    PttArticle { board: String, pid: String },
    /// 文章代碼；沒寫看板時是這篇的看板
    Aid { board: Option<String>, aid: String },
    /// 全螢幕看圖：這篇的圖（原網址, 顯示用網址）與點的是第幾張
    Image { items: Rc<Vec<crate::viewer::Item>>, index: usize },
    /// 同標題（同主題串）或同作者的文章：在這個看板裡搜尋
    Same { board: String, author: bool, value: String },
}

/// PinTT 上同板近兩天的熱門文章（文章最後）
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Related {
    pub board: String,
    pub ptt_id: String,
    pub title: String,
    pub net: i32,
}

/// PinTT 為這篇整理好的資料（/api/app/a/板/檔名）
#[derive(Debug, serde::Deserialize)]
struct Extras {
    #[serde(default)]
    previews: Vec<ExtraPreview>,
    #[serde(default)]
    related: Vec<Related>,
}

#[derive(Debug, serde::Deserialize)]
struct ExtraPreview {
    url: String,
    title: Option<String>,
    description: Option<String>,
    site: Option<String>,
    img: Option<String>,
}

/// 文章頁的動作，交給 Root 處理
pub enum ArticleAction {
    Push { kind: PushKind, text: String },
    Reply,
    Edit { body: String },
    Delete,
}

type OnAction = Rc<dyn Fn(ArticleAction, &mut Window, &mut gpui::App)>;
pub type OnLink = Rc<dyn Fn(Link, &mut Window, &mut gpui::App)>;

/// 推文列的狀態
struct PushBar {
    input: Entity<InputState>,
    kind: PushKind,
    /// 推文一行最多幾欄（中文字 2 欄）
    room: usize,
    /// 已經按了一次送出，等確認
    confirming: bool,
    busy: bool,
}

/// 字串佔幾欄（中日韓全形 2 欄）
fn cols(s: &str) -> usize {
    s.chars().map(|c| if (c as u32) < 0x1100 { 1 } else { 2 }).sum()
}

/// 一段文字與其中可以點的範圍
#[derive(Clone)]
struct Rich {
    text: SharedString,
    links: Vec<(Range<usize>, Link)>,
    /// 段落裡的圖片、影片（依出現順序、不重複）：（原網址, 媒體）
    media: Vec<(String, Media)>,
    /// 其他網頁的網址：段落下面顯示預覽卡片（不重複）
    cards: Vec<String>,
}

fn link_of(url: &str) -> Link {
    match rich::ptt_article(url) {
        Some((board, pid)) => Link::PttArticle { board, pid },
        None => Link::Url(url.to_string()),
    }
}

fn rich_text(text: &str) -> Rich {
    let mut out = String::new();
    let mut links = Vec::new();
    let mut media: Vec<(String, Media)> = Vec::new();
    let mut cards: Vec<String> = Vec::new();
    for sp in rich::spans(text) {
        let start = out.len();
        match sp {
            Span::Text(s) => out.push_str(&s),
            Span::Url(u) => {
                out.push_str(&u);
                match rich::media(&u) {
                    Some(m) if !media.iter().any(|(x, _)| *x == u) => media.push((u.clone(), m)),
                    Some(_) => {}
                    None if rich::ptt_article(&u).is_none() && !cards.contains(&u) => cards.push(u.clone()),
                    None => {}
                }
                links.push((start..out.len(), link_of(&u)));
            }
            Span::Ref { text, board, aid } => {
                out.push_str(&text);
                links.push((start..out.len(), Link::Aid { board, aid }));
            }
        }
    }
    Rich { text: out.into(), links, media, cards }
}

/// 推文快速篩選（全部／只看推／只看噓／只看原PO／只看含圖）
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PushFilter {
    #[default]
    All,
    Push,
    Boo,
    Op,
    Images,
}

#[derive(Clone)]
enum Row {
    Header { title: SharedString, author: SharedString, time: SharedString, board: SharedString },
    Text(Rich),
    Quote { header: Option<Rich>, lines: Vec<(u8, Rich)> },
    Sys(Rich),
    PushStats { total: u32, push: u32, boo: u32, arrow: u32, op: u32, images: u32 },
    Replies {
        items: Vec<(Reply, u32, SharedString, Rich)>,
        floor_label: SharedString,
        is_op: bool,
        ip: Option<SharedString>,
        aria_label: SharedString,
    },
    Note { text: SharedString, meta: bool },
    /// 文章最後：同標題、同作者的文章
    Tools { board: String, title: String, author: String },
    /// PinTT 上同板的熱門文章
    Related(Rc<Vec<Related>>),
}

pub struct ArticleView {
    /// 未篩選前的完整列（切換推文篩選時從這裡重建顯示列）
    all_rows: Rc<Vec<Row>>,
    rows: Rc<Vec<Row>>,
    filter: PushFilter,
    state: ListState,
    push: Option<PushBar>,
    on_action: Option<OnAction>,
    on_link: Option<OnLink>,
    /// 推文送出後的結果或錯誤
    status: Option<SharedString>,
    /// 正在看誰的推文（點了一則推文）與同作者推文列索引（1/N 導覽）
    focus_user: Option<String>,
    focus_rows: Vec<usize>,
    focus_pos: usize,
    /// 文章內關鍵字／樓層即時搜尋
    search_open: bool,
    search_input: Option<Entity<InputState>>,
    search_query: String,
    search_hits: Vec<usize>,
    search_pos: usize,
    /// 目前因黑名單隱藏的推文組數
    blocked_hidden: usize,
    /// 上次建構顯示列時的黑名單人數（從設定回來時自動同步）
    blocked_ver: usize,
    /// 本文裡的圖（依出現順序）：全螢幕看圖時可以左右換
    gallery: Rc<Vec<crate::viewer::Item>>,
    /// 收藏與瀏覽記錄用：（看板, 文章檔名, 標題, 作者）；信件沒有
    entry: Option<(String, String, String, String)>,
    bookmarked: bool,
    /// 已經問過 PinTT（連結預覽、同板熱門）
    extras_asked: bool,
    related: Option<Rc<Vec<Related>>>,
    /// 推文幾則（追蹤用）
    replies: u32,
    tracked: bool,
    /// 文章作者帳號（不含暱稱）與目前登入的使用者帳號：相同才顯示修改／刪除
    author: Option<String>,
    me_user: Option<String>,
    /// 可修改的內文（簽名分隔線 `--`／發信站之前）
    raw_body: String,
    confirm_delete: bool,
    deleting: bool,
}

/// 擷取可修改的文章內文（停在 `--`、發信站、編輯紀錄之前）
fn editable_body(a: &Article) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in &a.body {
        match line {
            Line::Body(s) => {
                if s.trim() == "--" {
                    break;
                }
                out.push(s.as_str());
            }
            Line::Meta(_) | Line::Comment(_) => break,
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn author_id(a: &Article) -> Option<String> {
    a.header.as_ref().and_then(|h| h.author.split_whitespace().next()).filter(|s| !s.is_empty()).map(str::to_string)
}

/// 推文（推、噓、→）幾則
fn reply_count(a: &Article) -> u32 {
    a.replies.iter().filter(|r| ["push", "boo", "arrow"].contains(&r.kind.as_str())).count() as u32
}

/// 收藏與瀏覽記錄用的資料：有看板與文章檔名才算（信件沒有）
fn entry_of(a: &Article) -> Option<(String, String, String, String)> {
    let h = a.header.as_ref()?;
    let pid = a.pid.clone()?;
    if h.board.is_empty() {
        return None;
    }
    Some((h.board.clone(), pid, h.title.clone(), h.author.clone()))
}

/// 本文（不含推文）裡的圖，依出現順序
fn gallery_of(rows: &[Row]) -> Rc<Vec<crate::viewer::Item>> {
    let mut v = Vec::new();
    for r in rows {
        if let Row::Text(rt) = r {
            for (u, m) in &rt.media {
                if let Media::Image(src) = m {
                    v.push((u.clone(), src.clone()));
                }
            }
        }
    }
    Rc::new(v)
}

/// 連續、同一人、同一種（推／噓／→）的推文併成一組；新格式留言每則有自己的樓層，不合併
fn rows_of(a: Article) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut post_ym = None;
    let article_author = author_id(&a);
    let tools = a.header.as_ref().filter(|h| !h.board.is_empty() && !h.title.is_empty()).map(|h| Row::Tools { board: h.board.clone(), title: h.title.clone(), author: h.author.split_whitespace().next().unwrap_or("").to_string() });
    if let Some(h) = &a.header {
        post_ym = rich::parse_post_time(&h.time).map(|(y, m, ..)| (y, m));
        rows.push(Row::Header { title: h.title.clone().into(), author: h.author.clone().into(), time: rich::post_time(&h.time).into(), board: h.board.clone().into() });
    }
    let lines: Vec<String> = a
        .body
        .into_iter()
        .filter_map(|l| match l {
            Line::Body(s) | Line::Meta(s) => Some(s),
            Line::Comment(_) => None,
        })
        .collect();
    // 已經預覽過的網址：同一個網址在文章裡出現好幾次只預覽第一次
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for b in rich::blocks(&lines) {
        match b {
            // 長段落以空行分開成好幾列（捲動時只排版看得到的）；有預覽的網址那一行之後也切開，
            // 圖片、影片、網頁預覽就緊接在自己那一行下面，不會全部堆在段落最後
            Block::Text(ls) => {
                let mut para: Vec<String> = Vec::new();
                let mut flush = |para: &mut Vec<String>, rows: &mut Vec<Row>| {
                    if !para.is_empty() {
                        let mut r = rich_text(&para.join("\n"));
                        r.media.retain(|(u, _)| seen.insert(u.clone()));
                        r.cards.retain(|u| seen.insert(u.clone()));
                        rows.push(Row::Text(r));
                        para.clear();
                    }
                };
                for l in ls {
                    if l.trim().is_empty() {
                        flush(&mut para, &mut rows);
                        continue;
                    }
                    let previews = rich::spans(&l).iter().any(|s| matches!(s, Span::Url(u) if rich::ptt_article(u).is_none()));
                    para.push(l);
                    if previews {
                        flush(&mut para, &mut rows);
                    }
                }
                flush(&mut para, &mut rows);
            }
            Block::Quote { header, lines } => rows.push(Row::Quote {
                header: header.map(|h| rich_text(h.trim_start_matches("※").trim())),
                lines: lines.into_iter().map(|(d, l)| (d, rich_text(&l))).collect(),
            }),
            Block::Sys(ls) => rows.push(Row::Sys(rich_text(&ls.join("\n")))),
        }
    }
    let (mut push_n, mut boo_n, mut arrow_n, mut other_n, mut op_n) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for r in &a.replies {
        let is_reply = match r.kind.as_str() {
            "push" => {
                push_n += 1;
                true
            }
            "boo" => {
                boo_n += 1;
                true
            }
            "arrow" => {
                arrow_n += 1;
                true
            }
            "note" | "meta" => false,
            _ => {
                other_n += 1;
                true
            }
        };
        if is_reply && article_author.as_deref().is_some_and(|au| !au.is_empty() && au.eq_ignore_ascii_case(&r.user)) {
            op_n += 1;
        }
    }
    let total_replies = push_n + boo_n + arrow_n + other_n;
    let stats_row_ix = if total_replies > 0 {
        let ix = rows.len();
        rows.push(Row::PushStats { total: total_replies, push: push_n, boo: boo_n, arrow: arrow_n, op: op_n, images: 0 });
        Some(ix)
    } else {
        None
    };
    let mut group: Vec<(Reply, u32, SharedString, Rich)> = Vec::new();
    let flush = |group: &mut Vec<(Reply, u32, SharedString, Rich)>, rows: &mut Vec<Row>| {
        if !group.is_empty() {
            let items = std::mem::take(group);
            let (f, first_floor, ftime, _) = &items[0];
            let last_floor = items.last().map(|x| x.1).unwrap_or(*first_floor);
            let floor_label: SharedString = if last_floor > *first_floor {
                format!("{first_floor}–{last_floor}F").into()
            } else {
                format!("{first_floor}F").into()
            };
            let is_op = article_author.as_deref().is_some_and(|a| !a.is_empty() && a.eq_ignore_ascii_case(&f.user));
            let ip = f.ip.as_deref().filter(|s| !s.is_empty()).map(|s| SharedString::from(s.to_string()));
            let aria_label: SharedString = format!(
                "{floor_label} {} {}{} {}：{}",
                tag(&f.kind),
                f.user,
                if is_op { " 原PO" } else { "" },
                ftime,
                items.iter().map(|(r, ..)| if r.removed { "（已被板主移除）" } else { r.text.as_str() }).collect::<Vec<_>>().join(" ")
            )
            .into();
            rows.push(Row::Replies { items, floor_label, is_op, ip, aria_label });
        }
    };
    let mut floor_seq: u32 = 0;
    let mut img_replies: u32 = 0;
    for r in a.replies {
        if r.kind == "note" || r.kind == "meta" {
            flush(&mut group, &mut rows);
            rows.push(Row::Note { text: r.text.clone().into(), meta: r.kind == "meta" });
            continue;
        }
        floor_seq += 1;
        let floor = r.floor.unwrap_or(floor_seq);
        let same = group.first().is_some_and(|(f, ..)| !r.user.is_empty() && f.user == r.user && f.kind == r.kind && ["push", "boo", "arrow"].contains(&r.kind.as_str()));
        if !same {
            flush(&mut group, &mut rows);
        }
        let time: SharedString = rich::push_time(post_ym, &r.time).into();
        let text = rich_text(&r.text);
        if !r.removed && !text.media.is_empty() {
            img_replies += 1;
        }
        group.push((r, floor, time, text));
    }
    flush(&mut group, &mut rows);
    if let Some(ix) = stats_row_ix
        && let Some(Row::PushStats { images, .. }) = rows.get_mut(ix)
    {
        *images = img_replies;
    }
    rows.extend(tools);
    rows
}

/// 依目前的推文篩選條件與黑名單過濾列（不影響本文與文末工具列）；回傳（顯示列, 黑名單隱藏組數）
fn filtered_rows(all: &[Row], filter: PushFilter, s: &crate::settings::Settings) -> (Vec<Row>, usize) {
    let has_blocks = !s.blocked_users.is_empty();
    let has_mutes = !s.muted_keywords.is_empty();
    if filter == PushFilter::All && !has_blocks && !has_mutes {
        return (all.to_vec(), 0);
    }
    let mut out = Vec::with_capacity(all.len());
    let mut matched = 0usize;
    let mut hidden_blocked = 0usize;
    let mut stats_ix = None;
    for r in all {
        match r {
            Row::PushStats { .. } => {
                stats_ix = Some(out.len());
                out.push(r.clone());
            }
            Row::Replies { items, is_op, .. } => {
                if has_blocks && items.first().is_some_and(|(f, ..)| s.is_blocked(&f.user)) {
                    hidden_blocked += 1;
                    continue;
                }
                if has_mutes && items.iter().any(|(r, ..)| s.is_muted_text(&r.text)) {
                    hidden_blocked += 1;
                    continue;
                }
                let keep = match filter {
                    PushFilter::All => true,
                    PushFilter::Push => items.first().is_some_and(|(f, ..)| f.kind == "push"),
                    PushFilter::Boo => items.first().is_some_and(|(f, ..)| f.kind == "boo"),
                    PushFilter::Op => *is_op,
                    PushFilter::Images => items.iter().any(|(r, _, _, rt)| !r.removed && !rt.media.is_empty()),
                };
                if keep {
                    matched += 1;
                    out.push(r.clone());
                }
            }
            Row::Note { .. } if filter != PushFilter::All => {}
            _ => out.push(r.clone()),
        }
    }
    if filter != PushFilter::All
        && matched == 0
        && let Some(pos) = stats_ix
    {
        out.insert(pos + 1, Row::Note { text: "此篩選條件下沒有推文".into(), meta: true });
    }
    (out, hidden_blocked)
}

/// 解析樓層查詢：`50`、`50F`、`50f`、`50樓`、`#50` → `Some(50)`
fn parse_floor_query(q: &str) -> Option<u32> {
    let t = q.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    let t = t
        .strip_suffix('F')
        .or_else(|| t.strip_suffix('f'))
        .or_else(|| t.strip_suffix('樓'))
        .unwrap_or(t)
        .trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<u32>().ok().filter(|&n| n > 0 && n <= 100_000)
}

fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_lowercase().contains(needle_lower)
}

/// 計算文章內搜尋命中的列索引（樓層查詢優先命中對應樓層）
fn search_row_hits(rows: &[Row], query: &str) -> Vec<usize> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    if let Some(floor) = parse_floor_query(q) {
        for (ix, r) in rows.iter().enumerate() {
            if let Row::Replies { items, .. } = r
                && items.iter().any(|(_, fl, ..)| *fl == floor)
            {
                hits.push(ix);
            }
        }
    }
    let needle = q.to_lowercase();
    for (ix, r) in rows.iter().enumerate() {
        if hits.contains(&ix) {
            continue;
        }
        let matched = match r {
            Row::Header { title, author, .. } => contains_ci(title.as_ref(), &needle) || contains_ci(author.as_ref(), &needle),
            Row::Text(rt) | Row::Sys(rt) => contains_ci(rt.text.as_ref(), &needle),
            Row::Quote { header, lines } => {
                header.as_ref().is_some_and(|h| contains_ci(h.text.as_ref(), &needle))
                    || lines.iter().any(|(_, l)| contains_ci(l.text.as_ref(), &needle))
            }
            Row::Replies { items, floor_label, .. } => {
                contains_ci(floor_label.as_ref(), &needle)
                    || items.iter().any(|(rep, _, _, rt)| contains_ci(&rep.user, &needle) || contains_ci(rt.text.as_ref(), &needle))
            }
            Row::Note { text, .. } => contains_ci(text.as_ref(), &needle),
            _ => false,
        };
        if matched {
            hits.push(ix);
        }
    }
    hits
}

impl ArticleView {
    /// 只能看（信件、網頁版）
    pub fn new(a: Article) -> Self {
        let entry = entry_of(&a);
        if let Some((b, p, title, author)) = &entry {
            crate::library::visit(b, p, title, author);
        }
        let bookmarked = entry.as_ref().is_some_and(|(b, p, ..)| crate::library::is_bookmarked(b, p));
        let replies = reply_count(&a);
        let tracked = entry.as_ref().is_some_and(|(b, p, ..)| crate::library::is_tracked(b, p));
        if let (true, Some((b, p, ..))) = (tracked, &entry) {
            crate::library::track_seen(b, p, replies);
        }
        let author = author_id(&a);
        let raw_body = editable_body(&a);
        let all_rows = rows_of(a);
        let gallery = gallery_of(&all_rows);
        if let (Some((b, p, title, _)), Some((_, src))) = (&entry, gallery.first()) {
            crate::cover::cache_thumb(b, Some(p), title, &crate::cover::small_image(src));
        }
        let s = crate::settings::get();
        let (display, blocked_hidden) = filtered_rows(&all_rows, PushFilter::All, &s);
        let state = ListState::new(display.len(), ListAlignment::Top, px(220.));
        ArticleView {
            all_rows: Rc::new(all_rows),
            rows: Rc::new(display),
            filter: PushFilter::All,
            state,
            push: None,
            on_action: None,
            on_link: None,
            status: None,
            focus_user: None,
            focus_rows: Vec::new(),
            focus_pos: 0,
            search_open: false,
            search_input: None,
            search_query: String::new(),
            search_hits: Vec::new(),
            search_pos: 0,
            blocked_hidden,
            blocked_ver: s.filter_version(),
            gallery,
            entry,
            bookmarked,
            extras_asked: false,
            related: None,
            replies,
            tracked,
            author,
            me_user: None,
            raw_body,
            confirm_delete: false,
            deleting: false,
        }
    }

    /// 設定目前登入的使用者帳號（與文章作者相同時顯示修改／刪除）
    pub fn with_owner(mut self, user: Option<&str>) -> Self {
        self.me_user = user.map(str::to_string);
        self
    }

    fn is_own(&self) -> bool {
        self.on_action.is_some()
            && self.me_user.as_deref().is_some_and(|u| self.author.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(u)))
    }

    pub fn delete_failed(&mut self, msg: String, cx: &mut Context<Self>) {
        self.deleting = false;
        self.confirm_delete = false;
        self.status = Some(msg.clone().into());
        crate::toast(&msg, cx);
        cx.notify();
    }

    /// 點連結、文章代碼時交給誰
    pub fn with_links(mut self, on_link: OnLink) -> Self {
        self.on_link = Some(on_link);
        self
    }

    /// 看板文章：可以推文、回文
    pub fn with_actions(a: Article, room: usize, window: &mut Window, cx: &mut Context<Self>, on_action: impl Fn(ArticleAction, &mut Window, &mut gpui::App) + 'static) -> Self {
        let mut v = Self::new(a);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("推文…"));
        // 打字時更新字數、取消「確定送出？」
        cx.subscribe(&input, |this: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(p) = this.push.as_mut() {
                    p.confirming = false;
                }
                cx.notify();
            }
        })
        .detach();
        v.push = Some(PushBar { input, kind: PushKind::Push, room, confirming: false, busy: false });
        v.on_action = Some(Rc::new(on_action));
        v
    }

    /// 推文完成（成功：清空輸入框；失敗：顯示原因，內容保留）
    pub fn push_done(&mut self, result: Result<(), String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.push.as_mut() {
            p.busy = false;
            p.confirming = false;
            match result {
                Ok(()) => {
                    p.input.update(cx, |s, cx| s.set_value("", window, cx));
                    self.status = Some("已推文".into());
                }
                Err(e) => self.status = Some(e.into()),
            }
        }
        cx.notify();
    }

    fn push_bar(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.push.as_ref()?;
        let text = p.input.read(cx).value().to_string();
        let used = cols(&text);
        let over = used > p.room;
        let kind_btn = |id: &'static str, k: PushKind, label: &'static str, cx: &mut Context<Self>| {
            let selected = self.push.as_ref().is_some_and(|p| p.kind == k);
            let b = Button::new(id).label(label).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.push.as_mut() {
                    p.kind = k;
                    p.confirming = false;
                }
                cx.notify();
            }));
            if selected { b.primary() } else { b }
        };
        let send_label = if p.busy { "送出中…" } else if p.confirming { "確定送出？" } else { "送出" };
        let can_send = !text.trim().is_empty() && !over && !p.busy;
        Some(
            div()
                .flex_none()
                .border_t_1()
                .border_color(t.line)
                .bg(t.surface)
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .when_some(self.status.clone(), |d, s| d.child(div().px_2().text_sm().text_color(t.muted).child(s)))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(kind_btn("push-up", PushKind::Push, "推", cx))
                        .child(kind_btn("push-boo", PushKind::Boo, "噓", cx))
                        .child(kind_btn("push-arrow", PushKind::Arrow, "→", cx))
                        .child(div().flex_1())
                        .child(div().text_sm().text_color(if over { t.accent } else { t.muted }).child(format!("{used}/{}", p.room))),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(Input::new(&p.input)))
                        .child({
                            let b = Button::new("push-send").label(send_label).loading(p.busy).on_click(cx.listener(move |this, _, window, cx| {
                                let Some(p) = this.push.as_mut() else { return };
                                let text = p.input.read(cx).value().trim().to_string();
                                if text.is_empty() || p.busy {
                                    return;
                                }
                                // 推文送出就不能收回：第一次按只是確認
                                if !p.confirming {
                                    p.confirming = true;
                                    cx.notify();
                                    return;
                                }
                                p.busy = true;
                                let kind = p.kind;
                                this.status = None;
                                cx.notify();
                                if let Some(act) = this.on_action.clone() {
                                    act(ArticleAction::Push { kind, text }, window, cx);
                                }
                            }));
                            if can_send { b.primary() } else { b }
                        }),
                )
                .into_any_element(),
        )
    }

    /// 先顯示快取，最新的內容（例如新推文）到了再換上；捲動位置保留
    pub fn set_article(&mut self, a: Article, cx: &mut Context<Self>) {
        if self.entry.is_none() {
            self.entry = entry_of(&a);
            if let Some((b, p, title, author)) = &self.entry {
                crate::library::visit(b, p, title, author);
                self.bookmarked = crate::library::is_bookmarked(b, p);
            }
        }
        self.replies = reply_count(&a);
        if let Some((b, p, ..)) = &self.entry {
            self.tracked = crate::library::is_tracked(b, p);
            if self.tracked {
                crate::library::track_seen(b, p, self.replies);
            }
        }
        self.author = author_id(&a);
        self.raw_body = editable_body(&a);
        let mut all = rows_of(a);
        if let Some(r) = &self.related {
            all.push(Row::Related(r.clone()));
        }
        let old = self.rows.len();
        let top = self.state.logical_scroll_top();
        self.gallery = gallery_of(&all);
        if let (Some((b, p, title, _)), Some((_, src))) = (&self.entry, self.gallery.first()) {
            crate::cover::cache_thumb(b, Some(p), title, &crate::cover::small_image(src));
        }
        let s = crate::settings::get();
        let (display, hidden) = filtered_rows(&all, self.filter, &s);
        let all_rc = Rc::new(all);
        let new_len = display.len();
        self.all_rows = all_rc;
        self.rows = Rc::new(display);
        self.blocked_hidden = hidden;
        self.blocked_ver = s.filter_version();
        // 串流補頁或修改文章時，原本末尾列（如最後一組推文或 Tools）高度與索引都會改變，
        // 全部失效重算並還原捲動位置，避免列高快取錯位或截斷
        self.state.splice(0..old, new_len);
        if new_len > 0 {
            let ix = top.item_ix.min(new_len - 1);
            self.state.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: top.offset_in_item });
        }
        if let Some(u) = self.focus_user.clone() {
            self.rebuild_focus_rows(&u, None);
        }
        if self.search_open && !self.search_query.is_empty() {
            self.search_hits = search_row_hits(&self.rows, &self.search_query);
            self.search_pos = self.search_pos.min(self.search_hits.len().saturating_sub(1));
        }
        cx.notify();
    }

    fn rebuild_display(&mut self, scroll_to_stats: bool) {
        let s = crate::settings::get();
        let old = self.rows.len();
        let (display, hidden) = filtered_rows(&self.all_rows, self.filter, &s);
        let stats_ix = if scroll_to_stats { display.iter().position(|r| matches!(r, Row::PushStats { .. })) } else { None };
        let new_len = display.len();
        self.rows = Rc::new(display);
        self.blocked_hidden = hidden;
        self.blocked_ver = s.filter_version();
        self.state.splice(0..old, new_len);
        if let Some(ix) = stats_ix {
            self.state.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        }
        if let Some(u) = self.focus_user.clone() {
            self.rebuild_focus_rows(&u, None);
        }
        if self.search_open && !self.search_query.is_empty() {
            self.search_hits = search_row_hits(&self.rows, &self.search_query);
            self.search_pos = self.search_pos.min(self.search_hits.len().saturating_sub(1));
        }
    }

    fn set_filter(&mut self, next: PushFilter, cx: &mut Context<Self>) {
        let target = if self.filter == next && next != PushFilter::All { PushFilter::All } else { next };
        if target == self.filter {
            return;
        }
        self.filter = target;
        self.rebuild_display(true);
        cx.notify();
    }

    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_open {
            self.search_open = false;
            self.search_query.clear();
            self.search_hits.clear();
            self.search_pos = 0;
            cx.notify();
            return;
        }
        self.search_open = true;
        if self.search_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("搜尋關鍵字或樓層（如 50F）"));
            cx.subscribe(&input, |this: &mut Self, inp, e: &InputEvent, cx| match e {
                InputEvent::Change => {
                    let q = inp.read(cx).value().to_string();
                    this.apply_search(q, true, cx);
                }
                InputEvent::PressEnter { .. } => {
                    if !this.search_hits.is_empty() {
                        this.step_search(1, cx);
                    }
                }
                _ => {}
            })
            .detach();
            self.search_input = Some(input);
        }
        if let Some(inp) = &self.search_input {
            inp.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn apply_search(&mut self, query: String, jump_first: bool, cx: &mut Context<Self>) {
        self.search_query = query;
        self.search_hits = search_row_hits(&self.rows, &self.search_query);
        self.search_pos = 0;
        if jump_first && let Some(&ix) = self.search_hits.first() {
            self.state.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        }
        cx.notify();
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.search_hits.len();
        if len == 0 {
            return;
        }
        self.search_pos = ((self.search_pos as isize + delta).rem_euclid(len as isize)) as usize;
        let ix = self.search_hits[self.search_pos];
        self.state.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        cx.notify();
    }

    fn block_focus_user(&mut self, cx: &mut Context<Self>) {
        let Some(user) = self.focus_user.take() else { return };
        self.focus_rows.clear();
        self.focus_pos = 0;
        crate::settings::update(|s| {
            s.block_user(&user);
        });
        self.rebuild_display(false);
        crate::toast(&format!("已封鎖 {user}（可在設定 → 黑名單解除）"), cx);
        cx.notify();
    }

    fn rebuild_focus_rows(&mut self, user: &str, clicked_row: Option<usize>) {
        self.focus_rows = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(ix, r)| match r {
                Row::Replies { items, .. } if items.first().is_some_and(|(f, ..)| f.user.eq_ignore_ascii_case(user)) => Some(ix),
                _ => None,
            })
            .collect();
        self.focus_pos = clicked_row
            .and_then(|rix| self.focus_rows.iter().position(|&x| x == rix))
            .unwrap_or_else(|| self.focus_pos.min(self.focus_rows.len().saturating_sub(1)));
    }

    fn toggle_focus_user(&mut self, user: String, clicked_row: usize, cx: &mut Context<Self>) {
        if self.focus_user.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(&user)) {
            self.focus_user = None;
            self.focus_rows.clear();
            self.focus_pos = 0;
        } else {
            self.rebuild_focus_rows(&user, Some(clicked_row));
            self.focus_user = Some(user);
        }
        cx.notify();
    }

    fn step_focus(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.focus_rows.len();
        if len == 0 {
            return;
        }
        self.focus_pos = ((self.focus_pos as isize + delta).rem_euclid(len as isize)) as usize;
        let ix = self.focus_rows[self.focus_pos];
        self.state.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
        cx.notify();
    }

}

fn tag(kind: &str) -> &'static str {
    match kind {
        "push" => "推",
        "boo" => "噓",
        "arrow" => "→",
        _ => "言",
    }
}

thread_local! {
    /// 剛點了連結：同一次點擊不要再當成「點推文」
    static LINK_CLICK: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

fn link_just_clicked() -> bool {
    LINK_CLICK.with(|c| c.get()).is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400))
}

/// 一段文字；有連結時連結可以點（藍色、底線）。
/// 不用 GPUI 的 InteractiveText：它在按下後要重畫一次才開始等放開，觸控的點擊（按下、放開同時送來）會被吃掉。
/// 改成整段可以點，點的位置用文字排版換算成第幾個字，落在哪個連結就開哪個
fn rich_el(id: ElementId, r: &Rich, t: Theme, on_link: &Option<OnLink>) -> AnyElement {
    if r.links.is_empty() {
        return div().child(r.text.clone()).into_any_element();
    }
    let style = HighlightStyle { color: Some(t.link.into()), underline: Some(UnderlineStyle { thickness: px(1.), ..Default::default() }), ..Default::default() };
    let styled = StyledText::new(r.text.clone()).with_highlights(r.links.iter().map(|(range, _)| (range.clone(), style)));
    let layout = styled.layout().clone();
    let links = r.links.clone();
    let on_link = on_link.clone();
    div()
        .id(id)
        .child(styled)
        .on_click(move |e, window, cx| {
            // 捲動中碰到連結是要停住列表，不是要開連結
            if !crate::is_tap(e) {
                return;
            }
            let Ok(ix) = layout.index_for_position(e.position()) else { return };
            if let (Some(f), Some((_, l))) = (&on_link, links.iter().find(|(range, _)| range.contains(&ix))) {
                LINK_CLICK.with(|c| c.set(Some(std::time::Instant::now())));
                f(l.clone(), window, cx);
            }
        })
        .into_any_element()
}

/// 段落下面的圖片、YouTube 卡片。高度固定，載入前後版面不會跳
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn media_el(ix: usize, k: usize, url: &str, m: &Media, t: Theme, on_link: &Option<OnLink>, small: bool, show_images: bool, gallery: &Rc<Vec<crate::viewer::Item>>, cx: &mut gpui::App, me: &WeakEntity<ArticleView>) -> AnyElement {
    let on_link = on_link.clone();
    // 圖片：全螢幕看（本文的圖可以左右換；推文裡的圖單獨一張）。影片：交給瀏覽器或 YouTube
    let target = match m {
        Media::Image(src) => match gallery.iter().position(|(o, _)| o == url) {
            Some(index) => Link::Image { items: gallery.clone(), index },
            None => Link::Image { items: Rc::new(vec![(url.to_string(), src.clone())]), index: 0 },
        },
        Media::YouTube { .. } => Link::Url(url.to_string()),
    };
    let click = move |e: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
        if crate::is_tap(e)
            && let Some(f) = &on_link
        {
            LINK_CLICK.with(|c| c.set(Some(std::time::Instant::now())));
            f(target.clone(), window, cx);
        }
    };
    let h = if small { 120. } else { 260. };
    // 設定關掉「自動載入圖片」：只放一列「看圖」，點了才載
    if !show_images {
        return div()
            .id(ElementId::NamedInteger("media".into(), (ix * 64 + k) as u64))
            .role(Role::Link)
            .aria_label(if matches!(m, Media::Image(_)) { "看圖" } else { "YouTube 影片" })
            .mt_2()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(t.chip)
            .text_sm()
            .text_color(t.link)
            .cursor_pointer()
            .on_click(click)
            .child(if matches!(m, Media::Image(_)) { "🖼 看圖" } else { "▶ YouTube 影片" })
            .into_any_element();
    }
    match m {
        Media::Image(src) => div()
            .id(ElementId::NamedInteger("media".into(), (ix * 64 + k) as u64))
            .role(Role::Image)
            .aria_label("圖片（點了全螢幕看）")
            .when(small, |d| d.w(px(160.)))
            .when(!small, |d| d.w_full())
            .h(px(h))
            .mt_2()
            .rounded_md()
            .overflow_hidden()
            .bg(t.chip)
            .cursor_pointer()
            .on_click(click)
            .child(
                // 先載小張的（imgur 有 640px 的縮小版，快很多）；點開全螢幕才載原圖。
                // 要有 id，GPUI 才會一直換下一格（GIF 會動）
                img(SharedString::from(crate::cover::small_image(src)))
                    .id(ElementId::NamedInteger("img".into(), (ix * 64 + k) as u64))
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .with_fallback(move || div().size_full().flex().items_center().justify_center().text_sm().text_color(t.muted).child("圖片載入失敗").into_any_element()),
            )
            .into_any_element(),
        Media::YouTube { thumb, .. } => {
            // 影片標題（oEmbed）；推文裡的小卡片不抓
            let title = if small { None } else { crate::preview::get(url, true, me, cx).flatten().map(|p| (p.title, p.site)) };
            div()
            .id(ElementId::NamedInteger("media".into(), (ix * 64 + k) as u64))
            .role(Role::Link)
            .aria_label("YouTube 影片")
            .when(small, |d| d.w(px(213.)))
            .when(!small, |d| d.w_full())
            .h(px(h))
            .mt_2()
            .rounded_md()
            .overflow_hidden()
            .bg(gpui::rgb(0x000000))
            .relative()
            .cursor_pointer()
            .on_click(click)
            .child(img(SharedString::from(thumb.clone())).size_full().object_fit(ObjectFit::Cover))
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div().size(px(if small { 36. } else { 56. })).rounded_full().bg(gpui::rgba(0x000000aa)).flex().items_center().justify_center().text_color(gpui::rgb(0xffffff)).child("▶"),
                ),
            )
            .child(match title {
                Some((title, site)) => div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .px_3()
                    .py_2()
                    .bg(gpui::rgba(0x000000b0))
                    .text_color(gpui::rgb(0xffffff))
                    .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).line_clamp(2).child(title))
                    .child(div().text_xs().opacity(0.8).child(site.unwrap_or_else(|| "YouTube".into())))
                    .into_any_element(),
                None => div().absolute().left_2().bottom_2().px_2().rounded_sm().bg(gpui::rgba(0x000000aa)).text_xs().text_color(gpui::rgb(0xffffff)).child("YouTube").into_any_element(),
            })
            .into_any_element()
        }
    }
}

/// 網頁連結的預覽卡片（網站名、標題、說明、縮圖）；抓到之前只有網域與網址。高度固定，版面不跳
#[allow(clippy::too_many_arguments)]
fn card_el(ix: usize, k: usize, url: &str, t: Theme, on_link: &Option<OnLink>, cx: &mut gpui::App, me: &WeakEntity<ArticleView>) -> AnyElement {
    let p = crate::preview::get(url, false, me, cx).flatten();
    let on_link = on_link.clone();
    let open = url.to_string();
    let site: SharedString = p.as_ref().and_then(|p| p.site.clone()).unwrap_or_else(|| rich::host_of(url)).into();
    let title: SharedString = p.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| url.to_string()).into();
    let desc = p.as_ref().and_then(|p| p.description.clone());
    let image = p.as_ref().and_then(|p| p.image.clone());
    div()
        .id(ElementId::NamedInteger("card".into(), (ix * 64 + k) as u64))
        .role(Role::Link)
        .aria_label(format!("{site}：{title}"))
        .mt_2()
        .h(px(84.))
        .w_full()
        .flex()
        .rounded_md()
        .border_1()
        .border_color(t.line)
        .bg(t.bg)
        .overflow_hidden()
        .cursor_pointer()
        .on_click(move |e, window, cx| {
            if crate::is_tap(e)
                && let Some(f) = &on_link
            {
                LINK_CLICK.with(|c| c.set(Some(std::time::Instant::now())));
                f(link_of(&open), window, cx);
            }
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .child(div().text_xs().text_color(t.muted).truncate().child(site))
                .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).line_clamp(if desc.is_some() { 1 } else { 2 }).child(title))
                .when_some(desc, |d, s| d.child(div().text_xs().text_color(t.muted).line_clamp(2).child(s))),
        )
        .when_some(image, |d, src| d.child(div().flex_none().w(px(84.)).h_full().bg(t.chip).child(img(SharedString::from(src)).size_full().object_fit(ObjectFit::Cover))))
        .into_any_element()
}

/// 長按一列時要複製的：（面板標題, 文字, 推文的帳號）
fn row_text(r: &Row) -> (&'static str, String, Option<String>) {
    match r {
        Row::Header { title, author, time, board } => ("複製標題", format!("{title}\n{author} · {board} · {time}"), None),
        Row::Text(rt) | Row::Sys(rt) => ("複製段落", rt.text.to_string(), None),
        Row::Quote { header, lines } => {
            let mut v: Vec<String> = header.iter().map(|h| h.text.to_string()).collect();
            v.extend(lines.iter().map(|(_, l)| l.text.to_string()));
            ("複製引述", v.join("\n"), None)
        }
        Row::Note { text, .. } => ("複製", text.to_string(), None),
        Row::Tools { title, author, .. } => ("複製", format!("{title}\n{author}"), None),
        Row::Related(r) => ("複製", r.iter().map(|x| x.title.clone()).collect::<Vec<_>>().join("\n"), None),
        Row::PushStats { total, push, boo, arrow, .. } => ("複製推文統計", format!("推文共 {total} 則（推 {push}、噓 {boo}、→ {arrow}）"), None),
        Row::Replies { items: g, .. } => {
            let user = g.first().map(|(r, ..)| r.user.clone());
            let text = g.iter().filter(|(r, ..)| !r.removed).map(|(_, _, _, rt)| rt.text.to_string()).collect::<Vec<_>>().join("");
            ("複製推文", text, user.filter(|u| !u.is_empty()))
        }
    }
}

/// 整篇（不含推文）的文字
fn full_text(rows: &[Row]) -> String {
    rows.iter().filter(|r| !matches!(r, Row::PushStats { .. } | Row::Replies { .. } | Row::Tools { .. } | Row::Related(_))).map(|r| row_text(r).1).collect::<Vec<_>>().join("\n\n")
}

#[allow(clippy::too_many_arguments)]
fn row(
    ix: usize,
    r: &Row,
    t: Theme,
    on_link: &Option<OnLink>,
    on_user: &Rc<dyn Fn((String, usize), &mut Window, &mut gpui::App)>,
    on_filter: &Rc<dyn Fn(PushFilter, &mut Window, &mut gpui::App)>,
    filter: PushFilter,
    blocked_hidden: usize,
    mono: bool,
    gallery: &Rc<Vec<crate::viewer::Item>>,
    focus: Option<&str>,
    show_images: bool,
    show_push_ip: bool,
    cx: &mut gpui::App,
    me: &WeakEntity<ArticleView>,
) -> AnyElement {
    let id = |k: usize| ElementId::NamedInteger("txt".into(), (ix * 256 + k) as u64);
    match r {
        Row::Header { title, author, time, board } => {
            let author_short = author.split_whitespace().next().unwrap_or("");
            let initial: SharedString = author_short.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into()).into();
            let avatar_bg = t.avatar_color(author_short);
            div()
                .id(("row", ix))
                .role(Role::Heading)
                .aria_label(format!("{title}，{author}，{board}，{time}"))
                .px_4()
                .pt_4()
                .pb_4()
                .mb_3()
                .flex()
                .flex_col()
                .gap_3()
                .border_b_1()
                .border_color(t.line)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(!board.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px_2()
                                    .py(px(2.))
                                    .rounded_full()
                                    .bg(Hsla::from(t.accent).opacity(0.14))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.accent)
                                    .child(board.clone()),
                            )
                        })
                        .child(div().text_xs().text_color(t.muted).child(time.clone())),
                )
                .child(div().text_xl().font_weight(gpui::FontWeight::BOLD).child(title.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .size(px(26.))
                                .rounded_full()
                                .bg(avatar_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(gpui::rgb(0xffffff))
                                .child(initial),
                        )
                        .child(div().min_w_0().truncate().text_sm().font_weight(gpui::FontWeight::BOLD).text_color(t.text).child(author.clone())),
                )
                .into_any_element()
        }
        Row::Text(rt) => div()
            .id(("row", ix))
            .role(Role::Paragraph)
            .aria_label(rt.text.clone())
            .px_4()
            .pb_3()
            .when(mono, |d| d.font_family(crate::theme::mono_font()).text_sm())
            .child(rich_el(id(0), rt, t, on_link))
            .children(rt.media.iter().enumerate().map(|(k, (u, m))| media_el(ix, k, u, m, t, on_link, false, show_images, gallery, cx, me)).collect::<Vec<_>>())
            .children(rt.cards.iter().enumerate().map(|(k, u)| card_el(ix, k, u, t, on_link, cx, me)).collect::<Vec<_>>())
            .into_any_element(),
        Row::Quote { header, lines } => div()
            .id(("row", ix))
            .role(Role::Blockquote)
            .px_4()
            .pb_3()
            .child(
                div()
                    .border_l_4()
                    .border_color(t.line)
                    .bg(t.bg)
                    .rounded_r_md()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .when(mono, |d| d.font_family(crate::theme::mono_font()))
                    .text_color(t.muted)
                    .flex()
                    .flex_col()
                    .when_some(header.as_ref(), |d, h| d.child(div().font_weight(gpui::FontWeight::BOLD).mb_1().child(rich_el(id(0), h, t, on_link))))
                    .children(lines.iter().enumerate().map(|(k, (depth, l))| {
                        div()
                            .min_h(px(8.))
                            // 更早的引述（: : ）縮排、更淡
                            .when(*depth > 1, |d| d.pl_3().opacity(0.7))
                            .child(rich_el(id(k + 1), l, t, on_link))
                    })),
            )
            .into_any_element(),
        Row::Sys(rt) => div().id(("row", ix)).role(Role::Paragraph).aria_label(rt.text.clone()).px_4().pb_3().text_xs().when(mono, |d| d.font_family(crate::theme::mono_font())).text_color(t.muted).child(rich_el(id(0), rt, t, on_link)).into_any_element(),
        Row::Note { text, meta } => div()
            .id(("row", ix))
            .role(Role::Paragraph)
            .aria_label(text.clone())
            .px_4()
            .py_1()
            .when(*meta, |d| d.text_sm())
            .text_color(t.muted)
            .child(text.clone())
            .into_any_element(),
        Row::Tools { board, title, author } => {
            let btn = |id: &'static str, label: String, link: Link| {
                let on_link = on_link.clone();
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .px_3()
                    .py_2()
                    .rounded_full()
                    .bg(t.chip)
                    .text_sm()
                    .cursor_pointer()
                    .on_click(move |e, window, cx| {
                        if crate::is_tap(e)
                            && let Some(f) = &on_link
                        {
                            f(link.clone(), window, cx)
                        }
                    })
                    .child(label)
            };
            div()
                .id(("row", ix))
                .px_4()
                .pt_4()
                .pb_2()
                .mt_2()
                .border_t_1()
                .border_color(t.line)
                .flex()
                .flex_wrap()
                .gap_2()
                .child(btn("same-title", "同標題文章".into(), Link::Same { board: board.clone(), author: false, value: title.clone() }))
                .when(!author.is_empty(), |d| d.child(btn("same-author", format!("{author} 的文章"), Link::Same { board: board.clone(), author: true, value: author.clone() })))
                .into_any_element()
        }
        Row::Related(list) => div()
            .id(("row", ix))
            .px_4()
            .pt_2()
            .pb_6()
            .flex()
            .flex_col()
            .child(div().py_2().text_sm().font_weight(gpui::FontWeight::BOLD).text_color(t.muted).child("PinTT：同板熱門"))
            .children(list.iter().enumerate().map(|(k, r)| {
                let on_link = on_link.clone();
                let link = Link::PttArticle { board: r.board.clone(), pid: r.ptt_id.clone() };
                let (net, color) = if r.net >= 100 { ("爆".to_string(), t.accent) } else { (r.net.to_string(), t.up) };
                div()
                    .id(("related", k))
                    .role(Role::Link)
                    .aria_label(r.title.clone())
                    .py_2()
                    .flex()
                    .gap_3()
                    .border_b_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .on_click(move |e, window, cx| {
                        if crate::is_tap(e)
                            && let Some(f) = &on_link
                        {
                            f(link.clone(), window, cx)
                        }
                    })
                    .child(div().flex_none().w(px(28.)).font_weight(gpui::FontWeight::BOLD).text_color(color).child(net))
                    .child(div().flex_1().min_w_0().truncate().child(r.title.clone()))
            }))
            .into_any_element(),
        Row::PushStats { total, push, boo, arrow, op, images } => {
            let denom = (*push + *boo + *arrow).max(1) as f32;
            let p_frac = *push as f32 / denom;
            let a_frac = *arrow as f32 / denom;
            let b_frac = *boo as f32 / denom;
            let net = *push as i32 - *boo as i32;
            let net_text = if net > 0 { format!("淨推 +{net}") } else if net < 0 { format!("淨推 {net}") } else { "推噓持平".into() };
            let chip = |cid: &'static str, f: PushFilter, label: String, color: gpui::Rgba| {
                let active = filter == f;
                let on_filter = on_filter.clone();
                // 依背景亮度自動選黑／白字，確保深淺色與各種強調色下都清楚可讀
                let luma = 0.299 * color.r + 0.587 * color.g + 0.114 * color.b;
                let active_fg = if luma > 0.6 { gpui::rgb(0x111317) } else { gpui::rgb(0xffffff) };
                div()
                    .id(cid)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .px_3()
                    .py(px(5.))
                    .rounded_full()
                    .text_xs()
                    .font_weight(gpui::FontWeight::BOLD)
                    .when(active, |d| d.bg(color).text_color(active_fg))
                    .when(!active, |d| d.bg(t.chip).text_color(color))
                    .cursor_pointer()
                    .on_click(move |e, window, cx| {
                        if crate::is_tap(e) {
                            on_filter(f, window, cx);
                        }
                    })
                    .child(label)
            };
            div()
                .id(("row", ix))
                .role(Role::Status)
                .aria_label(format!("推文共 {total} 則，推 {push}，噓 {boo}，箭頭 {arrow}"))
                .mx_4()
                .my_3()
                .p_3()
                .rounded_xl()
                .bg(t.bg)
                .border_1()
                .border_color(t.line)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child(format!("推文共 {total} 則")))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if net > 0 { t.up } else if net < 0 { t.accent } else { t.muted })
                                .child(net_text),
                        ),
                )
                // 推／→／噓 視覺化風向比例條
                .child(
                    div()
                        .h(px(6.))
                        .w_full()
                        .rounded_full()
                        .overflow_hidden()
                        .bg(t.chip)
                        .flex()
                        .when(*push > 0, |d| d.child(div().h_full().w(relative(p_frac)).bg(t.up)))
                        .when(*arrow > 0, |d| d.child(div().h_full().w(relative(a_frac)).bg(Hsla::from(t.muted).opacity(0.45))))
                        .when(*boo > 0, |d| d.child(div().h_full().w(relative(b_frac)).bg(t.accent))),
                )
                // 一鍵篩選膠囊：全部／推／噓／原PO／含圖
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(chip("pf-all", PushFilter::All, format!("全部 {total}"), t.text))
                        .child(chip("pf-push", PushFilter::Push, format!("推 {push}"), t.up))
                        .child(chip("pf-boo", PushFilter::Boo, format!("噓 {boo}"), t.accent))
                        .when(*op > 0, |d| d.child(chip("pf-op", PushFilter::Op, format!("原PO {op}"), t.accent)))
                        .when(*images > 0, |d| d.child(chip("pf-img", PushFilter::Images, format!("含圖 {images}"), t.link)))
                        .when(blocked_hidden > 0, |d| {
                            d.child(div().text_xs().text_color(t.muted).child(format!("已過濾 {blocked_hidden} 則")))
                        }),
                )
                .into_any_element()
        }
        Row::Replies { items: g, floor_label, is_op, ip, aria_label } => {
            let (f, _, ftime, _) = &g[0];
            let color = match f.kind.as_str() {
                "push" => t.up,
                "boo" => t.accent,
                _ => t.muted,
            };
            let user = f.user.clone();
            let on_user = on_user.clone();
            // 標出同一個帳號的推文（同 pttweb）：底色、帳號變色
            let focused = focus.is_some_and(|u| u.eq_ignore_ascii_case(&f.user));
            div()
                .id(("row", ix))
                .role(Role::ListItem)
                .aria_label(aria_label.clone())
                .when(focused, |d| d.bg(t.chip).border_l_4().border_color(t.accent))
                .px_4()
                .py_2()
                .flex()
                .gap_3()
                .items_start()
                .cursor_pointer()
                .on_click(move |e, window, cx| {
                    if crate::is_tap(e) && !link_just_clicked() && !user.is_empty() {
                        on_user((user.clone(), ix), window, cx);
                    }
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(28.))
                        .rounded_full()
                        .bg(t.chip)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(color)
                        .child(tag(&f.kind)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            // 帳號、原PO、樓層、時間、IP：窄的時候整個換行，不會被切開
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_x_2()
                                .text_sm()
                                .child(div().font_weight(gpui::FontWeight::BOLD).when(focused, |d| d.text_color(t.accent)).child(f.user.clone()))
                                .when(*is_op, |d| {
                                    d.child(
                                        div()
                                            .px_2()
                                            .py(px(1.))
                                            .rounded_full()
                                            .bg(t.accent)
                                            .text_color(gpui::rgb(0xffffff))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .child("原PO"),
                                    )
                                })
                                .child(div().text_xs().text_color(t.muted).child(floor_label.clone()))
                                .child(div().text_xs().text_color(t.muted).child(ftime.clone()))
                                .when_some(ip.clone().filter(|_| show_push_ip), |d, ip| d.child(div().text_xs().text_color(t.muted).opacity(0.8).child(ip))),
                        )
                        .children(
                            g.iter()
                                .enumerate()
                                .map(|(k, (r, _, _, rt))| {
                                    let thumbs: Vec<AnyElement> = if r.removed { Vec::new() } else { rt.media.iter().enumerate().map(|(m, (u, md))| media_el(ix, k * 8 + m, u, md, t, on_link, true, show_images, gallery, cx, me)).collect() };
                                    div()
                                        .when(r.removed, |d| d.text_color(t.muted))
                                        .child(if r.removed { div().child(SharedString::from("（已被板主移除）")).into_any_element() } else { rich_el(id(k), rt, t, on_link) })
                                        .children(thumbs)
                                })
                                .collect::<Vec<_>>(),
                        ),
                )
                .into_any_element()
        }
    }
}

impl ArticleView {
    /// 問 PinTT 這篇整理好的資料：連結預覽卡片（不用 App 自己一個個抓網頁）、同板熱門。
    /// PinTT 沒收錄這篇（不夠熱、PTT2 的文章）就算了
    fn ask_pintt(&mut self, cx: &mut Context<Self>) {
        if self.extras_asked {
            return;
        }
        self.extras_asked = true;
        let Some((board, pid, ..)) = self.entry.clone() else { return };
        let url = format!("{}/api/app/a/{board}/{pid}", crate::cover::API);
        let client = cx.http_client();
        cx.spawn(async move |this, cx| {
            let Ok(x) = crate::cover::get_json::<Extras>(client, url).await else { return };
            for p in x.previews {
                let Some(title) = p.title.filter(|t| !t.trim().is_empty()) else { continue };
                let image = p.img.map(|i| if i.starts_with('/') { format!("{}{i}", crate::cover::API) } else { i });
                crate::preview::seed(&p.url, rich::Preview { title, description: p.description, image, site: p.site });
            }
            let _ = this.update(cx, |this, cx| {
                if !x.related.is_empty() {
                    let r = Rc::new(x.related);
                    this.related = Some(r.clone());
                    let mut all: Vec<Row> = (*this.all_rows).clone();
                    all.push(Row::Related(r.clone()));
                    this.all_rows = Rc::new(all);
                    let mut rows: Vec<Row> = (*this.rows).clone();
                    let old = rows.len();
                    rows.push(Row::Related(r));
                    this.state.splice(old..old, 1);
                    this.rows = Rc::new(rows);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ArticleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        self.ask_pintt(cx);
        let s = crate::settings::get();
        if s.filter_version() != self.blocked_ver {
            self.rebuild_display(false);
        }
        let rows = self.rows.clone();
        // 右上角：自己的文章可修改／刪除；「搜尋」固定可用；其餘依設定「文章工具列」的開關與順序排列
        // 0 回文、1 收藏、2 追蹤、3 修改、4 刪除、5 同標題、6 同作者、7 複製整篇、8 內文搜尋／跳樓、9 等寬切換
        let mut actions: Vec<(&'static str, &'static str, u8)> = Vec::new();
        actions.push(("article-search", if self.search_open { "收起" } else { "搜尋" }, 8));
        if self.is_own() {
            actions.push(("article-edit", "修改", 3));
            actions.push(("article-delete", if self.deleting { "刪除中…" } else if self.confirm_delete { "確定刪除" } else { "刪除" }, 4));
        }
        for &tool in &s.article_tools {
            match tool {
                crate::settings::ArticleTool::Track if self.entry.is_some() => {
                    actions.push(("article-track", if self.tracked { "追蹤中" } else { "追蹤" }, 2));
                }
                crate::settings::ArticleTool::Bookmark if self.entry.is_some() => {
                    actions.push(("article-bookmark", if self.bookmarked { "已收藏" } else { "收藏" }, 1));
                }
                crate::settings::ArticleTool::Reply if self.on_action.is_some() => {
                    actions.push(("article-reply", "回文", 0));
                }
                crate::settings::ArticleTool::SameTitle if self.entry.is_some() && self.on_link.is_some() => {
                    actions.push(("article-same-title", "同標題", 5));
                }
                crate::settings::ArticleTool::SameAuthor if self.entry.is_some() && self.author.is_some() && self.on_link.is_some() => {
                    actions.push(("article-same-author", "同作者", 6));
                }
                crate::settings::ArticleTool::CopyFull => {
                    actions.push(("article-copy-full", "複製", 7));
                }
                crate::settings::ArticleTool::Mono => {
                    actions.push(("article-mono", if s.mono_body { "標準字" } else { "等寬" }, 9));
                }
                _ => {}
            }
        }
        let act = self.on_action.clone();
        let on_link_top = self.on_link.clone();
        let me_top = cx.entity().downgrade();
        let top = crate::top_bar_with(
            "article-back",
            None,
            t,
            actions,
            Rc::new(move |which: u8, window: &mut Window, cx: &mut gpui::App| {
                if which == 1 {
                    if let Some(v) = me_top.upgrade() {
                        v.update(cx, |v, cx| {
                            if let Some((b, p, title, author)) = &v.entry {
                                v.bookmarked = crate::library::toggle_bookmark(b, p, title, author);
                                cx.notify();
                            }
                        });
                    }
                } else if which == 2 {
                    if let Some(v) = me_top.upgrade() {
                        v.update(cx, |v, cx| {
                            if let Some((b, p, title, author)) = &v.entry {
                                match crate::library::toggle_track(b, p, title, author, v.replies) {
                                    Ok(on) => {
                                        v.tracked = on;
                                        crate::toast(if on { "追蹤中：有新推文會通知（App 開著時每 10 分鐘看一次）" } else { "不追蹤了" }, cx);
                                        #[cfg(target_os = "android")]
                                        if on {
                                            crate::android::ask_notify_permission();
                                        }
                                    }
                                    Err(e) => crate::toast(&e, cx),
                                }
                                cx.notify();
                            }
                        });
                    }
                } else if which == 3 {
                    if let (Some(v), Some(act)) = (me_top.upgrade(), &act) {
                        let body = v.read(cx).raw_body.clone();
                        act(ArticleAction::Edit { body }, window, cx);
                    }
                } else if which == 4 {
                    if let Some(v) = me_top.upgrade() {
                        let go = v.update(cx, |v, cx| {
                            if v.deleting {
                                return false;
                            }
                            if !v.confirm_delete {
                                v.confirm_delete = true;
                                crate::toast("再按一次「確定刪除」就會刪掉這篇文章", cx);
                                cx.notify();
                                return false;
                            }
                            v.deleting = true;
                            v.confirm_delete = false;
                            cx.notify();
                            true
                        });
                        if go && let Some(act) = &act {
                            act(ArticleAction::Delete, window, cx);
                        }
                    }
                } else if which == 5 {
                    if let (Some(v), Some(f)) = (me_top.upgrade(), &on_link_top)
                        && let Some((board, _, title, _)) = v.read(cx).entry.clone()
                    {
                        f(Link::Same { board, author: false, value: title }, window, cx);
                    }
                } else if which == 6 {
                    if let (Some(v), Some(f)) = (me_top.upgrade(), &on_link_top) {
                        let vr = v.read(cx);
                        if let (Some((board, ..)), Some(author)) = (vr.entry.clone(), vr.author.clone()) {
                            f(Link::Same { board, author: true, value: author }, window, cx);
                        }
                    }
                } else if which == 7 {
                    if let Some(v) = me_top.upgrade() {
                        let text = full_text(&v.read(cx).all_rows);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        crate::toast("已複製整篇文章", cx);
                    }
                } else if which == 8 {
                    if let Some(v) = me_top.upgrade() {
                        v.update(cx, |v, cx| v.toggle_search(window, cx));
                    }
                } else if which == 9 {
                    let mut next = false;
                    crate::settings::update(|s| {
                        s.mono_body = !s.mono_body;
                        next = s.mono_body;
                    });
                    crate::toast(if next { "已切換等寬字體（適合表格／ANSI 圖）" } else { "已切換標準閱讀字體" }, cx);
                    window.refresh();
                } else if let Some(act) = &act {
                    act(ArticleAction::Reply, window, cx);
                }
            }),
        )
        .into_any_element();
        let search_bar = self.search_bar(t, cx);
        let bar = self.push_bar(t, cx);
        let focus_bar = self.focus_nav_bar(t, cx);
        let show_jump = s.has_tool(crate::settings::ArticleTool::JumpButtons);
        let show_images = s.images;
        let show_push_ip = s.show_push_ip;
        let mono_body = s.mono_body;
        let blocked_hidden = self.blocked_hidden;
        let search_hits: Rc<Vec<usize>> = if self.search_open && !self.search_hits.is_empty() { Rc::new(self.search_hits.clone()) } else { Rc::new(Vec::new()) };
        let active_hit = if self.search_open { self.search_hits.get(self.search_pos).copied() } else { None };
        let on_link = self.on_link.clone();
        let me = cx.entity().downgrade();
        let me_rows = me.clone();
        let me_filter = me.clone();
        let gallery = self.gallery.clone();
        let focus = self.focus_user.clone();
        let filter = self.filter;
        let entry = self.entry.clone();
        let on_user: Rc<dyn Fn((String, usize), &mut Window, &mut gpui::App)> = Rc::new(move |(user, rix), _window, cx| {
            if let Some(v) = me.upgrade() {
                v.update(cx, |v, cx| v.toggle_focus_user(user, rix, cx));
            }
        });
        let on_filter: Rc<dyn Fn(PushFilter, &mut Window, &mut gpui::App)> = Rc::new(move |f, _window, cx| {
            if let Some(v) = me_filter.upgrade() {
                v.update(cx, |v, cx| v.set_filter(f, cx));
            }
        });
        // 單一容器級長按偵測：每列只記下排版邊界，不對每一列重複註冊事件監聽，滑動更省資源
        let hit_rows: Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>> = Rc::new(RefCell::new(Vec::new()));
        let hit_rows_listen = hit_rows.clone();
        let rows_lp = rows.clone();
        let all_rows_lp = self.all_rows.clone();
        let long_press_overlay = gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let hit_rows = hit_rows_listen.clone();
                let rows = rows_lp.clone();
                let all_rows = all_rows_lp.clone();
                let entry = entry.clone();
                window.on_mouse_event(move |e: &gpui::LongPressEvent, phase, window, cx| {
                    if phase.bubble() && e.phase == gpui::TouchPhase::Started && !window.default_prevented() {
                        let hit = hit_rows.borrow().iter().find(|(_, b)| b.contains(&e.start_position)).map(|(ix, _)| *ix);
                        if let Some(ix) = hit
                            && let Some(r) = rows.get(ix)
                        {
                            window.prevent_default();
                            cx.stop_propagation();
                            crate::haptic();
                            let (title, text, user) = row_text(r);
                            let mut extras: Vec<(SharedString, String)> = Vec::new();
                            if let Some(u) = user {
                                extras.push(("複製帳號".into(), u));
                            }
                            extras.push(("複製整篇".into(), full_text(&all_rows)));
                            if let Some((b, p, ..)) = &entry {
                                if let Some(aid) = ptt_core::aid::from_pid(p) {
                                    extras.push(("複製代碼".into(), format!("#{aid} ({b})")));
                                }
                                extras.push(("複製網址".into(), format!("https://www.ptt.cc/bbs/{b}/{p}.html")));
                            }
                            crate::show_copy(crate::CopyReq { title: title.into(), text, extras }, window, cx);
                        }
                    }
                });
            },
        )
        .absolute()
        .size_0();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.surface)
            .child(top)
            .children(search_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .on_scroll(|_, _, _| crate::mark_scrolled())
                    .child(long_press_overlay)
                    .child(
                        list(self.state.clone(), move |ix, _window, cx| {
                            let t0 = std::time::Instant::now();
                            let hit_rows = hit_rows.clone();
                            let is_active_hit = active_hit == Some(ix);
                            let is_any_hit = !is_active_hit && search_hits.contains(&ix);
                            let el = div()
                                .w_full()
                                .relative()
                                .when(is_active_hit, |d| d.bg(Hsla::from(t.accent).opacity(0.14)).border_l_4().border_color(t.accent))
                                .when(is_any_hit, |d| d.bg(Hsla::from(t.accent).opacity(0.06)))
                                .child(row(ix, &rows[ix], t, &on_link, &on_user, &on_filter, filter, blocked_hidden, mono_body, &gallery, focus.as_deref(), show_images, show_push_ip, cx, &me_rows))
                                .child(
                                    gpui::canvas(
                                        move |bounds, _, _| {
                                            hit_rows.borrow_mut().push((ix, bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .into_any_element();
                            crate::telemetry::record_render_work(
                                "article",
                                t0.elapsed(),
                                1,
                                Some(format!("rows={} imgs={}", rows.len(), if show_images { "on" } else { "off" })),
                            );
                            el
                        })
                        .size_full(),
                    ),
            )
            .when(show_jump, |d| d.child(self.jump_buttons(t, bar.is_some(), focus_bar.is_some(), cx)))
            .children(focus_bar)
            .children(bar)
    }
}

impl ArticleView {
    /// 文章內關鍵字／樓層搜尋列（點頂端「搜尋」展開）
    fn search_bar(&self, t: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.search_open {
            return None;
        }
        let input = self.search_input.as_ref()?;
        let total = self.search_hits.len();
        let count_label = if self.search_query.trim().is_empty() {
            String::new()
        } else if total == 0 {
            "0 筆".into()
        } else {
            format!("{}/{}", self.search_pos + 1, total)
        };
        let nav_btn = |id: &'static str, aria: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(aria)
                .min_w(px(34.))
                .h(px(34.))
                .px_2()
                .rounded_full()
                .bg(t.chip)
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .cursor_pointer()
                .child(label)
        };
        Some(
            div()
                .id("article-search-bar")
                .flex_none()
                .px_3()
                .py_2()
                .bg(t.bg)
                .border_b_1()
                .border_color(t.line)
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(input)))
                .when(!count_label.is_empty(), |d| {
                    d.child(div().flex_none().text_xs().font_weight(gpui::FontWeight::BOLD).text_color(if total > 0 { t.accent } else { t.muted }).child(count_label))
                })
                .when(total > 1, |d| {
                    d.child(nav_btn("as-prev", "上一筆符合", "▲").on_click(cx.listener(|this, e, _, cx| {
                        if crate::is_tap(e) {
                            this.step_search(-1, cx);
                        }
                    })))
                    .child(nav_btn("as-next", "下一筆符合", "▼").on_click(cx.listener(|this, e, _, cx| {
                        if crate::is_tap(e) {
                            this.step_search(1, cx);
                        }
                    })))
                })
                .child(nav_btn("as-close", "關閉文章搜尋", "×").on_click(cx.listener(|this, e, window, cx| {
                    if crate::is_tap(e) {
                        this.toggle_search(window, cx);
                    }
                })))
                .into_any_element(),
        )
    }

    /// 同作者推文 1/N 導覽列（點一則推文後出現在下方，可上一則／下一則跳轉或一鍵封鎖）
    fn focus_nav_bar(&self, t: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let user = self.focus_user.as_ref()?;
        let total = self.focus_rows.len();
        if total == 0 {
            return None;
        }
        let pos = self.focus_pos + 1;
        let nav_btn = |id: &'static str, aria: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(aria)
                .min_w(px(36.))
                .h(px(32.))
                .px_2()
                .rounded_full()
                .bg(t.chip)
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .child(label)
        };
        Some(
            div()
                .id("focus-nav")
                .role(Role::Status)
                .aria_label(format!("{user} 的推文第 {pos} / {total} 則"))
                .flex_none()
                .px_4()
                .py_2()
                .bg(t.bg)
                .border_t_1()
                .border_color(t.line)
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.accent)
                        .child(format!("{user}  {pos}/{total}")),
                )
                .when(total > 1, |d| {
                    d.child(nav_btn("focus-prev", "上一則同作者推文", "▲").on_click(cx.listener(|this, e, _, cx| {
                        if crate::is_tap(e) {
                            this.step_focus(-1, cx);
                        }
                    })))
                    .child(nav_btn("focus-next", "下一則同作者推文", "▼").on_click(cx.listener(|this, e, _, cx| {
                        if crate::is_tap(e) {
                            this.step_focus(1, cx);
                        }
                    })))
                })
                .child(
                    div()
                        .id("focus-block")
                        .role(Role::Button)
                        .aria_label(format!("封鎖 {user}"))
                        .h(px(32.))
                        .px_3()
                        .rounded_full()
                        .bg(Hsla::from(t.accent).opacity(0.14))
                        .text_color(t.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::BOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, e, _, cx| {
                            if crate::is_tap(e) {
                                this.block_focus_user(cx);
                            }
                        }))
                        .child("封鎖"),
                )
                .child(nav_btn("focus-clear", "取消標示同作者", "×").on_click(cx.listener(|this, e, _, cx| {
                    if crate::is_tap(e) {
                        this.focus_user = None;
                        this.focus_rows.clear();
                        this.focus_pos = 0;
                        cx.notify();
                    }
                })))
                .into_any_element(),
        )
    }

    /// 右下角浮著「頂／底」：推文幾百則的文章一下就到最新推文（或回到開頭）
    fn jump_buttons(&self, t: Theme, has_bar: bool, has_focus: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.rows.len();
        let bottom_px = 16. + if has_bar { 104. } else { 0. } + if has_focus { 52. } else { 0. };
        let btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(if label == "頂" { "回到開頭" } else { "跳到最後" })
                .size(px(44.))
                .rounded_full()
                .bg(t.surface)
                .border_1()
                .border_color(t.line)
                .shadow_md()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(t.muted)
                .cursor_pointer()
                .child(label)
        };
        div()
            .absolute()
            .right(px(12.))
            .bottom(px(bottom_px))
            .flex()
            .flex_col()
            .gap_2()
            .child(btn("jump-top", "頂").on_click(cx.listener(|this, e, _, cx| {
                if crate::is_tap(e) {
                    this.state.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) });
                    cx.notify();
                }
            })))
            .child(btn("jump-bottom", "底").on_click(cx.listener(move |this, e, _, cx| {
                if crate::is_tap(e) && n > 0 {
                    // 直接把最後一列放到畫面上（還沒排版過的列高度是估的，「捲到看得到」會停在半路）；
                    // 最後一列下面的空白由列表自己收回
                    this.state.scroll_to(gpui::ListOffset { item_ix: n - 1, offset_in_item: px(0.) });
                    cx.notify();
                }
            })))
    }
}
