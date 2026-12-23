//! 看板內搜尋：支援「多條件疊加」（標題＋作者＋推文數同時篩選），或直接用文章代碼（#1h6HI5wa）開啟文章。
//! 結果用文章列表畫面顯示（見 Root::search）。

use crate::theme::Theme;
use gpui::{Context, Entity, SharedString, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Query {
    /// 直接開文章代碼（#1h6HI5wa）
    Aid(String),
    /// 多條件疊加搜尋（至少填其中一項）
    Combined {
        title: Option<String>,
        author: Option<String>,
        pushes: Option<i32>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabMode {
    Combined,
    Aid,
}

type OnSearch = Rc<dyn Fn(Query, &mut Window, &mut gpui::App)>;

pub struct SearchView {
    board: SharedString,
    mode: TabMode,
    title_input: Entity<InputState>,
    author_input: Entity<InputState>,
    pushes_input: Entity<InputState>,
    aid_input: Entity<InputState>,
    error: Option<SharedString>,
    busy: bool,
    on_search: OnSearch,
}

impl SearchView {
    pub fn new(board: String, window: &mut Window, cx: &mut Context<Self>, on_search: impl Fn(Query, &mut Window, &mut gpui::App) + 'static) -> Self {
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("標題關鍵字（選填，例如 台積電）"));
        let author_input = cx.new(|cx| InputState::new(window, cx).placeholder("作者帳號（選填）"));
        let pushes_input = cx.new(|cx| InputState::new(window, cx).placeholder("推文數（選填，例如 10 或 -5）"));
        let aid_input = cx.new(|cx| InputState::new(window, cx).placeholder("#1h6HI5wa"));
        for inp in [&title_input, &author_input, &pushes_input, &aid_input] {
            cx.subscribe_in(inp, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.submit(window, cx);
                }
            })
            .detach();
        }
        SearchView {
            board: board.into(),
            mode: TabMode::Combined,
            title_input,
            author_input,
            pushes_input,
            aid_input,
            error: None,
            busy: false,
            on_search: Rc::new(on_search),
        }
    }

    pub fn done(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = error.map(Into::into);
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let query = match self.mode {
            TabMode::Aid => {
                let v = self.aid_input.read(cx).value().trim().to_string();
                if v.is_empty() {
                    return;
                }
                Query::Aid(v)
            }
            TabMode::Combined => {
                let title = Some(self.title_input.read(cx).value().trim().to_string()).filter(|s| !s.is_empty());
                let author = Some(self.author_input.read(cx).value().trim().to_string()).filter(|s| !s.is_empty());
                let raw_p = self.pushes_input.read(cx).value().trim().to_string();
                let pushes = if raw_p.is_empty() {
                    None
                } else {
                    match raw_p.parse::<i32>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            self.error = Some("推文數要是數字（例如 10 或 -5）".into());
                            cx.notify();
                            return;
                        }
                    }
                };
                if title.is_none() && author.is_none() && pushes.is_none() {
                    self.error = Some("請至少輸入一項條件（標題、作者或推文數）".into());
                    cx.notify();
                    return;
                }
                Query::Combined { title, author, pushes }
            }
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        (self.on_search.clone())(query, window, cx);
    }
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let mode_btn = |m: TabMode, id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let b = Button::new(id).label(label).on_click(cx.listener(move |this, _, _, cx| {
                this.mode = m;
                this.error = None;
                cx.notify();
            }));
            if self.mode == m { b.primary() } else { b }
        };
        let quick_push = |id: &'static str, label: &'static str, val: &'static str, cx: &mut Context<Self>| {
            Button::new(id).label(label).on_click(cx.listener(move |this, _, window, cx| {
                this.pushes_input.update(cx, |s, cx| s.set_value(val, window, cx));
                cx.notify();
            }))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(crate::top_bar("search-back", Some(format!("搜尋 {}", self.board).into()), t))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .max_w(px(560.))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(mode_btn(TabMode::Combined, "sm-combined", "多條件搜尋", cx))
                            .child(mode_btn(TabMode::Aid, "sm-aid", "文章代碼 (#AID)", cx)),
                    )
                    .when(self.mode == TabMode::Combined, |d| {
                        d.child(div().text_xs().text_color(t.muted).child("可同時疊加標題、作者與推文數條件（按 Enter 直接搜尋）"))
                            .child(div().flex().flex_col().gap_1().child(div().text_xs().text_color(t.muted).child("標題包含")).child(Input::new(&self.title_input)))
                            .child(div().flex().flex_col().gap_1().child(div().text_xs().text_color(t.muted).child("作者帳號")).child(Input::new(&self.author_input)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(div().text_xs().text_color(t.muted).child("推／噓文數（正數＝至少幾推，負數＝至少幾噓）"))
                                    .child(Input::new(&self.pushes_input))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_2()
                                            .pt_1()
                                            .child(quick_push("qp-10", "≥10 推", "10", cx))
                                            .child(quick_push("qp-50", "≥50 推", "50", cx))
                                            .child(quick_push("qp-100", "爆文 (100)", "100", cx))
                                            .child(quick_push("qp-boo", "≥10 噓", "-10", cx)),
                                    ),
                            )
                    })
                    .when(self.mode == TabMode::Aid, |d| {
                        d.child(div().text_xs().text_color(t.muted).child("輸入 8 碼文章代碼直接開啟該篇文章")).child(Input::new(&self.aid_input))
                    })
                    .when_some(self.error.clone(), |d, e| d.child(div().text_sm().text_color(t.accent).child(e)))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(Button::new("search-go").primary().loading(self.busy).label(if self.busy { "搜尋中…" } else { "搜尋" }).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))
                            .when(self.mode == TabMode::Combined, |d| {
                                d.child(Button::new("search-clear").label("清除條件").on_click(cx.listener(|this, _, window, cx| {
                                    this.title_input.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.author_input.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.pushes_input.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.error = None;
                                    cx.notify();
                                })))
                            }),
                    ),
            )
    }
}
