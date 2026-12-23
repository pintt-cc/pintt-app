//! 瀏覽記錄與收藏文章：存在這台裝置（App 資料夾的 history.json、bookmarks.json），不用登入也能用。
//!
//! - 瀏覽記錄：打開過的文章，最近的在前面，同一篇只留最近一次，最多 500 篇
//! - 收藏文章：文章頁右上角的「收藏」，可以再按一次取消
//!
//! 文章用「看板 + 文章檔名（M.1765300000.A.1B2）」認；登入時用文章代碼開，網頁版用檔名開。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 瀏覽記錄最多幾篇
const HISTORY_MAX: usize = 500;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub board: String,
    /// 文章檔名（M.1765300000.A.1B2）
    pub pid: String,
    pub title: String,
    pub author: String,
    /// 看的時間或收藏的時間（Unix 秒）
    pub at: u64,
    /// 追蹤的文章：上次看的時候有幾則推文、最近一次檢查有幾則
    #[serde(default)]
    pub seen: u32,
    #[serde(default)]
    pub latest: u32,
}

impl Entry {
    /// 追蹤的文章：還沒看的新推文
    pub fn unseen(&self) -> u32 {
        self.latest.saturating_sub(self.seen)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    History,
    Bookmarks,
    /// 追蹤推文的文章（App 開著時定時檢查有沒有新推文）
    Tracking,
}

impl Kind {
    fn file(self) -> &'static str {
        match self {
            Kind::History => "history.json",
            Kind::Bookmarks => "bookmarks.json",
            Kind::Tracking => "tracking.json",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::History => "瀏覽記錄",
            Kind::Bookmarks => "收藏文章",
            Kind::Tracking => "追蹤的文章",
        }
    }
}

