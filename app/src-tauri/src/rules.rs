//! 畫面辨識規則：啟動時用上次下載並驗證過的（每次啟動都重新驗簽），沒有就用內建的；
//! 之後每 6 小時到 brand.json 的 rulesUrl 檢查新版（同一網址加 .sig 是簽章）。
//! 任何一步失敗都繼續用目前的規則。brand.json 沒有設 rulesUrl 或 rulesPublicKey 就不做線上更新。

use crate::brand::BRAND;
use crate::{err, now, AppState};
use ptt_core::rules_update;
use ptt_core::screen::Rules;
use ptt_core::store::Store;
use std::time::Duration;
use tauri::Manager;

const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// 目前用的規則從哪裡來，給設定頁顯示
#[derive(Clone, serde::Serialize)]
pub struct RulesInfo {
    pub version: u32,
    /// builtin：App 內建；downloaded：線上下載並驗證過
    pub source: &'static str,
    /// 最近一次線上檢查的結果（沒有檢查過是空的）
    pub last_check: String,
}

/// 啟動時的規則：驗證過的快取，否則內建
pub fn initial(store: &Store) -> (Rules, RulesInfo) {
    let builtin = Rules::builtin();
    if let Ok(Some((toml, sig, _))) = store.rules() {
        if let Ok(r) = rules_update::verify(toml.as_bytes(), &sig, &BRAND.rules_public_key, builtin.version) {
            let info = RulesInfo { version: r.version, source: "downloaded", last_check: String::new() };
            return (r, info);
        }
    }
    let info = RulesInfo { version: builtin.version, source: "builtin", last_check: String::new() };
    (builtin, info)
}

/// 背景定期檢查（不碰 PTT，只連規則檔網址）
pub fn spawn_updates(app: tauri::AppHandle) {
    if BRAND.rules_url.is_empty() || BRAND.rules_public_key.is_empty() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        loop {
            let state = app.state::<AppState>();
            let result = match check(&state).await {
                Ok(v) => format!("已是最新（第 {v} 版）"),
                Err(e) => format!("沒有更新：{e}"),
            };
            if let Ok(mut info) = state.rules_info.lock() {
                info.last_check = result;
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// 下載、驗證；版本不低於目前的才採用並存起來。回傳目前的版本
async fn check(state: &AppState) -> Result<u32, crate::AppError> {
    let toml = state.web.fetch_text(&BRAND.rules_url).await.map_err(err)?;
    let sig = state.web.fetch_text(&format!("{}.sig", BRAND.rules_url)).await.map_err(err)?;
    let have = state.rules.lock().map_err(err)?.version;
    let rules = rules_update::verify(toml.as_bytes(), &sig, &BRAND.rules_public_key, have).map_err(err)?;
    let version = rules.version;
    state.store.lock().map_err(err)?.put_rules(&toml, &sig, now()).map_err(err)?;
    *state.rules.lock().map_err(err)? = rules;
    if let Ok(mut info) = state.rules_info.lock() {
        info.version = version;
        info.source = "downloaded";
    }
    Ok(version)
}
