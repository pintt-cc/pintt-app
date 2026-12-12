//! 依「欄」切割一列文字。PTT 的版面以欄計算：ASCII 佔 1 欄，其他字（全部來自 Big5 雙位元組字）佔 2 欄。
//! 與 `term` 的寬度規則相同，所以 `Term::row_text` 的結果與錄下的畫面文字都能用。

/// 把一列展開成每欄一格；寬字的右半格是 `None`
pub fn columns(line: &str) -> Vec<Option<char>> {
    let mut out = Vec::with_capacity(80);
    for ch in line.chars() {
        out.push(Some(ch));
        if !ch.is_ascii() {
            out.push(None);
        }
    }
    out
}

/// 取第 `from` 欄到第 `to` 欄（不含）之間的文字，去掉前後空白。寬字只要有一半落在範圍內就算進來。
pub fn slice(cols: &[Option<char>], from: usize, to: usize) -> String {
    let mut s = String::new();
    let mut i = from.min(cols.len());
    // 從寬字的右半格開始：往前一格把整個字帶進來
    if i > 0 && i < cols.len() && cols[i].is_none() {
        i -= 1;
    }
    while i < to.min(cols.len()) {
        if let Some(ch) = cols[i] {
            s.push(ch);
        }
        i += 1;
    }
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_chars_take_two_columns() {
        let c = columns("ab中文cd");
        assert_eq!(c.len(), 8);
        assert_eq!(slice(&c, 2, 6), "中文");
        assert_eq!(slice(&c, 3, 6), "中文");
        assert_eq!(slice(&c, 6, 8), "cd");
        assert_eq!(slice(&c, 6, 99), "cd");
    }
}
