//! 文章列表：單欄動態牆（同 Tauri 版）。每則：作者 · 日期（可縮）＋置底／推文數（不縮），下面是最多兩行的標題。
//! 用 uniform_list：只畫看得到的那幾則，幾千則也一樣順。
//!
//! 看板列表、搜尋結果、網頁版列表都用這個畫面；能做的事（搜尋、發文、載入更早的）由 [`ListOptions`] 決定。

use crate::theme::Theme;
use gpui::{Context, ElementId, Hsla, ObjectFit, Role, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, img, prelude::*, px, rems, uniform_list};
use ptt_core::list::{ArticleList, ListItem};
use std::collections::HashMap;
use std::rc::Rc;

/// 列表上的動作，交給 Root 處理
#[derive(Clone)]
pub enum ListAction {
    Open(ListItem),
    /// 載入更早的文章（參數：目前最舊那篇的編號；網頁版是上一頁的頁碼）
    Older(u32),
    Search,
    Post,
    ToggleFavorite,
}

type OnAction = Rc<dyn Fn(ListAction, &mut Window, &mut gpui::App)>;

#[derive(Clone, Copy, Default)]
pub struct ListOptions {
    pub search: bool,
    pub post: bool,
    /// `Some(true)` 已在我的最愛、`Some(false)` 未加入、`None` 不顯示（網頁版／搜尋結果）
    pub favorite: Option<bool>,
}

/// 看板文章列表快捷篩選（零等待本地篩選）
#[derive(Clone, PartialEq, Eq, Default)]
enum QuickFilter {
    #[default]
    All,
    Hot,
    Push10,
    Cat(SharedString),
}

pub struct ListView {
    board: SharedString,
    items: Rc<Vec<ListItem>>,
    on_action: OnAction,
    opts: ListOptions,
    /// 還有更早的（BBS：最舊那篇的編號 > 1；網頁版：上一頁的頁碼）
    older: Option<u32>,
    loading_older: bool,
    /// 自動載入失敗過：等使用者手動按一次（不然失敗的那列一直在畫面上，會一直重試）
    older_failed: bool,
    /// 標題列下面的說明（例如搜尋條件）
    subtitle: Option<SharedString>,
    /// 快捷篩選狀態與預先統計的熱門分類／爆文數
    filter: QuickFilter,
    hot_count: usize,
    push10_count: usize,
    top_cats: Vec<(SharedString, usize)>,
    /// 已向 PinTT 抓取本看板縮圖清單
    thumbs_asked: bool,
    /// 桌面鍵盤導覽（j/k/↑/↓/Enter）選取與自動捲動把手
    scroll: UniformListScrollHandle,
    selected: Option<usize>,
    visible_cache: Vec<usize>,
}

/// 滑到底自動載入更早的文章，直到列表有這麼多篇（之後改成手動按）
const AUTO_OLDER_LIMIT: usize = 1000;

/// 置底文章在最上面，一般文章新的在上
fn ordered(items: Vec<ListItem>) -> Vec<ListItem> {
    let mut out: Vec<ListItem> = items.iter().filter(|i| i.pinned).cloned().collect();
    let mut rest: Vec<ListItem> = items.into_iter().filter(|i| !i.pinned).collect();
    rest.sort_by(|a, b| b.number.cmp(&a.number));
    out.extend(rest);
    out
}

/// BBS 列表：最舊那篇的編號大於 1 就還有更早的
fn bbs_older(items: &[ListItem]) -> Option<u32> {
    items.iter().filter(|i| !i.pinned).filter_map(|i| i.number).min().filter(|n| *n > 1)
}

