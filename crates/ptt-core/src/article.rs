//! 文章頁（瀏覽畫面）的解析：一頁 23 列內文加最後一列狀態列。
//!
//! 每一列分類成標頭、內文、系統訊息（※ 開頭）、推文。推文有兩種格式：
//! - 舊格式（PTT）：`推 user: 內容  [IP] MM/DD HH:MM`，噓、→ 同理
//! - 新格式（2026-12 在 PTT2 看到，留言可被板主移除）：`user: 內容  MM/DD HH:MM #樓層`，
//!   被移除的樓層是 `#~1`；長留言的後續列是 `→` 加空白開頭、沒有帳號
//!
//! 跨頁的組合（同一篇文章的多頁、留言接續）由呼叫端處理。

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub author: String,
    pub nick: String,
    pub board: String,
    pub title: String,
    pub time: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub page: u32,
    pub pages: u32,
    pub percent: u32,
    pub first_line: u32,
    pub last_line: u32,
}

impl Position {
    pub fn is_last_page(&self) -> bool {
        self.percent >= 100
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Comment {
    /// 舊格式推文：tag 是 推／噓／→
    Push { tag: char, user: String, text: String, ip: Option<String>, time: String },
    /// 新格式留言；`removed` = 被板主移除
    Reply { user: String, text: String, time: String, floor: u32, removed: bool },
    /// 新格式留言的後續列
    Continued { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Line {
    Body(String),
    /// ※ 開頭的系統訊息（發信站、編輯紀錄、轉錄）
    Meta(String),
    Comment(Comment),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// 只有第一頁有
    pub header: Option<Header>,
    pub lines: Vec<Line>,
    pub position: Position,
    /// `lines[0]` 是文章的第幾行（狀態列的行號）。第一頁標頭佔第 1～3 行，分隔線不算一行，內文從第 4 行起。
    #[serde(default)]
    pub first_body_line: u32,
}

static FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"瀏覽 第 (\d+)/(\d+) 頁 \(\s*(\d+)%\)\s+目前顯示: 第 (\d+)~(\d+) 行").unwrap()
});
static OLD_PUSH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(推|噓|→) ([A-Za-z][A-Za-z0-9]{1,11})\s*:\s?(.*?)\s*(?:(\d{1,3}(?:\.\d{1,3}){3})\s+)?(\d{2}/\d{2}(?: \d{2}:\d{2})?)\s*$").unwrap()
});
static NEW_REPLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Za-z][A-Za-z0-9]{1,11}): (.*?)\s+(\d{2}/\d{2} \d{2}:\d{2}) #(~?)(\d+)\s*$").unwrap()
});
static CONTINUED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^→\s{2,}(\S.*?)\s*$").unwrap());
static AUTHOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*作者\s+(\S+)\s*\((.*?)\)\s*(?:看板\s+(\S+))?\s*$").unwrap()
});

fn field(line: &str, name: &str) -> Option<String> {
    line.trim_start().strip_prefix(name).map(|s| s.trim().to_string())
}

pub fn parse_line(line: &str) -> Line {
    let t = line.trim_end();
    if let Some(m) = OLD_PUSH.captures(t) {
        return Line::Comment(Comment::Push {
            tag: m[1].chars().next().unwrap_or('→'),
            user: m[2].to_string(),
            text: m[3].to_string(),
            ip: m.get(4).map(|x| x.as_str().to_string()),
            time: m[5].to_string(),
        });
    }
    if let Some(m) = NEW_REPLY.captures(t) {
        return Line::Comment(Comment::Reply {
            user: m[1].to_string(),
            text: m[2].to_string(),
            time: m[3].to_string(),
            removed: &m[4] == "~",
            floor: m[5].parse().unwrap_or(0),
        });
    }
    if let Some(m) = CONTINUED.captures(t) {
        return Line::Comment(Comment::Continued { text: m[1].to_string() });
    }
    if t.trim_start().starts_with('※') {
        return Line::Meta(t.trim().to_string());
    }
    Line::Body(t.to_string())
}

