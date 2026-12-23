//! 設定畫面（主選單 → 設定）。每一項改了馬上生效、存在這台裝置；說明見 settings.rs。

use crate::settings::{self, AccentColor, ArticleTool, FONT_SCALES, Settings, ThemeMode};
use crate::theme::Theme;
use gpui::{Context, ElementId, Entity, Role, SharedString, Window, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};

pub struct SettingsView {
    block_input: Entity<InputState>,
    mute_input: Entity<InputState>,
    sig_input: Entity<TextareaState>,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let block_input = cx.new(|cx| InputState::new(window, cx).placeholder("輸入要封鎖的 PTT ID"));
        cx.subscribe_in(&block_input, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.add_blocked(window, cx);
            }
        })
        .detach();
        let mute_input = cx.new(|cx| InputState::new(window, cx).placeholder("輸入要過濾的關鍵字"));
        cx.subscribe_in(&mute_input, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.add_muted(window, cx);
            }
        })
        .detach();
        let cur_sig = settings::get().custom_signature.clone();
        let sig_input = cx.new(|cx| TextareaState::new(window, cx).placeholder("自訂簽名檔（最多 4 行，留空則不附）").auto_grow(2, 4));
        if !cur_sig.is_empty() {
            sig_input.update(cx, |s, cx| s.set_value(cur_sig, window, cx));
        }
        SettingsView { block_input, mute_input, sig_input }
    }

    fn add_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.block_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let mut added = false;
        settings::update(|s| {
            added = s.block_user(&raw);
        });
        self.block_input.update(cx, |s, cx| s.set_value("", window, cx));
        if added {
            crate::toast(&format!("已封鎖 {raw}"), cx);
        } else {
            crate::toast(&format!("{raw} 已在黑名單中"), cx);
        }
        cx.notify();
    }

    fn add_muted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.mute_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let mut added = false;
        settings::update(|s| {
            added = s.mute_keyword(&raw);
        });
        self.mute_input.update(cx, |s, cx| s.set_value("", window, cx));
        if added {
            crate::toast(&format!("已過濾關鍵字「{raw}」"), cx);
        } else {
            crate::toast(&format!("「{raw}」已在過濾清單中"), cx);
        }
        cx.notify();
    }

    fn save_signature(&mut self, cx: &mut Context<Self>) {
        let raw = self.sig_input.read(cx).value().to_string();
        let cleaned: String = raw
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .take(4)
            .collect::<Vec<_>>()
            .join("\n");
        settings::update(|s| s.custom_signature = cleaned.clone());
        crate::toast(if cleaned.is_empty() { "已清空自訂簽名檔" } else { "已儲存自訂簽名檔" }, cx);
        cx.notify();
    }
}

const THEMES: [(ThemeMode, &str); 4] = [(ThemeMode::System, "跟系統"), (ThemeMode::Light, "淺色"), (ThemeMode::Dark, "深色"), (ThemeMode::Black, "純黑")];

fn section(title: &str, t: Theme) -> impl IntoElement {
    div().px_4().pt_5().pb_2().text_sm().font_weight(gpui::FontWeight::BOLD).text_color(t.muted).child(title.to_string())
}

/// 一排選項（目前的那個是實心）
fn choices<T: Copy + PartialEq + 'static>(id: &'static str, opts: Vec<(T, &'static str)>, current: T, t: Theme, set: fn(&mut Settings, T)) -> impl IntoElement {
    div().px_4().py_3().bg(t.surface).border_t_1().border_b_1().border_color(t.line).flex().flex_wrap().gap_2().children(opts.into_iter().enumerate().map(move |(i, (v, label))| {
        let on = v == current;
        div()
            .id(ElementId::NamedInteger(id.into(), i as u64))
            .role(Role::Button)
            .aria_label(label)
            .px_4()
            .py_2()
            .rounded_full()
            .cursor_pointer()
            .when(on, |d| d.bg(t.text).text_color(t.surface))
            .when(!on, |d| d.bg(t.chip).text_color(t.text))
            .on_click(move |e, window, _| {
                if crate::is_tap(e) {
                    settings::update(|s| set(s, v));
                    window.refresh();
                }
            })
            .child(label)
    }))
}

