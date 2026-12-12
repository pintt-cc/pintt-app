//! 品牌設定：名稱、ID、網址、User-Agent、功能開關都來自 brand/brand.json（唯一來源）。
//! 下游專案換品牌或關掉功能時只改那個檔案，不改這裡的程式。

use serde::Deserialize;
use std::sync::LazyLock;

// 網址、規則檔等欄位給之後的功能用（PinTT API、規則檔更新）
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Brand {
    pub name: String,
    pub identifier: String,
    pub website: String,
    /// 讀 www.ptt.cc 時照實標示的 User-Agent
    pub user_agent: String,
    /// 系統鑰匙圈裡的服務名稱
    pub keyring_service: String,
    pub pintt_api: String,
    /// PinTT API 的公開識別碼（打包在 App 裡、視同公開，只能讀公開資料）
    pub pintt_client_id: String,
    pub rules_url: String,
    pub rules_public_key: String,
    pub features: Features,
}

/// 可以整組關掉的功能；介面與這裡的指令都會檢查
#[allow(dead_code)]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Features {
    /// 不登入、讀 www.ptt.cc
    pub web: bool,
    pub push: bool,
    /// 發文（之後也包含回文、寄信）
    pub post: bool,
    /// 終端機模式（看畫面與按鍵）
    pub terminal: bool,
    /// PinTT 會員功能（已刪除文章、備份圖片）
    pub pintt_member: bool,
}

pub static BRAND: LazyLock<Brand> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../brand/brand.json")).expect("brand/brand.json 格式錯誤"));

impl Brand {
    /// 功能被關掉時回錯誤（介面本來就不會顯示入口，這裡是第二道檢查）
    pub fn require(&self, enabled: bool) -> Result<(), String> {
        if enabled { Ok(()) } else { Err(format!("{} 沒有提供這個功能", self.name)) }
    }
}