fn path(kind: Kind) -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join(kind.file()))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 清單，最近的在前面
pub fn list(kind: Kind) -> Vec<Entry> {
    path(kind).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

thread_local! {
    /// 看過的文章（看板列表標示用，每一列都要查，不能每次讀檔）：「板|檔名」與「板|作者|標題」
    static SEEN: std::cell::RefCell<Option<std::collections::HashSet<String>>> = const { std::cell::RefCell::new(None) };
    /// 追蹤文章的新推文總數（底部「我的」紅點每格都會查，快取在記憶體避免每格讀檔）
    static UNSEEN: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// 「我的」分頁三格統計卡快取：（收藏數, 追蹤數, 瀏覽數）
    static COUNTS: std::cell::Cell<Option<(usize, usize, usize)>> = const { std::cell::Cell::new(None) };
}

fn seen_keys(e: &Entry) -> [String; 2] {
    let b = e.board.to_ascii_lowercase();
    [format!("{b}|{}", e.pid), format!("{b}|{}|{}", e.author, e.title)]
}

/// 看過這篇沒有：網頁版列表有檔名用檔名；登入時的列表沒有檔名，用作者＋標題
pub fn seen(board: &str, pid: Option<&str>, author: &str, title: &str) -> bool {
    SEEN.with(|c| {
        let mut c = c.borrow_mut();
        let set = c.get_or_insert_with(|| list(Kind::History).iter().flat_map(seen_keys).collect());
        let b = board.to_ascii_lowercase();
        match pid {
            Some(p) => set.contains(&format!("{b}|{p}")),
            None => set.contains(&format!("{b}|{author}|{title}")),
        }
    })
}

fn write(kind: Kind, v: &[Entry]) {
    if kind == Kind::History {
        SEEN.with(|c| *c.borrow_mut() = None);
    } else if kind == Kind::Tracking {
        UNSEEN.with(|c| c.set(Some(v.iter().map(Entry::unseen).sum())));
    }
    COUNTS.with(|c| c.set(None));
    let Some(p) = path(kind) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(json) = serde_json::to_string(v) else { return };
    // 先寫暫存檔再改名：寫到一半當掉也不會把清單弄壞
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn same(a: &Entry, board: &str, pid: &str) -> bool {
    a.pid == pid && a.board.eq_ignore_ascii_case(board)
}

/// 記下看了這篇（同一篇移到最前面；無痕模式開啟時略過）
pub fn visit(board: &str, pid: &str, title: &str, author: &str) {
    if board.is_empty() || pid.is_empty() || crate::settings::get().incognito {
        return;
    }
    let mut v = list(Kind::History);
    v.retain(|e| !same(e, board, pid));
    v.insert(0, Entry { board: board.into(), pid: pid.into(), title: title.into(), author: author.into(), at: now(), seen: 0, latest: 0 });
    v.truncate(HISTORY_MAX);
    write(Kind::History, &v);
}

pub fn is_bookmarked(board: &str, pid: &str) -> bool {
    list(Kind::Bookmarks).iter().any(|e| same(e, board, pid))
}

/// 收藏或取消收藏；回傳現在是否已收藏
pub fn toggle_bookmark(board: &str, pid: &str, title: &str, author: &str) -> bool {
    let mut v = list(Kind::Bookmarks);
    if v.iter().any(|e| same(e, board, pid)) {
        v.retain(|e| !same(e, board, pid));
        write(Kind::Bookmarks, &v);
        false
    } else {
        v.insert(0, Entry { board: board.into(), pid: pid.into(), title: title.into(), author: author.into(), at: now(), seen: 0, latest: 0 });
        write(Kind::Bookmarks, &v);
        true
    }
}

/// 最多追蹤幾篇（每篇都要定時去讀）
pub const TRACK_MAX: usize = 30;

pub fn is_tracked(board: &str, pid: &str) -> bool {
    list(Kind::Tracking).iter().any(|e| same(e, board, pid))
}

/// 追蹤或取消；`replies`：現在有幾則推文（之後多出來的才算新的）。回傳現在是否追蹤中；滿了回傳 Err
pub fn toggle_track(board: &str, pid: &str, title: &str, author: &str, replies: u32) -> Result<bool, String> {
    let mut v = list(Kind::Tracking);
    if v.iter().any(|e| same(e, board, pid)) {
        v.retain(|e| !same(e, board, pid));
        write(Kind::Tracking, &v);
        return Ok(false);
    }
    if v.len() >= TRACK_MAX {
        return Err(format!("最多追蹤 {TRACK_MAX} 篇，先取消幾篇"));
    }
    v.insert(0, Entry { board: board.into(), pid: pid.into(), title: title.into(), author: author.into(), at: now(), seen: replies, latest: replies });
    write(Kind::Tracking, &v);
    Ok(true)
}

/// 看了追蹤的文章（現在有 `replies` 則）：新推文歸零
pub fn track_seen(board: &str, pid: &str, replies: u32) {
    let mut v = list(Kind::Tracking);
    let mut changed = false;
    for e in v.iter_mut().filter(|e| same(e, board, pid)) {
        e.seen = replies;
        e.latest = e.latest.max(replies);
        changed = true;
    }
    if changed {
        write(Kind::Tracking, &v);
    }
}

/// 檢查到的推文數
pub fn track_update(board: &str, pid: &str, replies: u32) {
    let mut v = list(Kind::Tracking);
    let mut changed = false;
    for e in v.iter_mut().filter(|e| same(e, board, pid) && e.latest != replies) {
        e.latest = replies;
        changed = true;
    }
    if changed {
        write(Kind::Tracking, &v);
    }
}

/// （收藏數, 追蹤數, 瀏覽數）：供「我的」分頁頂部統計卡使用，快取於記憶體
pub fn counts() -> (usize, usize, usize) {
    COUNTS.with(|c| {
        if let Some(v) = c.get() {
            return v;
        }
        let v = (list(Kind::Bookmarks).len(), list(Kind::Tracking).len(), list(Kind::History).len());
        c.set(Some(v));
        v
    })
}

/// 所有追蹤的文章加起來的新推文（已快取於記憶體，避免每格渲染讀磁碟）
pub fn unseen_total() -> u32 {
    UNSEEN.with(|c| {
        if let Some(n) = c.get() {
            return n;
        }
        let n = list(Kind::Tracking).iter().map(Entry::unseen).sum();
        c.set(Some(n));
        n
    })
}

/// 從清單拿掉一篇
pub fn remove(kind: Kind, board: &str, pid: &str) {
    let mut v = list(kind);
    v.retain(|e| !same(e, board, pid));
    write(kind, &v);
}

/// 清空（瀏覽記錄）
pub fn clear(kind: Kind) {
    write(kind, &[]);
}

/// 「12-14 Mon 02:41」：清單上顯示的時間（台灣時間）
pub fn when(at: u64) -> String {
    // 台灣 UTC+8，沒有日光節約
    let t = at as i64 + 8 * 3600;
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // 1970-01-01 之後的天數 → 年月日（Howard Hinnant 的演算法）
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    const WEEK: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    format!("{m:02}-{d:02} {} {:02}:{:02}", WEEK[days.rem_euclid(7) as usize], secs / 3600, secs % 3600 / 60)
}
