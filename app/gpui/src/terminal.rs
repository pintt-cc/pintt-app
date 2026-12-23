//! 終端機：照 PTT 的 80×24 格子畫（含顏色），可以直接按鍵操作所有功能。
//! 桌面：直接打字與方向鍵；手機：下面的輸入列送文字，按鈕送 Enter、方向鍵、翻頁等。

use crate::theme::Theme;
use gpui::{Context, Entity, FocusHandle, Hsla, KeyDownEvent, Rgba, SharedString, Window, div, prelude::*, px, rgb};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use ptt_service::TermView;
use std::rc::Rc;

type OnKeys = Rc<dyn Fn(Vec<u8>, &mut Window, &mut gpui::App)>;

pub struct TerminalView {
    view: Option<TermView>,
    input: Entity<InputState>,
    focus: FocusHandle,
    on_keys: OnKeys,
}

/// ANSI 8 色（暗、亮）
fn color(i: u8, bright: bool) -> Rgba {
    let dark = [0x000000, 0xaa0000, 0x00aa00, 0xaa5500, 0x0000aa, 0xaa00aa, 0x00aaaa, 0xaaaaaa];
    let light = [0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff];
    rgb(if bright { light[(i & 7) as usize] } else { dark[(i & 7) as usize] })
}

/// 桌面的按鍵 → 送給 PTT 的位元組
fn key_bytes(e: &KeyDownEvent) -> Option<Vec<u8>> {
    let k = e.keystroke.key.as_str();
    let m = &e.keystroke.modifiers;
    if m.control && k.len() == 1 {
        let c = k.as_bytes()[0].to_ascii_lowercase();
        if c.is_ascii_lowercase() {
            return Some(vec![c - b'a' + 1]);
        }
    }
    let seq: &[u8] = match k {
        "enter" => b"\r",
        "escape" => b"\x1b",
        "backspace" => b"\x7f",
        "tab" => b"\t",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[1~",
        "end" => b"\x1b[4~",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "delete" => b"\x1b[3~",
        _ => {
            return e.keystroke.key_char.as_ref().filter(|s| !s.is_empty()).map(|s| s.as_bytes().to_vec());
        }
    };
    Some(seq.to_vec())
}

impl TerminalView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, on_keys: impl Fn(Vec<u8>, &mut Window, &mut gpui::App) + 'static) -> Self {
        TerminalView { view: None, input: cx.new(|cx| InputState::new(window, cx).placeholder("輸入文字，按送出")), focus: cx.focus_handle(), on_keys: Rc::new(on_keys) }
    }

    pub fn set_view(&mut self, v: TermView, cx: &mut Context<Self>) {
        self.view = Some(v);
        cx.notify();
    }

    fn send(&self, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        (self.on_keys.clone())(bytes, window, cx);
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let mono: SharedString = crate::theme::mono_font().into();
        // 80 欄剛好塞滿寬度：一格的寬度由視窗寬度決定，字級跟著縮放（手機上不會被切掉）
        let avail = f32::from(window.viewport_size().width) - 16.0;
        let cell = (avail / 80.0).clamp(4.5, 11.0);
        let font = cell / 0.6;
        let row_h = (cell * 2.1).max(font * 1.15);
        let rows: Vec<gpui::AnyElement> = match &self.view {
            None => vec![div().p_4().text_color(t.muted).child("讀取畫面…").into_any_element()],
            Some(v) => v
                .rows
                .iter()
                .enumerate()
                .map(|(r, cells)| {
                    // 同樣顏色的連續半形字合成一段（等寬字型，寬度剛好）；全形字各自一格、寬度固定兩欄，
                    // 這樣不論中文字型實際多寬，格子都對得齊
                    let mut spans: Vec<(String, u32, Rgba, Rgba)> = Vec::new();
                    for c in cells {
                        let (mut fg, mut bg) = (color(c.fg, c.b), color(c.bg, false));
                        if c.r {
                            std::mem::swap(&mut fg, &mut bg);
                        }
                        let ch = if c.c == '\0' { ' ' } else { c.c };
                        let w = u32::from(c.w.max(1));
                        match spans.last_mut() {
                            Some(last) if w == 1 && last.1 > 0 && last.2 == fg && last.3 == bg && !last.0.chars().any(|x| x as u32 >= 0x1100) => {
                                last.0.push(ch);
                                last.1 += 1;
                            }
                            _ => spans.push((ch.to_string(), w, fg, bg)),
                        }
                    }
                    let cursor_row = v.cursor.0 == r;
                    div()
                        .flex()
                        .h(px(row_h))
                        .when(cursor_row, |d| d.border_b_1().border_color(Hsla::from(color(7, true)).opacity(0.25)))
                        .children(spans.into_iter().map(|(s, w, fg, bg)| div().flex_none().w(px(cell * w as f32)).overflow_hidden().text_color(fg).bg(bg).child(s)))
                        .into_any_element()
                })
                .collect(),
        };
        let key = |id: &'static str, label: &'static str, bytes: &'static [u8], cx: &mut Context<Self>| {
            Button::new(id).label(label).on_click(cx.listener(move |this, _, window, cx| this.send(bytes.to_vec(), window, cx)))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(crate::top_bar("term-back", Some("終端機".into()), t))
            .child(
                div()
                    .id("term-screen")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                        if let Some(b) = key_bytes(e) {
                            this.send(b, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
                    .flex_1()
                    .overflow_y_scroll()
                    .bg(rgb(0x000000))
                    .p_2()
                    .font_family(mono)
                    .text_size(px(font))
                    .line_height(px(row_h))
                    .children(rows),
            )
            .child(
                div()
                    .flex_none()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_t_1()
                    .border_color(t.line)
                    .child(
                        div().flex().gap_2().items_center().child(div().flex_1().min_w_0().child(Input::new(&self.input))).child(Button::new("term-send").primary().label("送出").on_click(cx.listener(|this, _, window, cx| {
                            let s = this.input.read(cx).value().to_string();
                            if !s.is_empty() {
                                this.send(s.into_bytes(), window, cx);
                                this.input.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                        }))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(key("k-enter", "Enter", b"\r", cx))
                            .child(key("k-left", "←", b"\x1b[D", cx))
                            .child(key("k-up", "↑", b"\x1b[A", cx))
                            .child(key("k-down", "↓", b"\x1b[B", cx))
                            .child(key("k-right", "→", b"\x1b[C", cx))
                            .child(key("k-pgup", "PgUp", b"\x1b[5~", cx))
                            .child(key("k-pgdn", "PgDn", b"\x1b[6~", cx))
                            .child(key("k-space", "空白", b" ", cx))
                            .child(key("k-q", "q", b"q", cx))
                            .child(key("k-ctrll", "重畫", b"\x0c", cx)),
                    ),
            )
    }
}
