//! 網頁版入口（www.ptt.cc，不用登入，只能看）：輸入看板名稱；成人看板要勾「已滿 18 歲」。

use crate::theme::Theme;
use gpui::{Context, Entity, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use std::rc::Rc;

type OnOpen = Rc<dyn Fn(String, bool, &mut Window, &mut gpui::App)>;

/// 常見看板（點了直接進）
const SUGGESTED: [&str; 8] = ["Gossiping", "Stock", "C_Chat", "Baseball", "Lifeismoney", "NBA", "HatePolitics", "Tech_Job"];

pub struct WebHomeView {
    input: Entity<InputState>,
    over18: bool,
    on_open: OnOpen,
}

impl WebHomeView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, on_open: impl Fn(String, bool, &mut Window, &mut gpui::App) + 'static) -> Self {
        WebHomeView { input: cx.new(|cx| InputState::new(window, cx).placeholder("看板名稱，例如 Gossiping")), over18: false, on_open: Rc::new(on_open) }
    }
}

impl Render for WebHomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let over18 = self.over18;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(crate::top_bar("web-back", Some("網頁版（不登入）".into()), t))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .max_w(px(560.))
                    .child(div().text_sm().text_color(t.muted).child("讀 www.ptt.cc 的網頁，不用帳號；只能看文章，不能推文或發文。"))
                    .child(
                        div().flex().gap_2().items_center().child(div().flex_1().min_w_0().child(Input::new(&self.input))).child(Button::new("web-go").primary().label("前往").on_click(cx.listener(|this, _, window, cx| {
                            let b = this.input.read(cx).value().trim().to_string();
                            if !b.is_empty() {
                                (this.on_open.clone())(b, this.over18, window, cx);
                            }
                        }))),
                    )
                    .child(Checkbox::new("over18").label("我已滿 18 歲（成人看板需要）").checked(over18).on_click(cx.listener(|this, c: &bool, _, cx| {
                        this.over18 = *c;
                        cx.notify();
                    })))
                    .child(div().text_sm().text_color(t.muted).child("常見看板"))
                    .child(div().flex().flex_wrap().gap_2().children(SUGGESTED.iter().map(|b| {
                        let name = b.to_string();
                        Button::new(*b).label(*b).on_click(cx.listener(move |this, _, window, cx| (this.on_open.clone())(name.clone(), this.over18, window, cx)))
                    }))),
            )
    }
}