/// 統計目前列表中的爆文數、推>=10數與出現頻率最高的前 5 個 `[分類]`
fn summarize(items: &[ListItem]) -> (usize, usize, Vec<(SharedString, usize)>) {
    let mut hot = 0usize;
    let mut push10 = 0usize;
    let mut cats: HashMap<String, usize> = HashMap::new();
    for it in items {
        if it.deleted() {
            continue;
        }
        if it.net >= 100 {
            hot += 1;
        }
        if it.net >= 10 {
            push10 += 1;
        }
        if let Some(c) = split_title(it).0 {
            *cats.entry(c.to_string()).or_insert(0) += 1;
        }
    }
    let mut top: Vec<(SharedString, usize)> = cats.into_iter().map(|(k, v)| (k.into(), v)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.as_ref().cmp(b.0.as_ref())));
    top.truncate(5);
    (hot, push10, top)
}

impl ListView {
    pub fn new(list: ArticleList, opts: ListOptions, on_action: impl Fn(ListAction, &mut Window, &mut gpui::App) + 'static) -> Self {
        let older = bbs_older(&list.items);
        let items = ordered(list.items);
        let (hot_count, push10_count, top_cats) = summarize(&items);
        ListView {
            board: list.board.into(),
            items: Rc::new(items),
            on_action: Rc::new(on_action),
            opts,
            older,
            loading_older: false,
            older_failed: false,
            subtitle: None,
            filter: QuickFilter::All,
            hot_count,
            push10_count,
            top_cats,
            thumbs_asked: false,
            scroll: UniformListScrollHandle::new(),
            selected: None,
            visible_cache: Vec::new(),
        }
    }

    /// 桌面鍵盤上下移動選取列（j / ↓ 往下，k / ↑ 往上）並捲動至可見區
    pub fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.visible_cache.len();
        if len == 0 {
            self.selected = None;
            return;
        }
        let next = match self.selected {
            None => {
                if delta >= 0 { 0 } else { len - 1 }
            }
            Some(cur) => ((cur as isize) + delta).clamp(0, (len - 1) as isize) as usize,
        };
        self.selected = Some(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// 桌面鍵盤按 Enter 開啟目前選取的文章
    pub fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row_ix = self.selected.unwrap_or(0);
        let Some(&item_ix) = self.visible_cache.get(row_ix) else { return };
        let Some(item) = self.items.get(item_ix).cloned() else { return };
        self.selected = Some(row_ix);
        (self.on_action.clone())(ListAction::Open(item), window, cx);
    }

    fn refresh_summary(&mut self) {
        let (hot, push10, cats) = summarize(&self.items);
        self.hot_count = hot;
        self.push10_count = push10;
        self.top_cats = cats;
    }

