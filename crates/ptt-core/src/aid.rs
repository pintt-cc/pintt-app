//! 文章代碼（AID）：從文章檔名（`M.1645588921.A.70E`）算出 PTT 的 8 碼文章代碼（例如 `1Y4ex_Su`）。
//!
//! 算法見 pttbbs `docs/tech/aids.txt` 與 `common/bbs/aids.c` 的 `fn2aidu()`、`aidu2aidc()`：
//! AIDu = (檔名裡的時間 << 12) | 最後三位十六進位數字（舊檔名沒有這段就是 0），
//! 再用 `0-9A-Za-z-_` 這 64 個字，每 6 位元一個字，寫成 8 個字。文摘（G 開頭）不支援。
//!
//! 文章列表的編號在搜尋模式下是「搜尋結果裡的第幾篇」，離開搜尋就指到別篇；
//! 文章代碼不會變，所以從搜尋結果打開的文章，推文、回文都用文章代碼指定。

const TABLE: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_";

/// 檔名 → 文章代碼；不是一般文章的檔名就是 None
pub fn from_pid(pid: &str) -> Option<String> {
    let rest = pid.strip_prefix("M.")?;
    let (ts, tail) = rest.split_once(".A")?;
    if ts.is_empty() || !ts.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ts: u64 = ts.parse().ok()?;
    if ts > u64::from(u32::MAX) {
        return None;
    }
    let hex = match tail {
        "" => 0,
        t => {
            let h = t.strip_prefix('.')?;
            if h.len() != 3 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u64::from_str_radix(h, 16).ok()?
        }
    };
    let mut v = (ts << 12) | hex;
    let mut out = [0u8; 8];
    for c in out.iter_mut().rev() {
        *c = TABLE[(v % 64) as usize];
        v /= 64;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// 是不是文章代碼的樣子（8 個字，都在代碼用的字表裡）
pub fn is_aid(aid: &str) -> bool {
    aid.len() == 8 && aid.bytes().all(|b| TABLE.contains(&b))
}

/// 一行文字裡的文章檔名，例如「※ 文章網址: https://www.ptt.cc/bbs/Test/M.1645588921.A.70E.html」
pub fn pid_in(text: &str) -> Option<String> {
    let after = &text[text.find("/bbs/")? + "/bbs/".len()..];
    let file = &after[after.find('/')? + 1..];
    let pid = &file[..file.find(".html")?];
    from_pid(pid).map(|_| pid.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_aids() {
        // 八卦板公告的「文章代碼(AID): #1h6HI5wa」，網址是 M.1796805765.A.EA4
        assert_eq!(from_pid("M.1796805765.A.EA4").as_deref(), Some("1h6HI5wa"));
        // 舊檔名沒有最後三位
        assert_eq!(from_pid("M.1234567890.A").map(|a| a.len()), Some(8));
        for bad in ["G.1796805765.A.EA4", "M.abc.A.EA4", "M.1796805765.A.EA", "M.1796805765.A.XYZ", "M..A", ""] {
            assert_eq!(from_pid(bad), None, "{bad}");
        }
        assert!(is_aid("1h6HI5wa"));
        assert!(!is_aid("1h6HI5w") && !is_aid("1h6HI5w!"));
    }

    #[test]
    fn pid_from_url_line() {
        assert_eq!(pid_in("※ 文章網址: https://www.ptt.cc/bbs/Test/M.1645588921.A.70E.html").as_deref(), Some("M.1645588921.A.70E"));
        assert_eq!(pid_in("※ 發信站: 批踢踢實業坊(ptt.cc)"), None);
        assert_eq!(pid_in("https://www.ptt.cc/bbs/Test/index.html"), None);
    }
}
