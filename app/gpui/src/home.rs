//! 主選單：我的最愛往上一頁就是這裡。登入時列出所有功能；網頁版（不登入）只列不用帳號的。

use crate::theme::Theme;
use gpui::{Context, Role, SharedString, Window, div, prelude::*, px};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HomeAction {
    SearchBoards,
    Mail,
    Bookmarks,
    History,
    Tracking,
    Terminal,
    Settings,
    /// 登出（網頁版：去登入）
    Account,
}

type OnAction = Rc<dyn Fn(HomeAction, &mut Window, &mut gpui::App)>;

pub struct HomeView {
    /// 登入的帳號（網頁版是 None）
    who: Option<SharedString>,
    on_action: OnAction,
}

impl HomeView {
    pub fn new(who: Option<String>, on_action: impl Fn(HomeAction, &mut Window, &mut gpui::App) + 'static) -> Self {
        HomeView { who: who.map(Into::into), on_action: Rc::new(on_action) }
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let logged_in = self.who.is_some();
        let (bookmarks_n, tracking_n, history_n) = crate::library::counts();
        let unseen = crate::library::unseen_total();
        let incognito = crate::settings::get().incognito;
        let (who_name, who_site): (SharedString, SharedString) = match &self.who {
            Some(w) => match w.split_once(" @ ") {
                Some((u, s)) => (u.to_string().into(), s.to_string().into()),
                None => (w.clone(), "已登入".into()),
            },
            None => ("訪客模式".into(), "網頁版・不登入".into()),
        };
        let avatar_ch: SharedString = who_name.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_else(|| "P".into()).into();
        let mut items: Vec<(HomeAction, &str, SharedString)> = Vec::new();
        if logged_in {
            items.push((HomeAction::Mail, "站內信箱", "閱讀與寄送 PTT 站內信".into()));
            items.push((HomeAction::SearchBoards, "熱門／搜尋看板", "探索熱門看板，或用中英文板名找板".into()));
            items.push((HomeAction::Terminal, "終端機模式", "直接用鍵盤操作原始 BBS 畫面".into()));
        }
        items.push((HomeAction::Settings, "個人化設定", "主題、強調色、縮圖、黑名單、無痕、字級".into()));
        let act = self.on_action.clone();
        let white = gpui::rgb(0xffffff);
        let stat_card = |id: &'static str, count: usize, label: &'static str, badge: Option<String>, action: HomeAction| {
            let act = act.clone();
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(format!("{label} {count} 篇"))
                .flex_1()
                .min_w_0()
                .rounded_xl()
                .bg(t.surface)
                .border_1()
                .border_color(t.line)
                .px_3()
                .py_3()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .hover(|s| s.bg(t.chip))
                .on_click(move |e, window, cx| {
                    if crate::is_tap(e) {
                        act(action, window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_xl().font_weight(gpui::FontWeight::BOLD).child(count.to_string()))
                        .when_some(badge, |d, b| {
                            d.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(t.accent)
                                    .text_color(white)
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(b),
                            )
                        }),
                )
                .child(div().text_xs().text_color(t.muted).child(label))
        };
        let item_count = items.len();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(crate::top_bar("home-back", Some("我的".into()), t))
            .child(
                div()
                    .id("home-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_8()
                    // 個人帳號卡
                    .child(
                        div()
                            .mx_4()
                            .mt_4()
                            .p_4()
                            .rounded_xl()
                            .bg(t.surface)
                            .border_1()
                            .border_color(t.line)
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(48.))
                                    .rounded_full()
                                    .bg(gpui::Hsla::from(t.accent).opacity(0.2))
                                    .border_1()
                                    .border_color(gpui::Hsla::from(t.accent).opacity(0.45))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.accent)
                                    .child(avatar_ch),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).truncate().child(who_name))
                                    .child(
                                        div().flex().child(
                                            div()
                                                .px_2()
                                                .py(px(1.))
                                                .rounded_full()
                                                .bg(t.chip)
                                                .text_xs()
                                                .text_color(t.muted)
                                                .child(who_site),
                                        ),
                                    ),
                            )
                            .child({
                                let act = act.clone();
                                let lbl = if logged_in { "登出" } else { "登入 PTT" };
                                div()
                                    .id("home-account")
                                    .role(Role::Button)
                                    .aria_label(lbl)
                                    .flex_none()
                                    .px_3()
                                    .py_2()
                                    .rounded_full()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .when(logged_in, |d| d.bg(t.chip).text_color(t.accent))
                                    .when(!logged_in, |d| d.bg(t.accent).text_color(white))
                                    .cursor_pointer()
                                    .on_click(move |e, window, cx| {
                                        if crate::is_tap(e) {
                                            act(HomeAction::Account, window, cx);
                                        }
                                    })
                                    .child(lbl)
                            }),
                    )
                    // 三格快捷統計卡（收藏／追蹤／瀏覽）
                    .child(
                        div()
                            .mx_4()
                            .mt_3()
                            .flex()
                            .gap_2()
                            .child(stat_card("home-bookmarks", bookmarks_n, "收藏文章", None, HomeAction::Bookmarks))
                            .child(stat_card("home-tracking", tracking_n, "追蹤文章", (unseen > 0).then(|| format!("+{unseen}")), HomeAction::Tracking))
                            .child(stat_card("home-history", history_n, "瀏覽記錄", incognito.then(|| "無痕".into()), HomeAction::History)),
                    )
                    // 分組功能卡片
                    .child(
                        div()
                            .mx_4()
                            .mt_4()
                            .rounded_xl()
                            .bg(t.surface)
                            .border_1()
                            .border_color(t.line)
                            .overflow_hidden()
                            .children(items.into_iter().enumerate().map(|(i, (a, label, hint))| {
                                let act = act.clone();
                                let key = crate::flash_key(&["home", label]);
                                let flash = if crate::flash_active() { crate::flash_level(key, window) } else { 0.0 };
                                div()
                                    .id(SharedString::from(format!("home-{label}")))
                                    .role(Role::Button)
                                    .aria_label(label.to_string())
                                    .px_4()
                                    .py_3()
                                    .when(i + 1 < item_count, |d| d.border_b_1().border_color(t.line))
                                    .when(flash > 0.0, |d| d.bg(gpui::Hsla::from(t.chip).blend(gpui::Hsla::from(t.line).opacity(flash))))
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .cursor_pointer()
                                    .on_click(move |e, window, cx| {
                                        if crate::is_tap(e) {
                                            crate::flash(key);
                                            window.refresh();
                                            act(a, window, cx);
                                        }
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().font_weight(gpui::FontWeight::BOLD).child(label.to_string()))
                                            .child(div().text_xs().text_color(t.muted).child(hint)),
                                    )
                                    .child(div().flex_none().text_lg().text_color(t.muted).child("›"))
                            })),
                    ),
            )
    }
}
