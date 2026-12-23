//! 撰寫：發文（標題＋內文）、回文（內文；用原標題、不引用原文）、寄信（收件人＋標題＋內文）。
//! 送出前檢查長度（同 ptt-core 的規則），送出要再按一次確認：發出去就收不回來。
//! 邊打邊存草稿（drafts.rs）：再進來會接著寫，送出成功才刪掉。

use crate::theme::Theme;
use gpui::{Context, Entity, SharedString, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use ptt_core::session::{POST_LINE_COLS, POST_MAX_LINES, TITLE_COLS};
use std::rc::Rc;

#[derive(Clone)]
pub enum Mode {
    Post { board: String },
    Reply { board: String, title: String },
    Edit { board: String, title: String, initial: String },
    Mail,
}

/// 送出的內容
pub struct Draft {
    pub to: String,
    pub title: String,
    pub body: String,
}

type OnSubmit = Rc<dyn Fn(Draft, &mut Window, &mut gpui::App)>;

pub struct ComposeView {
    mode: Mode,
    to: Option<Entity<InputState>>,
    title: Option<Entity<InputState>>,
    body: Entity<TextareaState>,
    confirming: bool,
    busy: bool,
    error: Option<SharedString>,
    on_submit: OnSubmit,
    /// 草稿的鍵（在哪裡寫）
    key: String,
    /// 打開時接著上次的草稿
    restored: bool,
    /// 送出時是否附加設定中的簽名檔／來源標記（修改文章與寄信預設不附）
    attach_sig: bool,
}

impl Mode {
    fn draft_key(&self) -> String {
        match self {
            Mode::Post { board } => format!("post:{board}"),
            Mode::Reply { board, title } => format!("reply:{board}:{title}"),
            Mode::Edit { board, title, .. } => format!("edit:{board}:{title}"),
            Mode::Mail => "mail".into(),
        }
    }
}

impl ComposeView {
    pub fn new(mode: Mode, window: &mut Window, cx: &mut Context<Self>, on_submit: impl Fn(Draft, &mut Window, &mut gpui::App) + 'static) -> Self {
        let to = matches!(mode, Mode::Mail).then(|| cx.new(|cx| InputState::new(window, cx).placeholder("收件人帳號")));
        let title = (!matches!(mode, Mode::Reply { .. } | Mode::Edit { .. })).then(|| cx.new(|cx| InputState::new(window, cx).placeholder("標題")));
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("內文").auto_grow(8, 20));
        // 上次沒送出的草稿：接著寫；修改文章若無草稿則先填入原文內文
        let key = mode.draft_key();
        let saved = crate::drafts::get(&key);
        if let Some(d) = &saved {
            if let Some(s) = &to {
                s.update(cx, |s, cx| s.set_value(d.to.clone(), window, cx));
            }
            if let Some(s) = &title {
                s.update(cx, |s, cx| s.set_value(d.title.clone(), window, cx));
            }
            body.update(cx, |s, cx| s.set_value(d.body.clone(), window, cx));
        } else if let Mode::Edit { initial, .. } = &mode {
            body.update(cx, |s, cx| s.set_value(initial.clone(), window, cx));
        }
        // 改了內容就取消「確定送出？」，並存草稿
        for s in to.iter().chain(title.iter()) {
            cx.subscribe(s, |this: &mut Self, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.confirming = false;
                    this.save_draft(cx);
                    cx.notify();
                }
            })
            .detach();
        }
        cx.subscribe(&body, |this: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.confirming = false;
                this.save_draft(cx);
                cx.notify();
            }
        })
        .detach();
        let attach_sig = matches!(mode, Mode::Post { .. } | Mode::Reply { .. }) && crate::settings::get().compose_footer().is_some();
        ComposeView { mode, to, title, body, confirming: false, busy: false, error: None, on_submit: Rc::new(on_submit), key, restored: saved.is_some(), attach_sig }
    }

    pub fn done(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.busy = false;
        self.confirming = false;
        self.error = error.map(Into::into);
        cx.notify();
    }

    fn save_draft(&self, cx: &Context<Self>) {
        let d = self.draft(cx);
        crate::drafts::put(&self.key, crate::drafts::Saved { to: d.to, title: d.title, body: d.body, at: 0 });
    }

    /// 送出成功：草稿不要了
    pub fn sent(&self) {
        crate::drafts::remove(&self.key);
    }

    fn draft(&self, cx: &Context<Self>) -> Draft {
        Draft {
            to: self.to.as_ref().map(|s| s.read(cx).value().trim().to_string()).unwrap_or_default(),
            title: self.title.as_ref().map(|s| s.read(cx).value().trim().to_string()).unwrap_or_default(),
            body: self.body.read(cx).value().to_string(),
        }
    }

    /// 送出前的檢查（同 ptt-core）；回傳錯誤訊息
    fn check(&self, d: &Draft) -> Option<String> {
        if matches!(self.mode, Mode::Mail) {
            if let Err(e) = ptt_core::session::check_user_id(&d.to) {
                return Some(e.to_string());
            }
        }
        if self.title.is_some() {
            if let Err(e) = ptt_core::session::check_title(&d.title) {
                return Some(e.to_string());
            }
        }
        if d.body.trim().is_empty() {
            return Some("內文是空的".into());
        }
        if let Err(e) = ptt_core::session::prepare_body(&d.body) {
            return Some(e.to_string());
        }
        None
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let mut d = self.draft(cx);
        if self.attach_sig
            && matches!(self.mode, Mode::Post { .. } | Mode::Reply { .. })
            && let Some(footer) = crate::settings::get().compose_footer()
            && !d.body.trim().is_empty()
        {
            d.body = format!("{}{}", d.body.trim_end(), footer);
        }
        if let Some(e) = self.check(&d) {
            self.error = Some(e.into());
            self.confirming = false;
            cx.notify();
            return;
        }
        if !self.confirming {
            self.confirming = true;
            self.error = None;
            cx.notify();
            return;
        }
        self.busy = true;
        cx.notify();
        (self.on_submit.clone())(d, window, cx);
    }
}

