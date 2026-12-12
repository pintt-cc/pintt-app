//! 畫面辨識規則的線上更新：規則檔（TOML）加上 Ed25519 簽章。
//!
//! - App 只內建公鑰；私鑰離線保管，簽好的規則檔放到網站上。就算網站被改，沒有私鑰也簽不出 App 會接受的檔案。
//! - 版本號不能比目前用的低（防止拿舊規則回來替換）。
//! - 規則檔只有「畫面上要比對的文字」，不含程式碼或按鍵序列（App Store 2.5.2）。
//! - 任何一步失敗，呼叫端就繼續用目前的規則（上一份有效的，或內建的）。
//!
//! 金鑰與簽章都是 base64：私鑰是 32 位元組的種子，公鑰 32 位元組，簽章 64 位元組。

use crate::screen::Rules;
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UpdateError {
    #[error("沒有設定規則檔的公鑰，不做線上更新")]
    NoKey,
    #[error("金鑰格式錯誤")]
    BadKey,
    #[error("簽章不符，不採用這份規則檔")]
    BadSignature,
    #[error("規則檔格式錯誤：{0}")]
    Parse(String),
    #[error("規則檔版本 {got} 比目前的 {have} 舊，不採用")]
    Older { got: u32, have: u32 },
}

fn decode<const N: usize>(b64: &str, err: UpdateError) -> Result<[u8; N], UpdateError> {
    STANDARD.decode(b64.trim()).ok().and_then(|v| v.try_into().ok()).ok_or(err)
}

/// 驗證簽章、解析規則檔，版本至少要 `min_version`
pub fn verify(toml: &[u8], signature_b64: &str, public_key_b64: &str, min_version: u32) -> Result<Rules, UpdateError> {
    if public_key_b64.trim().is_empty() {
        return Err(UpdateError::NoKey);
    }
    let key = VerifyingKey::from_bytes(&decode::<32>(public_key_b64, UpdateError::BadKey)?).map_err(|_| UpdateError::BadKey)?;
    let sig = Signature::from_bytes(&decode::<64>(signature_b64, UpdateError::BadSignature)?);
    key.verify_strict(toml, &sig).map_err(|_| UpdateError::BadSignature)?;
    let text = std::str::from_utf8(toml).map_err(|e| UpdateError::Parse(e.to_string()))?;
    let rules = Rules::parse(text).map_err(|e| UpdateError::Parse(e.to_string()))?;
    if rules.version < min_version {
        return Err(UpdateError::Older { got: rules.version, have: min_version });
    }
    Ok(rules)
}

/// 用私鑰（32 位元組種子的 base64）簽規則檔，回傳簽章（base64）。給發佈工具用
pub fn sign(toml: &[u8], secret_b64: &str) -> Result<String, UpdateError> {
    let key = SigningKey::from_bytes(&decode::<32>(secret_b64, UpdateError::BadKey)?);
    Ok(STANDARD.encode(key.sign(toml).to_bytes()))
}

/// 32 位元組的亂數種子 → 私鑰（base64）
pub fn secret_from_seed(seed: [u8; 32]) -> String {
    STANDARD.encode(seed)
}

/// 由私鑰算出公鑰（base64）
pub fn public_key(secret_b64: &str) -> Result<String, UpdateError> {
    let key = SigningKey::from_bytes(&decode::<32>(secret_b64, UpdateError::BadKey)?);
    Ok(STANDARD.encode(key.verifying_key().to_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::DEFAULT_RULES;

    const SECRET: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA="; // 測試用：1..=32
    const OTHER: &str = "ICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICA=";

    #[test]
    fn signed_rules_are_accepted() {
        let sig = sign(DEFAULT_RULES.as_bytes(), SECRET).unwrap();
        let pk = public_key(SECRET).unwrap();
        let r = verify(DEFAULT_RULES.as_bytes(), &sig, &pk, 1).unwrap();
        assert_eq!(r.version, Rules::builtin().version);
    }

    #[test]
    fn anything_wrong_is_rejected() {
        let pk = public_key(SECRET).unwrap();
        let sig = sign(DEFAULT_RULES.as_bytes(), SECRET).unwrap();
        // 改一個字
        let tampered = DEFAULT_RULES.replace("請輸入您的密碼", "請輸入你的密碼");
        assert_eq!(verify(tampered.as_bytes(), &sig, &pk, 1).unwrap_err(), UpdateError::BadSignature);
        // 別把鑰匙簽的
        let other_sig = sign(DEFAULT_RULES.as_bytes(), OTHER).unwrap();
        assert_eq!(verify(DEFAULT_RULES.as_bytes(), &other_sig, &pk, 1).unwrap_err(), UpdateError::BadSignature);
        // 簽章亂碼、沒設公鑰、公鑰壞掉
        assert_eq!(verify(DEFAULT_RULES.as_bytes(), "not base64!", &pk, 1).unwrap_err(), UpdateError::BadSignature);
        assert_eq!(verify(DEFAULT_RULES.as_bytes(), &sig, "", 1).unwrap_err(), UpdateError::NoKey);
        assert_eq!(verify(DEFAULT_RULES.as_bytes(), &sig, "AAAA", 1).unwrap_err(), UpdateError::BadKey);
        // 版本比目前的舊
        assert!(matches!(verify(DEFAULT_RULES.as_bytes(), &sig, &pk, 99), Err(UpdateError::Older { have: 99, .. })));
        // 簽章正確但內容不是規則檔
        let junk = b"not = [toml";
        assert!(matches!(verify(junk, &sign(junk, SECRET).unwrap(), &pk, 1), Err(UpdateError::Parse(_))));
    }
}
