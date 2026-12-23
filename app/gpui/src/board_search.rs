//! 搜尋看板：邊打邊列出符合的看板（英文板名或中文名稱）。第一列永遠是「直接前往」輸入的板名，
//! 清單裡沒有的冷門看板也到得了。
//!
//! 看板清單內建在 App 裡（boards.json：PinTT 收錄的看板與中文名稱，約 800 個），不用連線。
//! 還沒輸入時列出熱門看板（www.ptt.cc 的熱門看板頁，含人氣）。
//! 網頁版另外有「我已滿 18 歲」（成人看板需要）。

use crate::theme::Theme;
use gpui::{Context, Entity, Role, SharedString, Window, div, prelude::*};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use serde::Deserialize;
use std::rc::Rc;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Board {
    name: String,
    title: String,
}

static BOARDS: LazyLock<Vec<Board>> = LazyLock::new(|| serde_json::from_str(include_str!("boards.json")).unwrap_or_default());

/// 最多列幾個結果
const LIMIT: usize = 60;

type OnOpen = Rc<dyn Fn(String, bool, &mut Window, &mut gpui::App)>;

pub struct BoardSearchView {
    input: Entity<InputState>,
    /// 網頁版：顯示「我已滿 18 歲」
    web: bool,
    over18: bool,
    on_open: OnOpen,
    /// 熱門看板（讀到之前是空的）：（板名, 說明）
    hot: Vec<(String, String)>,
    hot_status: Option<SharedString>,
}

fn valid_board(s: &str) -> bool {
    !s.is_empty() && s.len() <= 15 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 符合的看板：板名開頭相符的排前面，其次板名或中文名稱含有輸入的字
fn matches(q: &str) -> Vec<&'static Board> {
    let q = q.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let lq = q.to_lowercase();
    let mut starts: Vec<&Board> = Vec::new();
    let mut contains: Vec<&Board> = Vec::new();
    for b in BOARDS.iter() {
        let ln = b.name.to_lowercase();
        if ln.starts_with(&lq) {
            starts.push(b);
        } else if ln.contains(&lq) || b.title.contains(q) {
            contains.push(b);
        }
    }
    starts.sort_by_key(|b| b.name.len());
    starts.extend(contains);
    starts.truncate(LIMIT);
    starts
}

impl BoardSearchView {
    pub fn new(web: bool, window: &mut Window, cx: &mut Context<Self>, on_open: impl Fn(String, bool, &mut Window, &mut gpui::App) + 'static) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("看板名稱，例如 Gossiping 或 八卦"));
        // 每打一個字就更新結果
        cx.subscribe(&input, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        input.update(cx, |s, cx| s.focus(window, cx));
        BoardSearchView { input, web, over18: crate::settings::get().over18, on_open: Rc::new(on_open), hot: Vec::new(), hot_status: Some("讀取熱門看板…".into()) }
    }

    pub fn set_hot(&mut self, r: Result<Vec<ptt_core::web::HotBoard>, String>, cx: &mut Context<Self>) {
        match r {
            Ok(list) => {
                self.hot = list.into_iter().map(|b| (b.name, format!("{} 人 · {} · {}", b.users, b.class, b.title))).collect();
                self.hot_status = None;
            }
            Err(e) => self.hot_status = Some(format!("讀不到熱門看板：{e}").into()),
        }
        cx.notify();
    }
}

impl Render for BoardSearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let q = self.input.read(cx).value().trim().to_string();
        let found = matches(&q);
        // 第一列：直接前往輸入的板名（清單裡已經有完全相同的就不重複）
        let direct = valid_board(&q) && !found.iter().any(|b| b.name.eq_ignore_ascii_case(&q));
        let mut rows: Vec<(String, String)> = Vec::new();
        if q.is_empty() {
            // 還沒輸入：熱門看板
            rows.extend(self.hot.iter().cloned());
        }
        if direct {
            rows.push((q.clone(), format!("直接前往 {q}")));
        }
        rows.extend(found.iter().map(|b| (b.name.clone(), b.title.clone())));
        let open = self.on_open.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(crate::top_bar("search-boards-back", Some("搜尋看板".into()), t))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .bg(t.surface)
                    .border_b_1()
                    .border_color(t.line)
                    .child(Input::new(&self.input))
                    .when(self.web, |d| {
                        d.child(Checkbox::new("over18").label("我已滿 18 歲（成人看板需要）").checked(self.over18).on_click(cx.listener(|this, c: &bool, _, cx| {
                            this.over18 = *c;
                            // 記住（設定裡的「我已滿 18 歲」）
                            let v = *c;
                            crate::settings::update(|s| s.over18 = v);
                            cx.notify();
                        })))
                    }),
            )
            .when(rows.is_empty() && !q.is_empty(), |d| d.child(div().p_4().text_sm().text_color(t.muted).child("找不到符合的看板（板名只能有英文字母、數字、_ 與 -）")))
            .when(q.is_empty(), |d| d.child(div().px_4().py_2().text_sm().text_color(t.muted).child(self.hot_status.clone().unwrap_or_else(|| "熱門看板".into()))))
            .child(
                div().id("search-boards-list").flex_1().overflow_y_scroll().children(rows.into_iter().enumerate().map(|(ix, (name, title))| {
                    let open = open.clone();
                    let over18 = self.over18;
                    let key = crate::flash_key(&["search-board", &name]);
                    let flash = crate::flash_level(key, window);
                    let label = format!("{name} {title}");
                    let name_shown = name.clone();
                    div()
                        .id(("search-board", ix))
                        .role(Role::Button)
                        .aria_label(label)
                        .h(gpui::rems(3.5))
                        .px_4()
                        .flex()
                        .items_center()
                        .gap_3()
                        .border_b_1()
                        .border_color(t.line)
                        .bg(t.surface)
                        .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
                        .cursor_pointer()
                        .on_scroll(|_, _, _| crate::mark_scrolled())
                        .on_click(move |e, window, cx| {
                            if crate::is_tap(e) {
                                crate::flash(key);
                                window.refresh();
                                open(name.clone(), over18, window, cx);
                            }
                        })
                        .child(div().flex_none().font_weight(gpui::FontWeight::BOLD).child(SharedString::from(name_shown)))
                        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(t.muted).child(title.clone()))
                })),
            )
    }
}
