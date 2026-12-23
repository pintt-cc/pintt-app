// PinTT：重新開一個乾淨的 App（同 ProcessPhoenix 的做法）。跑在獨立的程序（AndroidManifest 的 android:process=":phoenix"）：
// 結束原本的程序後再打開 App，新的 App 就在全新的程序裡。用在系統於同一個程序裡重建 Activity 時（GPUI 只能建立一次）。
package dev.gpui.mobile;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

public class PinttPhoenix extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        int pid = getIntent().getIntExtra("pid", -1);
        if (pid > 0) android.os.Process.killProcess(pid);
        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (launch != null) {
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
            startActivity(launch);
        }
        finish();
        Runtime.getRuntime().exit(0);
    }
}
