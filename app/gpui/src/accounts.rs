//! 儲存的帳號（可以多組）：帳號清單在 App 資料夾的 accounts.json，密碼不以明文存檔。
//!
//! - Android：用 Android Keystore 裡的金鑰加密（金鑰在系統的安全硬體裡，連 App 自己都拿不到原始金鑰），
//!   加密後的字串存在清單裡；換手機或清除資料後就解不開，要重新輸入
//! - 桌面：存在系統的憑證管理（Windows 認證管理員、macOS 鑰匙圈），清單裡不放密碼
//!
//! 清單依最近使用排序：第一個是打開 App 時自動登入的帳號（有存密碼的話）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Account {
    pub site: String,
    pub user: String,
    /// Android：Keystore 加密後的密碼
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<String>,
    /// 最近一次登入（Unix 秒）
    #[serde(default)]
    pub last_used: u64,
    /// 是否記住「踢掉其他重複登入的連線」
    #[serde(default)]
    pub kick: bool,
}

impl Account {
    /// 「帳號 @ 站台」
    pub fn label(&self) -> String {
        format!("{} @ {}", self.user, self.site)
    }
}

fn path() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join("accounts.json"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 儲存的帳號，最近用的在前面
pub fn list() -> Vec<Account> {
    let mut v: Vec<Account> = path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v.sort_by(|a, b| b.last_used.cmp(&a.last_used));
    v
}

fn write(v: &[Account]) -> Result<(), String> {
    let p = path().ok_or("找不到 App 資料夾")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    // 先寫暫存檔再改名：寫到一半當掉也不會把清單弄壞
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn entry(site: &str, user: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("PinTT", &format!("{site}/{user}")).map_err(|e| e.to_string())
}

/// 記住帳號（`pass` 為 None 時只記帳號）；同一站台、同一帳號覆蓋舊的
pub fn save(site: &str, user: &str, pass: Option<&str>, kick: bool) -> Result<(), String> {
    let mut v = list();
    let old = v.iter().position(|a| a.site == site && a.user.eq_ignore_ascii_case(user)).map(|i| v.remove(i));
    #[allow(unused_mut)]
    let mut sealed = old.and_then(|a| a.sealed);
    if let Some(pass) = pass {
        #[cfg(target_os = "android")]
        {
            sealed = Some(crate::android::seal(pass).ok_or("系統無法加密密碼")?);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            entry(site, user)?.set_password(pass).map_err(|e| e.to_string())?;
        }
        #[cfg(target_os = "ios")]
        let _ = pass;
    }
    v.insert(0, Account { site: site.into(), user: user.into(), sealed, last_used: now(), kick });
    write(&v)
}

/// 忘記這個帳號（連同密碼）
pub fn remove(site: &str, user: &str) -> Result<(), String> {
    let mut v = list();
    v.retain(|a| !(a.site == site && a.user.eq_ignore_ascii_case(user)));
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Ok(e) = entry(site, user) {
        let _ = e.delete_credential();
    }
    write(&v)
}

/// 儲存的密碼（沒存、或解不開時是 None）
pub fn password(a: &Account) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        a.sealed.as_deref().and_then(crate::android::unseal)
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        entry(&a.site, &a.user).ok()?.get_password().ok()
    }
    #[cfg(target_os = "ios")]
    {
        let _ = a;
        None
    }
}
