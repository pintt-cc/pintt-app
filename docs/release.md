# 發布 Android 正式版

正式版 APK 要用同一把金鑰簽章：Android 只接受「同一把金鑰簽的新版」覆蓋安裝。
**金鑰遺失就不能再更新**，使用者只能移除重裝，所以金鑰要另外備份一份到安全的地方。

金鑰不放進這個 repo，也不放進 GitHub（GitHub Actions 建的都是除錯簽章版，只供測試）。

## 第一次：產生金鑰

```sh
d=/root/pintt/pintt-app-release          # 只有 root 能讀的地方
mkdir -p $d && chmod 700 $d && umask 077
head -c 24 /dev/urandom | base64 | tr -d '/+=' > $d/password
docker run --rm -v $d:/k -w /k pintt-app-android \
  keytool -genkeypair -keystore release.keystore -storetype PKCS12 -alias pintt \
  -keyalg RSA -keysize 4096 -validity 10000 -dname CN=PinTT \
  -storepass:file password -keypass:file password
```

憑證上只寫 `CN=PinTT`，不放個人資料。

## 每次發布

```sh
sh scripts/ui-check.sh                  # 建置介面（並檢查爆版）
sh scripts/app-android-release.sh       # 建置、簽章 → local/pintt-app-<版本>.apk
```

腳本最後會印出簽章憑證的 SHA-256 和 APK 的 SHA-256。發布時把 APK 的 SHA-256 一起公布，
使用者可以核對下載的檔案沒有被改過。

## 簽章憑證

pintt-app 正式版的簽章憑證（SHA-256）：

```
00:95:AD:62:C6:A2:C5:76:AE:60:C9:A0:3F:E5:96:21:D1:0F:E7:CE:95:14:70:08:21:C5:20:A3:C0:6A:7D:01
```

不是這張憑證簽的 APK，就不是這個專案發布的。
