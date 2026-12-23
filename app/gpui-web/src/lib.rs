//! PinTT Web（GPUI WebAssembly + WebGPU / WebGL2）：
//! 直接在瀏覽器 GPU Canvas 上執行與原生版相同架構的 Rust GPUI 介面，
//! 透過同源代理（/proxy/pintt 與 /proxy/ptt）即時瀏覽 PinTT 熱門封面故事、看板列表與文章推文風向。

#![cfg(target_arch = "wasm32")]

use futures::AsyncReadExt;
use gpui::{
    App, Application, Context, ElementId, Entity, Hsla, ListAlignment, ListState, ObjectFit,
    Rgba, SharedString, Window, WindowOptions, div, img, list, prelude::*, px, relative, rgb,
};
use http_client::{AsyncBody, HttpClient, http};
use ptt_core::{
    article::{Article, Line, Reply},
    list::{ArticleList, ListItem},
    rich::{self, Block},
};
use serde::Deserialize;
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[derive(Clone, Copy)]
struct Theme {
    bg: Rgba,
    surface: Rgba,
    text: Rgba,
    muted: Rgba,
    line: Rgba,
    chip: Rgba,
    accent: Rgba,
    up: Rgba,
    down: Rgba,
}

impl Theme {
    fn oled() -> Self {
        Theme {
            bg: rgb(0x000000),
            surface: rgb(0x0b0d12),
            text: rgb(0xe8ecf3),
            muted: rgb(0x8b95aa),
            line: rgb(0x1f2533),
            chip: rgb(0x171b24),
            accent: rgb(0xff6457),
            up: rgb(0xfacc15),
            down: rgb(0x4ade80),
        }
    }

    fn avatar_color(&self, seed: &str) -> Rgba {
        const PALETTE: [u32; 8] = [0x3b82f6, 0x10b981, 0xf59e0b, 0xec4899, 0x8b5cf6, 0x14b8a6, 0xf97316, 0x6366f1];
        let mut h: u32 = 2166136261;
        for b in seed.bytes() {
            h ^= b.to_ascii_lowercase() as u32;
            h = h.wrapping_mul(16777619);
        }
        rgb(PALETTE[(h as usize) % PALETTE.len()])
    }
}

