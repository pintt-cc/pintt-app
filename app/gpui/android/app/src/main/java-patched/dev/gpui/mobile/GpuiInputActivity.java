// PinTT 的修正版，取自 gpui-mobile（https://github.com/itsbalamurali/gpui-mobile，commit 391d8b5，
// Apache-2.0）的 src/android/java/dev/gpui/mobile/GpuiInputActivity.java。改動：
// 1. 第一次顯示鍵盤時，等輸入代理接上視窗後再要求鍵盤，並明確要求（見 gpuiShowKeyboard）
// 2. 閃退記錄：未捕捉的 Java 例外寫進 App 資料夾的 crash.txt（Rust 端 crash.rs 下次打開時顯示）
// 3. pinttOpenUrl：開網址（gpui-mobile 的 open_url 在 Android 上還沒實作）
// 4. pinttSeal／pinttUnseal：用 Android Keystore 的金鑰加解密（儲存的密碼，見 Rust 端 accounts.rs）
// 5. pinttRelaunch：重新開一個乾淨的 App（見 PinttPhoenix.java）
// 6. pinttHaptic：長按時輕震一下（依系統的觸覺回饋設定）
// 7. pinttNotify／pinttAskNotify：系統通知（追蹤的文章有新推文）與 Android 13 的通知權限
// 8. 生命週期寫進 diag.log（App 意外重開時查原因：被系統收掉、被關閉、還是設定變更）
// 上游修好 1、3 之後，其餘改成另外一個小檔案，這個檔與 app/build.gradle.kts 的排除一起拿掉。
package dev.gpui.mobile;

import android.app.NativeActivity;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.TextWatcher;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputConnectionWrapper;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;

/** NativeActivity with a UI-thread InputConnection for multistage IMEs. */
public class GpuiInputActivity extends NativeActivity {
    private InputProxy input;

    /**
     * Tells Rust whether an accessibility client (a screen reader, or UiAutomation, which
     * is what {@code uiautomator dump} and Appium use) is connected. AccessKit's Android
     * adapter never learns that one left, and GPUI rebuilds its whole accessibility tree on
     * every frame until told otherwise, so Rust stops building it when this says false.
     * AccessibilityManager's enabled state is true while a service or UiAutomation is bound.
     */
    private final AccessibilityManager.AccessibilityStateChangeListener a11yListener =
            enabled -> nativeA11yClients(enabled);

    @Override protected void onCreate(Bundle state) {
        // NativeActivity's dlopen alone does not register JNI native methods.
        try {
            String library = getPackageManager().getActivityInfo(getComponentName(),
                    PackageManager.GET_META_DATA).metaData.getString("android.app.lib_name");
            if (library != null) System.loadLibrary(library);
        } catch (PackageManager.NameNotFoundException error) {
            throw new IllegalStateException(error);
        }
        super.onCreate(state);
        recordCrashes();
        diag("Activity 建立（" + (state != null ? "系統還原" : "新開") + "）");
        AccessibilityManager manager = (AccessibilityManager) getSystemService(ACCESSIBILITY_SERVICE);
        if (manager != null) manager.addAccessibilityStateChangeListener(a11yListener);
    }