    /// 背景抓取 PinTT 本看板預縮 WebP 縮圖（單一請求、不額外打 ptt.cc，失敗自動忽略）
    fn ask_board_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.thumbs_asked || self.board.is_empty() {
            return;
        }
        let s = crate::settings::get();
        if !s.list_thumbs || !s.images {
            return;
        }
        self.thumbs_asked = true;
        let board = self.board.to_string();
        let url = format!("{}/api/app/home?board={}&range=week&sort=new&page=1", crate::cover::API, ptt_core::web::query_encode(&board));
        let client = cx.http_client();
        cx.spawn(async move |this, cx| {
            let Ok(page) = crate::cover::get_json::<crate::cover::Page>(client, url).await else { return };
            let mut count = 0usize;
            for it in &page.items {
                if let Some(th) = crate::cover::thumb_of(it) {
                    crate::cover::cache_thumb(&it.board, Some(&it.ptt_id), &it.title, &th);
                    count += 1;
                }
            }
            if count > 0 {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// 列表的看板
    pub fn board(&self) -> String {
        self.board.to_string()
    }

    /// 更新「加入／移出我的最愛」按鈕狀態
    pub fn set_favorite(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.opts.favorite.is_some() {
            self.opts.favorite = Some(on);
            cx.notify();
        }
    }

    /// 標題列下面的說明（例如搜尋條件）
    pub fn set_subtitle(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.subtitle = Some(s.into());
        cx.notify();
    }

    /// 網頁版：更早的用頁碼（BBS 用最舊的編號，見 set_list）
    pub fn set_older_page(&mut self, page: Option<u32>, cx: &mut Context<Self>) {
        self.older = page;
        cx.notify();
    }

    /// 先顯示快取，最新的列表到了再換上
    pub fn set_list(&mut self, list: ArticleList, cx: &mut Context<Self>) {
        self.older = bbs_older(&list.items);
        self.board = list.board.into();
        self.items = Rc::new(ordered(list.items));
        self.refresh_summary();
        cx.notify();
    }

    /// 接上更早的一頁（去掉重複的）；網頁版另外給下一個頁碼
    pub fn append_older(&mut self, more: ArticleList, next_page: Option<Option<u32>>, cx: &mut Context<Self>) {
        let mut all: Vec<ListItem> = self.items.as_ref().clone();
        for it in more.items {
            let dup = all.iter().any(|x| (x.number.is_some() && x.number == it.number) || (x.pid.is_some() && x.pid == it.pid) || (x.pinned && it.pinned && x.title == it.title));
            if !dup {
                all.push(it);
            }
        }
        // 網頁版沒有編號：保持網頁的順序（新的在上），更早的接在後面
        if all.iter().any(|i| i.number.is_some()) {
            all = ordered(all);
        }
        self.older = match next_page {
            Some(p) => p,
            None => bbs_older(&all),
        };
        self.items = Rc::new(all);
        self.refresh_summary();
        self.loading_older = false;
        cx.notify();
    }

    pub fn older_failed(&mut self, cx: &mut Context<Self>) {
        self.loading_older = false;
        self.older_failed = true;
        cx.notify();
    }
}

/// 推文數：爆／X1～XX／數字；0 不顯示
fn net_label(net: i32) -> Option<(String, bool, bool)> {
    match net {
        0 => None,
        n if n >= 100 => Some(("爆".into(), true, false)),
        n if n <= -100 => Some(("XX".into(), false, true)),
        n if n < 0 => Some((format!("X{}", (-n + 9) / 10), false, true)),
        n => Some((n.to_string(), false, false)),
    }
}

/// 看過了沒（設定「標出看過的文章」）：這台裝置的瀏覽記錄，加上 PTT 自己的已讀標記（登入時的列表：「+」是沒看過）。
/// 回傳（看過, 看過但有新推文）
fn read_state(board: &str, it: &ListItem, mark_read: bool) -> (bool, bool) {
    if !mark_read || it.pinned {
        return (false, false);
    }
    let local = crate::library::seen(board, it.pid.as_deref(), &it.author, &it.title);
    // PTT 的標記：'+' 沒看過、'~' 看過但之後有新推文、'M' 被標記且沒看過；空白、'm' 等是看過
    let bbs = it.pid.is_none() && it.number.is_some();
    let ptt_read = bbs && !matches!(it.mark, '+' | 'M' | '~' | '=' | 'S');
    let updated = bbs && matches!(it.mark, '~' | '=');
    (local || ptt_read, updated)
}

/// 標題顯示文字：回文補上 `Re: `、轉錄補上 `Fw: `（避免重複前綴）
fn display_title(it: &ListItem) -> SharedString {
    if it.title.is_empty() {
        return "（無標題）".into();
    }
    let t = it.title.trim_start();
    let has_prefix = |p: &[u8]| t.as_bytes().get(..p.len()).is_some_and(|b| b.eq_ignore_ascii_case(p));
    if it.kind == "R:" {
        if has_prefix(b"re:") {
            it.title.clone().into()
        } else {
            format!("Re: {}", it.title).into()
        }
    } else if it.kind == "轉" {
        if has_prefix(b"fw:") {
            it.title.clone().into()
        } else {
            format!("Fw: {}", it.title).into()
        }
    } else {
        it.title.clone().into()
    }
}

/// 標題拆分：拆出 `[分類]` 標籤（若有），回文／轉錄保留 `Re: `／`Fw: ` 前綴
fn split_title(it: &ListItem) -> (Option<SharedString>, SharedString) {
    let raw = display_title(it);
    let s = raw.as_ref();
    let (prefix, rest) = if let Some(r) = s.strip_prefix("Re: ") {
        ("Re: ", r.trim_start())
    } else if let Some(r) = s.strip_prefix("Fw: ") {
        ("Fw: ", r.trim_start())
    } else {
        ("", s.trim_start())
    };
    if let Some(after_open) = rest.strip_prefix('[')
        && let Some(close) = after_open.find(']')
    {
        let cat = after_open[..close].trim();
        let body = after_open[close + 1..].trim_start();
        if !cat.is_empty() && cat.chars().count() <= 8 && !cat.contains('[') && !body.is_empty() {
            let clean: SharedString = if prefix.is_empty() { body.to_string().into() } else { format!("{prefix}{body}").into() };
            return (Some(cat.to_string().into()), clean);
        }
    }
    (None, raw)
}

/// 分類膠囊顏色（公告／新聞／一般分類各有區辨色）
fn category_color(cat: &str, t: Theme) -> gpui::Rgba {
    match cat {
        "公告" | "版務" | "板務" | "水桶" => t.accent,
        "新聞" | "情報" | "爆卦" | "快訊" => t.link,
        _ => t.avatar_color(cat),
    }
}

/// 列表的一則（搜尋結果、網頁版也用）
#[allow(clippy::too_many_arguments)]
pub fn item_row(ix: usize, it: &ListItem, board: &str, mark_read: bool, show_thumbs: bool, compact: bool, selected: bool, flash_on: bool, t: Theme, on_open: Rc<dyn Fn(ListItem, &mut Window, &mut gpui::App)>, window: &mut Window) -> impl IntoElement {
    let (read, updated) = read_state(board, it, mark_read);
    let thumb = if show_thumbs && !it.deleted() { crate::cover::lookup_thumb(board, it.pid.as_deref(), &it.title) } else { None };
    // 點擊回饋：沒有點擊動畫進行中時略過雜湊計算，節省滑動時的每列開銷
    let flash = if flash_on {
        let key = crate::flash_key(&[&it.number.map(|n| n.to_string()).unwrap_or_default(), it.pid.as_deref().unwrap_or(""), &it.title]);
        crate::flash_level(key, window)
    } else {
        0.0
    };
    let meta = format!("· {}", it.date);
    let net = net_label(it.net);
    let full_title = display_title(it);
    let (cat, title) = split_title(it);
    // 螢幕閱讀器與自動化工具讀得到：作者、日期、推文數、標題
    let label = format!("{} {} {}{}", it.author, it.date, net.as_ref().map(|n| format!("{} ", n.0)).unwrap_or_default(), full_title);
    let item = it.clone();
    // 左側獨立推數徽章（置底／爆／10+／1-9／噓文）
    let score_badge = if it.pinned {
        div()
            .w(px(38.))
            .h(px(26.))
            .rounded_md()
            .bg(Hsla::from(t.accent).opacity(0.14))
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(t.accent)
            .child("置底")
            .into_any_element()
    } else if let Some((nlabel, hot, down)) = net {
        let (bg, fg): (Hsla, Hsla) = if hot {
            (t.accent.into(), gpui::rgb(0xffffff).into())
        } else if down {
            (Hsla::from(t.down).opacity(0.16), t.down.into())
        } else if it.net >= 10 {
            (Hsla::from(t.up).opacity(0.16), t.up.into())
        } else {
            (t.chip.into(), t.up.into())
        };
        div()
            .w(px(38.))
            .h(px(26.))
            .rounded_md()
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(fg)
            .child(nlabel)
            .into_any_element()
    } else {
        div()
            .w(px(38.))
            .h(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(Hsla::from(t.muted).opacity(0.4))
            .child("·")
            .into_any_element()
    };
    div()
        .id(("article", it.number.map(|n| n as usize).unwrap_or(1_000_000 + ix)))
        .role(Role::ListItem)
        .aria_label(label)
        .w_full()
        .px_4()
        .py(if compact { px(6.) } else { px(10.) })
        .h(if compact { rems(3.85) } else { rems(5.2) })
        .bg(if selected { Hsla::from(t.accent).opacity(0.11) } else { t.surface.into() })
        .when(selected, |d| d.border_l_4().border_color(t.accent))
        .border_b_1()
        .border_color(t.line)
        .cursor_pointer()
        .hover(|s| s.bg(t.chip))
        .when(flash > 0.0, |d| d.bg(Hsla::from(t.chip).blend(Hsla::from(t.line).opacity(flash))))
        .on_click(move |e, window, cx| {
            if crate::is_tap(e) {
                let key = crate::flash_key(&[&item.number.map(|n| n.to_string()).unwrap_or_default(), item.pid.as_deref().unwrap_or(""), &item.title]);
                crate::flash(key);
                window.refresh();
                on_open(item.clone(), window, cx)
            }
        })
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_none().child(score_badge))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        // 已被刪除：變淡、不加粗（點了只會說明，讀不到）
                        // 看過的：不加粗、顏色淡一點（還是看得清楚）
                        .when(!it.deleted() && !read, |d| d.font_weight(gpui::FontWeight::BOLD))
                        .when(read && !it.deleted(), |d| d.text_color(Hsla::from(t.text).opacity(0.62)))
                        .when(it.deleted(), |d| d.text_color(t.muted))
                        .line_clamp(if compact { 1 } else { 2 })
                        .child(title),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(t.muted)
                        .when_some(cat, |d, c| {
                            let cc = if read || it.deleted() { t.muted } else { category_color(c.as_ref(), t) };
                            d.child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(Hsla::from(cc).opacity(0.14))
                                    .text_color(cc)
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(c),
                            )
                        })
                        // 只有作者可以縮：ID 很長時日期仍然看得到
                        .child(div().min_w_0().truncate().child(it.author.clone()))
                        .child(div().flex_none().child(meta))
                        .when(updated, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(Hsla::from(t.link).opacity(0.15))
                                    .text_color(t.link)
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("新推"),
                            )
                        }),
                ),
        )
        // 動態牆模式：右側圓角預覽縮圖（有圖的文章才顯示，沒圖時標題享有完整寬度）
        .when_some(thumb, |d, src| {
            d.child(
                div()
                    .flex_none()
                    .w(if compact { px(48.) } else { px(68.) })
                    .h(if compact { px(36.) } else { px(52.) })
                    .rounded_md()
                    .overflow_hidden()
                    .bg(t.chip)
                    .child(img(src).size_full().object_fit(ObjectFit::Cover)),
            )
        })
}

