//! 瀏覽記錄、收藏文章的清單（資料見 library.rs）：點一下打開，右邊「移除」；瀏覽記錄可以全部清除（按兩次）。

use crate::library::{self, Entry, Kind};
use crate::theme::Theme;
use gpui::{Context, Role, SharedString, Window, div, prelude::*, px};
use std::rc::Rc;

type OnOpen = Rc<dyn Fn(Entry, &mut Window, &mut gpui::App)>;

pub struct ShelfView {
    kind: Kind,
    items: Vec<Entry>,
    /// 按了一次「清除全部」，等確認
    clearing: bool,
    on_open: OnOpen,
}

impl ShelfView {
    pub fn new(kind: Kind, on_open: impl Fn(Entry, &mut Window, &mut gpui::App) + 'static) -> Self {
        ShelfView { kind, items: library::list(kind), clearing: false, on_open: Rc::new(on_open) }
    }

    /// 回到這頁時重新讀（文章頁可能收藏或取消了）
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.items = library::list(self.kind);
        cx.notify();
    }
}

impl Render for ShelfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let kind = self.kind;
        let actions: Vec<(&'static str, &'static str, ())> = if kind == Kind::History && !self.items.is_empty() {
            vec![("shelf-clear", if self.clearing { "確定清除？" } else { "清除全部" }, ())]
        } else {
            Vec::new()
        };
        let me = cx.entity().downgrade();
        let on_clear: Rc<dyn Fn((), &mut Window, &mut gpui::App)> = Rc::new(move |_, _, cx| {
            if let Some(v) = me.upgrade() {
                v.update(cx, |v, cx| {
                    if v.clearing {
                        library::clear(v.kind);
                        v.items.clear();
                        v.clearing = false;
                    } else {
                        v.clearing = true;
                    }
                    cx.notify();
                });
            }
        });
        let empty = match kind {
            Kind::History => "還沒有看過的文章",
            Kind::Bookmarks => "還沒有收藏的文章（文章頁右上角按「收藏」）",
            Kind::Tracking => "還沒有追蹤的文章（文章頁右上角按「追蹤」：App 開著時每 10 分鐘看一次有沒有新推文）",
        };
        let incognito = kind == Kind::History && crate::settings::get().incognito;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(crate::top_bar_with("shelf-back", Some(kind.title().into()), t, actions, on_clear))
            .when(incognito, |d| {
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .bg(t.chip)
                        .border_b_1()
                        .border_color(t.line)
                        .text_xs()
                        .text_color(t.muted)
                        .child("無痕瀏覽模式開啟中：不會記錄新的瀏覽記錄（可於設定關閉）"),
                )
            })
            .when(self.items.is_empty(), |d| d.child(div().p_4().text_sm().text_color(t.muted).child(empty)))
            .child(div().id("shelf-list").flex_1().overflow_y_scroll().children(self.items.iter().enumerate().map(|(ix, e)| {
                let open = self.on_open.clone();
                let entry = e.clone();
                let key = crate::flash_key(&["shelf", &e.board, &e.pid]);
                let flash = crate::flash_level(key, window);
                let (board, pid) = (e.board.clone(), e.pid.clone());
                div()
                    .id(("shelf", ix))
                    .role(Role::ListItem)
                    .aria_label(format!("{} {} {}", e.board, e.author, e.title))
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(t.line)
                    .bg(t.surface)
                    .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
                    .cursor_pointer()
                    .on_scroll(|_, _, _| crate::mark_scrolled())
                    .on_click(move |ev, window, cx| {
                        if crate::is_tap(ev) {
                            crate::flash(key);
                            window.refresh();
                            open(entry.clone(), window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().text_color(t.muted).truncate().child(format!("{} · {} · {}", e.board, e.author, library::when(e.at))))
                            .child(div().font_weight(gpui::FontWeight::BOLD).line_clamp(2).child(SharedString::from(if e.title.is_empty() { "（無標題）".to_string() } else { e.title.clone() }))),
                    )
                    .when(kind == Kind::Tracking && e.unseen() > 0, |d| {
                        d.child(div().flex_none().px_2().py_1().rounded_full().bg(t.accent).text_color(gpui::rgb(0xffffff)).text_sm().child(format!("+{} 新推文", e.unseen())))
                    })
                    .child(
                        div()
                            .id(("shelf-remove", ix))
                            .role(Role::Button)
                            .aria_label("移除")
                            .flex_none()
                            .px_2()
                            .py_1()
                            .min_w(px(44.))
                            .text_sm()
                            .text_color(t.muted)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // 不要連帶打開這篇
                                cx.stop_propagation();
                                library::remove(this.kind, &board, &pid);
                                this.items.retain(|x| !(x.board == board && x.pid == pid));
                                cx.notify();
                            }))
                            .child("移除"),
                    )
            })))
    }
}
