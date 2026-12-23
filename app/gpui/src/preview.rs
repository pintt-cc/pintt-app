//! 網址預覽（同 PinTT 網站的連結卡片）：一般網頁讀 Open Graph（標題、說明、縮圖、網站名），
//! YouTube 問官方的 oEmbed（影片標題、頻道）。
//!
//! - 段落捲到畫面上才抓（看不到的不抓）；同一個網址只抓一次，結果留在記憶體
//! - 只要網頁開頭（Range 前 512 KB），標題與縮圖都在 <head> 裡
//! - 抓不到、沒有標題：卡片只顯示網域與網址，照樣可以點

use futures::AsyncReadExt;
use gpui::{App, WeakEntity};
use http_client::{AsyncBody, http};
use ptt_core::rich::{self, Preview};
use std::cell::RefCell;
use std::collections::HashMap;

const HEAD_BYTES: u64 = 512 * 1024;

enum State {
    Loading,
    Done(Option<Preview>),
}

thread_local! {
    static CACHE: RefCell<HashMap<String, State>> = RefCell::new(HashMap::new());
}

/// 網址裡要編碼的字元（放進 oEmbed 的查詢字串）
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// 放進別處（PinTT）已經抓好的預覽：之後 `get` 直接用，不用再抓網頁
pub fn seed(url: &str, p: Preview) {
    CACHE.with(|c| {
        c.borrow_mut().insert(url.to_string(), State::Done(Some(p)));
    });
}

/// 已經有結果就回傳（`Some(None)` = 抓過但沒有預覽）；第一次問到就開始抓，抓到後讓 `notify` 重畫
pub fn get<V: 'static>(url: &str, youtube: bool, notify: &WeakEntity<V>, cx: &mut App) -> Option<Option<Preview>> {
    let hit = CACHE.with(|c| {
        c.borrow().get(url).map(|s| match s {
            State::Loading => None,
            State::Done(p) => Some(p.clone()),
        })
    });
    if let Some(r) = hit {
        return r;
    }
    CACHE.with(|c| c.borrow_mut().insert(url.to_string(), State::Loading));
    let fetch = if youtube { format!("https://www.youtube.com/oembed?format=json&url={}", encode(url)) } else { url.to_string() };
    let client = cx.http_client();
    let key = url.to_string();
    let notify = notify.clone();
    cx.spawn(async move |cx| {
        let result: Option<Preview> = async {
            let req = http::Request::get(&fetch).header("Range", format!("bytes=0-{}", HEAD_BYTES - 1)).body(AsyncBody::empty()).ok()?;
            let res = client.send(req).await.ok()?;
            if !res.status().is_success() {
                return None;
            }
            // 圖片、影片、PDF 不是網頁
            let ct = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
            if !ct.is_empty() && !ct.contains("html") && !ct.contains("json") {
                return None;
            }
            let mut body = Vec::new();
            res.into_body().take(HEAD_BYTES).read_to_end(&mut body).await.ok()?;
            let text = String::from_utf8_lossy(&body);
            if youtube {
                let v: serde_json::Value = serde_json::from_str(&text).ok()?;
                let title = v["title"].as_str()?.to_string();
                let site = v["author_name"].as_str().map(|a| format!("YouTube · {a}")).or(Some("YouTube".into()));
                Some(Preview { title, description: None, image: None, site })
            } else {
                rich::parse_preview(&text, &key)
            }
        }
        .await;
        // 抓的時候 PinTT 已經給了（seed）就用 PinTT 的
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if !matches!(c.get(&key), Some(State::Done(Some(_)))) {
                c.insert(key, State::Done(result));
            }
        });
        let _ = notify.update(cx, |_, cx| cx.notify());
    })
    .detach();
    None
}