/// 解析一個文章畫面；最後一列不是瀏覽狀態列就回 None
pub fn parse(lines: &[String]) -> Option<Page> {
    let (last, rest) = lines.split_last()?;
    let m = FOOTER.captures(last)?;
    let n = |i: usize| m[i].parse::<u32>().unwrap_or(0);
    let position = Position { page: n(1), pages: n(2), percent: n(3), first_line: n(4), last_line: n(5) };
    let mut body = rest;
    let mut header = None;
    let mut first_body_line = position.first_line;
    if position.first_line == 1 {
        if let (Some(a), Some(title), Some(time)) = (
            rest.first().and_then(|l| AUTHOR.captures(l.trim_end())),
            rest.get(1).and_then(|l| field(l, "標題")),
            rest.get(2).and_then(|l| field(l, "時間")),
        ) {
            header = Some(Header {
                author: a[1].to_string(),
                nick: a[2].to_string(),
                board: a.get(3).map(|b| b.as_str().to_string()).unwrap_or_default(),
                title,
                time,
            });
            // 標頭三列加一條分隔線（分隔線不算一行）
            body = &rest[4.min(rest.len())..];
            first_body_line = 4;
        }
    }
    // 只取狀態列說有內容的那幾行，下面的空白列不要
    let count = (position.last_line + 1).saturating_sub(first_body_line) as usize;
    let lines: Vec<Line> = body.iter().take(count).map(|l| parse_line(l)).collect();
    Some(Page { header, lines, position, first_body_line })
}

/// 組合好的整篇文章：給介面直接顯示
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Article {
    pub header: Option<Header>,
    /// 第一則推文之前的內容（內文與 ※ 系統訊息）
    pub body: Vec<Line>,
    pub replies: Vec<Reply>,
    /// 文章檔名（M.1645588921.A.70E），從內文的「※ 文章網址」取得；舊快取沒有這欄
    #[serde(default)]
    pub pid: Option<String>,
}

/// 一則推文。kind：push（推）、boo（噓）、arrow（→）、reply（新格式留言）、
/// note（作者夾在推文之間的文字）、meta（夾在推文之間的 ※ 系統訊息，例如編輯紀錄）
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub kind: String,
    pub user: String,
    pub text: String,
    pub time: String,
    pub ip: Option<String>,
    pub floor: Option<u32>,
    pub removed: bool,
}

fn join(a: &str, b: &str) -> String {
    // 中文直接接；英數字之間補空白
    let gap = a.chars().last().is_some_and(|c| c.is_ascii_alphanumeric()) && b.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    if gap { format!("{a} {b}") } else { format!("{a}{b}") }
}

