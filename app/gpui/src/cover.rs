//! 封面故事：PinTT 網站整理的熱門文章（pintt.cc/api/app/home），像 JPTT 的封面故事。
//!
//! - 每篇一張卡片：縮圖（PinTT 做好的小張 WebP，沒有就用文章第一張圖）、看板、標題、推數、熱度曲線、第一則推文
//! - 上方切換一天內／一週內／一個月內、最熱／最新；「正在變熱」是推數增加最快的文章
//! - 滑到底自動載下一頁；點文章用 PTT 讀（登入時可以推文），不是讀 PinTT 的副本
//! - 搜尋爆文（同一個畫面的另一種模式）：所有看板的熱門文章標題（pintt.cc/api/app/search）；PTT 自己的搜尋只能一個看板找

use crate::theme::Theme;
use futures::AsyncReadExt;
use gpui::{Context, ElementId, Entity, ListAlignment, ListState, ObjectFit, Role, SharedString, Window, div, img, list, prelude::*, px, rems};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use http_client::{AsyncBody, http};
use serde::Deserialize;
use std::rc::Rc;

pub const API: &str = "https://pintt.cc";
/// 卡片高度（rem：跟著字級設定一起變大）
const ROW_H: f32 = 8.9;

#[derive(Clone, Debug, Deserialize)]
pub struct Top {
    pub tag: String,
    pub content: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Item {
    pub board: String,
    pub board_title: Option<String>,
    pub ptt_id: String,
    pub title: String,
    pub posted_ts: String,
    pub net: i32,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub image_count: i64,
    pub thumb: Option<String>,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub heat: Vec<i32>,
    #[serde(default)]
    pub top: Vec<Top>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Brief {
    pub board: String,
    pub ptt_id: String,
    pub title: String,
    pub net: i32,
    pub gain: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct Page {
    pub items: Vec<Item>,
    pub has_more: bool,
    #[serde(default)]
    pub rising: Vec<Brief>,
}

/// 打開文章：（看板, 文章檔名, 標題）
pub type OnOpen = Rc<dyn Fn((String, String, String), &mut Window, &mut gpui::App)>;

const RANGES: [(&str, &str); 3] = [("today", "一天內"), ("week", "一週內"), ("month", "一個月內")];

/// 預先算好的卡片顯示資料：滑動時每格不必重跑正則、時間換算與字串配置
#[derive(Clone)]
struct PreparedItem {
    item: Item,
    board_label: SharedString,
    age_label: SharedString,
    img_count_label: Option<SharedString>,
    thumb: Option<SharedString>,
    hero_img: Option<SharedString>,
    first: Option<SharedString>,
    aria_card: SharedString,
    aria_hero: SharedString,
    flash_key: u64,
    hero_flash_key: u64,
}

impl PreparedItem {
    fn from_item(it: Item) -> Self {
        let board_label: SharedString = match &it.board_title {
            Some(bt) if !bt.is_empty() => format!("{} · {}", it.board, bt).into(),
            _ => it.board.clone().into(),
        };
        let age_label: SharedString = age(&it.posted_ts).into();
        let img_count_label = (it.image_count > 0).then(|| SharedString::from(format!("{} 張圖", it.image_count)));
        let thumb = thumb_of(&it).map(SharedString::from);
        if let Some(th) = &thumb {
            cache_thumb(&it.board, Some(&it.ptt_id), &it.title, th.as_ref());
        }
        let hero_img = hero_image_of(&it).map(SharedString::from);
        let first = it
            .top
            .iter()
            .find_map(|p| p.content.as_deref().filter(|c| !c.trim().is_empty()).map(|c| SharedString::from(format!("{} {}", p.tag, c.trim()))));
        let aria_card: SharedString = format!("{}，{}，{} 推", it.title, it.board, it.net).into();
        let aria_hero: SharedString = format!("頭條：{}，{}，{} 推", it.title, it.board, it.net).into();
        let flash_key = crate::flash_key(&["cover", &it.board, &it.ptt_id]);
        let hero_flash_key = crate::flash_key(&["cover-hero", &it.board, &it.ptt_id]);
        PreparedItem { item: it, board_label, age_label, img_count_label, thumb, hero_img, first, aria_card, aria_hero, flash_key, hero_flash_key }
    }
}

pub struct CoverView {
    range: usize,
    newest: bool,
    items: Rc<Vec<PreparedItem>>,
    rising: Rc<Vec<Brief>>,
    list_state: ListState,
    page: u32,
    has_more: bool,
    loading: bool,
    error: Option<SharedString>,
    /// 換分類時舊的請求晚回來不要蓋掉
    generation: u32,
    on_open: OnOpen,
    /// 搜尋爆文模式：搜尋框與目前的關鍵字
    search: Option<Entity<InputState>>,
    query: String,
}

/// 讀 JSON（最多 4 MB）
pub async fn get_json<T: serde::de::DeserializeOwned>(client: std::sync::Arc<dyn http_client::HttpClient>, url: String) -> Result<T, String> {
    let req = http::Request::get(&url).body(AsyncBody::empty()).map_err(|e| e.to_string())?;
    let res = client.send(req).await.map_err(|e| format!("連不上 PinTT：{e}"))?;
    let status = res.status();
    let mut body = Vec::new();
    res.into_body().take(4 * 1024 * 1024).read_to_end(&mut body).await.map_err(|e| e.to_string())?;
    if status.as_u16() == 503 {
        return Err("PinTT 維護中，等一下再試".into());
    }
    if !status.is_success() {
        return Err(format!("PinTT 回應 {}", status.as_u16()));
    }
    serde_json::from_slice(&body).map_err(|e| format!("看不懂 PinTT 的回應：{e}"))
}

// 跨畫面文章縮圖快取（封面故事、看板批次縮圖、已開文章共用）：讓看板文章列表也能即時顯示預覽縮圖
thread_local! {
    static THUMB_CACHE: std::cell::RefCell<std::collections::HashMap<String, SharedString>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

const THUMB_CACHE_MAX: usize = 1600;

fn norm_title_key(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn cache_thumb(board: &str, pid: Option<&str>, title: &str, url: &str) {
    if board.is_empty() || url.is_empty() {
        return;
    }
    let b = board.to_ascii_lowercase();
    let v: SharedString = url.to_string().into();
    THUMB_CACHE.with(|c| {
        let mut m = c.borrow_mut();
        if m.len() >= THUMB_CACHE_MAX {
            m.clear();
        }
        if let Some(p) = pid.filter(|p| !p.is_empty()) {
            m.insert(format!("p|{b}|{p}"), v.clone());
        }
        let t = norm_title_key(title);
        if !t.is_empty() {
            m.insert(format!("t|{b}|{t}"), v);
        }
    });
}

pub fn lookup_thumb(board: &str, pid: Option<&str>, title: &str) -> Option<SharedString> {
    if board.is_empty() {
        return None;
    }
    let b = board.to_ascii_lowercase();
    THUMB_CACHE.with(|c| {
        let m = c.borrow();
        if let Some(p) = pid.filter(|p| !p.is_empty())
            && let Some(u) = m.get(&format!("p|{b}|{p}"))
        {
            return Some(u.clone());
        }
        let t = norm_title_key(title);
        if !t.is_empty()
            && let Some(u) = m.get(&format!("t|{b}|{t}"))
        {
            return Some(u.clone());
        }
        None
    })
}

/// 卡片的縮圖：PinTT 的小張 WebP；沒有的話第一張圖（imgur 用小張的版本，快很多）或 YouTube 預覽圖
pub fn thumb_of(it: &Item) -> Option<String> {
    if let Some(t) = &it.thumb {
        return Some(if t.starts_with('/') { format!("{API}{t}") } else { t.clone() });
    }
    it.images.iter().find_map(|u| match ptt_core::rich::media(u)? {
        ptt_core::rich::Media::Image(src) => Some(small_image(&src)),
        ptt_core::rich::Media::YouTube { thumb, .. } => Some(thumb.replace("/hqdefault.", "/mqdefault.")),
    })
}

/// imgur 的圖有縮小版（檔名後面加一個字母）：卡片、內文先顯示小的，點開看圖才載原圖
pub fn small_image(src: &str) -> String {
    if let Some(rest) = src.strip_prefix("https://i.imgur.com/")
        && let Some((name, ext)) = rest.rsplit_once('.')
        && name.len() >= 5
        && name.len() <= 8
        && name.bytes().all(|b| b.is_ascii_alphanumeric())
        && matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp")
    {
        return format!("https://i.imgur.com/{name}l.jpg");
    }
    src.to_string()
}

/// 「3 小時前」：ISO 時間（2026-12-13T10:52:38Z）到現在多久
pub fn age(ts: &str) -> String {
    let Some(t) = parse_ts(ts) else { return String::new() };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(t);
    let s = (now - t).max(0);
    match s {
        0..60 => "剛剛".into(),
        60..3600 => format!("{} 分鐘前", s / 60),
        3600..86400 => format!("{} 小時前", s / 3600),
        _ => format!("{} 天前", s / 86400),
    }
}

/// ISO 8601（UTC，Z 或 +00:00）→ Unix 秒
fn parse_ts(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    // 公曆日期 → 從 1970-01-01 起的天數（Howard Hinnant 的算法）
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

/// 頭條大圖：優先挑高解析度圖片（imgur 用 640px 縮小版已足夠清晰），沒有再退回縮圖
fn hero_image_of(it: &Item) -> Option<String> {
    if let Some(u) = it.images.iter().find_map(|u| match ptt_core::rich::media(u)? {
        ptt_core::rich::Media::Image(src) => Some(small_image(&src)),
        ptt_core::rich::Media::YouTube { thumb, .. } => Some(thumb),
    }) {
        return Some(u);
    }
    thumb_of(it)
}

impl CoverView {
    pub fn new(on_open: OnOpen, cx: &mut Context<Self>) -> Self {
        let mut v = CoverView {
            range: 0,
            newest: false,
            items: Rc::new(Vec::new()),
            rising: Rc::new(Vec::new()),
            list_state: ListState::new(0, ListAlignment::Top, px(240.)),
            page: 0,
            has_more: true,
            loading: false,
            error: None,
            generation: 0,
            on_open,
            search: None,
            query: String::new(),
        };
        v.load(true, cx);
        v
    }

    /// 搜尋爆文：輸入關鍵字按 Enter
    pub fn searching(on_open: OnOpen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("搜尋所有看板的爆文標題，例如 台積電"));
        cx.subscribe(&input, |this: &mut Self, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                let q = input.read(cx).value().trim().to_string();
                if !q.is_empty() && q != this.query {
                    this.query = q;
                    this.load(true, cx);
                }
            }
        })
        .detach();
        input.update(cx, |s, cx| s.focus(window, cx));
        CoverView {
            range: 0,
            newest: false,
            items: Rc::new(Vec::new()),
            rising: Rc::new(Vec::new()),
            list_state: ListState::new(0, ListAlignment::Top, px(240.)),
            page: 0,
            has_more: false,
            loading: false,
            error: None,
            generation: 0,
            on_open,
            search: Some(input),
            query: String::new(),
        }
    }

    fn sync_list(&mut self, reset: bool, prev_items: usize) {
        let more = self.has_more && !self.items.is_empty();
        let new_total = self.items.len() + usize::from(more);
        if reset {
            self.list_state.reset(new_total);
        } else {
            let old_total = self.list_state.item_count();
            let keep = prev_items.min(old_total).min(new_total);
            self.list_state.splice(keep..old_total, new_total - keep);
        }
    }

    /// `reset`：從第一頁重新讀（換分類、重新整理）
    fn load(&mut self, reset: bool, cx: &mut Context<Self>) {
        if reset {
            self.generation += 1;
            self.page = 0;
            self.has_more = true;
            self.loading = false;
            self.items = Rc::new(Vec::new());
            self.sync_list(true, 0);
        }
        if self.search.is_some() && self.query.is_empty() {
            return;
        }
        if self.loading || !self.has_more {
            return;
        }
        self.loading = true;
        self.error = None;
        let page = self.page + 1;
        let url = if self.search.is_some() {
            format!("{API}/api/app/search?q={}&page={page}", ptt_core::web::query_encode(&self.query))
        } else {
            format!("{API}/api/app/home?range={}&sort={}&page={page}", RANGES[self.range].0, if self.newest { "new" } else { "hot" })
        };
        let client = cx.http_client();
        let generation = self.generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = get_json::<Page>(client, url).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                let prev_items = this.items.len();
                match r {
                    Ok(p) => {
                        let mut items = if page == 1 { Vec::new() } else { (*this.items).clone() };
                        // 換頁時排名會變：同一篇不要出現兩次
                        for it in p.items {
                            if !items.iter().any(|o: &PreparedItem| o.item.ptt_id == it.ptt_id && o.item.board == it.board) {
                                items.push(PreparedItem::from_item(it));
                            }
                        }
                        this.items = Rc::new(items);
                        if page == 1 {
                            this.rising = Rc::new(p.rising);
                        }
                        this.page = page;
                        this.has_more = p.has_more;
                        this.sync_list(page == 1, prev_items);
                    }
                    Err(e) => {
                        this.error = Some(e.into());
                        this.sync_list(false, prev_items);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn chip(id: impl Into<ElementId>, label: &str, on: bool, t: Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.to_string())
        .flex_none()
        .px_3()
        .py_1()
        .rounded_full()
        .text_sm()
        .cursor_pointer()
        .when(on, |d| d.bg(t.text).text_color(t.surface))
        .when(!on, |d| d.bg(t.chip).text_color(t.text))
        .child(label.to_string())
}

/// 推數的顏色（同 PTT：100 以上「爆」）
fn net_label(net: i32, t: Theme) -> (String, gpui::Rgba) {
    if net >= 100 {
        ("爆".into(), t.accent)
    } else if net > 0 {
        (net.to_string(), t.up)
    } else {
        (net.to_string(), t.down)
    }
}

/// 熱度曲線：最多 12 根長條（淨推數，舊到新）
fn sparkline(heat: &[i32], t: Theme) -> impl IntoElement {
    let pts: Vec<i32> = if heat.len() > 12 { heat[heat.len() - 12..].to_vec() } else { heat.to_vec() };
    let max = pts.iter().copied().max().unwrap_or(0).max(1) as f32;
    div().flex_none().h(px(18.)).flex().items_end().gap(px(2.)).children(pts.into_iter().map(move |v| {
        let h = (v.max(0) as f32 / max * 18.).max(2.);
        div().w(px(4.)).h(px(h)).rounded_sm().bg(gpui::Hsla::from(t.accent).opacity(0.55))
    }))
}

/// 封面故事大圖頭條（第一篇）：全寬橫幅大圖＋深色底襯標題＋推數熱度與精選推文
fn hero_card(pi: &PreparedItem, flash_on: bool, t: Theme, on_open: OnOpen, window: &mut Window) -> gpui::AnyElement {
    let it = &pi.item;
    let key = pi.hero_flash_key;
    let flash = if flash_on { crate::flash_level(key, window) } else { 0.0 };
    let (net, net_color) = net_label(it.net, t);
    let open = (it.board.clone(), it.ptt_id.clone(), it.title.clone());
    let white = gpui::rgb(0xffffff);
    div()
        .id("cover-hero")
        .role(Role::Button)
        .aria_label(pi.aria_hero.clone())
        .w_full()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(t.line)
        .bg(t.bg)
        .child(
            div()
                .id("cover-hero-card")
                .w_full()
                .rounded_lg()
                .overflow_hidden()
                .border_1()
                .border_color(t.line)
                .bg(t.surface)
                .cursor_pointer()
                .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
                .on_click(move |e, window, cx| {
                    if crate::is_tap(e) {
                        crate::flash(key);
                        window.refresh();
                        on_open(open.clone(), window, cx)
                    }
                })
                .child(match pi.hero_img.clone() {
                    Some(src) => div()
                        .w_full()
                        .h(px(200.))
                        .relative()
                        .bg(t.chip)
                        .overflow_hidden()
                        .child(img(src).size_full().object_fit(ObjectFit::Cover).with_fallback(|| div().into_any_element()))
                        .child(
                            div()
                                .absolute()
                                .top_3()
                                .left_3()
                                .px_2()
                                .py(px(2.))
                                .rounded_full()
                                .bg(gpui::rgba(0x000000a8))
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(white)
                                .child(format!("頭條 · {}", it.board)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_3()
                                .right_3()
                                .px_2()
                                .py(px(2.))
                                .rounded_full()
                                .bg(net_color)
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(white)
                                .child(net.clone()),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .px_4()
                                .py_3()
                                .bg(gpui::rgba(0x000000b8))
                                .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).text_color(white).line_clamp(2).child(it.title.clone())),
                        )
                        .into_any_element(),
                    None => div()
                        .w_full()
                        .px_4()
                        .pt_4()
                        .pb_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_full()
                                        .bg(t.accent)
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(white)
                                        .child("頭條"),
                                )
                                .child(div().text_xs().text_color(t.muted).truncate().child(pi.board_label.clone())),
                        )
                        .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).line_clamp(2).when(it.deleted, |d| d.text_color(t.muted)).child(it.title.clone()))
                        .into_any_element(),
                })
                .child(
                    div()
                        .px_4()
                        .py_3()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .text_color(t.muted)
                                .child(div().min_w_0().truncate().child(pi.board_label.clone()))
                                .child(div().flex_none().child(pi.age_label.clone()))
                                .when_some(pi.img_count_label.clone(), |d, lbl| d.child(div().flex_none().child(lbl))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_none().font_weight(gpui::FontWeight::BOLD).text_color(net_color).child(net))
                                .child(sparkline(&it.heat, t))
                                .child(div().flex_1().min_w_0().text_xs().text_color(t.muted).truncate().children(pi.first.clone())),
                        ),
                ),
        )
        .into_any_element()
}

