//! 桌面版進入點。`--demo`：不連線，用範例資料（Android 從函式庫的 android_main 進來，不用這個檔）
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn main() {
    pintt_ui::run_desktop(std::env::args().any(|a| a == "--demo"));
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn main() {}
