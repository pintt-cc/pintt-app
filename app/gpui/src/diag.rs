//! 診斷記錄：App 意外重開、PTT 畫面跟預期不同這類「事後很難重現」的事，記在這台裝置（App 資料夾的 diag.log），
//! 使用者可以從「設定 → 關於 → 診斷記錄」複製給開發者。
//!
//! - 只記事件、錯誤與出錯當下的 PTT 畫面文字；不記密碼、不記輸入的內容
//! - 最多留約 300 行（超過就丟最舊的）

use std::io::Write;

const MAX_LINES: usize = 300;

fn path() -> Option<std::path::PathBuf> {
    crate::data_dir().map(|d| d.join("diag.log"))
}

fn now_text() -> String {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    crate::library::when(at)
}

/// 記一筆（可以多行）
pub fn log(event: &str) {
    let Some(p) = path() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "[{}] {}", now_text(), event.trim_end());
    }
    trim(&p);
}

fn trim(p: &std::path::Path) {
    let Ok(s) = std::fs::read_to_string(p) else { return };
    let lines: Vec<&str> = s.lines().collect();
    if lines.len() > MAX_LINES * 2 {
        let keep = lines[lines.len() - MAX_LINES..].join("\n") + "\n";
        let _ = std::fs::write(p, keep);
    }
}

/// 全部（給「複製診斷記錄」）
pub fn read() -> String {
    path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default()
}

pub fn clear() {
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}

/// PTT 畫面 → 純文字（去掉每行尾端空白、尾端空行）
pub fn screen_text(v: &ptt_service::TermView) -> String {
    let mut lines: Vec<String> = v.rows.iter().map(|r| r.iter().map(|c| c.c).collect::<String>().trim_end().to_string()).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}
