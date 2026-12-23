//! 文章列表畫面（看板內）的解析。
//!
//! 每列的欄位位置（2026-12 在 PTT2 實測）：
//! ```text
//! 欄  0    游標「>」
//!     1-6  編號；置底文章是「★」
//!     8    標記：+ 未讀、M／m 被標記、~ 有新推文…
//!     9-10 推文數：空白、1～99、爆、X1～XX（負數）
//!     11-15 日期 MM/DD
//!     17-29 作者
//!     30-31 類型：□、R:、轉、ˇ…
//!     33-   標題
//! ```

use crate::cols::{columns, slice};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListItem {
    /// 文章編號；置底文章、網頁版沒有
    pub number: Option<u32>,
    /// 文章代碼（網頁版用，例如 M.1796717231.A.489）；BBS 列表沒有
    #[serde(default)]
    pub pid: Option<String>,
    pub pinned: bool,
    /// 游標在這列
    pub cursor: bool,
    pub mark: char,
    /// 淨推文數：爆 = 100、X1 = -10、XX = -100、空白 = 0
    pub net: i32,
    pub date: String,
    pub author: String,
    pub kind: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleList {
    pub board: String,
    pub items: Vec<ListItem>,
}

impl ArticleList {
    /// 畫面上最新的一篇（不含置底）
    pub fn newest(&self) -> Option<&ListItem> {
        self.items.iter().filter(|i| !i.pinned).max_by_key(|i| i.number)
    }

    pub fn cursor(&self) -> Option<&ListItem> {
        self.items.iter().find(|i| i.cursor)
    }
}

/// 置底文章沒有編號：用標題算一個快取鍵（最高位元設為 1，不會和真的文章編號重疊）
pub fn pinned_key(title: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in title.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h | 0x8000_0000
}

/// 推文數欄：空白 0、數字、爆 100、X1～X9 = -10～-90、XX = -100
pub fn parse_net(s: &str) -> Option<i32> {
    let s = s.trim();
    match s {
        "" => Some(0),
        "爆" => Some(100),
        "XX" => Some(-100),
        _ if s.starts_with('X') => s[1..].parse::<i32>().ok().map(|d| -10 * d),
        _ => s.parse().ok(),
    }
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() == 5 || b.len() == 4) && s.split('/').count() == 2 && s.split('/').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
}

pub fn parse_row(line: &str) -> Option<ListItem> {
    let c = columns(line);
    if c.len() < 34 {
        return None;
    }
    let number = slice(&c, 1, 7);
    let pinned = number.contains('★');
    let date = slice(&c, 11, 16);
    if !is_date(&date) || (!pinned && number.parse::<u32>().is_err()) {
        return None;
    }
    Some(ListItem {
        number: if pinned { None } else { number.parse().ok() },
        pid: None,
        pinned,
        cursor: c[0] == Some('>'),
        mark: c[8].unwrap_or(' '),
        net: parse_net(&slice(&c, 9, 11))?,
        date,
        author: slice(&c, 17, 30),
        kind: slice(&c, 30, 32),
        title: slice(&c, 32, c.len()),
    })
}

/// 第一列右邊的板名標記：一般是「看板《板名》」，搜尋模式（按 / a Z 等之後）是「系列《板名》」
/// （mbbsd/menu.c redraw_title()）。有新信時第一列中間會換成「你有新信件」，左右兩段不變
const TITLE_TAILS: [&str; 2] = ["看板《", "系列《"];

/// 是不是在搜尋模式（列表只列出符合條件的文章）
pub fn searching(lines: &[String]) -> bool {
    lines.first().is_some_and(|t| t.contains("系列《"))
}

/// 解析整個畫面；第一列沒有「看板《…》」或「系列《…》」就不是文章列表
pub fn parse(lines: &[String]) -> Option<ArticleList> {
    let top = lines.first()?;
    let (pos, tail) = TITLE_TAILS.iter().filter_map(|t| top.rfind(t).map(|p| (p, *t))).max_by_key(|(p, _)| *p)?;
    let start = pos + tail.len();
    let end = top[start..].find('》')? + start;
    let board = top[start..end].to_string();
    let items = lines.iter().skip(3).filter_map(|l| parse_row(l)).collect();
    Some(ArticleList { board, items })
}

impl ListItem {
    /// 已被刪除的文章：列表上還有一列（作者「-」，標題「(本文已被刪除) [帳號]」或「(已被某人刪除) <帳號>」），
    /// 但已經打不開。介面照樣顯示，點了直接說明，不去讀
    pub fn deleted(&self) -> bool {
        let t = self.title.trim_start();
        self.author == "-" || t.starts_with("(本文已被刪除)") || (t.starts_with("(已被") && t.contains("刪除)"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn deleted_rows() {
        let item = |author: &str, title: &str| ListItem {
            number: Some(1),
            pid: None,
            pinned: false,
            cursor: false,
            mark: ' ',
            net: 0,
            date: "12/13".into(),
            author: author.into(),
            kind: String::new(),
            title: title.into(),
        };
        assert!(item("-", "(本文已被刪除) [abc]").deleted());
        assert!(item("abc", "(已被moderator刪除) <abc> 違規").deleted());
        assert!(!item("abc", "[問題] 刪除的文章怎麼救").deleted());
    }

    use super::*;

    #[test]
    fn push_counts() {
        assert_eq!(parse_net(""), Some(0));
        assert_eq!(parse_net("12"), Some(12));
        assert_eq!(parse_net("爆"), Some(100));
        assert_eq!(parse_net("X3"), Some(-30));
        assert_eq!(parse_net("XX"), Some(-100));
        assert_eq!(parse_net("?"), None);
    }

    #[test]
    fn rows() {
        let r = parse_row("  20010 + 112/07 p002         □ 沉迷網路又念後段學校的博士生").unwrap();
        assert_eq!((r.number, r.mark, r.net, r.date.as_str(), r.author.as_str()), (Some(20010), '+', 1, "12/07", "p002"));
        assert_eq!(r.title, "沉迷網路又念後段學校的博士生");
        let r = parse_row(">   ★  M 312/04 ptt000001    □ [么吉] 評分系統開啟").unwrap();
        assert!(r.pinned && r.cursor);
        assert_eq!((r.number, r.mark, r.net), (None, 'M', 3));
        assert!(parse_row("   編號  推日 期 作  者       文  章  標  題").is_none());
    }
}