impl Render for ComposeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let (heading, what): (SharedString, &str) = match &self.mode {
            Mode::Post { board } => (format!("在 {board} 發文").into(), "發文"),
            Mode::Reply { board, title } => {
                let shown = if title.starts_with("Re:") || title.starts_with("R:") {
                    title.clone()
                } else {
                    format!("Re: {title}")
                };
                (format!("回文到 {board}：{shown}").into(), "回文")
            }
            Mode::Edit { board, title, .. } => (format!("修改文章（{board}）：{title}").into(), "儲存修改"),
            Mode::Mail => ("寫信".into(), "寄出"),
        };
        let footer_preview = if matches!(self.mode, Mode::Post { .. } | Mode::Reply { .. }) {
            crate::settings::get().compose_footer()
        } else {
            None
        };
        let label = if self.busy { format!("{what}中…") } else if self.confirming { format!("確定{what}？") } else { what.to_string() };
        div()
            .id("compose")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(crate::top_bar("compose-back", Some(heading), t))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .max_w(px(720.))
                    .children(self.to.as_ref().map(|s| Input::new(s)))
                    .children(self.title.as_ref().map(|s| Input::new(s)))
                    .when(self.restored, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .text_color(t.muted)
                                .child("接著上次的草稿")
                                .child(Button::new("draft-clear").label("清掉重寫").on_click(cx.listener(|this, _, window, cx| {
                                    for s in this.to.iter().chain(this.title.iter()) {
                                        s.update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    this.body.update(cx, |s, cx| s.set_value("", window, cx));
                                    crate::drafts::remove(&this.key);
                                    this.restored = false;
                                    cx.notify();
                                }))),
                        )
                    })
                    .child(Textarea::new(&self.body))
                    .when_some(footer_preview, |d, fp| {
                        let on = self.attach_sig;
                        let preview = fp.trim().replace('\n', " · ");
                        d.child(
                            div()
                                .id("compose-sig-toggle")
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(t.surface)
                                .border_1()
                                .border_color(t.line)
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.attach_sig = !this.attach_sig;
                                    this.confirming = false;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_none()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_full()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .when(on, |el| el.bg(t.accent).text_color(gpui::rgb(0xffffff)))
                                        .when(!on, |el| el.bg(t.chip).text_color(t.muted))
                                        .child(if on { "附簽名檔：開" } else { "附簽名檔：關" }),
                                )
                                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(t.muted).child(preview)),
                        )
                    })
                    .child(div().text_sm().text_color(t.muted).child(format!("標題最多 {TITLE_COLS} 欄、每行最多 {POST_LINE_COLS} 欄、最多 {POST_MAX_LINES} 行（中文字 2 欄）")))
                    .when_some(self.error.clone(), |d, e| d.child(div().text_sm().text_color(t.accent).child(e)))
                    .when(self.confirming && !self.busy, |d| d.child(div().text_sm().text_color(t.accent).child("送出後就不能收回，再按一次確定")))
                    .child(Button::new("compose-send").primary().loading(self.busy).label(label).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))),
            )
    }
}