fn card(ix: usize, pi: &PreparedItem, flash_on: bool, t: Theme, on_open: OnOpen, window: &mut Window) -> gpui::AnyElement {
    let it = &pi.item;
    let key = pi.flash_key;
    let flash = if flash_on { crate::flash_level(key, window) } else { 0.0 };
    let (net, net_color) = net_label(it.net, t);
    let open = (it.board.clone(), it.ptt_id.clone(), it.title.clone());
    div()
        .id(("cover", ix))
        .role(Role::Button)
        .aria_label(pi.aria_card.clone())
        .w_full()
        .h(rems(ROW_H))
        .px_4()
        .py_3()
        .flex()
        .gap_3()
        .border_b_1()
        .border_color(t.line)
        .bg(t.surface)
        .cursor_pointer()
        .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
        .on_click(move |e, window, cx| {
            if crate::is_tap(e) {
                crate::flash(key);
                window.refresh();
                on_open(open.clone(), window, cx)
            }
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(t.muted)
                        .child(div().min_w_0().truncate().child(pi.board_label.clone()))
                        .child(div().flex_none().child(pi.age_label.clone()))
                        .when_some(pi.img_count_label.clone(), |d, lbl| d.child(div().flex_none().child(lbl))),
                )
                .child(div().font_weight(gpui::FontWeight::BOLD).line_clamp(2).when(it.deleted, |d| d.text_color(t.muted)).child(it.title.clone()))
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_none().font_weight(gpui::FontWeight::BOLD).text_color(net_color).child(net))
                        .child(sparkline(&it.heat, t))
                        .child(div().flex_1().min_w_0().text_xs().text_color(t.muted).truncate().children(pi.first.clone())),
                ),
        )
        .when_some(pi.thumb.clone(), |d, src| {
            d.child(
                div()
                    .flex_none()
                    .size(rems(ROW_H - 1.5))
                    .rounded_md()
                    .overflow_hidden()
                    .bg(t.chip)
                    .child(img(src).size_full().object_fit(ObjectFit::Cover).with_fallback(|| div().into_any_element())),
            )
        })
        .into_any_element()
}

