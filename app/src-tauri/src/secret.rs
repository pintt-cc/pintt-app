//! 「記住密碼」存在哪裡：
//! - 桌面版：系統鑰匙圈（macOS 鑰匙圈、Windows 認證管理員、Linux Secret Service），用 keyring 套件
//! - Android：Android Keystore 加密後存在 App 私有的空間（app/android/SecretPlugin.kt）
//! - 其他平台（iOS 還沒做）：不提供，介面上也不顯示「記住密碼」
//!
//! 密碼只存在這台裝置上，不經過任何伺服器。

use crate::brand::BRAND;
use tauri::{AppHandle, Runtime};

/// 這個平台能不能記住密碼
pub const AVAILABLE: bool = cfg!(any(desktop, target_os = "android"));

#[cfg(desktop)]
fn entry(key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(&BRAND.keyring_service, key).map_err(|e| e.to_string())
}

#[cfg(desktop)]
pub fn get<R: Runtime>(_app: &AppHandle<R>, key: &str) -> Option<String> {
    entry(key).ok()?.get_password().ok()
}

#[cfg(desktop)]
pub fn set<R: Runtime>(_app: &AppHandle<R>, key: &str, value: &str) -> Result<(), String> {
    entry(key)?.set_password(value).map_err(|e| e.to_string())
}

#[cfg(desktop)]
pub fn delete<R: Runtime>(_app: &AppHandle<R>, key: &str) {
    if let Ok(e) = entry(key) {
        let _ = e.delete_credential();
    }
}

/// 外掛：Android 上把 Kotlin 那邊的 SecretPlugin 接進來；其他平台什麼都不做
pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("secret")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                // 套件名稱跟著品牌設定（Kotlin 檔建置時會換成同一個套件）
                let package: &'static str = Box::leak(BRAND.identifier.clone().into_boxed_str());
                let handle = _api.register_android_plugin(package, "SecretPlugin")?;
                _app.manage(android::Plugin(handle));
            }
            Ok(())
        })
        .build()
}

#[cfg(target_os = "android")]
mod android {
    pub struct Plugin<R: tauri::Runtime>(pub tauri::plugin::PluginHandle<R>);
}

#[cfg(target_os = "android")]
#[derive(serde::Deserialize)]
struct Got {
    value: Option<String>,
}

#[cfg(target_os = "android")]
fn plugin<R: Runtime>(app: &AppHandle<R>) -> Option<tauri::State<'_, android::Plugin<R>>> {
    use tauri::Manager;
    app.try_state::<android::Plugin<R>>()
}

#[cfg(target_os = "android")]
pub fn get<R: Runtime>(app: &AppHandle<R>, key: &str) -> Option<String> {
    let got: Got = plugin(app)?.0.run_mobile_plugin("get", serde_json::json!({ "key": key })).ok()?;
    got.value
}

#[cfg(target_os = "android")]
pub fn set<R: Runtime>(app: &AppHandle<R>, key: &str, value: &str) -> Result<(), String> {
    let p = plugin(app).ok_or("Android Keystore 外掛沒有載入")?;
    p.0.run_mobile_plugin::<serde_json::Value>("set", serde_json::json!({ "key": key, "value": value })).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(target_os = "android")]
pub fn delete<R: Runtime>(app: &AppHandle<R>, key: &str) {
    if let Some(p) = plugin(app) {
        let _ = p.0.run_mobile_plugin::<serde_json::Value>("delete", serde_json::json!({ "key": key }));
    }
}

#[cfg(not(any(desktop, target_os = "android")))]
pub fn get<R: Runtime>(_app: &AppHandle<R>, _key: &str) -> Option<String> {
    None
}

#[cfg(not(any(desktop, target_os = "android")))]
pub fn set<R: Runtime>(_app: &AppHandle<R>, _key: &str, _value: &str) -> Result<(), String> {
    Err("這個平台還不能記住密碼".into())
}

#[cfg(not(any(desktop, target_os = "android")))]
pub fn delete<R: Runtime>(_app: &AppHandle<R>, _key: &str) {}

/// 除錯版 Android 的自我測試：存、讀、刪一次，結果寫在 App 資料夾的 secret-selftest.txt
/// （scripts/app-android.sh 用 adb run-as 讀出來）。正式版不會編進去
#[cfg(all(debug_assertions, target_os = "android"))]
pub fn self_test<R: Runtime>(app: AppHandle<R>, dir: std::path::PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let key = "self-test";
        let value = "測試 ok 123";
        let result = (|| {
            set(&app, key, value)?;
            if get(&app, key).as_deref() != Some(value) {
                return Err("讀回來的內容不同".to_string());
            }
            delete(&app, key);
            if get(&app, key).is_some() {
                return Err("刪除後還讀得到".to_string());
            }
            Ok(())
        })();
        let text = match result {
            Ok(()) => "ok".to_string(),
            Err(e) => format!("失敗：{e}"),
        };
        let _ = std::fs::write(dir.join("secret-selftest.txt"), text);
    });
}
