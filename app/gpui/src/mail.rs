//! 信箱：信件列表（新的在上），點一封讀信；右上角寫信。信不存進快取。

use crate::theme::Theme;
use gpui::{Context, Role, SharedString, Window, div, prelude::*, uniform_list};
use ptt_core::mail::MailItem;
use std::rc::Rc;

#[derive(Clone)]
pub enum MailAction {
    Open(u32),
    Compose,
}

type OnAction = Rc<dyn Fn(MailAction, &mut Window, &mut gpui::App)>;

pub struct MailView {
    items: Rc<Vec<MailItem>>,
    status: Option<SharedString>,
    on_action: OnAction,
}

impl MailView {
    pub fn new(on_action: impl Fn(MailAction, &mut Window, &mut gpui::App) + 'static) -> Self {
        MailView { items: Rc::new(Vec::new()), status: Some("讀取信箱…".into()), on_action: Rc::new(on_action) }
    }

    pub fn set_items(&mut self, mut items: Vec<MailItem>, cx: &mut Context<Self>) {
        items.sort_by(|a, b| b.number.cmp(&a.number));
        self.status = if items.is_empty() { Some("沒有信".into()) } else { None };
        self.items = Rc::new(items);
        cx.notify();
    }

    pub fn set_status(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status = Some(s.into());
        cx.notify();
    }
}

impl Render for MailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let items = self.items.clone();
        let act = self.on_action.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(crate::top_bar_with("mail-back", Some("信箱".into()), t, vec![("mail-compose", "寫信", MailAction::Compose)], act.clone()))
            .when_some(self.status.clone(), |d, s| d.child(div().p_4().text_sm().text_color(t.muted).child(s)))
            .child(
                uniform_list("mails", items.len(), cx.processor(move |_this, range: std::ops::Range<usize>, window, _cx| {
                    range
                        .map(|ix| {
                            let m = items[ix].clone();
                            let act = act.clone();
                            // 狀態字元：+ 未讀
                            let unread = m.mark == '+';
                            let key = crate::flash_key(&["mail", &m.number.to_string()]);
                            let flash = crate::flash_level(key, window);
                            div()
                                .id(("mail", m.number as usize))
                                .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
                                .role(Role::ListItem)
                                .aria_label(format!("{}{} {} {}", if unread { "未讀 " } else { "" }, m.author, m.date, m.title))
                                .w_full()
                                .h(gpui::rems(4.5))
                                .px_4()
                                .py_2()
                                .border_b_1()
                                .border_color(t.line)
                                .cursor_pointer()
                                .hover(|s| s.bg(t.chip))
                                .on_scroll(|_, _, _| crate::mark_scrolled())
                                .on_click(move |e, window, cx| {
                                    if crate::is_tap(e) {
                                        crate::flash(key);
                                        window.refresh();
                                        act(MailAction::Open(m.number), window, cx)
                                    }
                                })
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().flex().gap_2().text_sm().text_color(t.muted).child(div().min_w_0().truncate().child(items[ix].author.clone())).child(div().flex_none().child(items[ix].date.clone())).when(unread, |d| d.child(div().text_color(t.accent).child("未讀"))))
                                .child(div().when(unread, |d| d.font_weight(gpui::FontWeight::BOLD)).truncate().child(items[ix].title.clone()))
                        })
                        .collect::<Vec<_>>()
                }))
                .flex_1()
                .w_full(),
            )
    }
}
