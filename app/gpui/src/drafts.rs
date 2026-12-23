//! 撰寫的草稿：邊打邊存在這台裝置（App 資料夾的 drafts.json），離開撰寫畫面、App 被關掉也不會不見。
//! 依「在哪裡寫」分開：發文（看板）、回文（看板＋標題）、寫信。送出成功就刪掉。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub to: String,
    pub title: String,
    pub body: String,
    /// 存的時間（Unix 秒）
    pub at: u64,
}

impl Saved {
    pub fn is_empty(&self) -> bool {
        self.to.trim().is_empty() && self.title.trim().is_empty() && self.body.trim().is_empty()
    }
}

fn path() -> Option<std::path::PathBuf> {
    crate::data_dir().map(|d| d.join("drafts.json"))
}

fn all() -> BTreeMap<String, Saved> {
    path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write(m: &BTreeMap<String, Saved>) {
    let Some(p) = path() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string(m)
        && std::fs::write(&tmp, json).is_ok()
    {
        let _ = std::fs::rename(&tmp, &p);
    }
}

pub fn get(key: &str) -> Option<Saved> {
    all().remove(key).filter(|s| !s.is_empty())
}

/// 存草稿（空的就刪掉）；最多留 30 份，舊的先丟
pub fn put(key: &str, mut s: Saved) {
    let mut m = all();
    if s.is_empty() {
        if m.remove(key).is_some() {
            write(&m);
        }
        return;
    }
    s.at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    m.insert(key.to_string(), s);
    while m.len() > 30 {
        let Some(oldest) = m.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| k.clone()) else { break };
        m.remove(&oldest);
    }
    write(&m);
}

pub fn remove(key: &str) {
    let mut m = all();
    if m.remove(key).is_some() {
        write(&m);
    }
}