#[derive(Clone, Debug, Deserialize)]
struct CoverItem {
    board: String,
    #[serde(default)]
    board_title: Option<String>,
    ptt_id: String,
    title: String,
    #[serde(default)]
    net: i32,
    #[serde(default)]
    thumb: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CoverPage {
    #[serde(default)]
    items: Vec<CoverItem>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Hot,
    Boards,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PushFilter {
    #[default]
    All,
    Push,
    Boo,
    Op,
}

#[derive(Clone)]
enum Screen {
    Hot,
    Boards,
    BoardList { board: SharedString, items: Rc<Vec<ListItem>>, loading: bool, err: Option<SharedString> },
    Article {
        board: SharedString,
        title: SharedString,
        author: SharedString,
        time: SharedString,
        paragraphs: Rc<Vec<SharedString>>,
        replies: Rc<Vec<(Reply, u32, bool)>>,
        push: u32,
        boo: u32,
        arrow: u32,
        op: u32,
        filter: PushFilter,
        loading: bool,
        err: Option<SharedString>,
    },
}

const HOT_BOARDS: &[(&str, &str)] = &[
    ("Gossiping", "八卦"),
    ("Stock", "股票"),
    ("C_Chat", "希洽"),
    ("NBA", "籃球"),
    ("Baseball", "棒球"),
    ("LoL", "英雄聯盟"),
    ("Lifeismoney", "省錢"),
    ("Tech_Job", "科技業"),
    ("car", "汽車"),
    ("MobileComm", "行動通訊"),
    ("PC_Shopping", "電蝦"),
    ("Beauty", "表特"),
];

fn origin_base() -> String {
    web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default()
}

/// 目前頁面所在的目錄網址（結尾必為 `/`），相容獨立預覽埠 `/` 與子路徑 `/web-preview/`
fn base_dir() -> String {
    let href = web_sys::window()
        .and_then(|w| w.location().href().ok())
        .unwrap_or_default();
    let without_query = href.split(['?', '#']).next().unwrap_or(&href);
    match without_query.rfind('/') {
        Some(idx) => format!("{}/", &without_query[..idx]),
        None => format!("{}/", origin_base()),
    }
}

fn demo_list() -> ArticleList {
    serde_json::from_str(include_str!("../../../ui/src/data/ptt2-list.json")).unwrap_or(ArticleList {
        board: "Test".into(),
        items: Vec::new(),
    })
}

fn demo_cover_items() -> Vec<CoverItem> {
    demo_list()
        .items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| CoverItem {
            board: "Demo".into(),
            board_title: Some("離線預覽範例".into()),
            ptt_id: it.number.map(|n| format!("demo-{n}")).unwrap_or_else(|| format!("demo-{idx}")),
            title: it.title,
            net: it.net,
            thumb: None,
        })
        .collect()
}

fn demo_article(fallback_title: &str) -> Article {
    let mut art: Article = serde_json::from_str(include_str!("../../../ui/src/data/ptt2-article.json")).expect("demo article");
    if !fallback_title.is_empty()
        && let Some(h) = art.header.as_mut()
    {
        h.title = fallback_title.to_string();
    }
    art
}

async fn fetch_bytes(client: Arc<dyn HttpClient>, url: String) -> Result<Vec<u8>, String> {
    let req = http::Request::get(&url)
        .body(AsyncBody::empty())
        .map_err(|e| e.to_string())?;
    let res = client.send(req).await.map_err(|e| format!("連線失敗：{e}"))?;
    let status = res.status();
    let mut body = Vec::new();
    res.into_body()
        .take(8 * 1024 * 1024)
        .read_to_end(&mut body)
        .await
        .map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    Ok(body)
}

struct WebApp {
    tab: Tab,
    stack: Vec<Screen>,
    range: &'static str,
    cover_items: Rc<Vec<CoverItem>>,
    cover_loading: bool,
    cover_err: Option<SharedString>,
    list_state: ListState,
}

impl WebApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let mut app = WebApp {
            tab: Tab::Hot,
            stack: vec![Screen::Hot],
            range: "today",
            cover_items: Rc::new(Vec::new()),
            cover_loading: false,
            cover_err: None,
            list_state: ListState::new(0, ListAlignment::Top, px(220.)),
        };
        app.load_cover(cx);
        app
    }

    fn load_cover(&mut self, cx: &mut Context<Self>) {
        self.cover_loading = true;
        self.cover_err = None;
        let url = format!("{}/proxy/pintt/api/app/home?range={}&sort=hot&page=1", origin_base(), self.range);
        let client = cx.http_client();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = async {
                let bytes = fetch_bytes(client, url).await?;
                serde_json::from_slice::<CoverPage>(&bytes).map_err(|e| format!("解析失敗：{e}"))
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.cover_loading = false;
                match res {
                    Ok(p) if !p.items.is_empty() => {
                        this.list_state.reset(p.items.len());
                        this.cover_items = Rc::new(p.items);
                    }
                    _ => {
                        // 獨立靜態預覽埠無遠端代理時自動改載內建範例資料，確保畫面可完整操作
                        let fallback = demo_cover_items();
                        this.list_state.reset(fallback.len());
                        this.cover_items = Rc::new(fallback);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_board(&mut self, board: String, cx: &mut Context<Self>) {
        let b_ss: SharedString = board.clone().into();
        self.stack.push(Screen::BoardList {
            board: b_ss.clone(),
            items: Rc::new(Vec::new()),
            loading: true,
            err: None,
        });
        let url = format!("{}/proxy/ptt/bbs/{}/index.html", origin_base(), board);
        let client = cx.http_client();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = async {
                let bytes = fetch_bytes(client, url).await?;
                let html = String::from_utf8_lossy(&bytes);
                let parsed: ArticleList = ptt_core::web::parse_index(&html, &board).list;
                Ok::<Vec<ListItem>, String>(parsed.items)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Screen::BoardList { board: cur, items, loading, err: _ }) = this.stack.last_mut()
                    && *cur == b_ss
                {
                    *loading = false;
                    match res {
                        Ok(v) if !v.is_empty() => *items = Rc::new(v),
                        _ => *items = Rc::new(demo_list().items),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_article(&mut self, board: String, pid: String, fallback_title: String, cx: &mut Context<Self>) {
        let b_ss: SharedString = board.clone().into();
        let fallback_for_art = fallback_title.clone();
        self.stack.push(Screen::Article {
            board: b_ss.clone(),
            title: fallback_title.into(),
            author: "".into(),
            time: "".into(),
            paragraphs: Rc::new(Vec::new()),
            replies: Rc::new(Vec::new()),
            push: 0,
            boo: 0,
            arrow: 0,
            op: 0,
            filter: PushFilter::All,
            loading: true,
            err: None,
        });
        let url = format!("{}/proxy/ptt/bbs/{}/{}.html", origin_base(), board, pid);
        let client = cx.http_client();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = async {
                let bytes = fetch_bytes(client, url).await?;
                let html = String::from_utf8_lossy(&bytes);
                let art: Article = ptt_core::web::parse_article(&html)
                    .ok_or_else(|| "無法解析文章內容".to_string())?;
                Ok::<Article, String>(art)
            }
            .await
            .or_else(|_| Ok::<Article, String>(demo_article(&fallback_for_art)));
            let _ = this.update(cx, |this, cx| {
                if let Some(Screen::Article {
                    board: cur,
                    title,
                    author,
                    time,
                    paragraphs,
                    replies,
                    push,
                    boo,
                    arrow,
                    op,
                    loading,
                    err,
                    ..
                }) = this.stack.last_mut()
                    && *cur == b_ss
                {
                    *loading = false;
                    match res {
                        Ok(art) => {
                            let op_id = art
                                .header
                                .as_ref()
                                .and_then(|h| h.author.split_whitespace().next())
                                .unwrap_or("")
                                .to_string();
                            if let Some(h) = &art.header {
                                *title = h.title.clone().into();
                                *author = h.author.clone().into();
                                *time = rich::post_time(&h.time).into();
                            }
                            let raw_lines: Vec<String> = art
                                .body
                                .into_iter()
                                .filter_map(|l| match l {
                                    Line::Body(s) | Line::Meta(s) => Some(s),
                                    Line::Comment(_) => None,
                                })
                                .collect();
                            let mut paras: Vec<SharedString> = Vec::new();
                            for blk in rich::blocks(&raw_lines) {
                                match blk {
                                    Block::Text(ls) => paras.push(ls.join("\n").into()),
                                    Block::Quote { header, lines } => {
                                        let mut q = Vec::new();
                                        if let Some(h) = header {
                                            q.push(h);
                                        }
                                        for (_, l) in lines {
                                            q.push(format!("▎ {l}"));
                                        }
                                        paras.push(q.join("\n").into());
                                    }
                                    Block::Sys(ls) => paras.push(ls.join("\n").into()),
                                }
                            }
                            *paragraphs = Rc::new(paras);
                            let (mut p_n, mut b_n, mut a_n, mut op_n) = (0u32, 0u32, 0u32, 0u32);
                            let mut fl = 0u32;
                            let mut reps = Vec::new();
                            for r in art.replies {
                                if r.kind == "note" || r.kind == "meta" {
                                    continue;
                                }
                                fl += 1;
                                match r.kind.as_str() {
                                    "push" => p_n += 1,
                                    "boo" => b_n += 1,
                                    _ => a_n += 1,
                                }
                                let is_op = !op_id.is_empty() && op_id.eq_ignore_ascii_case(&r.user);
                                if is_op {
                                    op_n += 1;
                                }
                                reps.push((r, fl, is_op));
                            }
                            *push = p_n;
                            *boo = b_n;
                            *arrow = a_n;
                            *op = op_n;
                            *replies = Rc::new(reps);
                        }
                        Err(e) => *err = Some(e.into()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pop(&mut self, cx: &mut Context<Self>) {
        if self.stack.len() > 1 {
            self.stack.pop();
            cx.notify();
        }
    }
}

impl Render for WebApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::oled();
        let can_back = self.stack.len() > 1;
        let cur = self.stack.last().cloned().unwrap_or(Screen::Hot);

        let top_title: SharedString = match &cur {
            Screen::Hot => "PinTT Web · 熱門封面故事".into(),
            Screen::Boards => "PinTT Web · 熱門看板".into(),
            Screen::BoardList { board, .. } => format!("看板 · {board}").into(),
            Screen::Article { board, .. } => format!("文章 · {board}").into(),
        };

        let body = match cur {
            Screen::Hot => {
                let items = self.cover_items.clone();
                let ranges = [("today", "一天內"), ("week", "一週內"), ("month", "一個月內")];
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_none()
                            .px_4()
                            .py_2()
                            .bg(t.bg)
                            .border_b_1()
                            .border_color(t.line)
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(ranges.into_iter().map(|(code, label)| {
                                let on = self.range == code;
                                div()
                                    .id(SharedString::from(format!("rng-{code}")))
                                    .px_3()
                                    .py(px(5.))
                                    .rounded_full()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .cursor_pointer()
                                    .when(on, |d| d.bg(t.accent).text_color(rgb(0xffffff)))
                                    .when(!on, |d| d.bg(t.chip).text_color(t.muted))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.range != code {
                                            this.range = code;
                                            this.load_cover(cx);
                                        }
                                    }))
                                    .child(label)
                            }))
                            .child(div().flex_1())
                            .child(div().text_xs().text_color(t.muted).child("GPUI WebGPU / WebGL2")),
                    )
                    .when(self.cover_loading, |d| d.child(div().p_4().text_sm().text_color(t.muted).child("載入 PinTT 熱門文章中…")))
                    .when_some(self.cover_err.clone(), |d, e| d.child(div().p_4().text_sm().text_color(t.accent).child(e)))
                    .child(
                        div().flex_1().min_h_0().w_full().child(
                            list(self.list_state.clone(), cx.processor(move |_this: &mut Self, ix: usize, _w, cx| {
                                let it: &CoverItem = &items[ix];
                                let board = it.board.clone();
                                let pid = it.ptt_id.clone();
                                let title = it.title.clone();
                                let thumb_url = it.thumb.as_ref().map(|u| {
                                    if u.starts_with('/') {
                                        SharedString::from(format!("{}/proxy/pintt{u}", origin_base()))
                                    } else {
                                        SharedString::from(u.clone())
                                    }
                                });
                                let net_text = if it.net >= 100 { "爆".to_string() } else { it.net.to_string() };
                                let hot = it.net >= 100;
                                div()
                                    .id(ElementId::NamedInteger("cover".into(), ix as u64))
                                    .w_full()
                                    .px_4()
                                    .py_3()
                                    .bg(t.surface)
                                    .border_b_1()
                                    .border_color(t.line)
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_article(board.clone(), pid.clone(), title.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(38.))
                                            .h(px(26.))
                                            .rounded_md()
                                            .bg(if hot { Hsla::from(t.accent) } else { Hsla::from(t.up).opacity(0.16) })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(if hot { rgb(0xffffff) } else { t.up })
                                            .child(net_text),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(div().font_weight(gpui::FontWeight::BOLD).line_clamp(2).child(it.title.clone()))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(t.muted)
                                                    .child(match &it.board_title {
                                                        Some(bt) if !bt.is_empty() => format!("{} · {bt}", it.board),
                                                        _ => it.board.clone(),
                                                    }),
                                            ),
                                    )
                                    .when_some(thumb_url, |d, src| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .w(px(72.))
                                                .h(px(54.))
                                                .rounded_md()
                                                .overflow_hidden()
                                                .bg(t.chip)
                                                .child(img(src).size_full().object_fit(ObjectFit::Cover)),
                                        )
                                    })
                                    .into_any_element()
                            }))
                            .size_full(),
                        ),
                    )
                    .into_any_element()
            }
            Screen::Boards => div()
                .id("web-boards")
                .flex_1()
                .overflow_y_scroll()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .children(HOT_BOARDS.iter().enumerate().map(|(i, (name, title))| {
                    let b = (*name).to_string();
                    let av = t.avatar_color(name);
                    let initial = name.chars().next().unwrap_or('P').to_ascii_uppercase().to_string();
                    div()
                        .id(ElementId::NamedInteger("hb".into(), i as u64))
                        .px_4()
                        .py_3()
                        .rounded_xl()
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.line)
                        .flex()
                        .items_center()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_board(b.clone(), cx);
                        }))
                        .child(
                            div()
                                .size(px(36.))
                                .rounded_full()
                                .bg(Hsla::from(av).opacity(0.18))
                                .border_1()
                                .border_color(Hsla::from(av).opacity(0.45))
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(av)
                                .child(initial),
                        )
                        .child(div().font_weight(gpui::FontWeight::BOLD).child(*name))
                        .child(div().px_2().py(px(2.)).rounded_full().bg(t.chip).text_xs().text_color(t.muted).child(*title))
                        .child(div().flex_1())
                        .child(div().text_color(t.muted).child("›"))
                }))
                .into_any_element(),
            Screen::BoardList { board, items, loading, err } => div()
                .id("web-board-list")
                .flex_1()
                .overflow_y_scroll()
                .when(loading, |d| d.child(div().p_4().text_sm().text_color(t.muted).child("載入看板文章中…")))
                .when_some(err, |d, e| d.child(div().p_4().text_sm().text_color(t.accent).child(e)))
                .children(items.iter().enumerate().map(|(i, it)| {
                    let b = board.to_string();
                    let pid = it.pid.clone();
                    let title = it.title.clone();
                    let hot = it.net >= 100;
                    let score = if it.net >= 100 { "爆".into() } else if it.net > 0 { it.net.to_string() } else if it.net < 0 { format!("X{}", (-it.net + 9) / 10) } else { "·".into() };
                    div()
                        .id(ElementId::NamedInteger("bl".into(), i as u64))
                        .px_4()
                        .py_3()
                        .bg(t.surface)
                        .border_b_1()
                        .border_color(t.line)
                        .flex()
                        .items_center()
                        .gap_3()
                        .when(pid.is_some(), |d| {
                            let pid = pid.unwrap();
                            d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                this.open_article(b.clone(), pid.clone(), title.clone(), cx);
                            }))
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(px(36.))
                                .h(px(26.))
                                .rounded_md()
                                .bg(if hot { Hsla::from(t.accent) } else { Hsla::from(t.chip) })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if hot { rgb(0xffffff) } else if it.net < 0 { t.down } else { t.up })
                                .child(score),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().font_weight(gpui::FontWeight::BOLD).line_clamp(2).child(it.title.clone()))
                                .child(div().text_xs().text_color(t.muted).child(format!("{} · {}", it.author, it.date))),
                        )
                }))
                .into_any_element(),
            Screen::Article { board, title, author, time, paragraphs, replies, push, boo, arrow, op, filter, loading, err } => {
                let total = push + boo + arrow;
                let denom = total.max(1) as f32;
                let net = push as i32 - boo as i32;
                let fchip = |cid: &'static str, target: PushFilter, label: String, color: Rgba| {
                    let on = filter == target;
                    let luma = 0.299 * color.r + 0.587 * color.g + 0.114 * color.b;
                    let fg = if luma > 0.6 { rgb(0x111317) } else { rgb(0xffffff) };
                    div()
                        .id(cid)
                        .px_3()
                        .py(px(4.))
                        .rounded_full()
                        .text_xs()
                        .font_weight(gpui::FontWeight::BOLD)
                        .cursor_pointer()
                        .when(on, |d| d.bg(color).text_color(fg))
                        .when(!on, |d| d.bg(t.chip).text_color(color))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Screen::Article { filter: f, .. }) = this.stack.last_mut() {
                                *f = if *f == target && target != PushFilter::All { PushFilter::All } else { target };
                                cx.notify();
                            }
                        }))
                        .child(label)
                };
                div()
                    .id("web-article")
                    .flex_1()
                    .overflow_y_scroll()
                    .bg(t.surface)
                    .child(
                        div()
                            .px_4()
                            .py_4()
                            .border_b_1()
                            .border_color(t.line)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().px_2().py(px(2.)).rounded_full().bg(Hsla::from(t.accent).opacity(0.16)).text_xs().font_weight(gpui::FontWeight::BOLD).text_color(t.accent).child(board))
                                    .child(div().text_xs().text_color(t.muted).child(time)),
                            )
                            .child(div().text_xl().font_weight(gpui::FontWeight::BOLD).child(title))
                            .when(!author.is_empty(), |d| d.child(div().text_sm().text_color(t.muted).child(author))),
                    )
                    .when(loading, |d| d.child(div().p_4().text_sm().text_color(t.muted).child("讀取文章中…")))
                    .when_some(err, |d, e| d.child(div().p_4().text_sm().text_color(t.accent).child(e)))
                    .children(paragraphs.iter().map(|p| div().px_4().py_2().child(p.clone())))
                    .when(total > 0, |d| {
                        d.child(
                            div()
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
                                        .justify_between()
                                        .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child(format!("推文共 {total} 則")))
                                        .child(div().text_xs().font_weight(gpui::FontWeight::BOLD).text_color(if net >= 0 { t.up } else { t.accent }).child(format!("淨推 {:+}", net))),
                                )
                                .child(
                                    div()
                                        .h(px(6.))
                                        .w_full()
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(t.chip)
                                        .flex()
                                        .when(push > 0, |d| d.child(div().h_full().w(relative(push as f32 / denom)).bg(t.up)))
                                        .when(arrow > 0, |d| d.child(div().h_full().w(relative(arrow as f32 / denom)).bg(Hsla::from(t.muted).opacity(0.45))))
                                        .when(boo > 0, |d| d.child(div().h_full().w(relative(boo as f32 / denom)).bg(t.accent))),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(fchip("wf-all", PushFilter::All, format!("全部 {total}"), t.text))
                                        .child(fchip("wf-push", PushFilter::Push, format!("推 {push}"), t.up))
                                        .child(fchip("wf-boo", PushFilter::Boo, format!("噓 {boo}"), t.accent))
                                        .when(op > 0, |d| d.child(fchip("wf-op", PushFilter::Op, format!("原PO {op}"), t.accent))),
                                ),
                        )
                    })
                    .children(
                        replies
                            .iter()
                            .filter(|(r, _, is_op)| match filter {
                                PushFilter::All => true,
                                PushFilter::Push => r.kind == "push",
                                PushFilter::Boo => r.kind == "boo",
                                PushFilter::Op => *is_op,
                            })
                            .take(300)
                            .map(|(r, fl, is_op)| {
                                let (tag, col) = match r.kind.as_str() {
                                    "push" => ("推", t.up),
                                    "boo" => ("噓", t.accent),
                                    _ => ("→", t.muted),
                                };
                                div()
                                    .px_4()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(t.line)
                                    .flex()
                                    .gap_3()
                                    .child(div().flex_none().size(px(26.)).rounded_full().bg(t.chip).flex().items_center().justify_center().text_xs().font_weight(gpui::FontWeight::BOLD).text_color(col).child(tag))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .text_xs()
                                                    .child(div().font_weight(gpui::FontWeight::BOLD).text_color(t.text).child(r.user.clone()))
                                                    .when(*is_op, |d| d.child(div().px_2().rounded_full().bg(t.accent).text_color(rgb(0xffffff)).child("原PO")))
                                                    .child(div().text_color(t.muted).child(format!("{fl}F  {}", r.time))),
                                            )
                                            .child(div().text_sm().child(r.text.clone())),
                                    )
                            }),
                    )
                    .into_any_element()
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .font_family("Liberation Sans")
            .child(
                div()
                    .flex_none()
                    .h(px(52.))
                    .px_3()
                    .bg(t.surface)
                    .border_b_1()
                    .border_color(t.line)
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(can_back, |d| {
                        d.child(
                            div()
                                .id("web-back")
                                .size(px(36.))
                                .rounded_full()
                                .bg(t.chip)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.pop(cx)))
                                .child("←"),
                        )
                    })
                    .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::BOLD).child(top_title)),
            )
            .child(body)
            .when(!can_back, |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(56.))
                        .bg(t.surface)
                        .border_t_1()
                        .border_color(t.line)
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .id("wt-hot")
                                .flex_1()
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if self.tab == Tab::Hot { t.accent } else { t.muted })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.tab = Tab::Hot;
                                    this.stack = vec![Screen::Hot];
                                    cx.notify();
                                }))
                                .child("★ 熱門封面"),
                        )
                        .child(
                            div()
                                .id("wt-boards")
                                .flex_1()
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(if self.tab == Tab::Boards { t.accent } else { t.muted })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.tab = Tab::Boards;
                                    this.stack = vec![Screen::Boards];
                                    cx.notify();
                                }))
                                .child("≡ 熱門看板"),
                        ),
                )
            })
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    gpui_web::init_logging();
    let platform = Rc::new(gpui_web::WebPlatform::new_with_backend_and_font_fallback(
        false,
        gpui_web::WebBackendPreference::Auto,
        gpui_web::CanvasFontFallback::EmojiAndCjk,
    ));
    let app = Application::with_platform(platform);
    app.run(|cx: &mut App| {
        let http: Arc<dyn HttpClient> = Arc::new(gpui_web::FetchHttpClient::new(cx.foreground_executor().to_send()));
        cx.set_http_client(http.clone());
        let base = base_dir();
        let font_url = format!("{base}fonts/LiberationSans-Regular.ttf");
        let font_bold_url = format!("{base}fonts/LiberationSans-Bold.ttf");
        cx.spawn(async move |cx| {
            let mut fonts: Vec<Cow<'static, [u8]>> = Vec::new();
            if let Ok(b) = fetch_bytes(http.clone(), font_url).await {
                fonts.push(Cow::Owned(b));
            }
            if let Ok(b) = fetch_bytes(http, font_bold_url).await {
                fonts.push(Cow::Owned(b));
            }
            let _ = cx.update(|cx| {
                if !fonts.is_empty() {
                    let _ = cx.text_system().add_fonts(fonts);
                }
                let _ = cx.open_window(WindowOptions::default(), |_window, cx| {
                    let view: Entity<WebApp> = cx.new(WebApp::new);
                    view
                });
            });
        })
        .detach();
    });
}
