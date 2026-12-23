# accesskit_android 0.7.5（PinTT 修正版）

取自 crates.io 的 accesskit_android 0.7.5（MIT OR Apache-2.0，AccessKit Authors），
由 `app/gpui/Cargo.toml` 的 `[patch.crates-io]` 替換原版。只改了 `src/event.rs` 的 `send_completed_event`：

- 送出無障礙事件前先確認 `AccessibilityManager.isEnabled()`。事件是先排進佇列、之後才在 UI 執行緒送出；
  中間無障礙服務剛好全部離開時，Android 會丟出 IllegalStateException（"Accessibility off"），
  原版 `unwrap()` 讓整個 App 閃退（2026-12-14 使用者手機上點輸入框就閃退，閃退記錄指到 event.rs:64）。
  Flutter 原版（這段程式的來源）送出前也有同樣的檢查。
- 萬一 Java 還是丟出例外：清掉例外、丟棄這個事件，不讓 App 閃退。

上游已修（AccessKit PR #803，2026-09-19 合併，accesskit_android 0.9.0 起）。gpui-mobile 固定在 0.7.5，
因為 0.9 需要 accesskit 0.25，而 gpui-pre 0.3.12 用 0.24；gpui-mobile 升到 0.9 以上之後，
刪掉這個資料夾與 `[patch.crates-io]`。
