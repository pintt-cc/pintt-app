//! 終端機畫面：固定 80×24 的格子，只負責「把 PTT 送來的位元組變成畫面」，不懂 PTT 的任何畫面。
//!
//! PTT 以「欄」計算版面：Big5 一個中文字是 2 個位元組、佔 2 欄。
//! - Big5 模式（登入前一定是）：雙位元組字照 Big5 解碼，佔 2 欄。
//! - UTF-8 模式（登入時帳號後加「,」）：PTT 把 Big5 轉成 UTF-8 送出，所以非 ASCII 字一律佔 2 欄
//!   （它們全部來自 Big5 的雙位元組字）。這個假設要在實測時對照畫面確認。
//!
//! 不用 xterm.js 這類「寬字元格子」的終端機，原因見 docs/design.md：PTT 的色碼可以插在一個中文字的
//! 兩個位元組中間，畫面寬度也完全依位元組計算。

use serde::Serialize;

pub const COLS: usize = 80;
pub const ROWS: usize = 24;
/// 連線時向 PTT 要求較高的終端機高度（pttbbs 上限 100 列）：每頁多出約 3.4 倍內容，大幅減少翻頁次數
pub const TALL_ROWS: usize = 80;

/// 顏色 0～7（黑紅綠黃藍紫青白）；預設前景 7、背景 0
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr {
    pub fg: u8,
    pub bg: u8,
    pub bold: bool,
    pub blink: bool,
    pub reverse: bool,
}

impl Default for Attr {
    fn default() -> Self {
        Attr { fg: 7, bg: 0, bold: false, blink: false, reverse: false }
    }
}

/// 一格。寬字的左半格放字，右半格 `cont = true`、不放字。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
    pub wide: bool,
    pub cont: bool,
}

/// 給介面畫終端機畫面用的一格：c 字元、w 寬度（1 或 2 欄）、fg／bg 顏色 0～7、b 粗體（亮色）、r 反白。
/// 寬字的右半格不輸出（w = 2 已經包含）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CellView {
    pub c: char,
    pub w: u8,
    pub fg: u8,
    pub bg: u8,
    pub b: bool,
    pub r: bool,
}

impl Cell {
    const BLANK: Cell = Cell { ch: ' ', attr: Attr { fg: 7, bg: 0, bold: false, blink: false, reverse: false }, wide: false, cont: false };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Big5,
    Utf8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Esc,
    /// ESC ( 或 ESC ) 之後：再吃一個位元組（字集選擇，不處理）
    Charset,
    Csi(Vec<u8>),
    /// OSC（例如 PTT 文章網址的 OSC 8 超連結）：吃到 BEL 或 ESC \ 為止
    Osc,
    OscEsc,
}

pub struct Term {
    rows: usize,
    cells: Vec<Cell>,
    row: usize,
    col: usize,
    saved: (usize, usize),
    attr: Attr,
    top: usize,
    bottom: usize,
    state: State,
    enc: Encoding,
    /// 還沒湊齊的多位元組字（Big5 的前導位元組、UTF-8 的前幾個位元組）；中間夾控制碼也不清掉
    pending: Vec<u8>,
    /// 認不得的控制序列（給除錯與「PTT 改版了」的警示用）
    unknown: Vec<String>,
    /// 要回給伺服器的資料（例如 PTT 用 CSI 6 n 問游標位置）
    replies: Vec<u8>,
}

impl Default for Term {
    fn default() -> Self {
        Self::new()
    }
}

impl Term {
    pub fn new() -> Self {
        Self::with_rows(ROWS)
    }

    pub fn with_rows(rows: usize) -> Self {
        let rows = rows.max(ROWS);
        Term {
            rows,
            cells: vec![Cell::BLANK; COLS * rows],
            row: 0,
            col: 0,
            saved: (0, 0),
            attr: Attr::default(),
            top: 0,
            bottom: rows - 1,
            state: State::Ground,
            enc: Encoding::Big5,
            pending: Vec::new(),
            unknown: Vec::new(),
            replies: Vec::new(),
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// 取出並清空要回給伺服器的資料；呼叫端在每次 `feed` 之後送出
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.replies)
    }

