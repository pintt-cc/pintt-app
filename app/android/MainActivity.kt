// Android 主程式（建置時覆蓋 Tauri 產生的版本，見 scripts/app-android.sh）。
// 新版 Android 讓 App 畫到螢幕最邊緣（Android 15 起強制），但 WebView 不會把狀態列、導覽列、鍵盤的高度
// 告訴網頁（CSS 的 safe-area-inset 一直是 0），所以在這裡把它們當成內容的邊距：
// 標題不會被狀態列蓋住，鍵盤跳出來時推文欄也不會被擋住。
// 套件名稱要和 brand/brand.json 的 identifier 一致（下游換品牌時，腳本會換掉第一行）。
package cc.pintt.app

import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    val content = findViewById<android.view.View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val types = WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
      val bars = insets.getInsets(types)
      view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }
}
