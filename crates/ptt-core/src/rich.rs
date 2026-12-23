//! 文章內文的結構與連結（介面無關）：引述區塊、網址、文章代碼、圖片與 YouTube、時間格式。
//! 規則與 PinTT 網站（web/public/components/Body.tsx、lib/format.ts、lib/pttref.tsx）相同，
//! 兩邊看到的文章長得一樣。
//!
//! - 「※ 引述《…》之銘言」與「: 」開頭的行 → 引述區塊，「: : 」是更深一層
//! - 結尾從最後一個「--」起（有「※ 發信站」時）→ 系統區塊（簽名檔、發信站、編輯紀錄）
//! - 網址只收 ASCII 可見字元（同 PTT），「…/abc乾那賽」停在中文前
//! - 文章代碼：「NBA 看板 #1h5uvh1m」「#1h5uvh1m (NBA)」「#1h5uvh1m」（目前的看板）

use regex::Regex;
use std::sync::LazyLock;

/// 內文的一塊
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// 一般段落（多行）
    Text(Vec<String>),
    /// 引述：標頭（「※ 引述《…》之銘言」）與每行（深度從 1 起）
    Quote { header: Option<String>, lines: Vec<(u8, String)> },
    /// 結尾的簽名檔、發信站、編輯紀錄
    Sys(Vec<String>),
}

static QUOTE_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^※ 引述《.*》之銘言[:：]?\s*$").unwrap());

fn is_quote_line(l: &str) -> bool {
    l == ":" || l.starts_with(": ")
}

/// PTT 的欄寬：ASCII 1 欄，其他 2 欄
fn cols(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// 引文寫到行尾（76 欄以上）時 PTT 把剩下的字硬換到下一行，而且那行沒有「: 」：短的接續行接回上一行
fn is_wrap_tail(prev: &str, l: &str) -> bool {
    cols(prev) >= 76 && !l.trim().is_empty() && !is_quote_line(l) && !QUOTE_HEAD.is_match(l) && cols(l) <= 40
}

fn quote_line(l: &str) -> (u8, String) {
    let mut depth = 0u8;
    let mut rest = l;
    while rest == ":" || rest.starts_with(": ") {
        depth = depth.saturating_add(1);
        rest = rest.strip_prefix(": ").unwrap_or("");
    }
    (depth, rest.to_string())
}

/// 內文各行（不含推文）切成區塊
pub fn blocks(lines: &[String]) -> Vec<Block> {
    // 結尾的系統區塊：最後一個「※ 發信站」往前找最後一個「--」
    let sys_start = match lines.iter().rposition(|l| l.starts_with("※ 發信站")) {
        Some(f) => lines[..f].iter().rposition(|l| l.trim() == "--").unwrap_or(f),
        None => lines.len(),
    };
    let mut out = Vec::new();
    let mut text: Vec<String> = Vec::new();
    let flush = |text: &mut Vec<String>, out: &mut Vec<Block>| {
        // 去掉頭尾的空行
        while text.first().is_some_and(|l| l.trim().is_empty()) {
            text.remove(0);
        }
        while text.last().is_some_and(|l| l.trim().is_empty()) {
            text.pop();
        }
        if !text.is_empty() {
            out.push(Block::Text(std::mem::take(text)));
        }
        text.clear();
    };
    let mut i = 0;
    while i < sys_start {
        let l = &lines[i];
        if QUOTE_HEAD.is_match(l) || is_quote_line(l) {
            let header = QUOTE_HEAD.is_match(l).then(|| l.clone());
            if header.is_some() {
                i += 1;
            }
            let mut q: Vec<(u8, String)> = Vec::new();
            while i < sys_start {
                if is_quote_line(&lines[i]) {
                    q.push(quote_line(&lines[i]));
                    i += 1;
                } else if !q.is_empty() && is_wrap_tail(&lines[i - 1], &lines[i]) {
                    q.last_mut().unwrap().1.push_str(&lines[i]);
                    i += 1;
                } else if !q.is_empty()
                    && lines[i].trim().is_empty()
                    && lines[i + 1..sys_start].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| is_quote_line(l))
                {
                    // 引文中間夾著真的空行（前面沒有「: 」）、後面還是引文：同一個引述框，空行當間隔
                    let depth = q.last().map_or(1, |l| l.0);
                    q.push((depth, String::new()));
                    i += 1;
                } else {
                    break;
                }
            }
            if q.is_empty() {
                // 只有標頭沒有引文：當一般文字
                text.push(header.unwrap_or_default());
                continue;
            }
            flush(&mut text, &mut out);
            out.push(Block::Quote { header, lines: q });
            continue;
        }
        text.push(l.clone());
        i += 1;
    }
    flush(&mut text, &mut out);
    let sys: Vec<String> = lines[sys_start..].iter().filter(|l| l.trim() != "--").cloned().collect();
    let sys: Vec<String> = sys.into_iter().skip_while(|l| l.trim().is_empty()).collect();
    if !sys.is_empty() {
        out.push(Block::Sys(sys));
    }
    out
}

