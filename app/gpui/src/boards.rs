//! 看板：我的最愛，加上直接輸入看板名稱前往。

use crate::theme::Theme;
use gpui::{Context, Entity, Role, SharedString, Window, div, prelude::*, px, uniform_list};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use ptt_core::boards::BoardRow;
use std::rc::Rc;

type OnOpen = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// 看板頁右上角的動作
#[derive(Clone)]
pub enum BoardsAction {
    Mail,
    Terminal,
    Logout,
}

type OnAction = Rc<dyn Fn(BoardsAction, &mut Window, &mut gpui::App)>;

pub struct BoardsView {
    rows: Rc<Vec<BoardRow>>,
    go: Entity<InputState>,
    status: Option<SharedString>,
    on_open: OnOpen,
    on_action: OnAction,
}

impl BoardsView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        on_open: impl Fn(String, &mut Window, &mut gpui::App) + 'static,
        on_action: impl Fn(BoardsAction, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        BoardsView {
            rows: Rc::new(Vec::new()),
            go: cx.new(|cx| InputState::new(window, cx).placeholder("看板名稱，例如 Test")),
            status: Some("讀取我的最愛…".into()),
            on_open: Rc::new(on_open),
            on_action: Rc::new(on_action),
        }
    }

    pub fn set_rows(&mut self, rows: Vec<BoardRow>, cx: &mut Context<Self>) {
        self.status = if rows.iter().any(|r| r.name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) && !r.name.is_empty()) {
            None
        } else {
            Some("我的最愛是空的".into())
        };
        self.rows = Rc::new(rows);
        cx.notify();
    }

    pub fn set_status(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some(s.into());
        cx.notify();
    }
}

impl Render for BoardsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let rows = self.rows.clone();
        let open = self.on_open.clone();
        let go_state = self.go.clone();
        let open_go = self.on_open.clone();
        let act = self.on_action.clone();
        let flash_on = crate::flash_active();
        let white = gpui::rgb(0xffffff);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(crate::top_bar_with(
                "boards-title",
                Some("我的最愛".into()),
                t,
                vec![("boards-mail", "信箱", BoardsAction::Mail), ("boards-term", "終端機", BoardsAction::Terminal), ("boards-logout", "登出", BoardsAction::Logout)],
                act,
            ))
            .child(
                div()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .flex()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(t.line)
                    .bg(t.surface)
                    .child(div().flex_1().child(Input::new(&self.go)))
                    .child(Button::new("go").primary().label("前往").on_click(move |_, window, cx| {
                        let name = go_state.read(cx).value().trim().to_string();
                        if !name.is_empty() {
                            open_go(name, window, cx);
                        }
                    })),
            )
            .when_some(self.status.clone(), |d, s| d.child(div().p_4().text_sm().text_color(t.muted).child(s)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_scroll(|_, _, _| crate::mark_scrolled())
                    .child(
                        uniform_list("boards", rows.len(), cx.processor(move |_this, range: std::ops::Range<usize>, window, _cx| {
                            range
                                .map(|ix| {
                                    let r = &rows[ix];
                                    let open = open.clone();
                                    let name = r.name.clone();
                                    let flash = if flash_on {
                                        crate::flash_level(crate::flash_key(&["board", &r.name]), window)
                                    } else {
                                        0.0
                                    };
                                    let initial: SharedString = r.name.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_else(|| "B".into()).into();
                                    let avatar_bg = t.avatar_color(&r.name);
                                    let subtitle = r.title.trim_start_matches(['◎', 'Σ', '●', ' ', '\u{3000}']);
                                    let pop = r.popularity.trim();
                                    let is_hot = pop == "爆" || pop == "HOT" || pop.parse::<u32>().is_ok_and(|n| n >= 100);
                                    div()
                                        .id(("board", ix))
                                        .bg(t.surface)
                                        .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
                                        .role(Role::ListItem)
                                        .aria_label(format!("{} {}", r.name, r.title))
                                        .w_full()
                                        .h(gpui::rems(4.3))
                                        .px_4()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .border_b_1()
                                        .border_color(t.line)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.chip))
                                        .on_click(move |e, window, cx| {
                                            if crate::is_tap(e) {
                                                crate::flash(crate::flash_key(&["board", &name]));
                                                window.refresh();
                                                open(name.clone(), window, cx)
                                            }
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(38.))
                                                .rounded_full()
                                                .bg(gpui::Hsla::from(avatar_bg).opacity(0.22))
                                                .border_1()
                                                .border_color(gpui::Hsla::from(avatar_bg).opacity(0.45))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(avatar_bg)
                                                .child(initial),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(div().font_weight(gpui::FontWeight::BOLD).truncate().child(r.name.clone()))
                                                        .when(!r.class.trim().is_empty(), |d| {
                                                            d.child(
                                                                div()
                                                                    .flex_none()
                                                                    .px_2()
                                                                    .py(px(1.))
                                                                    .rounded_full()
                                                                    .bg(t.chip)
                                                                    .text_xs()
                                                                    .text_color(t.muted)
                                                                    .child(r.class.trim().to_string()),
                                                            )
                                                        }),
                                                )
                                                .child(div().text_xs().text_color(t.muted).truncate().child(subtitle.to_string())),
                                        )
                                        .when(!pop.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .px_2()
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .when(is_hot, |d| d.bg(t.accent).text_color(white))
                                                    .when(!is_hot, |d| d.bg(t.chip).text_color(t.muted))
                                                    .child(pop.to_string()),
                                            )
                                        })
                                })
                                .collect::<Vec<_>>()
                        }))
                        .size_full(),
                    ),
            )
    }
}