/// 開關（標題、說明）
fn toggle(id: &'static str, label: &str, hint: &str, on: bool, t: Theme, set: fn(&mut Settings, bool)) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(SharedString::from(format!("{label}：{}", if on { "開" } else { "關" })))
        .px_4()
        .py_3()
        .bg(t.surface)
        .border_b_1()
        .border_color(t.line)
        .flex()
        .items_center()
        .gap_3()
        .cursor_pointer()
        .on_click(move |e, window, _| {
            if crate::is_tap(e) {
                settings::update(|s| set(s, !on));
                window.refresh();
            }
        })
        .child(div().flex_1().min_w_0().child(div().child(label.to_string())).child(div().text_sm().text_color(t.muted).child(hint.to_string())))
        .child(
            // 開關：圓點在右邊 = 開
            div()
                .flex_none()
                .w(px(46.))
                .h(px(26.))
                .rounded_full()
                .p(px(3.))
                .flex()
                .when(on, |d| d.justify_end().bg(t.accent))
                .when(!on, |d| d.justify_start().bg(t.line))
                .child(div().size(px(20.)).rounded_full().bg(gpui::rgb(0xffffff))),
        )
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let s = settings::get();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(crate::top_bar("settings-back", Some("設定".into()), t))
            .child(
                div()
                    .id("settings-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .pb_8()
                    .child(section("外觀", t))
                    .child(choices("theme", THEMES.to_vec(), s.theme, t, |s, v| s.theme = v))
                    .child(section("主題強調色", t))
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_t_1()
                            .border_b_1()
                            .border_color(t.line)
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(AccentColor::ALL.into_iter().enumerate().map(|(i, c)| {
                                let on = c == s.accent;
                                let swatch = gpui::rgb(c.hex(t.is_dark()));
                                div()
                                    .id(ElementId::NamedInteger("accent".into(), i as u64))
                                    .role(Role::Button)
                                    .aria_label(c.label())
                                    .px_3()
                                    .py_2()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .border_1()
                                    .when(on, |d| d.bg(t.text).text_color(t.surface).border_color(t.text))
                                    .when(!on, |d| d.bg(t.chip).text_color(t.text).border_color(t.line))
                                    .on_click(move |e, window, _| {
                                        if crate::is_tap(e) {
                                            settings::update(|s| s.accent = c);
                                            window.refresh();
                                        }
                                    })
                                    .child(div().size(px(12.)).rounded_full().bg(swatch))
                                    .child(c.label())
                            })),
                    )
                    .child(section("字級", t))
                    .child(choices("font", FONT_SCALES.iter().enumerate().map(|(i, (_, l))| (i, *l)).collect(), s.font, t, |s, v| s.font = v))
                    .child(section("開 App 先看（登入時）", t))
                    .child(choices("start", vec![(false, "我的最愛"), (true, "封面故事")], s.cover_first, t, |s, v| s.cover_first = v))
                    .child(section("看板", t))
                    .child(
                        div()
                            .border_t_1()
                            .border_color(t.line)
                            .child(toggle("hide-pinned", "隱藏置底文", "看板最下面的公告、板規不顯示", s.hide_pinned, t, |s, v| s.hide_pinned = v))
                            .child(toggle("mark-read", "標出看過的文章", "看過的標題變淡（依這台裝置的瀏覽記錄）", s.mark_read, t, |s, v| s.mark_read = v))
                            .child(toggle("list-thumbs", "文章列表預覽縮圖", "有圖片的熱門文章於列表右側顯示圓角縮圖", s.list_thumbs, t, |s, v| s.list_thumbs = v))
                            .child(toggle("compact-list", "緊湊列表密度", "單行標題與較窄列高，單頁可容納更多文章", s.compact_list, t, |s, v| s.compact_list = v)),
                    )
                    .child(section("文章與隱私", t))
                    .child(
                        div()
                            .border_t_1()
                            .border_color(t.line)
                            .child(toggle("images", "自動載入圖片", "關掉時內文的圖只顯示連結，點了才看（省流量）", s.images, t, |s, v| s.images = v))
                            .child(toggle("show-push-ip", "顯示推文 IP", "在每則推文樓層時間旁顯示來源 IP 位址", s.show_push_ip, t, |s, v| s.show_push_ip = v))
                            .child(toggle("mono-body", "等寬字體閱讀內文", "對齊股市報表、ASCII 美術字與排版表格", s.mono_body, t, |s, v| s.mono_body = v))
                            .child(toggle("incognito", "無痕瀏覽模式", "開啟後不記錄新的瀏覽記錄（已存記錄不受影響）", s.incognito, t, |s, v| s.incognito = v)),
                    )
                    .child(section("黑名單（隱藏指定 ID 的文章與推文）", t))
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_t_1()
                            .border_b_1()
                            .border_color(t.line)
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.block_input)))
                                    .child(Button::new("block-add").label("加入").primary().on_click(cx.listener(|this, _, window, cx| {
                                        this.add_blocked(window, cx);
                                    }))),
                            )
                            .child(if s.blocked_users.is_empty() {
                                div().text_xs().text_color(t.muted).child("目前沒有封鎖任何 ID（也可在文章點一則推文後直接按「封鎖」）").into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .children(s.blocked_users.iter().enumerate().map(|(i, u)| {
                                        let u_del = u.clone();
                                        div()
                                            .id(ElementId::NamedInteger("unblock".into(), i as u64))
                                            .role(Role::Button)
                                            .aria_label(format!("解除封鎖 {u}"))
                                            .px_3()
                                            .py_1()
                                            .rounded_full()
                                            .bg(t.chip)
                                            .text_sm()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .cursor_pointer()
                                            .on_click(move |e, window, cx| {
                                                if crate::is_tap(e) {
                                                    settings::update(|s| s.unblock_user(&u_del));
                                                    crate::toast(&format!("已解除封鎖 {u_del}"), cx);
                                                    window.refresh();
                                                }
                                            })
                                            .child(u.clone())
                                            .child(div().text_color(t.muted).child("×"))
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .child(section("關鍵字過濾（隱藏含指定詞的文章與推文）", t))
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_t_1()
                            .border_b_1()
                            .border_color(t.line)
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.mute_input)))
                                    .child(Button::new("mute-add").label("加入").primary().on_click(cx.listener(|this, _, window, cx| {
                                        this.add_muted(window, cx);
                                    }))),
                            )
                            .child(if s.muted_keywords.is_empty() {
                                div().text_xs().text_color(t.muted).child("目前沒有過濾任何關鍵字（看板標題與文章推文皆適用，不分大小寫）").into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .children(s.muted_keywords.iter().enumerate().map(|(i, kw)| {
                                        let kw_del = kw.clone();
                                        div()
                                            .id(ElementId::NamedInteger("unmute".into(), i as u64))
                                            .role(Role::Button)
                                            .aria_label(format!("移除關鍵字 {kw}"))
                                            .px_3()
                                            .py_1()
                                            .rounded_full()
                                            .bg(t.chip)
                                            .text_sm()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .cursor_pointer()
                                            .on_click(move |e, window, cx| {
                                                if crate::is_tap(e) {
                                                    settings::update(|s| s.unmute_keyword(&kw_del));
                                                    crate::toast(&format!("已移除關鍵字「{kw_del}」"), cx);
                                                    window.refresh();
                                                }
                                            })
                                            .child(kw.clone())
                                            .child(div().text_color(t.muted).child("×"))
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .child(section("文章工具列（可自訂開關與順序）", t))
                    .child({
                        // 已啟用的照自訂順序排在前面，未啟用的接在後面
                        let mut ordered: Vec<(ArticleTool, bool)> = s.article_tools.iter().copied().map(|tool| (tool, true)).collect();
                        for tool in ArticleTool::ALL {
                            if !s.has_tool(tool) {
                                ordered.push((tool, false));
                            }
                        }
                        let enabled_count = s.article_tools.len();
                        div().border_t_1().border_color(t.line).children(ordered.into_iter().enumerate().map(move |(i, (tool, on))| {
                            let can_up = on && i > 0;
                            let can_down = on && i + 1 < enabled_count;
                            div()
                                .id(ElementId::NamedInteger("art-tool".into(), i as u64))
                                .px_4()
                                .py_2()
                                .bg(t.surface)
                                .border_b_1()
                                .border_color(t.line)
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id(ElementId::NamedInteger("art-tool-toggle".into(), i as u64))
                                        .role(Role::CheckBox)
                                        .aria_label(SharedString::from(format!("文章工具 {}：{}", tool.label(), if on { "開" } else { "關" })))
                                        .flex_1()
                                        .min_w_0()
                                        .py_1()
                                        .cursor_pointer()
                                        .on_click(move |e, window, _| {
                                            if crate::is_tap(e) {
                                                settings::update(|s| s.toggle_tool(tool));
                                                window.refresh();
                                            }
                                        })
                                        .child(div().child(tool.label()))
                                        .child(div().text_xs().text_color(t.muted).child(tool.hint())),
                                )
                                .when(on, |d| {
                                    d.child(
                                        div()
                                            .id(ElementId::NamedInteger("art-tool-up".into(), i as u64))
                                            .role(Role::Button)
                                            .aria_label(SharedString::from(format!("{} 往前移", tool.label())))
                                            .size(px(34.))
                                            .rounded_full()
                                            .bg(t.chip)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(if can_up { t.text } else { t.muted })
                                            .when(can_up, |d| {
                                                d.cursor_pointer().on_click(move |e, window, _| {
                                                    if crate::is_tap(e) {
                                                        settings::update(|s| s.move_tool(tool, -1));
                                                        window.refresh();
                                                    }
                                                })
                                            })
                                            .child("▲"),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::NamedInteger("art-tool-down".into(), i as u64))
                                            .role(Role::Button)
                                            .aria_label(SharedString::from(format!("{} 往後移", tool.label())))
                                            .size(px(34.))
                                            .rounded_full()
                                            .bg(t.chip)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(if can_down { t.text } else { t.muted })
                                            .when(can_down, |d| {
                                                d.cursor_pointer().on_click(move |e, window, _| {
                                                    if crate::is_tap(e) {
                                                        settings::update(|s| s.move_tool(tool, 1));
                                                        window.refresh();
                                                    }
                                                })
                                            })
                                            .child("▼"),
                                    )
                                })
                                .child(
                                    div()
                                        .id(ElementId::NamedInteger("art-tool-sw".into(), i as u64))
                                        .flex_none()
                                        .w(px(46.))
                                        .h(px(26.))
                                        .rounded_full()
                                        .p(px(3.))
                                        .flex()
                                        .cursor_pointer()
                                        .when(on, |d| d.justify_end().bg(t.accent))
                                        .when(!on, |d| d.justify_start().bg(t.line))
                                        .on_click(move |e, window, _| {
                                            if crate::is_tap(e) {
                                                settings::update(|s| s.toggle_tool(tool));
                                                window.refresh();
                                            }
                                        })
                                        .child(div().size(px(20.)).rounded_full().bg(gpui::rgb(0xffffff))),
                                )
                        }))
                    })
                    .child(section("網頁版（不登入）", t))
                    .child(div().border_t_1().border_color(t.line).child(toggle("over18", "我已滿 18 歲", "八卦等成人看板要先同意才看得到", s.over18, t, |s, v| s.over18 = v)))
                    .child(section("發文簽名檔與來源標記", t))
                    .child(
                        div()
                            .border_t_1()
                            .border_color(t.line)
                            .child(toggle("sent-from-tag", "附上 App 來源標記", "發文與回文結尾附上「※ Sent from PinTT」（可在撰寫頁隨時關閉）", s.sent_from_tag, t, |s, v| s.sent_from_tag = v))
                            .child(
                                div()
                                    .px_4()
                                    .py_3()
                                    .bg(t.surface)
                                    .border_b_1()
                                    .border_color(t.line)
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(div().text_sm().child("自訂簽名檔（最多 4 行）"))
                                    .child(Textarea::new(&self.sig_input))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(Button::new("sig-save").label("儲存簽名檔").primary().on_click(cx.listener(|this, _, _, cx| {
                                                this.save_signature(cx);
                                            })))
                                            .child(Button::new("sig-clear").label("清空").on_click(cx.listener(|this, _, window, cx| {
                                                this.sig_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                settings::update(|s| s.custom_signature.clear());
                                                crate::toast("已清空自訂簽名檔", cx);
                                                cx.notify();
                                            }))),
                                    )
                                    .when_some(s.compose_footer(), |d, fp| {
                                        d.child(div().text_xs().text_color(t.muted).child(format!("預覽：{}", fp.trim().replace('\n', " / "))))
                                    }),
                            ),
                    )
                    .child(section("快取與儲存空間", t))
                    .child({
                        let cache_mb = settings::image_cache_bytes() as f64 / (1024.0 * 1024.0);
                        div()
                            .id("clear-image-cache")
                            .role(Role::Button)
                            .aria_label("清除圖片快取")
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_t_1()
                            .border_b_1()
                            .border_color(t.line)
                            .flex()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(|e, window, cx| {
                                if crate::is_tap(e) {
                                    let n = settings::clear_image_cache();
                                    crate::toast(&format!("已清除圖片快取（刪除 {n} 個檔案）"), cx);
                                    window.refresh();
                                }
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child("清除圖片快取")
                                    .child(div().text_sm().text_color(t.muted).child(format!("目前已使用 {cache_mb:.1} MB（清除後重看圖片會重新下載）"))),
                            )
                            .child(div().text_sm().text_color(t.link).child("清除"))
                    })
                    .child(section("關於", t))
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_t_1()
                            .border_b_1()
                            .border_color(t.line)
                            .text_sm()
                            .text_color(t.muted)
                            .child(format!("PinTT {}", env!("CARGO_PKG_VERSION")))
                            .child("封面故事、熱門文章由 PinTT 網站（pintt.cc）提供"),
                    )
                    .child(
                        div()
                            .id("copy-diag")
                            .role(Role::Button)
                            .aria_label("複製診斷記錄")
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_b_1()
                            .border_color(t.line)
                            .cursor_pointer()
                            .on_click(|e, _, cx| {
                                if crate::is_tap(e) {
                                    let text = crate::diag::read();
                                    let msg = if text.is_empty() { "目前沒有診斷記錄" } else { "已複製診斷記錄" };
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                    crate::toast(msg, cx);
                                }
                            })
                            .child(div().text_color(t.link).child("複製診斷記錄"))
                            .child(div().text_sm().text_color(t.muted).child("App 意外重開、文章讀不到時的記錄（含當時的 PTT 畫面文字，不含密碼），貼給開發者")),
                    )
                    .child(
                        div()
                            .id("clear-diag")
                            .role(Role::Button)
                            .aria_label("清除診斷記錄")
                            .px_4()
                            .py_3()
                            .bg(t.surface)
                            .border_b_1()
                            .border_color(t.line)
                            .cursor_pointer()
                            .on_click(|e, _, cx| {
                                if crate::is_tap(e) {
                                    crate::diag::clear();
                                    crate::toast("已清除診斷記錄", cx);
                                }
                            })
                            .child(div().text_color(t.muted).child("清除診斷記錄")),
                    ),
            )
    }
}
