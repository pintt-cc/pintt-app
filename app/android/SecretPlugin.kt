// 「記住密碼」在 Android 上的存放處（建置時複製進 Tauri 產生的專案，見 scripts/app-android.sh）。
// 密碼用 Android Keystore 裡的 AES-256-GCM 金鑰加密後，才存進 App 私有的 SharedPreferences。
// 金鑰由系統保管、不能匯出（有硬體安全模組的手機就放在硬體裡），別的 App 讀不到，也不會跟著備份走：
// 備份還原到新手機時解不開，這裡就當作沒記住、把舊資料刪掉，使用者重新輸入密碼即可。
// Keystore 的操作在某些手機上要幾百毫秒（硬體安全模組），所以都丟到背景的單一執行緒做：不卡畫面，也不會同時產生兩把金鑰。
// Rust 端見 app/src-tauri/src/secret.rs。套件名稱要和 brand/brand.json 的 identifier 一致（腳本會換掉第一行）。
package cc.pintt.app

import android.app.Activity
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.security.KeyStore
import java.util.concurrent.Executors
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@InvokeArg
class KeyArgs {
  lateinit var key: String
}

@InvokeArg
class SetArgs {
  lateinit var key: String
  lateinit var value: String
}

@TauriPlugin
class SecretPlugin(private val activity: Activity) : Plugin(activity) {
  private val alias = "app-secret"
  private val prefs by lazy { activity.getSharedPreferences("secret", Context.MODE_PRIVATE) }
  private val worker = Executors.newSingleThreadExecutor()

  /** Keystore 裡的金鑰；第一次用時產生 */
  private fun key(): SecretKey {
    val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (ks.getKey(alias, null) as? SecretKey)?.let { return it }
    val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    gen.init(
      KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build()
    )
    return gen.generateKey()
  }

  /** 加密後存起來：存的是「12 位元組 IV + 密文」的 Base64 */
  @Command
  fun set(invoke: Invoke) = worker.execute {
    try {
      val a = invoke.parseArgs(SetArgs::class.java)
      val c = Cipher.getInstance("AES/GCM/NoPadding")
      c.init(Cipher.ENCRYPT_MODE, key())
      val data = c.iv + c.doFinal(a.value.toByteArray(Charsets.UTF_8))
      prefs.edit().putString(a.key, Base64.encodeToString(data, Base64.NO_WRAP)).apply()
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("無法存進 Android Keystore：${e.javaClass.simpleName}")
    }
  }

  /** 回傳 { value }；沒有記住、或解不開（例如從備份還原）就沒有 value */
  @Command
  fun get(invoke: Invoke) = worker.execute {
    val ret = JSObject()
    try {
      val a = invoke.parseArgs(KeyArgs::class.java)
      prefs.getString(a.key, null)?.let { s ->
        try {
          val data = Base64.decode(s, Base64.NO_WRAP)
          val c = Cipher.getInstance("AES/GCM/NoPadding")
          c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data, 0, 12))
          ret.put("value", String(c.doFinal(data, 12, data.size - 12), Charsets.UTF_8))
        } catch (e: Exception) {
          prefs.edit().remove(a.key).apply()
        }
      }
      invoke.resolve(ret)
    } catch (e: Exception) {
      invoke.reject("無法讀取 Android Keystore：${e.javaClass.simpleName}")
    }
  }

  @Command
  fun delete(invoke: Invoke) = worker.execute {
    try {
      val a = invoke.parseArgs(KeyArgs::class.java)
      prefs.edit().remove(a.key).apply()
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("無法刪除記住的密碼：${e.javaClass.simpleName}")
    }
  }
}