/// 把同一篇文章的各頁組合起來：依行號去掉頁與頁之間重疊的列；
/// 新格式留言的後續列接回前一則；舊格式中同一人、同一分鐘的「→」接回前一則（PTT 把長推文切成多列）。
pub fn assemble(pages: &[Page]) -> Article {
    let mut seen = std::collections::BTreeMap::new();
    let mut header = None;
    for p in pages {
        if header.is_none() {
            header = p.header.clone();
        }
        for (i, l) in p.lines.iter().enumerate() {
            seen.entry(p.first_body_line + i as u32).or_insert_with(|| l.clone());
        }
    }
    let mut body = Vec::new();
    let mut replies: Vec<Reply> = Vec::new();
    for (_, line) in seen {
        let plain = |kind: &str, text: String| Reply { kind: kind.into(), user: String::new(), text, time: String::new(), ip: None, floor: None, removed: false };
        match line {
            Line::Comment(Comment::Push { tag, user, text, ip, time }) => {
                if let Some(prev) = replies.last_mut() {
                    if tag == '→' && prev.user == user && prev.time == time && matches!(prev.kind.as_str(), "push" | "boo" | "arrow") {
                        prev.text = join(&prev.text, &text);
                        continue;
                    }
                }
                let kind = match tag {
                    '推' => "push",
                    '噓' => "boo",
                    _ => "arrow",
                };
                replies.push(Reply { kind: kind.into(), user, text, time, ip, floor: None, removed: false });
            }
            Line::Comment(Comment::Reply { user, text, time, floor, removed }) => {
                replies.push(Reply { kind: "reply".into(), user, text, time, ip: None, floor: Some(floor), removed });
            }
            Line::Comment(Comment::Continued { text }) => match replies.last_mut() {
                Some(prev) if prev.kind == "reply" => prev.text = join(&prev.text, &text),
                _ => replies.push(plain("note", text)),
            },
            Line::Meta(s) if !replies.is_empty() => replies.push(plain("meta", s)),
            Line::Body(s) if !replies.is_empty() => {
                if !s.trim().is_empty() {
                    replies.push(plain("note", s));
                }
            }
            other => body.push(other),
        }
    }
    // 內文結尾的空白列去掉
    while matches!(body.last(), Some(Line::Body(s)) if s.trim().is_empty()) {
        body.pop();
    }
    let pid = pid_of(&body);
    Article { header, body, replies, pid }
}

/// 內文裡最後一行「※ 文章網址」的檔名（轉錄文章裡可能還引了原文的網址，取最後一行才是這篇）
pub fn pid_of(body: &[Line]) -> Option<String> {
    body.iter().rev().find_map(|l| match l {
        Line::Meta(s) | Line::Body(s) if s.contains("文章網址") => crate::aid::pid_in(s),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_style_pushes() {
        assert_eq!(
            parse_line("推 abc123: 好文推推                                   1.2.3.4 12/10 19:05"),
            Line::Comment(Comment::Push { tag: '推', user: "abc123".into(), text: "好文推推".into(), ip: Some("1.2.3.4".into()), time: "12/10 19:05".into() })
        );
        assert_eq!(
            parse_line("噓 xyz: 不行喔                                                12/10"),
            Line::Comment(Comment::Push { tag: '噓', user: "xyz".into(), text: "不行喔".into(), ip: None, time: "12/10".into() })
        );
    }

    fn page(first_body_line: u32, lines: &[&str]) -> Page {
        Page {
            header: None,
            lines: lines.iter().map(|l| parse_line(l)).collect(),
            position: Position { page: 1, pages: 2, percent: 50, first_line: first_body_line, last_line: first_body_line + lines.len() as u32 - 1 },
            first_body_line,
        }
    }

    #[test]
    fn assemble_dedupes_overlapping_pages_and_joins_split_pushes() {
        let a = assemble(&[
            page(4, &["內文一", "內文二", "※ 發信站: 批踢踢實業坊(ptt.cc)", "推 abc: 這是很長的推文前半                      12/10 19:05"]),
            // 第二頁從第 6 行開始，與第一頁重疊兩行
            page(6, &["※ 發信站: 批踢踢實業坊(ptt.cc)", "推 abc: 這是很長的推文前半                      12/10 19:05",
                      "→ abc: 後半                                       12/10 19:05", "噓 xyz: 不同意                                     12/10 19:07",
                      "→ xyz: 另一分鐘的補充                             12/10 19:08"]),
        ]);
        assert_eq!(a.body.len(), 3);
        let r: Vec<(&str, &str)> = a.replies.iter().map(|r| (r.kind.as_str(), r.text.as_str())).collect();
        assert_eq!(r, vec![("push", "這是很長的推文前半後半"), ("boo", "不同意"), ("arrow", "另一分鐘的補充")]);
    }

    #[test]
    fn body_text_that_looks_like_a_reply_needs_the_floor_number() {
        assert!(matches!(parse_line("note: 會議在 12/10 19:05"), Line::Body(_)));
    }
}
