//! ptt-core：PTT 客戶端核心。連線、終端機畫面、畫面辨識，不含任何介面與品牌。
//!
//! - `term`：把 PTT 送來的位元組變成 80×24 的畫面
//! - `list`、`boards`、`mail`、`article`：文章列表、看板列表（含我的最愛）、信件列表、文章畫面的解析
//! - `rules_update`：線上更新畫面辨識規則（Ed25519 簽章驗證）
//! - `screen`：依規則檔判斷目前在哪個畫面、有什麼提示
//! - `session`（功能 `session`）：登入、進看板、讀文章
//! - `ssh`（功能 `ssh`）：SSH 連線與主機金鑰比對
//! - `store`（功能 `store`）：本機快取
//! - `web`：讀 www.ptt.cc 網頁版（解析；抓取要功能 `web`）

pub mod aid;
pub mod article;
pub mod boards;
pub mod cols;
pub mod list;
pub mod rich;
pub mod mail;
pub mod rules_update;
pub mod screen;
pub mod term;
pub mod web;

/// 網頁版與圖片下載用的 HTTP 函式庫（App 跟著用同一版）
#[cfg(feature = "web")]
pub use reqwest;

#[cfg(feature = "session")]
pub mod session;

#[cfg(feature = "ssh")]
pub mod ssh;

#[cfg(feature = "ssh")]
pub mod ws;

#[cfg(feature = "store")]
pub mod store;