impl Render for CoverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let items = self.items.clone();
        let on_open = self.on_open.clone();
        let is_search = self.search.is_some();
        let flash_on = crate::flash_active();
        let me_more = cx.entity().downgrade();
        let refresh: Rc<dyn Fn((), &mut Window, &mut gpui::App)> = {
            let me = cx.entity().downgrade();
            Rc::new(move |_, _, cx| {
                let _ = me.update(cx, |this, cx| this.load(true, cx));
            })
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(crate::top_bar_with("cover-back", Some(if self.search.is_some() { "搜尋爆文".into() } else { "封面故事".into() }), t, if self.search.is_some() { Vec::new() } else { vec![("cover-refresh", "重新整理", ())] }, refresh))
            .when_some(self.search.clone(), |d, input| {
                d.child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_2()
                        .bg(t.surface)
                        .border_b_1()
                        .border_color(t.line)
                        .child(div().flex().gap_2().items_center().child(div().flex_1().min_w_0().child(Input::new(&input))).child({
                            let input = input.clone();
                            gpui_kit::component::button::Button::new("hot-search-go").label("搜尋").on_click(cx.listener(move |this, _, _, cx| {
                                let q = input.read(cx).value().trim().to_string();
                                if !q.is_empty() {
                                    this.query = q;
                                    this.load(true, cx);
                                }
                            }))
                        }))
                        .child(div().pt_1().text_xs().text_color(t.muted).child("PinTT 收錄的熱門文章（標題）")),
                )
                .when(!self.query.is_empty() && !self.loading && items.is_empty() && self.error.is_none(), |d| d.child(div().p_4().text_sm().text_color(t.muted).child(format!("找不到標題有「{}」的爆文", self.query))))
            })
            .when(self.search.is_none(), |d| d.child(
                div()
                    .id("cover-tabs")
                    .flex_none()
                    .px_4()
                    .py_2()
                    .flex()
                    .gap_2()
                    .overflow_x_scroll()
                    .bg(t.surface)
                    .border_b_1()
                    .border_color(t.line)
                    .children(RANGES.iter().enumerate().map(|(i, (_, label))| {
                        chip(("cover-range", i), label, self.range == i, t).on_click(cx.listener(move |this, e, _, cx| {
                            if crate::is_tap(e) && this.range != i {
                                this.range = i;
                                this.load(true, cx);
                            }
                        }))
                    }))
                    .child(div().w(px(12.)).flex_none())
                    .child(chip("cover-hot", "最熱", !self.newest, t).on_click(cx.listener(|this, e, _, cx| {
                        if crate::is_tap(e) && this.newest {
                            this.newest = false;
                            this.load(true, cx);
                        }
                    })))
                    .child(chip("cover-new", "最新", self.newest, t).on_click(cx.listener(|this, e, _, cx| {
                        if crate::is_tap(e) && !this.newest {
                            this.newest = true;
                            this.load(true, cx);
                        }
                    }))),
            ))
            .when(!self.rising.is_empty() && !self.newest && self.search.is_none(), |d| {
                let on_open = self.on_open.clone();
                d.child(
                    div()
                        .id("cover-rising")
                        .flex_none()
                        .px_4()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_x_scroll()
                        .border_b_1()
                        .border_color(t.line)
                        .child(div().flex_none().text_sm().font_weight(gpui::FontWeight::BOLD).text_color(t.accent).child("正在變熱"))
                        .children(self.rising.iter().enumerate().map(|(i, b)| {
                            let on_open = on_open.clone();
                            let open = (b.board.clone(), b.ptt_id.clone(), b.title.clone());
                            div()
                                .id(("rising", i))
                                .role(Role::Button)
                                .aria_label(b.title.clone())
                                .flex_none()
                                .max_w(px(260.))
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(t.surface)
                                .border_1()
                                .border_color(t.line)
                                .text_sm()
                                .truncate()
                                .cursor_pointer()
                                .on_click(move |e, window, cx| {
                                    if crate::is_tap(e) {
                                        on_open(open.clone(), window, cx)
                                    }
                                })
                                .child(format!("▲{} {}", b.gain.unwrap_or(b.net), b.title))
                        })),
                )
            })
            .when_some(self.error.clone(), |d, e| d.child(div().px_4().py_3().text_sm().text_color(t.accent).child(e)))
            // 第一次讀取中：灰色的卡片骨架，慢慢呼吸（比一片空白或轉圈圈更快有「快好了」的感覺）
            .when(items.is_empty() && self.loading, |d| {
                window.request_animation_frame();
                let phase = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f32()).unwrap_or(0.0);
                let a = 0.55 + 0.25 * (phase * 3.5).sin();
                let bar = move |w: f32| div().h(rems(0.9)).w(gpui::relative(w)).rounded_sm().bg(gpui::Hsla::from(t.line).opacity(a));
                d.children((0..5usize).map(move |i| {
                    div()
                        .id(("cover-skeleton", i))
                        .h(rems(ROW_H))
                        .px_4()
                        .py_3()
                        .flex()
                        .gap_3()
                        .border_b_1()
                        .border_color(t.line)
                        .bg(t.surface)
                        .child(div().flex_1().flex().flex_col().gap_2().child(bar(0.4)).child(bar(0.95)).child(bar(0.7)).child(div().flex_1()).child(bar(0.3)))
                        .child(div().flex_none().size(rems(ROW_H - 1.5)).rounded_md().bg(gpui::Hsla::from(t.line).opacity(a)))
                }))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_scroll(|_, _, _| crate::mark_scrolled())
                    .child(
                        list(self.list_state.clone(), move |ix, window, cx| {
                            if ix < items.len() {
                                if ix == 0 && !is_search {
                                    hero_card(&items[0], flash_on, t, on_open.clone(), window)
                                } else {
                                    card(ix, &items[ix], flash_on, t, on_open.clone(), window)
                                }
                            } else {
                                let me = me_more.clone();
                                cx.defer(move |cx| {
                                    if let Some(v) = me.upgrade() {
                                        v.update(cx, |this, cx| {
                                            if !this.loading && this.has_more && this.error.is_none() {
                                                this.load(false, cx);
                                            }
                                        });
                                    }
                                });
                                div().id("cover-more").w_full().h(rems(4.5)).flex().items_center().justify_center().text_sm().text_color(t.muted).child("載入中…").into_any_element()
                            }
                        })
                        .size_full(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ts() {
        assert_eq!(parse_ts("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_ts("2026-12-13T10:52:38Z"), Some(1797159158));
        assert_eq!(parse_ts("2026-12-13T19:43:15.991193Z"), Some(1797190995));
    }

    #[test]
    fn imgur_small() {
        assert_eq!(small_image("https://i.imgur.com/AbCd123.jpg"), "https://i.imgur.com/AbCd123l.jpg");
        assert_eq!(small_image("https://i.imgur.com/AbCd123.gif"), "https://i.imgur.com/AbCd123.gif");
        assert_eq!(small_image("https://i.meee.com.tw/x.png"), "https://i.meee.com.tw/x.png");
    }
}
