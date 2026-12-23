//! Android 專用：透過 JNI 呼叫 Activity（app/gpui/android 裡 GpuiInputActivity 的修正版）上的方法。
//! gpui-mobile 還沒有的功能放這裡：開網址（系統瀏覽器）、用 Android Keystore 加解密（儲存的密碼）。

use jni::objects::{JObject, JString};
use jni::{JNIEnv, JavaVM};

/// 在目前的執行緒取得 JNIEnv 與 Activity 後執行 `f`；Java 丟出例外時清掉、回傳 None（不讓 App 閃退）
fn with_activity<R>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<R>) -> Option<R> {
    let vm_ptr = gpui_mobile::android::jni::java_vm();
    let activity_ptr = gpui_mobile::android::jni::activity_as_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return None;
    }
    // SAFETY: 兩個指標都來自 android-activity，整個行程都有效（Activity 是 JNI 全域參照，不能刪）
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { JObject::from_raw(activity_ptr as jni::sys::jobject) };
    match f(&mut env, &activity) {
        Ok(r) => Some(r),
        Err(e) => {
            let _ = env.exception_clear();
            log::warn!("呼叫 Java 失敗：{e}");
            None
        }
    }
}

/// 用系統瀏覽器（或對應的 App，例如 YouTube）開網址
pub fn open_url(url: &str) -> bool {
    with_activity(|env, activity| {
        let s = env.new_string(url)?;
        env.call_method(activity, "pinttOpenUrl", "(Ljava/lang/String;)V", &[(&s).into()])?;
        Ok(())
    })
    .is_some()
}

/// 輕震一下（長按）：系統設定關掉觸覺回饋時不會震
pub fn haptic() {
    let _ = with_activity(|env, activity| {
        env.call_method(activity, "pinttHaptic", "()V", &[])?;
        Ok(())
    });
}

/// 系統通知（追蹤的文章有新推文）：點了打開 App
pub fn notify(title: &str, text: &str) {
    let _ = with_activity(|env, activity| {
        let t = env.new_string(title)?;
        let x = env.new_string(text)?;
        env.call_method(activity, "pinttNotify", "(Ljava/lang/String;Ljava/lang/String;)V", &[(&t).into(), (&x).into()])?;
        Ok(())
    });
}

/// Android 13 以上要先問使用者能不能發通知（第一次追蹤文章時）
pub fn ask_notify_permission() {
    let _ = with_activity(|env, activity| {
        env.call_method(activity, "pinttAskNotify", "()V", &[])?;
        Ok(())
    });
}

/// 呼叫 `String method(String)`；Java 回傳 null 時是 None
fn call_string(method: &str, arg: &str) -> Option<String> {
    with_activity(|env, activity| {
        let s = env.new_string(arg)?;
        let r = env.call_method(activity, method, "(Ljava/lang/String;)Ljava/lang/String;", &[(&s).into()])?.l()?;
        if r.is_null() {
            return Ok(None);
        }
        let js = JString::from(r);
        let out: String = env.get_string(&js)?.into();
        Ok(Some(out))
    })
    .flatten()
}

/// 用 Android Keystore 裡的金鑰加密（AES-GCM），回傳可以存檔的字串
pub fn seal(plain: &str) -> Option<String> {
    call_string("pinttSeal", plain)
}

/// [`seal`] 的反向
pub fn unseal(sealed: &str) -> Option<String> {
    call_string("pinttUnseal", sealed)
}

/// 重新開一個乾淨的 App（見 android_main）：叫 Activity 啟動在另一個程序的 PinttPhoenix，
/// 由它結束這個程序、再打開 App。用新的 Activity（gpui-mobile 記的是舊的）
pub fn relaunch(app: &android_activity::AndroidApp) {
    let (vm_ptr, activity_ptr) = (app.vm_as_ptr(), app.activity_as_ptr());
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return;
    }
    // SAFETY: 兩個指標都來自 android-activity，在這個 Activity 存在期間有效
    let Ok(vm) = (unsafe { JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }) else { return };
    let Ok(mut env) = vm.attach_current_thread() else { return };
    let activity = unsafe { JObject::from_raw(activity_ptr as jni::sys::jobject) };
    if env.call_method(&activity, "pinttRelaunch", "()V", &[]).is_err() {
        let _ = env.exception_clear();
    }
}
