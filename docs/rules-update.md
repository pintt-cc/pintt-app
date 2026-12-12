# 畫面辨識規則的線上更新

PTT 改畫面時，只要更新規則檔，所有 App 在幾小時內就會套用，不必發新版。

## 運作方式

- App 內建一份規則（`crates/ptt-core/rules/default.toml`），也內建規則檔的**公鑰**（`brand/brand.json` 的 `rulesPublicKey`）。
- App 啟動時用上次下載並驗證過的規則（每次啟動都重新驗證簽章），沒有就用內建的；之後每 6 小時到 `rulesUrl` 檢查一次，同一個網址加 `.sig` 是簽章。
- 只採用：簽章正確、格式正確、版本號（`version`）不低於目前所用的規則。任何一步失敗都繼續用目前的規則。
- 規則檔只有「畫面上要比對的文字」，不含程式碼或按鍵序列（App Store 審核 2.5.2）。需要新的動作時才發新版 App。
- `rulesUrl` 或 `rulesPublicKey` 是空的就不做線上更新。

## 發佈新規則

1. 第一次：產生金鑰。私鑰離線備份，**不要放進 git**；公鑰填進 `brand/brand.json`。
   ```sh
   ptt-cli rules-keygen ~/rules-signing.key
   ```
2. 修改規則檔，**把 `version` 加一**，並為新規則加上測試畫面與測試。
3. 簽章並自己驗一次：
   ```sh
   ptt-cli rules-sign ~/rules-signing.key rules.toml
   ptt-cli rules-verify <公鑰> rules.toml
   ```
4. 把 `rules.toml` 與 `rules.toml.sig` 放到 `rulesUrl` 指的位置（必須是 https）。

私鑰外洩時：產生新金鑰、發新版 App（換公鑰）；舊版 App 會繼續用最後一份有效的規則。
