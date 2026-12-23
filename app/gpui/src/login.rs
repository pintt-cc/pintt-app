//! 登入：站台（ptt.cc／ptt2.cc）、帳號、密碼、踢掉其他連線；帳號開了兩步驟驗證時接著輸入驗證碼。
//! 輸入框用 gpui-kit（含輸入法）。
//!
//! - 可以記住多組帳號（見 accounts.rs：密碼加密存在系統的金鑰庫，不是明文）；點一下就登入
//! - 打開 App 時用最近一次的帳號自動登入（有存密碼的話），可以取消
//! - 帳密交給 ptt-service；連線斷了（切到背景、換網路）由 ptt-service 自動重新登入

use crate::accounts::{self, Account};
use crate::theme::Theme;
use gpui::{Context, Entity, SharedString, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use ptt_service::{Login, Service};
use std::rc::Rc;

pub const SITES: [&str; 2] = ["ptt.cc", "ptt2.cc"];

/// 登入成功：（站台, 帳號）
type OnDone = Rc<dyn Fn((String, String), &mut Window, &mut gpui::App)>;
type OnWeb = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

pub struct LoginView {
    svc: Service,
    site: usize,
    user: Entity<InputState>,
    pass: Entity<InputState>,
    otp: Entity<InputState>,
    kick: bool,
    /// 登入成功後記住帳號密碼
    remember: bool,
    busy: bool,
    need_otp: bool,
    /// 自動登入中（可以取消）
    auto: Option<String>,
    accounts: Vec<Account>,
    /// 按了一次「忘記」，等確認的帳號
    forgetting: Option<usize>,
    error: Option<SharedString>,
    on_done: OnDone,
    on_web: OnWeb,
}

impl LoginView {
    /// `auto`：用最近一次的帳號自動登入（打開 App 時；登出後不要）
    pub fn new(
        svc: Service,
        auto: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_done: impl Fn((String, String), &mut Window, &mut gpui::App) + 'static,
        on_web: impl Fn(&mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        let accounts = accounts::list();
        if auto && !accounts.is_empty() {
            cx.defer_in(window, |this: &mut Self, window, cx| this.use_account(0, true, window, cx));
        }
        LoginView {
            svc,
            site: 0,
            user: cx.new(|cx| InputState::new(window, cx).placeholder("帳號")),
            pass: cx.new(|cx| InputState::new(window, cx).placeholder("密碼").masked(true)),
            otp: cx.new(|cx| InputState::new(window, cx).placeholder("驗證碼（6 位數）")),
            kick: false,
            remember: true,
            busy: false,
            need_otp: false,
            auto: None,
            accounts,
            forgetting: None,
            error: None,
            on_done: Rc::new(on_done),
            on_web: Rc::new(on_web),
        }
    }

    /// 用儲存的帳號：有密碼就直接登入，沒有就填好帳號、等輸入密碼
    fn use_account(&mut self, ix: usize, auto: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.accounts.get(ix).cloned() else { return };
        self.site = SITES.iter().position(|s| *s == a.site).unwrap_or(0);
        self.kick = a.kick;
        self.user.update(cx, |s, cx| s.set_value(a.user.clone(), window, cx));
        match accounts::password(&a) {
            Some(p) => {
                self.pass.update(cx, |s, cx| s.set_value(p, window, cx));
                if auto {
                    self.auto = Some(a.label().into());
                }
                self.submit(window, cx);
            }
            None => {
                self.pass.update(cx, |s, cx| s.set_value("", window, cx));
                if !auto {
                    self.error = Some("這個帳號沒有存密碼，請輸入密碼".into());
                    self.pass.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.notify();
            }
        }
    }

    fn forget(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.forgetting != Some(ix) {
            self.forgetting = Some(ix);
            cx.notify();
            return;
        }
        if let Some(a) = self.accounts.get(ix)
            && let Err(e) = accounts::remove(&a.site, &a.user)
        {
            self.error = Some(format!("刪除失敗：{e}").into());
        }
        self.accounts = accounts::list();
        self.forgetting = None;
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let user = self.user.read(cx).value().trim().to_string();
        let pass = self.pass.read(cx).value().to_string();
        let otp = self.otp.read(cx).value().trim().to_string();
        if !self.need_otp && (user.is_empty() || pass.is_empty()) {
            self.error = Some("請輸入帳號和密碼".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let svc = self.svc.clone();
        let site = SITES[self.site].to_string();
        let (need_otp, kick, remember) = (self.need_otp, self.kick, self.remember);
        cx.spawn_in(window, async move |this, cx| {
            let r = if need_otp { svc.submit_otp(&otp).await.map(|_| Login::Ok) } else { svc.login(&site, &user, &pass, kick).await };
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                // 使用者在連線中按了「取消」：不進去
                let cancelled = this.auto.is_none() && this.error.as_deref() == Some("已取消自動登入");
                match r {
                    Ok(Login::Ok) if !cancelled => {
                        this.auto = None;
                        if remember && !user.is_empty() {
                            // 記不住（系統金鑰庫有問題）也照樣登入，只提示
                            if let Err(e) = accounts::save(&site, &user, Some(&pass), kick) {
                                log::warn!("記住帳號失敗：{e}");
                            }
                        }
                        let who = if user.is_empty() { this.user.read(cx).value().trim().to_string() } else { user.clone() };
                        (this.on_done.clone())((site.clone(), who), window, cx)
                    }
                    Ok(Login::Ok) => {}
                    Ok(Login::NeedOtp) => {
                        this.auto = None;
                        this.need_otp = true;
                    }
                    Err(e) => {
                        this.auto = None;
                        this.error = Some(e.message.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for LoginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let site_btn = |ix: usize, cx: &mut Context<Self>| {
            let b = Button::new(("site", ix)).label(SITES[ix]).on_click(cx.listener(move |this, _, _, cx| {
                this.site = ix;
                cx.notify();
            }));
            if self.site == ix { b.primary() } else { b }
        };
        let saved: Vec<gpui::AnyElement> = if self.need_otp {
            Vec::new()
        } else {
            self.accounts
                .iter()
                .enumerate()
                .map(|(ix, a)| {
                    let forgetting = self.forgetting == Some(ix);
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(Button::new(("account", ix)).w_full().label(a.label()).on_click(cx.listener(move |this, _, window, cx| {
                            this.forgetting = None;
                            this.use_account(ix, false, window, cx)
                        }))))
                        .child(Button::new(("forget", ix)).label(if forgetting { "確定忘記？" } else { "忘記" }).on_click(cx.listener(move |this, _, _, cx| this.forget(ix, cx))))
                        .into_any_element()
                })
                .collect()
        };
        // 可以捲動：鍵盤出現、畫面變矮時，表單仍然摸得到
        div()
            .id("login")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                div()
                    .w_full()
                    .max_w(px(360.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child("登入 PTT"))
                    .when_some(self.auto.clone(), |d, who| {
                        d.child(div().text_sm().text_color(t.muted).child(format!("自動登入 {who}…"))).child(Button::new("auto-cancel").label("取消自動登入").on_click(cx.listener(|this, _, _, cx| {
                            this.auto = None;
                            this.error = Some("已取消自動登入".into());
                            cx.notify();
                        })))
                    })
                    .when(!saved.is_empty(), |d| d.child(div().text_sm().text_color(t.muted).child("儲存的帳號")).children(saved))
                    .child(div().flex().gap_2().child(site_btn(0, cx)).child(site_btn(1, cx)))
                    .when(!self.need_otp, |d| {
                        d.child(Input::new(&self.user))
                            .child(Input::new(&self.pass))
                            .child(Checkbox::new("remember").label("記住帳號密碼（加密存在這台裝置）").checked(self.remember).on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.remember = *checked;
                                cx.notify();
                            })))
                            .child(Checkbox::new("kick").label("踢掉其他重複登入的連線").checked(self.kick).on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.kick = *checked;
                                cx.notify();
                            })))
                    })
                    .when(self.need_otp, |d| d.child(div().text_sm().text_color(t.muted).child("這個帳號開了兩步驟驗證，請輸入驗證碼")).child(Input::new(&self.otp)))
                    .when_some(self.error.clone(), |d, e| d.child(div().text_sm().text_color(t.accent).child(e)))
                    .child(
                        Button::new("submit")
                            .primary()
                            .loading(self.busy)
                            .label(if self.busy { "連線中…" } else if self.need_otp { "送出驗證碼" } else { "登入" })
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    )
                    .child(Button::new("web-mode").label("不登入瀏覽（網頁版）").on_click(cx.listener(|this, _, window, cx| (this.on_web.clone())(window, cx)))),
            )
    }
}
