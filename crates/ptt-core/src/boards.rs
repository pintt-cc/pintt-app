//! 看板列表畫面（【看板列表】，「我的最愛」也是這個畫面）的解析。
//!
//! 每列的欄位位置（2026-12 在 PTT2 實測）：
//! ```text
//! 欄  0     游標「>」
//!     1-6   編號
//!     8-9   「ˇ」有未讀文章
//!     10-22 看板名稱
//!     23-26 類別（兩個中文字）
//!     28-29 看板種類符號：◎ 一般看板、Σ 群組…
//!     30-62 中文敘述
//!     63-66 人氣（空白＝很少人）
//!     67-   板主（太長時以「…」截斷）
//! ```

use crate::cols::{columns, slice};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardRow {
    pub number: u32,
    /// 看板名稱（英文）；我的最愛裡的目錄或分隔線不是看板，見 `is_board`
    pub name: String,
    pub class: String,
    /// 種類符號加中文敘述，原樣保留（例如「◎批踢踢兔新手服務中心」）
    pub title: String,
    pub unread: bool,
    /// 人氣：數字、「爆!」或空白
    pub popularity: String,
    pub moderators: String,
    pub cursor: bool,
}

impl BoardRow {
    /// 是看板（名稱只有英數、底線、連字號）；目錄、分隔線不是
    pub fn is_board(&self) -> bool {
        !self.name.is_empty() && self.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardListPage {
    /// 這是「我的最愛」（最下面一列寫著）
    pub favorites: bool,
    pub rows: Vec<BoardRow>,
}

/// 解析一列；不是看板列（標題、空白）就回 None
pub fn parse_row(line: &str) -> Option<BoardRow> {
    let c = columns(line);
    let number: u32 = slice(&c, 1, 7).parse().ok()?;
    let name = slice(&c, 10, 23);
    if name.is_empty() {
        return None;
    }
    Some(BoardRow {
        number,
        name,
        class: slice(&c, 23, 27),
        title: slice(&c, 28, 63),
        unread: slice(&c, 8, 10) == "ˇ",
        popularity: slice(&c, 63, 67),
        moderators: slice(&c, 67, 80),
        cursor: slice(&c, 0, 1) == ">",
    })
}

/// 解析整個畫面：第一列要是【看板列表】，第 3 列起到倒數第二列是看板
pub fn parse(lines: &[String]) -> Option<BoardListPage> {
    if !lines.first()?.contains("【看板列表】") {
        return None;
    }
    let favorites = lines.last().is_some_and(|l| l.contains("我的最愛"));
    let body = &lines[3.min(lines.len())..lines.len().saturating_sub(1)];
    Some(BoardListPage { favorites, rows: body.iter().filter_map(|l| parse_row(l)).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_screen() {
        let lines: Vec<String> =
            std::fs::read_to_string(format!("{}/tests/fixtures/screens/ptt2-favorites.txt", env!("CARGO_MANIFEST_DIR"))).unwrap().lines().map(String::from).collect();
        assert_eq!(lines.len(), 24);
        let p = parse(&lines).unwrap();
        assert!(p.favorites);
        assert_eq!(p.rows.len(), 9);
        let first = &p.rows[0];
        assert_eq!((first.number, first.name.as_str(), first.class.as_str(), first.unread, first.cursor), (1, "SYSOP", "嘰哩", true, true));
        assert_eq!((first.popularity.as_str(), first.moderators.as_str()), ("1", "站長"));
        assert_eq!(first.title, "◎批兔SYSOP(純圖/OP/無關灌水文刪)");
        let test = p.rows.iter().find(|r| r.name == "Test").unwrap();
        assert_eq!((test.class.as_str(), test.popularity.as_str(), test.moderators.as_str()), ("測試", "3", "ptt000001"));
        let suggest = p.rows.iter().find(|r| r.name == "PttSuggest").unwrap();
        assert!(!suggest.unread && suggest.popularity.is_empty());
        assert!(p.rows.iter().all(BoardRow::is_board));
        assert_eq!(p.rows.last().unwrap().title, "Σ[初　診]批踢踢兔看板連署、申請");
    }
}