    @Override public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_BACKGROUND) diag("系統要求釋放記憶體（level " + level + "）");
    }

    /** 診斷記錄：一行，格式同 Rust 端（diag.rs） */
    private void diag(String event) {
        try (java.io.FileWriter w = new java.io.FileWriter(new java.io.File(getFilesDir(), "diag.log"), true)) {
            String at = new java.text.SimpleDateFormat("MM-dd EEE HH:mm", java.util.Locale.US).format(new java.util.Date());
            w.write("[" + at + "] " + event + "\n");
        } catch (java.io.IOException e) {
            // 記不了就算了
        }
    }

    /** 未捕捉的例外寫進 crash.txt（只有錯誤與堆疊，不含輸入內容），再交給原本的處理器結束 App */
    private void recordCrashes() {
        final Thread.UncaughtExceptionHandler previous = Thread.getDefaultUncaughtExceptionHandler();
        final java.io.File file = new java.io.File(getFilesDir(), "crash.txt");
        Thread.setDefaultUncaughtExceptionHandler((thread, error) -> {
            try (java.io.PrintWriter out = new java.io.PrintWriter(new java.io.FileWriter(file))) {
                out.println("PinTT 閃退（Java，執行緒 " + thread.getName() + "）");
                out.println("系統：Android " + android.os.Build.VERSION.RELEASE + "（API " + android.os.Build.VERSION.SDK_INT + "），"
                        + android.os.Build.MANUFACTURER + " " + android.os.Build.MODEL);
                out.println("時間：" + System.currentTimeMillis() / 1000);
                error.printStackTrace(out);
            } catch (Throwable ignored) {
            }
            if (previous != null) previous.uncaughtException(thread, error);
        });
    }

    /** 用系統瀏覽器（或對應的 App）開網址 */
    public void pinttAskNotify() {
        if (android.os.Build.VERSION.SDK_INT >= 33
                && checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
            runOnUiThread(() -> requestPermissions(new String[] {"android.permission.POST_NOTIFICATIONS"}, 7101));
        }
    }

    public void pinttNotify(String title, String text) {
        try {
            android.app.NotificationManager nm = (android.app.NotificationManager) getSystemService(NOTIFICATION_SERVICE);
            if (nm == null) return;
            String channel = "pintt-track";
            if (android.os.Build.VERSION.SDK_INT >= 26) {
                nm.createNotificationChannel(new android.app.NotificationChannel(channel, "追蹤的文章", android.app.NotificationManager.IMPORTANCE_DEFAULT));
            }
            android.content.Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
            android.app.PendingIntent pi = android.app.PendingIntent.getActivity(this, 0, open, android.app.PendingIntent.FLAG_IMMUTABLE | android.app.PendingIntent.FLAG_UPDATE_CURRENT);
            android.app.Notification.Builder b = android.os.Build.VERSION.SDK_INT >= 26
                    ? new android.app.Notification.Builder(this, channel)
                    : new android.app.Notification.Builder(this);
            int icon = getResources().getIdentifier("ic_notify", "drawable", getPackageName());
            if (icon == 0) icon = android.R.drawable.stat_notify_chat;
            b.setSmallIcon(icon).setContentTitle(title).setContentText(text).setContentIntent(pi).setAutoCancel(true);
            nm.notify(7101, b.build());
        } catch (RuntimeException e) {
            // 沒有權限等：不通知
        }
    }

    public void pinttHaptic() {
        runOnUiThread(() -> {
            try {
                getWindow().getDecorView().performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS);
            } catch (RuntimeException e) {
                // 震不了就算了
            }
        });
    }

    public void pinttOpenUrl(String url) {
        runOnUiThread(() -> {
            try {
                startActivity(new android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url)));
            } catch (Exception e) {
                android.util.Log.w("pintt", "無法開啟網址", e);
            }
        });
    }

    /** 重新開一個乾淨的 App：啟動在另一個程序的 PinttPhoenix，由它結束這個程序再打開 App（見 Rust 端 android_main） */
    public void pinttRelaunch() {
        runOnUiThread(() -> {
            android.content.Intent i = new android.content.Intent(this, PinttPhoenix.class)
                    .putExtra("pid", android.os.Process.myPid())
                    .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(i);
        });
    }

    private static final String KEY_ALIAS = "pintt-accounts";

    /** Android Keystore 裡的 AES 金鑰（第一次用時產生；金鑰本身拿不出來） */
    private javax.crypto.SecretKey pinttKey() throws Exception {
        java.security.KeyStore ks = java.security.KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        if (ks.containsAlias(KEY_ALIAS)) {
            return ((java.security.KeyStore.SecretKeyEntry) ks.getEntry(KEY_ALIAS, null)).getSecretKey();
        }
        javax.crypto.KeyGenerator g = javax.crypto.KeyGenerator.getInstance(
                android.security.keystore.KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new android.security.keystore.KeyGenParameterSpec.Builder(KEY_ALIAS,
                android.security.keystore.KeyProperties.PURPOSE_ENCRYPT | android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        return g.generateKey();
    }

    /** AES-GCM 加密：回傳 Base64（12 位元組 IV + 密文）；失敗回傳 null */
    public String pinttSeal(String plain) {
        try {
            javax.crypto.Cipher c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
            c.init(javax.crypto.Cipher.ENCRYPT_MODE, pinttKey());
            byte[] iv = c.getIV();
            byte[] ct = c.doFinal(plain.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            byte[] out = new byte[iv.length + ct.length];
            System.arraycopy(iv, 0, out, 0, iv.length);
            System.arraycopy(ct, 0, out, iv.length, ct.length);
            return android.util.Base64.encodeToString(out, android.util.Base64.NO_WRAP);
        } catch (Exception e) {
            android.util.Log.w("pintt", "加密失敗", e);
            return null;
        }
    }

    /** pinttSeal 的反向；解不開（例如清除過資料、換了金鑰）回傳 null */
    public String pinttUnseal(String sealed) {
        try {
            byte[] in = android.util.Base64.decode(sealed, android.util.Base64.NO_WRAP);
            javax.crypto.Cipher c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
            c.init(javax.crypto.Cipher.DECRYPT_MODE, pinttKey(), new javax.crypto.spec.GCMParameterSpec(128, in, 0, 12));
            return new String(c.doFinal(in, 12, in.length - 12), java.nio.charset.StandardCharsets.UTF_8);
        } catch (Exception e) {
            android.util.Log.w("pintt", "解密失敗", e);
            return null;
        }
    }

    @Override protected void onDestroy() {
        diag("Activity 銷毀（finishing=" + isFinishing() + "，設定變更=" + isChangingConfigurations() + "）");
        AccessibilityManager manager = (AccessibilityManager) getSystemService(ACCESSIBILITY_SERVICE);
        if (manager != null) manager.removeAccessibilityStateChangeListener(a11yListener);
        super.onDestroy();
    }

    /**
     * The leaf view NativeActivity draws its surface into: Rust attaches the accessibility
     * adapter (AccessKit) to it, so assistive technology and UiAutomator see GPUI's node
     * tree under it. The content is a stack of wrappers over that view, and the soft-keyboard
     * proxy is added after it, so child 0 is always the way down.
     */
    public View gpuiA11yHost() {
        View view = findViewById(android.R.id.content);
        while (view instanceof ViewGroup && ((ViewGroup) view).getChildCount() > 0) {
            view = ((ViewGroup) view).getChildAt(0);
        }
        return view;
    }

    public void gpuiShowKeyboard(int keyboardType, long session) {
        runOnUiThread(() -> {
            if (input == null) {
                input = new InputProxy();
                input.setAlpha(0f);
                input.setPadding(0, 0, 0, 0);
                addContentView(input, new ViewGroup.LayoutParams(1, 1));
            }
            input.reset(session);
            int type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE;
            switch (keyboardType) {
                case 1: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS; break;
                case 2: type = InputType.TYPE_CLASS_PHONE; break;
                case 3: type = InputType.TYPE_CLASS_NUMBER; break;
                case 4: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI; break;
                case 5: type = InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL; break;
            }
            input.setInputType(type);
            input.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            input.requestFocus();
            InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            // A proxy added and focused in this same pass has not been laid out, and the IME
            // does not treat it as the served view yet, so restarting input and showing the
            // keyboard right away are ignored: the first text field never got a keyboard on
            // some phones. Do both on the proxy's next turn of the UI loop, unless a hide (which
            // clears focus) came in first. The user tapped a text field, so ask explicitly:
            // some keyboards ignore SHOW_IMPLICIT.
            final InputProxy proxy = input;
            proxy.post(() -> {
                if (!proxy.hasFocus()) return;
                imm.restartInput(proxy);
                imm.showSoftInput(proxy, 0);
            });
        });
    }

    public void gpuiHideKeyboard(long session) {
        runOnUiThread(() -> {
            if (input == null) return;
            input.reset(session);
            InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            imm.hideSoftInputFromWindow(input.getWindowToken(), 0);
            input.clearFocus();
        });
    }

    public void gpuiResetComposition(long session) {
        runOnUiThread(() -> {
            if (input == null) return;
            input.reset(session);
            ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE)).restartInput(input);
        });
    }

    private final class InputProxy extends EditText {
        private long session;
        private int depth;
        private boolean marked;

        InputProxy() {
            super(GpuiInputActivity.this);
            addTextChangedListener(new TextWatcher() {
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                public void onTextChanged(CharSequence s, int start, int before, int count) {}
                public void afterTextChanged(Editable text) {
                    // Hardware keyboards edit the widget directly, outside its
                    // InputConnection. IME mutations are batched by depth below.
                    if (depth == 0) { depth++; endEdit(); }
                }
            });
        }

        @Override public boolean onKeyDown(int code, KeyEvent event) {
            if (code == KeyEvent.KEYCODE_DEL && getText().length() == 0 && !marked) {
                nativeIme(session, 3, "", 1, 0);
                return true;
            }
            return super.onKeyDown(code, event);
        }

        void reset(long nextSession) {
            depth++;
            getText().clear();
            marked = false;
            session = nextSession;
            depth = 0;
        }

        private void endEdit() {
            if (--depth != 0) return;
            Editable text = getText();
            boolean composing = BaseInputConnection.getComposingSpanStart(text) >= 0;
            if (composing || marked || text.length() > 0) {
                nativeIme(session, composing ? 0 : 1, text.toString(),
                        Math.max(0, Selection.getSelectionStart(text)),
                        Math.max(0, Selection.getSelectionEnd(text)));
                marked = composing;
                if (!composing) {
                    depth++;
                    text.clear();
                    depth--;
                }
            }
        }

        @Override public boolean onKeyPreIme(int code, KeyEvent event) {
            if (code == KeyEvent.KEYCODE_BACK && event.getAction() == KeyEvent.ACTION_UP) {
                nativeIme(session, 4, "", 0, 0);
            }
            return super.onKeyPreIme(code, event);
        }

        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            InputConnection connection = super.onCreateInputConnection(info);
            if (connection == null) return null;
            final long connectionSession = session;
            return new InputConnectionWrapper(connection, false) {
                @Override public boolean beginBatchEdit() {
                    if (connectionSession != session) return false;
                    depth++;
                    return super.beginBatchEdit();
                }
                @Override public boolean endBatchEdit() {
                    if (connectionSession != session) return false;
                    boolean result = super.endBatchEdit();
                    if (depth > 0) endEdit();
                    return result;
                }
                @Override public boolean setComposingText(CharSequence text, int cursor) {
                    if (connectionSession != session) return false;
                    depth++;
                    try { return super.setComposingText(text, cursor); }
                    finally { endEdit(); }
                }
                @Override public boolean setComposingRegion(int start, int end) {
                    if (connectionSession != session) return false;
                    depth++;
                    try { return super.setComposingRegion(start, end); }
                    finally { endEdit(); }
                }
                @Override public boolean finishComposingText() {
                    if (connectionSession != session) return false;
                    depth++;
                    try { return super.finishComposingText(); }
                    finally { endEdit(); }
                }
                @Override public boolean commitText(CharSequence text, int cursor) {
                    if (connectionSession != session) return false;
                    depth++;
                    try { return super.commitText(text, cursor); }
                    finally { endEdit(); }
                }
                @Override public boolean setSelection(int start, int end) {
                    if (connectionSession != session) return false;
                    depth++;
                    try { return super.setSelection(start, end); }
                    finally { endEdit(); }
                }
                @Override public boolean deleteSurroundingText(int before, int after) {
                    if (connectionSession != session) return false;
                    if (getText().length() == 0 && !marked) {
                        nativeIme(session, 2, "", before, after);
                        return true;
                    }
                    depth++;
                    try { return super.deleteSurroundingText(before, after); }
                    finally { endEdit(); }
                }
                @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                    if (connectionSession != session) return false;
                    if (getText().length() == 0 && !marked) {
                        nativeIme(session, 3, "", before, after);
                        return true;
                    }
                    depth++;
                    try { return super.deleteSurroundingTextInCodePoints(before, after); }
                    finally { endEdit(); }
                }
                @Override public boolean sendKeyEvent(KeyEvent event) {
                    if (connectionSession != session) return false;
                    if (event.getKeyCode() == KeyEvent.KEYCODE_DEL) {
                        if (event.getAction() == KeyEvent.ACTION_DOWN) deleteSurroundingText(1, 0);
                        return true;
                    }
                    if (event.getKeyCode() == KeyEvent.KEYCODE_ENTER) {
                        if (event.getAction() == KeyEvent.ACTION_DOWN) commitText("\n", 1);
                        return true;
                    }
                    return super.sendKeyEvent(event);
                }
                @Override public boolean performEditorAction(int action) {
                    if (connectionSession != session) return false;
                    if (action == EditorInfo.IME_ACTION_DONE) {
                        finishComposingText();
                        nativeIme(session, 4, "", 0, 0);
                        return true;
                    }
                    return commitText("\n", 1);
                }
            };
        }
    }

    private static native void nativeIme(long session, int kind, String text, int start, int end);

    private static native void nativeA11yClients(boolean connected);
}