/// 一行文字裡的片段
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Url(String),
    /// 文章代碼；`board` 沒寫時是目前的看板
    Ref { text: String, board: Option<String>, aid: String },
}

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[!#-&(-;=?-~]+").unwrap());
static AID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#([0-9A-Za-z_-]{8})").unwrap());
static BOARD_BEFORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([A-Za-z0-9_-]{2,15}) ?看板 ?$").unwrap());
static BOARD_AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ ?[(（]([A-Za-z0-9_-]{2,15})[)）]").unwrap());

const AID_ALPHA: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_";

/// 文章代碼 → 發文時間（Unix 秒）；不像真的文章（2005 年以前、未來）回 None
pub fn aid_time(aid: &str) -> Option<u64> {
    if aid.len() != 8 {
        return None;
    }
    let mut v: u64 = 0;
    for c in aid.bytes() {
        v = v * 64 + AID_ALPHA.iter().position(|a| *a == c)? as u64;
    }
    let t = v >> 12;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(u64::MAX);
    (1_104_537_600..=now.saturating_add(86_400)).contains(&t).then_some(t)
}

/// 文章代碼 → 文章檔名（M.1765300000.A.1B2）；網頁版用檔名找文章
pub fn aid_to_pid(aid: &str) -> Option<String> {
    let t = aid_time(aid)?;
    let mut v: u64 = 0;
    for c in aid.bytes() {
        v = v * 64 + AID_ALPHA.iter().position(|a| *a == c)? as u64;
    }
    Some(format!("M.{t}.A.{:03X}", v & 0xfff))
}

fn is_aid_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// 不含網址的文字裡的文章代碼
fn refs(text: &str, out: &mut Vec<Span>) {
    let mut last = 0;
    for m in AID_RE.captures_iter(text) {
        let whole = m.get(0).unwrap();
        let aid = m[1].to_string();
        // 前後不能緊接英數字（一般的 hashtag、網址片段）
        if text[whole.end()..].chars().next().is_some_and(is_aid_char) {
            continue;
        }
        if text[..whole.start()].chars().last().is_some_and(|c| is_aid_char(c) || c == '&' || c == '#') {
            continue;
        }
        if aid_time(&aid).is_none() || whole.start() < last {
            continue;
        }
        let (mut start, mut end, mut board) = (whole.start(), whole.end(), None);
        if let Some(b) = BOARD_BEFORE.captures(&text[last..whole.start()]) {
            start = last + b.get(0).unwrap().start();
            board = Some(b[1].to_string());
        } else if let Some(b) = BOARD_AFTER.captures(&text[whole.end()..]) {
            end = whole.end() + b.get(0).unwrap().end();
            board = Some(b[1].to_string());
        }
        if start > last {
            out.push(Span::Text(text[last..start].to_string()));
        }
        out.push(Span::Ref { text: text[start..end].to_string(), board, aid });
        last = end;
    }
    if last < text.len() {
        out.push(Span::Text(text[last..].to_string()));
    }
}

/// 一行文字切成文字、網址、文章代碼
pub fn spans(text: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut last = 0;
    for m in URL.find_iter(text) {
        refs(&text[last..m.start()], &mut out);
        out.push(Span::Url(m.as_str().to_string()));
        last = m.end();
    }
    refs(&text[last..], &mut out);
    out
}

/// 網址拆成（主機、路徑、查詢字串）；不是 http(s) 回 None
fn split_url(url: &str) -> Option<(String, &str, &str)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    let after = &rest[end..];
    let after = after.split('#').next().unwrap_or("");
    let (path, query) = after.split_once('?').unwrap_or((after, ""));
    Some((host, path, query))
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

/// YouTube 影片（watch、youtu.be、shorts、live、embed）：影片 ID 與起始秒數
pub fn youtube(url: &str) -> Option<(String, u32)> {
    let (host, path, query) = split_url(url)?;
    let host = host.trim_start_matches("www.").trim_start_matches("m.").trim_start_matches("music.");
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    // 「youtu.be/ID&t=30」（少了 ?）是 PTT 上常見的寫法，YouTube 也接受：& 之後當成參數
    let (first, extra) = segs.first().map(|s| s.split_once('&').unwrap_or((s, ""))).unwrap_or(("", ""));
    let query = if host == "youtu.be" && !extra.is_empty() && query.is_empty() { extra } else { query };
    let id = match host {
        "youtu.be" => Some(first).filter(|s| !s.is_empty()),
        "youtube.com" | "youtube-nocookie.com" => match segs.first().copied() {
            Some("watch") => query_param(query, "v"),
            Some("shorts" | "live" | "embed" | "v") => segs.get(1).copied(),
            _ => None,
        },
        _ => None,
    }?;
    if id.len() != 11 || !id.chars().all(is_aid_char) {
        return None;
    }
    let t = query_param(query, "t").or_else(|| query_param(query, "start")).unwrap_or("");
    Some((id.to_string(), parse_seconds(t)))
}

/// 「1h2m3s」「90」「2m」→ 秒數；看不懂回 0
fn parse_seconds(t: &str) -> u32 {
    if let Ok(n) = t.trim_end_matches('s').parse::<u32>() {
        return n;
    }
    let (mut total, mut num) = (0u32, 0u32);
    for c in t.chars() {
        match c {
            '0'..='9' => num = num.saturating_mul(10).saturating_add(c as u32 - '0' as u32),
            'h' => (total, num) = (total + num * 3600, 0),
            'm' => (total, num) = (total + num * 60, 0),
            's' => (total, num) = (total + num, 0),
            _ => return 0,
        }
    }
    total + num
}

/// 網址代表的媒體
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Media {
    /// 可以直接顯示的圖片網址
    Image(String),
    /// YouTube 影片：ID、起始秒數、預覽圖網址
    YouTube { id: String, start: u32, thumb: String },
}

/// 網址是圖片或 YouTube 影片時，回傳顯示用的網址
pub fn media(url: &str) -> Option<Media> {
    if let Some((id, start)) = youtube(url) {
        let thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
        return Some(Media::YouTube { id, start, thumb });
    }
    let (host, path, _) = split_url(url)?;
    let last = path.rsplit('/').find(|s| !s.is_empty()).unwrap_or("");
    match host.as_str() {
        // imgur.com/AbCd123（分享頁）與 imgur.com/AbCd123.jpg 都是同一張圖；gif 保留才會動
        "imgur.com" | "m.imgur.com" => {
            let (name, ext) = last.split_once('.').unwrap_or((last, ""));
            let ok = (5..=8).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric());
            let ok = ok && (ext.is_empty() || ["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.to_ascii_lowercase().as_str()));
            // 相簿（/a/…、/gallery/…）不是單張圖
            let ok = ok && path.matches('/').count() == 1;
            ok.then(|| Media::Image(format!("https://i.imgur.com/{name}.{}", if ext.eq_ignore_ascii_case("gif") { "gif" } else { "jpg" })))
        }
        // i.verb.tw 沒有副檔名的短網址：補 .jpg
        "i.verb.tw" if !last.contains('.') && (4..=16).contains(&last.len()) => Some(Media::Image(format!("https://i.verb.tw/{last}.jpg"))),
        // 分享頁不是圖
        "ibb.co" => None,
        _ => {
            let ext = last.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            let twitter = host == "pbs.twimg.com" && path.starts_with("/media/");
            (["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.as_str()) || twitter).then(|| Media::Image(url.replacen("http://", "https://", 1)))
        }
    }
}

static PTT_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^https?://(?:www\.)?ptt\.cc/bbs/([A-Za-z0-9_-]{1,32})/(M\.\d+\.A\.[0-9A-F]{3})\.html(?:[?#].*)?$").unwrap());

/// PTT 文章網址 → （看板、文章檔名），在 App 裡直接開
pub fn ptt_article(url: &str) -> Option<(String, String)> {
    let m = PTT_URL.captures(url)?;
    Some((m[1].to_string(), m[2].to_string()))
}

/// 網頁的預覽（Open Graph）
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Preview {
    pub title: String,
    pub description: Option<String>,
    /// 縮圖的完整網址
    pub image: Option<String>,
    /// 網站名稱（og:site_name）
    pub site: Option<String>,
}

static META: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<meta\b[^>]*>").unwrap());
static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)([a-z:_-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());

/// HTML 的字元參照（&amp; &#39; &#x27; …）還原
pub fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // 字元參照最長十來個字元；以字元為單位找分號（不能在中文字中間切）
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
                n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            }?;
            Some((c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 網頁 HTML（開頭一段就夠）→ 預覽；沒有標題就不顯示預覽
pub fn parse_preview(html: &str, page_url: &str) -> Option<Preview> {
    let mut p = Preview::default();
    let (mut og_title, mut tw_title, mut desc, mut og_desc) = (None, None, None, None);
    for m in META.find_iter(html) {
        let mut key = None;
        let mut content = None;
        for a in ATTR.captures_iter(m.as_str()) {
            let v = a.get(2).or(a.get(3)).map(|v| v.as_str()).unwrap_or("");
            match a[1].to_ascii_lowercase().as_str() {
                "property" | "name" => key = Some(v.to_ascii_lowercase()),
                "content" => content = Some(html_unescape(v).trim().to_string()),
                _ => {}
            }
        }
        let (Some(k), Some(c)) = (key, content) else { continue };
        if c.is_empty() {
            continue;
        }
        match k.as_str() {
            "og:title" => og_title = og_title.or(Some(c)),
            "twitter:title" => tw_title = tw_title.or(Some(c)),
            "og:description" => og_desc = og_desc.or(Some(c)),
            "description" | "twitter:description" => desc = desc.or(Some(c)),
            "og:image" | "og:image:url" | "og:image:secure_url" | "twitter:image" => p.image = p.image.or(Some(c)),
            "og:site_name" => p.site = p.site.or(Some(c)),
            _ => {}
        }
    }
    let title = og_title.or(tw_title).or_else(|| TITLE.captures(html).map(|c| html_unescape(c[1].trim())))?;
    p.title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if p.title.is_empty() {
        return None;
    }
    p.description = og_desc.or(desc).map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "));
    // 縮圖網址補成完整網址
    p.image = p.image.and_then(|i| {
        if i.starts_with("https://") || i.starts_with("http://") {
            Some(i)
        } else if let Some(rest) = i.strip_prefix("//") {
            Some(format!("https://{rest}"))
        } else if i.starts_with('/') {
            let (scheme, rest) = page_url.split_once("://")?;
            let host = rest.split(['/', '?', '#']).next()?;
            Some(format!("{scheme}://{host}{i}"))
        } else {
            None
        }
    });
    Some(p)
}

/// 網址的主機名稱（去掉 www.），顯示在預覽卡片上
pub fn host_of(url: &str) -> String {
    split_url(url).map(|(h, ..)| h.trim_start_matches("www.").to_string()).unwrap_or_default()
}

/// 星期幾（0 = 日）
fn weekday(y: i32, m: u32, d: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    ((y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d as i32).rem_euclid(7)) as usize
}

const WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

fn fmt_date(y: i32, m: u32, d: u32, hm: Option<(u32, u32)>) -> String {
    let mut s = format!("{y:04}-{m:02}-{d:02} {}", WEEK[weekday(y, m, d)]);
    if let Some((h, min)) = hm {
        s.push_str(&format!(" {h:02}:{min:02}"));
    }
    s
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// 發文時間「Wed Dec  9 23:39:53 2026」→（年、月、日、時、分）
pub fn parse_post_time(s: &str) -> Option<(i32, u32, u32, u32, u32)> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() != 5 {
        return None;
    }
    let m = MONTHS.iter().position(|x| *x == p[1])? as u32 + 1;
    let d: u32 = p[2].parse().ok()?;
    let mut hms = p[3].split(':');
    let h: u32 = hms.next()?.parse().ok()?;
    let min: u32 = hms.next()?.parse().ok()?;
    let y: i32 = p[4].parse().ok()?;
    ((1..=31).contains(&d) && h < 24 && min < 60).then_some((y, m, d, h, min))
}

/// 發文時間 → 「2026-12-09 Wed 23:39」；看不懂的照原樣
pub fn post_time(s: &str) -> String {
    match parse_post_time(s) {
        Some((y, m, d, h, min)) => fmt_date(y, m, d, Some((h, min))),
        None => s.trim().to_string(),
    }
}

static PUSH_TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d{1,2})/(\d{1,2})(?:\s+(\d{1,2}):(\d{2}))?").unwrap());

/// 推文時間「12/10 01:23」（PTT 沒有年份）→「2026-12-10 Thu 01:23」：用發文的年份，
/// 推文月份比發文早就是跨年後的推文。不知道發文時間時照原樣
pub fn push_time(post: Option<(i32, u32)>, t: &str) -> String {
    let (Some((py, pm)), Some(c)) = (post, PUSH_TIME.captures(t)) else {
        return t.trim().to_string();
    };
    let (Ok(m), Ok(d)) = (c[1].parse::<u32>(), c[2].parse::<u32>()) else {
        return t.trim().to_string();
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return t.trim().to_string();
    }
    let y = if m < pm { py + 1 } else { py };
    let hm = c.get(3).zip(c.get(4)).and_then(|(h, mi)| Some((h.as_str().parse().ok()?, mi.as_str().parse().ok()?)));
    fmt_date(y, m, d, hm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn quotes_and_signature() {
        let b = blocks(&s(&[
            "※ 引述《abc (小明)》之銘言：",
            ": 第一行",
            ": : 更早的",
            "",
            "我的回覆",
            "",
            "--",
            "※ 發信站: 批踢踢實業坊(ptt.cc), 來自: 1.2.3.4 (臺灣)",
        ]));
        assert_eq!(
            b,
            vec![
                Block::Quote { header: Some("※ 引述《abc (小明)》之銘言：".into()), lines: vec![(1, "第一行".into()), (2, "更早的".into())] },
                Block::Text(s(&["我的回覆"])),
                Block::Sys(s(&["※ 發信站: 批踢踢實業坊(ptt.cc), 來自: 1.2.3.4 (臺灣)"])),
            ]
        );
    }

    #[test]
    fn blank_lines_inside_a_quote_keep_it_together() {
        let b = blocks(&s(&["※ 引述《abc》之銘言", ": 第一段", "", ": 第二段", "", "回覆"]));
        assert_eq!(
            b,
            vec![
                Block::Quote { header: Some("※ 引述《abc》之銘言".into()), lines: vec![(1, "第一段".into()), (1, String::new()), (1, "第二段".into())] },
                Block::Text(s(&["回覆"])),
            ]
        );
    }

    #[test]
    fn wrapped_quote_tail_joins_previous_line() {
        let long = format!(": {}", "字".repeat(38));
        let b = blocks(&s(&[&long, "日", "", "回覆"]));
        match &b[0] {
            Block::Quote { lines, .. } => assert!(lines[0].1.ends_with("字日")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn urls_stop_before_chinese() {
        assert_eq!(spans("看 https://youtu.be/JrXQcLdUIpw乾那賽"), vec![Span::Text("看 ".into()), Span::Url("https://youtu.be/JrXQcLdUIpw".into()), Span::Text("乾那賽".into())]);
    }

    #[test]
    fn article_codes() {
        let sp = spans("※ [本文轉錄自 NBA 看板 #1h5uvh1m ]");
        assert!(sp.contains(&Span::Ref { text: "NBA 看板 #1h5uvh1m".into(), board: Some("NBA".into()), aid: "1h5uvh1m".into() }), "{sp:?}");
        let sp = spans("文章代碼(AID): #1h5uvh1m (NBA)");
        assert!(sp.contains(&Span::Ref { text: "#1h5uvh1m (NBA)".into(), board: Some("NBA".into()), aid: "1h5uvh1m".into() }), "{sp:?}");
        let sp = spans("請看 #1h5uvh1m 那篇");
        assert!(sp.contains(&Span::Ref { text: "#1h5uvh1m".into(), board: None, aid: "1h5uvh1m".into() }), "{sp:?}");
        // hashtag、不像文章的代碼不算
        assert!(spans("#hashtags_").iter().all(|x| matches!(x, Span::Text(_))));
        assert!(spans("#00000000").iter().all(|x| matches!(x, Span::Text(_))));
        assert!(spans("a#1h5uvh1m").iter().all(|x| matches!(x, Span::Text(_))));
    }

    #[test]
    fn media_kinds() {
        assert_eq!(media("https://imgur.com/AbCd123"), Some(Media::Image("https://i.imgur.com/AbCd123.jpg".into())));
        assert_eq!(media("https://i.imgur.com/AbCd123.gif"), Some(Media::Image("https://i.imgur.com/AbCd123.gif".into())));
        assert_eq!(media("https://imgur.com/a/AbCd123"), None);
        assert_eq!(media("https://i.verb.tw/abcd12"), Some(Media::Image("https://i.verb.tw/abcd12.jpg".into())));
        assert_eq!(media("http://example.com/x/pic.PNG?x=1"), Some(Media::Image("https://example.com/x/pic.PNG?x=1".into())));
        assert_eq!(media("https://example.com/page"), None);
        assert_eq!(
            media("https://www.youtube.com/watch?v=JrXQcLdUIpw&t=1m30s"),
            Some(Media::YouTube { id: "JrXQcLdUIpw".into(), start: 90, thumb: "https://i.ytimg.com/vi/JrXQcLdUIpw/hqdefault.jpg".into() })
        );
        assert!(matches!(media("https://youtube.com/shorts/JrXQcLdUIpw"), Some(Media::YouTube { .. })));
        assert_eq!(youtube("https://youtu.be/wMHjG-PkHHk&t=2164"), Some(("wMHjG-PkHHk".into(), 2164)));
        assert_eq!(ptt_article("https://www.ptt.cc/bbs/Test/M.1765300000.A.1B2.html"), Some(("Test".into(), "M.1765300000.A.1B2".into())));
    }

    #[test]
    fn open_graph_preview() {
        let html = r#"<html><head><title>備用標題</title>
<meta property="og:title" content="Rust &amp; GPUI 入門">
<meta name="description" content="一般說明">
<meta property="og:description" content='OG 說明 &#x27;引號&#39;'>
<meta property="og:image" content="/img/cover.png">
<meta property="og:site_name" content="範例網站">
</head>"#;
        let p = parse_preview(html, "https://example.com/post/1").unwrap();
        assert_eq!(p.title, "Rust & GPUI 入門");
        assert_eq!(p.description.as_deref(), Some("OG 說明 'quote'".replace("quote", "引號").as_str()));
        assert_eq!(p.image.as_deref(), Some("https://example.com/img/cover.png"));
        assert_eq!(p.site.as_deref(), Some("範例網站"));
        // 沒有 og:title 時用 <title>
        let p = parse_preview("<title> 只有 \n 標題 </title>", "https://a.b/").unwrap();
        assert_eq!(p.title, "只有 標題");
        assert_eq!(parse_preview("<p>沒有標題</p>", "https://a.b/"), None);
        assert_eq!(html_unescape("a &amp;&lt;b&gt; &#26360; &bogus; &"), "a &<b> 書 &bogus; &");
        assert_eq!(host_of("https://www.example.com:8080/x?y"), "example.com");
    }

    #[test]
    fn aid_round_trip() {
        let pid = "M.1765300000.A.1B2";
        let aid = crate::aid::from_pid(pid).unwrap();
        assert_eq!(aid_to_pid(&aid).as_deref(), Some(pid));
    }

    #[test]
    fn times() {
        assert_eq!(post_time("Wed Dec  9 23:39:53 2026"), "2026-12-09 Wed 23:39");
        assert_eq!(push_time(Some((2026, 12)), "12/10 01:23"), "2026-12-10 Thu 01:23");
        // 十二月的文章、一月的推文：隔年
        assert_eq!(push_time(Some((2026, 12)), "01/02 08:00"), "2027-01-02 Sat 08:00");
        assert_eq!(push_time(None, "12/10 01:23"), "12/10 01:23");
        assert_eq!(weekday(2000, 1, 1), 6);
    }
}
