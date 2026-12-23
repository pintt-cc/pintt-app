//! 閃退記錄：App 意外關閉時把原因寫進 App 資料夾的 crash.txt，下次打開時顯示在最上面，可以複製回報。
//!
//! - Rust 的 panic：這裡的 panic hook（接在原本的 hook 前面，原本的照樣寫 logcat）
//! - Android 的 Java 例外：GpuiInputActivity 的未捕捉例外處理器寫同一個檔案
//!
//! 只記錄錯誤本身與發生位置，不含輸入的內容、帳號或密碼。

use std::path::PathBuf;

const FILE: &str = "crash.txt";
/// 記錄最多保留的長度（堆疊很長時截斷）
const MAX: usize = 12_000;

fn path() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join(FILE))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 安裝 panic hook。要在 App 的資料夾位置確定之後呼叫
pub fn install() {
    crate::telemetry::init();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(p) = path() {
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "（沒有訊息）".into());
            let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let thread = std::thread::current().name().unwrap_or("?").to_string();
            let bt = std::backtrace::Backtrace::force_capture();
            let mut text = format!(
                "PinTT {} 閃退（Rust，執行緒 {thread}）\n系統：{}\n時間：{}\n{msg}\n位置：{at}\n\n{bt}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                now()
            );
            text.truncate(text.floor_char_boundary(MAX));
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            crate::telemetry::log("PANIC", "crash", format!("{msg} at {at}"));
            std::thread::sleep(std::time::Duration::from_millis(120));
            let _ = std::fs::write(&p, text);
        }
        prev(info);
    }));
}

/// 上次的閃退記錄（還沒清掉的話）
pub fn last() -> Option<String> {
    let text = std::fs::read_to_string(path()?).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// 使用者看過了：刪掉記錄
pub fn clear() {
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}