    pub fn encoding(&self) -> Encoding {
        self.enc
    }

    /// 切換解碼方式（登入成功、PTT 開始送 UTF-8 時）。畫面保留。
    pub fn set_encoding(&mut self, enc: Encoding) {
        self.enc = enc;
        self.pending.clear();
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }

    pub fn cell(&self, row: usize, col: usize) -> Cell {
        self.cells[row * COLS + col]
    }

    /// 取出並清空認不得的控制序列紀錄
    pub fn take_unknown(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unknown)
    }

    /// 一列的文字（寬字只算一次），保留行尾空白，長度固定 80 欄
    pub fn row_text(&self, row: usize) -> String {
        self.cells[row * COLS..(row + 1) * COLS].iter().filter(|c| !c.cont).map(|c| c.ch).collect()
    }

    /// 整個畫面的每一格（含顏色），給介面畫終端機畫面
    pub fn snapshot(&self) -> Vec<Vec<CellView>> {
        (0..self.rows)
            .map(|r| {
                self.cells[r * COLS..(r + 1) * COLS]
                    .iter()
                    .filter(|c| !c.cont)
                    .map(|c| CellView { c: c.ch, w: if c.wide { 2 } else { 1 }, fg: c.attr.fg, bg: c.attr.bg, b: c.attr.bold, r: c.attr.reverse })
                    .collect()
            })
            .collect()
    }

    /// 整個畫面的文字，每列去掉行尾空白
    pub fn text(&self) -> Vec<String> {
        (0..self.rows).map(|r| self.row_text(r).trim_end().to_string()).collect()
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }

    fn byte(&mut self, b: u8) {
        match std::mem::replace(&mut self.state, State::Ground) {
            State::Ground => self.ground(b),
            State::Esc => self.esc(b),
            State::Charset => {}
            State::Csi(mut buf) => {
                if (0x40..=0x7e).contains(&b) {
                    self.csi(&buf, b);
                } else if buf.len() < 64 {
                    buf.push(b);
                    self.state = State::Csi(buf);
                }
            }
            State::Osc => {
                self.state = match b {
                    0x07 => State::Ground,
                    0x1b => State::OscEsc,
                    _ => State::Osc,
                }
            }
            State::OscEsc => {
                // ESC \ 結束 OSC；其他情況當作 OSC 被新的控制序列打斷
                if b != b'\\' {
                    self.esc(b);
                }
            }
        }
    }

    fn ground(&mut self, b: u8) {
        match b {
            0x1b => self.state = State::Esc,
            b'\r' => self.col = 0,
            b'\n' => self.linefeed(),
            0x08 => self.col = self.col.saturating_sub(1),
            b'\t' => self.col = ((self.col / 8) + 1) * 8,
            0x07 | 0x00 => {}
            0x01..=0x1f | 0x7f => {}
            _ => self.text_byte(b),
        }
    }

    fn esc(&mut self, b: u8) {
        match b {
            b'[' => self.state = State::Csi(Vec::new()),
            b']' => self.state = State::Osc,
            b'(' | b')' => self.state = State::Charset,
            b'7' => self.saved = (self.row, self.col),
            b'8' => (self.row, self.col) = self.saved,
            b'D' => self.linefeed(),
            b'E' => {
                self.col = 0;
                self.linefeed();
            }
            b'M' => self.reverse_index(),
            b'c' => *self = Term { enc: self.enc, ..Term::new() },
            _ => self.unknown.push(format!("ESC {}", b as char)),
        }
    }

    fn csi(&mut self, raw: &[u8], fin: u8) {
        let private = raw.first() == Some(&b'?');
        let body = if private { &raw[1..] } else { raw };
        let params: Vec<usize> = std::str::from_utf8(body)
            .unwrap_or("")
            .split(';')
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let p = |i: usize, d: usize| params.get(i).copied().filter(|&v| v != 0).unwrap_or(d);
        if private {
            // ?25h 顯示游標、?1049h 備用畫面等：與畫面內容無關
            return;
        }
        match fin {
            b'H' | b'f' => {
                self.row = (p(0, 1) - 1).min(self.rows - 1);
                self.col = (p(1, 1) - 1).min(COLS - 1);
            }
            b'A' => self.row = self.row.saturating_sub(p(0, 1)),
            b'B' => self.row = (self.row + p(0, 1)).min(self.rows - 1),
            b'C' => self.col = (self.col + p(0, 1)).min(COLS - 1),
            b'D' => self.col = self.col.saturating_sub(p(0, 1)),
            b'G' => self.col = (p(0, 1) - 1).min(COLS - 1),
            b'd' => self.row = (p(0, 1) - 1).min(self.rows - 1),
            b'J' => match params.first().copied().unwrap_or(0) {
                0 => self.clear(self.row * COLS + self.col, COLS * self.rows),
                1 => self.clear(0, self.row * COLS + self.col + 1),
                _ => self.clear(0, COLS * self.rows),
            },
            b'K' => {
                let start = self.row * COLS;
                match params.first().copied().unwrap_or(0) {
                    0 => self.clear(start + self.col, start + COLS),
                    1 => self.clear(start, start + self.col + 1),
                    _ => self.clear(start, start + COLS),
                }
            }
            b'm' => self.sgr(&params),
            b's' => self.saved = (self.row, self.col),
            b'u' => (self.row, self.col) = self.saved,
            b'r' => {
                let t = p(0, 1) - 1;
                let bt = p(1, self.rows) - 1;
                if t < bt && bt < self.rows {
                    self.top = t;
                    self.bottom = bt;
                } else {
                    self.top = 0;
                    self.bottom = self.rows - 1;
                }
                self.row = 0;
                self.col = 0;
            }
            b'L' => {
                for _ in 0..p(0, 1) {
                    self.scroll_down(self.row, self.bottom);
                }
            }
            b'M' => {
                for _ in 0..p(0, 1) {
                    self.scroll_up(self.row, self.bottom);
                }
            }
            b'@' => {
                let n = p(0, 1).min(COLS - self.col);
                let start = self.row * COLS + self.col;
                let end = self.row * COLS + COLS;
                self.cells.copy_within(start..end - n, start + n);
                self.clear(start, start + n);
            }
            b'P' => {
                let n = p(0, 1).min(COLS - self.col);
                let start = self.row * COLS + self.col;
                let end = self.row * COLS + COLS;
                self.cells.copy_within(start + n..end, start);
                self.clear(end - n, end);
            }
            b'X' => {
                let start = self.row * COLS + self.col;
                self.clear(start, (start + p(0, 1)).min(self.row * COLS + COLS));
            }
            // 裝置狀態查詢：5 = 終端機正常嗎、6 = 游標在哪（PTT 連線後會問）
            b'n' => match params.first().copied().unwrap_or(0) {
                5 => self.replies.extend_from_slice(b"\x1b[0n"),
                6 => self
                    .replies
                    .extend_from_slice(format!("\x1b[{};{}R", self.row + 1, self.col.min(COLS - 1) + 1).as_bytes()),
                _ => self.unknown.push(format!("CSI {} n", String::from_utf8_lossy(raw))),
            },
            _ => self.unknown.push(format!("CSI {} {}", String::from_utf8_lossy(raw), fin as char)),
        }
    }

    fn sgr(&mut self, params: &[usize]) {
        if params.is_empty() {
            self.attr = Attr::default();
            return;
        }
        for &v in params {
            match v {
                0 => self.attr = Attr::default(),
                1 => self.attr.bold = true,
                5 => self.attr.blink = true,
                7 => self.attr.reverse = true,
                22 => self.attr.bold = false,
                25 => self.attr.blink = false,
                27 => self.attr.reverse = false,
                30..=37 => self.attr.fg = (v - 30) as u8,
                39 => self.attr.fg = 7,
                40..=47 => self.attr.bg = (v - 40) as u8,
                49 => self.attr.bg = 0,
                _ => {}
            }
        }
    }

    fn text_byte(&mut self, b: u8) {
        if b < 0x80 && self.pending.is_empty() {
            self.put(b as char, false);
            return;
        }
        match self.enc {
            Encoding::Big5 => {
                if self.pending.is_empty() {
                    if (0x81..=0xfe).contains(&b) {
                        self.pending.push(b);
                    } else {
                        self.put('\u{fffd}', false);
                    }
                    return;
                }
                let pair = [self.pending[0], b];
                self.pending.clear();
                let (s, _, bad) = encoding_rs::BIG5.decode(&pair);
                match s.chars().next() {
                    Some(ch) if !bad => self.put(ch, true),
                    _ => {
                        // 後一個位元組不是合法的 Big5 第二位元組：前一個當壞字，這個位元組重新處理
                        self.put('\u{fffd}', true);
                        if b < 0x80 {
                            self.put(b as char, false);
                        }
                    }
                }
            }
            Encoding::Utf8 => {
                self.pending.push(b);
                let need = match self.pending[0] {
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf7 => 4,
                    _ => {
                        self.pending.clear();
                        self.put('\u{fffd}', false);
                        return;
                    }
                };
                if self.pending.len() < need {
                    return;
                }
                let s = String::from_utf8_lossy(&self.pending).into_owned();
                self.pending.clear();
                if let Some(ch) = s.chars().next() {
                    self.put(ch, true);
                }
            }
        }
    }

    fn put(&mut self, ch: char, wide: bool) {
        let w = if wide { 2 } else { 1 };
        if self.col + w > COLS {
            self.col = 0;
            self.linefeed();
        }
        let i = self.row * COLS + self.col;
        self.break_wide(i);
        if wide {
            self.break_wide(i + 1);
        }
        self.cells[i] = Cell { ch, attr: self.attr, wide, cont: false };
        if wide {
            self.cells[i + 1] = Cell { ch: ' ', attr: self.attr, wide: false, cont: true };
        }
        self.col += w;
        if self.col >= COLS {
            // 停在最後一欄之後：下一個字才換行（與 VT100 相同）
            self.col = COLS;
        }
    }

    /// 寫入位置原本是寬字的一半：另一半清成空白，避免留下半個字
    fn break_wide(&mut self, i: usize) {
        let c = self.cells[i];
        if c.cont && i > 0 && i % COLS != 0 {
            self.cells[i - 1] = Cell { ch: ' ', ..Cell::BLANK };
        } else if c.wide && (i + 1) % COLS != 0 {
            self.cells[i + 1] = Cell::BLANK;
        }
    }

    fn clear(&mut self, from: usize, to: usize) {
        let blank = Cell { attr: Attr { bg: self.attr.bg, ..Attr::default() }, ..Cell::BLANK };
        for c in &mut self.cells[from..to.min(COLS * self.rows)] {
            *c = blank;
        }
    }

    fn linefeed(&mut self) {
        if self.row == self.bottom {
            self.scroll_up(self.top, self.bottom);
        } else if self.row < self.rows - 1 {
            self.row += 1;
        }
        if self.col >= COLS {
            self.col = COLS - 1;
        }
    }

    fn reverse_index(&mut self) {
        if self.row == self.top {
            self.scroll_down(self.top, self.bottom);
        } else {
            self.row = self.row.saturating_sub(1);
        }
    }

    fn scroll_up(&mut self, top: usize, bottom: usize) {
        self.cells.copy_within((top + 1) * COLS..(bottom + 1) * COLS, top * COLS);
        self.clear(bottom * COLS, (bottom + 1) * COLS);
    }

    fn scroll_down(&mut self, top: usize, bottom: usize) {
        self.cells.copy_within(top * COLS..bottom * COLS, (top + 1) * COLS);
        self.clear(top * COLS, (top + 1) * COLS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big5(s: &str) -> Vec<u8> {
        encoding_rs::BIG5.encode(s).0.into_owned()
    }

    #[test]
    fn big5_wide_chars_take_two_columns() {
        let mut t = Term::new();
        t.feed(&big5("看板《Stock》"));
        // 看板 4 欄、《 2 欄、Stock 5 欄、》2 欄
        assert_eq!(t.cursor(), (0, 13));
        assert!(t.text()[0].starts_with("看板《Stock》"));
    }

    #[test]
    fn color_code_between_big5_bytes_keeps_the_char() {
        let mut t = Term::new();
        let b = big5("推");
        let mut bytes = vec![b[0]];
        bytes.extend_from_slice(b"\x1b[1;31m");
        bytes.push(b[1]);
        t.feed(&bytes);
        assert_eq!(t.cell(0, 0).ch, '推');
        assert_eq!(t.cell(0, 0).attr.fg, 1);
        assert!(t.cell(0, 1).cont);
    }

    #[test]
    fn utf8_mode_non_ascii_is_wide() {
        let mut t = Term::new();
        t.set_encoding(Encoding::Utf8);
        t.feed("【主功能表】".as_bytes());
        assert_eq!(t.cursor(), (0, 12));
        // 拆成兩段送也要能湊回來
        let mut t = Term::new();
        t.set_encoding(Encoding::Utf8);
        let s = "推文".as_bytes();
        t.feed(&s[..2]);
        t.feed(&s[2..]);
        assert_eq!(t.text()[0], "推文");
    }

    #[test]
    fn cursor_moves_and_clears() {
        let mut t = Term::new();
        t.feed(b"hello\x1b[2;3Hxy\x1b[1;3H\x1b[K");
        assert_eq!(t.text()[0], "he");
        assert_eq!(t.text()[1], "  xy");
        t.feed(b"\x1b[2J");
        assert!(t.text().iter().all(|r| r.is_empty()));
    }

    #[test]
    fn osc8_hyperlink_is_swallowed() {
        let mut t = Term::new();
        t.feed(b"\x1b]8;;https://www.ptt.cc/bbs/Stock/M.1.A.2.html\x07link\x1b]8;;\x1b\\ end");
        assert_eq!(t.text()[0], "link end");
    }

    #[test]
    fn overwriting_half_a_wide_char_clears_the_other_half() {
        let mut t = Term::new();
        t.feed(&big5("中文"));
        t.feed(b"\x1b[1;2Hx");
        assert_eq!(t.text()[0], " x文");
    }

    #[test]
    fn scrolls_at_the_bottom() {
        let mut t = Term::new();
        t.feed(b"first");
        t.feed(b"\x1b[24;1Hlast\r\n");
        assert_eq!(t.text()[22], "last");
        assert_eq!(t.text()[0], "");
    }

    #[test]
    fn answers_cursor_position_query() {
        let mut t = Term::new();
        t.feed(b"\x1b[21;27H\x1b[6n");
        assert_eq!(t.take_replies(), b"\x1b[21;27R".to_vec());
        assert!(t.take_replies().is_empty());
        assert!(t.take_unknown().is_empty());
    }

    #[test]
    fn snapshot_keeps_widths_and_colors() {
        let mut t = Term::new();
        t.feed(b"\x1b[1;31m");
        t.feed(&big5("推"));
        t.feed(b"\x1b[0mA");
        let row = &t.snapshot()[0];
        assert_eq!(row.len(), 79); // 80 欄：推 佔 2 欄只輸出一格
        assert_eq!((row[0].c, row[0].w, row[0].fg, row[0].b), ('推', 2, 1, true));
        assert_eq!((row[1].c, row[1].w, row[1].fg, row[1].b), ('A', 1, 7, false));
        assert_eq!(row.iter().map(|c| c.w as usize).sum::<usize>(), 80);
    }

    #[test]
    fn unknown_sequences_are_recorded() {
        let mut t = Term::new();
        t.feed(b"\x1b[5q");
        assert_eq!(t.take_unknown(), vec!["CSI 5 q".to_string()]);
    }
}
