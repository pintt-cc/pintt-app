//! 最後看到哪裡（看板、文章）：App 被系統收掉、意外重開時，自動登入後直接回到這裡，不是停在主選單。
//! 存在 App 資料夾的 spot.json；超過 30 分鐘就不接（那時候使用者多半是重新打開 App，不是被打斷）。

use serde::{Deserialize, Serialize};

/// 多久以內的才接回去（秒）
pub const RESUME_WITHIN: u64 = 30 * 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    /// 登入的站台；網頁版（不登入）是 None
    pub site: Option<String>,
    pub board: String,
    /// 正在看的文章（文章檔名）與標題；只在看板列表是 None
    pub pid: Option<String>,
    #[serde(default)]
    pub title: String,
    pub at: u64,
}

fn path() -> Option<std::path::PathBuf> {
    crate::data_dir().map(|d| d.join("spot.json"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn save(site: Option<&str>, board: &str, pid: Option<&str>, title: &str) {
    let Some(p) = path() else { return };
    if board.is_empty() {
        return;
    }
    let s = Spot { site: site.map(str::to_string), board: board.to_string(), pid: pid.map(str::to_string), title: title.to_string(), at: now() };
    if let Ok(json) = serde_json::to_string(&s) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

pub fn clear() {
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}

/// 30 分鐘內的；用過就刪（只接回一次）
pub fn take_recent() -> Option<Spot> {
    let p = path()?;
    let s: Spot = serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
    let _ = std::fs::remove_file(&p);
    (now().saturating_sub(s.at) <= RESUME_WITHIN).then_some(s)
}
