//! 信件列表畫面（【郵件選單】）的解析。
//!
//! 格式取自 PTT 原始碼 mbbsd/mail.c 的 maildoent()（2026-12）：每列依序是
//! 游標、編號、狀態、日期、寄件人、標題符號（◇ 一般、R: 回信、轉 轉寄）、標題。
//! 狀態：+ 未讀、空白 已讀、M／m 標記、R／r 已回覆、D 標記刪除。
//! 測試帳號沒有信，還沒錄到真實畫面，所以不寫死欄位位置，依欄位順序解析。

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailItem {
    pub number: u32,
    /// 狀態字元，見模組說明
    pub mark: char,
    pub date: String,
    pub author: String,
    /// ◇、R:、轉
    pub kind: String,
    pub title: String,
    pub cursor: bool,
}

impl MailItem {
    pub fn unread(&self) -> bool {
        matches!(self.mark, '+' | 'M' | 'R')
    }
}

/// 解析一列；不是信件列就回 None
pub fn parse_row(line: &str) -> Option<MailItem> {
    let t = line.trim_end();
    let (cursor, rest) = match t.trim_start().strip_prefix(['>', '●']) {
        Some(r) => (true, r),
        None => (false, t),
    };
    let rest = rest.trim_start();
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    let number: u32 = rest[..digits].parse().ok()?;
    // 編號後一個空白，再來是狀態字元（可能是空白）
    let after = rest[digits..].strip_prefix(' ')?;
    let mut chars = after.chars();
    let mark = chars.next()?;
    if !" +MmRrD".contains(mark) {
        return None;
    }
    let mut fields = chars.as_str().split_whitespace();
    let date = fields.next()?.to_string();
    if !date.contains('/') {
        return None;
    }
    let author = fields.next()?.to_string();
    let tail = fields.collect::<Vec<_>>().join(" ");
    let (kind, title) = ["◇", "R:", "轉"]
        .iter()
        .find_map(|k| tail.strip_prefix(k).map(|t| (k.to_string(), t.trim().to_string())))
        .unwrap_or_else(|| (String::new(), tail.clone()));
    Some(MailItem { number, mark, date, author, kind, title, cursor })
}

/// 解析整個畫面：第一列要有【郵件選單】
pub fn parse(lines: &[String]) -> Option<Vec<MailItem>> {
    if !lines.first()?.contains("【郵件選單】") {
        return None;
    }
    Some(lines.iter().skip(2).take(lines.len().saturating_sub(3)).filter_map(|l| parse_row(l)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_in_source_format() {
        // 依 maildoent() 的格式組出來的列：游標、"%5d %c "、日期、寄件人（15 欄）、符號 標題
        let r = parse_row(">    12 + 12/12  ptt000001       ◇ 測試信件標題").unwrap();
        assert_eq!((r.number, r.mark, r.date.as_str(), r.author.as_str(), r.kind.as_str(), r.title.as_str(), r.cursor), (12, '+', "12/12", "ptt000001", "◇", "測試信件標題", true));
        assert!(r.unread());
        let r = parse_row("      3    1/05  SYSOP           R: 回覆 你的申請").unwrap();
        assert_eq!((r.number, r.mark, r.date.as_str(), r.kind.as_str(), r.title.as_str(), r.cursor), (3, ' ', "1/05", "R:", "回覆 你的申請", false));
        assert!(!r.unread());
        assert_eq!(parse_row("      7 m 11/30  p002            轉 [轉錄] 好文").unwrap().kind, "轉");
        assert!(parse_row("  編號   日 期  作 者          信  件  標  題").is_none());
        assert!(parse_row("").is_none());
    }
}
