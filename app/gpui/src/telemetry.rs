//! 效能量測的接口。這個公開版本沒有接任何回報工具：下面的函式都是空的，App 不會因此對外連線。
//!
//! 畫面在這幾個時間點呼叫這裡；想接自己的量測工具（每秒幾格、哪一格畫太久）時，改這個檔就好。

use std::time::Duration;

/// App 啟動時呼叫一次
pub fn init() {}

/// 記一筆事件（例如閃退原因）
pub fn log(_level: &str, _tag: &str, _msg: impl Into<String>) {}

/// 某個畫面這一格花了多少 CPU 時間、重建了幾列
pub fn record_render_work(_screen: &'static str, _cpu: Duration, _rows: u32, _detail: Option<String>) {}

/// 每畫一格呼叫一次
pub fn on_paint_frame(_screen: &'static str) {}