impl Render for ListView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        self.ask_board_thumbs(cx);
        let items = self.items.clone();
        let s = crate::settings::get();
        let mark_read = s.mark_read;
        let show_thumbs = s.list_thumbs && s.images;
        let compact = s.compact_list;
        let flash_on = crate::flash_active();
        let has_blocks = !s.blocked_users.is_empty();
        let has_mutes = !s.muted_keywords.is_empty();
        // 依隱藏置底、黑名單、關鍵字過濾與快捷篩選產出目前要顯示的列索引
        let visible: Rc<Vec<usize>> = Rc::new(
            items
                .iter()
                .enumerate()
                .filter(|(_, it)| {
                    if s.hide_pinned && it.pinned {
                        return false;
                    }
                    if has_blocks && s.is_blocked(&it.author) {
                        return false;
                    }
                    if has_mutes && s.is_muted_text(&it.title) {
                        return false;
                    }
                    match &self.filter {
                        QuickFilter::All => true,
                        QuickFilter::Hot => !it.deleted() && it.net >= 100,
                        QuickFilter::Push10 => !it.deleted() && it.net >= 10,
                        QuickFilter::Cat(c) => !it.deleted() && split_title(it).0.as_deref() == Some(c.as_ref()),
                    }
                })
                .map(|(ix, _)| ix)
                .collect(),
        );
        let board = self.board.clone();
        let act = self.on_action.clone();
        let open: Rc<dyn Fn(ListItem, &mut Window, &mut gpui::App)> = {
            let act = act.clone();
            Rc::new(move |it, window, cx| act(ListAction::Open(it), window, cx))
        };
        // 最後一列：載入更早的文章
        let older = self.older;
        let loading = self.loading_older;
        let is_all = self.filter == QuickFilter::All;
        let visible_len = visible.len();
        self.visible_cache = (*visible).clone();
        if self.selected.is_some_and(|s| s >= visible_len) {
            self.selected = visible_len.checked_sub(1);
        }
        let selected_row = self.selected;
        let me_sel = cx.entity().downgrade();
        let count = visible_len + usize::from(older.is_some());
        let mut actions: Vec<(&'static str, &'static str, ListAction)> = Vec::new();
        if let Some(fav) = self.opts.favorite {
            actions.push(("list-fav", if fav { "已最愛" } else { "加最愛" }, ListAction::ToggleFavorite));
        }
        if self.opts.search {
            actions.push(("list-search", "搜尋", ListAction::Search));
        }
        let act_fab = act.clone();
        // 快捷篩選膠囊列（全部／爆文／推≥10／看板熱門分類）
        let show_bar = self.hot_count > 0 || self.push10_count > 0 || !self.top_cats.is_empty();
        let qchip = |cid: ElementId, target: QuickFilter, label: String, color: gpui::Rgba, cx: &mut Context<Self>| {
            let active = self.filter == target;
            let luma = 0.299 * color.r + 0.587 * color.g + 0.114 * color.b;
            let active_fg = if luma > 0.6 { gpui::rgb(0x111317) } else { gpui::rgb(0xffffff) };
            div()
                .id(cid)
                .role(Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .px_3()
                .py(px(4.))
                .rounded_full()
                .text_xs()
                .font_weight(gpui::FontWeight::BOLD)
                .when(active, |d| d.bg(color).text_color(active_fg))
                .when(!active, |d| d.bg(t.chip).text_color(color))
                .cursor_pointer()
                .on_click(cx.listener(move |this, e, _, cx| {
                    if crate::is_tap(e) {
                        this.filter = if this.filter == target && target != QuickFilter::All {
                            QuickFilter::All
                        } else {
                            target.clone()
                        };
                        cx.notify();
                    }
                }))
                .child(label)
        };
        let filter_bar = if show_bar {
            let mut chips = Vec::new();
            chips.push(qchip("qf-all".into(), QuickFilter::All, "全部".into(), t.text, cx));
            if self.hot_count > 0 {
                chips.push(qchip("qf-hot".into(), QuickFilter::Hot, format!("爆文 {}", self.hot_count), t.accent, cx));
            }
            if self.push10_count > 0 {
                chips.push(qchip("qf-p10".into(), QuickFilter::Push10, format!("推≥10 ({})", self.push10_count), t.up, cx));
            }
            for (i, (cat, n)) in self.top_cats.clone().into_iter().enumerate() {
                let cc = category_color(cat.as_ref(), t);
                chips.push(qchip(ElementId::NamedInteger("qf-cat".into(), i as u64), QuickFilter::Cat(cat.clone()), format!("{cat} {n}"), cc, cx));
            }
            Some(
                div()
                    .id("list-quick-filters")
                    .flex_none()
                    .w_full()
                    .overflow_x_scroll()
                    .px_4()
                    .py_2()
                    .bg(t.bg)
                    .border_b_1()
                    .border_color(t.line)
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(chips),
            )
        } else {
            None
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(crate::top_bar_with("list-back", Some(self.board.clone()), t, actions, act.clone()))
            .when_some(self.subtitle.clone(), |d, s| d.child(div().px_4().py_2().text_sm().text_color(t.muted).border_b_1().border_color(t.line).child(s)))
            .children(filter_bar)
            .when(visible_len == 0, |d| {
                d.child(div().p_4().text_sm().text_color(t.muted).child(if is_all { "沒有文章" } else { "此篩選條件下沒有文章（點「全部」顯示全部）" }))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_scroll(|_, _, _| crate::mark_scrolled())
                    .child(
                        uniform_list("articles", count, cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, window, cx| {
                            let t0 = std::time::Instant::now();
                            // 最後一列（載入更早的）出現在畫面上：僅於「全部」模式下自動載入，避免篩選時連刷舊頁
                            if is_all && range.contains(&visible_len) && !this.loading_older && !this.older_failed && items.len() < AUTO_OLDER_LIMIT
                                && let Some(before) = older
                            {
                                this.loading_older = true;
                                let act = act.clone();
                                cx.defer_in(window, move |_, window, cx| act(ListAction::Older(before), window, cx));
                            }
                            let row_count = range.len() as u32;
                            let built = range
                                .map(|row_ix| {
                                    if row_ix < visible_len {
                                        let ix = visible[row_ix];
                                        let open_cb = open.clone();
                                        let me_click = me_sel.clone();
                                        let wrapped_open: Rc<dyn Fn(ListItem, &mut Window, &mut gpui::App)> = Rc::new(move |item, window, cx| {
                                            if let Some(lv) = me_click.upgrade() {
                                                lv.update(cx, |lv, cx| {
                                                    lv.selected = Some(row_ix);
                                                    cx.notify();
                                                });
                                            }
                                            open_cb(item, window, cx);
                                        });
                                        item_row(ix, &items[ix], &board, mark_read, show_thumbs, compact, selected_row == Some(row_ix), flash_on, t, wrapped_open, window).into_any_element()
                                    } else {
                                        let before = older.unwrap_or(0);
                                        let act = act.clone();
                                        div()
                                            .id("older")
                                            .role(Role::Button)
                                            .aria_label("載入更早的文章")
                                            .w_full()
                                            .h(if compact { rems(3.85) } else { rems(5.2) })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_sm()
                                            .text_color(t.muted)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.chip))
                                            .on_click(cx.listener(move |this: &mut Self, e, window, cx| {
                                                if !crate::is_tap(e) || this.loading_older {
                                                    return;
                                                }
                                                this.loading_older = true;
                                                this.older_failed = false;
                                                cx.notify();
                                                act(ListAction::Older(before), window, cx);
                                            }))
                                            .child(if loading || this.loading_older { "載入中…" } else { "載入更早的文章" })
                                            .into_any_element()
                                    }
                                })
                                .collect::<Vec<_>>();
                            crate::telemetry::record_render_work(
                                "list",
                                t0.elapsed(),
                                row_count,
                                Some(format!("board={} items={} thumbs={}", board, visible_len, if show_thumbs { "on" } else { "off" })),
                            );
                            built
                        }))
                        .track_scroll(&self.scroll)
                        .size_full(),
                    ),
            )
            // 單手拇指友善的右下角浮動「＋ 發文」按鈕
            .when(self.opts.post, |d| {
                d.child(
                    div()
                        .id("list-post")
                        .role(Role::Button)
                        .aria_label("發文")
                        .occlude()
                        .absolute()
                        .right(px(16.))
                        .bottom(px(18.))
                        .h(px(46.))
                        .px_4()
                        .rounded_full()
                        .bg(t.accent)
                        .text_color(gpui::rgb(0xffffff))
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .text_sm()
                        .font_weight(gpui::FontWeight::BOLD)
                        .cursor_pointer()
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |e, window, cx| {
                            cx.stop_propagation();
                            if crate::is_tap(e) {
                                act_fab(ListAction::Post, window, cx);
                            }
                        })
                        .child("＋ 發文"),
                )
            })
    }
}
