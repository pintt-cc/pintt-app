//! GPUI 的 HTTP 客戶端：文章裡的圖片、YouTube 預覽圖由 GPUI 的 `img` 下載，經過這裡。
//! 用 ptt-core 的 reqwest（Android 的憑證設定與網頁版相同），跑在自己的小 tokio 執行緒池上。
//!
//! - 照實標示 User-Agent（品牌設定）
//! - 預設不送 Referer；少數圖床沒有 Referer 一律拒絕（verb.tw），只送 PinTT 網域，不送文章網址（同 PinTT 網站）
//! - 單一回應最多 20 MB
//! - 圖片存一份在手機上（App 資料夾的 images/，最多約 200 MB，滿了先丟最舊的）：
//!   重開文章、重開 App 時直接讀檔，不用再下載

use futures::future::BoxFuture;
use http_client::http::{self, HeaderValue};
use http_client::{AsyncBody, HttpClient, Response, Url};
use ptt_core::reqwest;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_BYTES: u64 = 20 * 1024 * 1024;
const NEED_REFERER: [&str; 1] = ["verb.tw"];

/// 記憶體圖片快取上限（24 MB，單張 <= 4 MB 才放進 RAM）：縮圖、封面圖與重開文章零磁碟 I/O 秒顯
const MEM_CACHE_MAX: usize = 24 * 1024 * 1024;
const MEM_ENTRY_MAX: usize = 4 * 1024 * 1024;

/// 圖片快取上限（超過就刪到 CACHE_KEEP）
const CACHE_MAX: u64 = 200 * 1024 * 1024;
const CACHE_KEEP: u64 = 150 * 1024 * 1024;

#[derive(Default)]
struct MemCache {
    map: HashMap<String, (String, bytes::Bytes)>,
    order: VecDeque<String>,
    total: usize,
}

impl MemCache {
    fn get(&self, key: &str) -> Option<(String, bytes::Bytes)> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, ct: String, data: bytes::Bytes) {
        let len = data.len();
        if len == 0 || len > MEM_ENTRY_MAX {
            return;
        }
        if let Some((_, old)) = self.map.remove(&key) {
            self.total = self.total.saturating_sub(old.len());
        }
        while self.total + len > MEM_CACHE_MAX {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some((_, old)) = self.map.remove(&oldest) {
                self.total = self.total.saturating_sub(old.len());
            }
        }
        self.total += len;
        self.order.push_back(key.clone());
        self.map.insert(key, (ct, data));
    }
}

pub struct Client {
    http: reqwest::Client,
    rt: tokio::runtime::Runtime,
    ua: HeaderValue,
    /// 圖片快取的資料夾
    cache: Option<std::path::PathBuf>,
    mem: Arc<Mutex<MemCache>>,
}

impl Client {
    pub fn new(user_agent: &str, cache: Option<std::path::PathBuf>) -> anyhow::Result<Client> {
        let http = ptt_core::web::http_client(user_agent, Duration::from_secs(30)).map_err(|e| anyhow::anyhow!("{e}"))?;
        // 4 條：一篇文章常有十幾張圖，同時多下載幾張
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).thread_name("pintt-http").enable_all().build()?;
        if let Some(dir) = &cache {
            let _ = std::fs::create_dir_all(dir);
            let dir = dir.clone();
            rt.spawn_blocking(move || trim_cache(&dir));
        }
        Ok(Client { http, rt, ua: HeaderValue::from_str(user_agent)?, cache, mem: Arc::new(Mutex::new(MemCache::default())) })
    }
}

/// 快取檔名：網址的雜湊
fn cache_file(dir: &std::path::Path, uri: &str) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    uri.hash(&mut h);
    dir.join(format!("{:016x}", h.finish()))
}

/// 快取檔：第一行是 Content-Type，後面是圖片（不改 mtime，減少手機閃存額外寫入）
fn read_cache(path: &std::path::Path) -> Option<(String, Vec<u8>)> {
    let data = std::fs::read(path).ok()?;
    let nl = data.iter().position(|b| *b == b'\n')?;
    let ct = String::from_utf8(data[..nl].to_vec()).ok()?;
    Some((ct, data[nl + 1..].to_vec()))
}

fn write_cache(path: &std::path::Path, ct: &str, bytes: &[u8]) {
    let tmp = path.with_extension("tmp");
    let mut data = Vec::with_capacity(ct.len() + 1 + bytes.len());
    data.extend_from_slice(ct.as_bytes());
    data.push(b'\n');
    data.extend_from_slice(bytes);
    if std::fs::write(&tmp, data).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// 快取太大：刪掉最久沒用的
fn trim_cache(dir: &std::path::Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= CACHE_MAX {
        return;
    }
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= CACHE_KEEP {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

fn needs_referer(uri: &str) -> bool {
    let host = uri.split("://").nth(1).and_then(|r| r.split(['/', '?', ':']).next()).unwrap_or("");
    NEED_REFERER.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.ua)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, req: http::Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let http = self.http.clone();
        let (parts, _body) = req.into_parts();
        let uri = parts.uri.to_string();
        // 只快取一般的 GET（不含只要開頭的 Range，例如網址預覽）
        let cacheable = parts.method == http::Method::GET && !parts.headers.contains_key("range");
        // 1. 記憶體快取命中：零執行緒切換、零磁碟 I/O 直接回傳
        if cacheable
            && let Some((ct, bytes)) = self.mem.lock().ok().and_then(|m| m.get(&uri))
        {
            return Box::pin(async move {
                Ok(Response::builder().status(200).header("content-type", ct).body(AsyncBody::from_bytes(bytes))?)
            });
        }
        let cache = self.cache.clone().filter(|_| cacheable).map(|d| cache_file(&d, &uri));
        let mem = self.mem.clone();
        let task = self.rt.spawn(async move {
            if let Some(path) = &cache {
                let p = path.clone();
                if let Ok(Some((ct, bytes))) = tokio::task::spawn_blocking(move || read_cache(&p)).await {
                    let b = bytes::Bytes::from(bytes);
                    if let Ok(mut m) = mem.lock() {
                        m.insert(uri.clone(), ct.clone(), b.clone());
                    }
                    return Ok::<_, anyhow::Error>((200, vec![("content-type".to_string(), ct.into_bytes())], b));
                }
            }
            let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())?;
            let mut rb = http.request(method, &uri);
            for (k, v) in parts.headers.iter() {
                rb = rb.header(k.as_str(), v.as_bytes());
            }
            if needs_referer(&uri) {
                rb = rb.header("Referer", "https://pintt.cc/");
            }
            let res = rb.send().await?;
            if res.content_length().is_some_and(|n| n > MAX_BYTES) {
                anyhow::bail!("太大（{} bytes）", res.content_length().unwrap_or(0));
            }
            let status = res.status().as_u16();
            let headers: Vec<(String, Vec<u8>)> = res.headers().iter().map(|(k, v)| (k.as_str().to_string(), v.as_bytes().to_vec())).collect();
            let bytes = res.bytes().await?;
            if bytes.len() as u64 > MAX_BYTES {
                anyhow::bail!("太大（{} bytes）", bytes.len());
            }
            // 圖片：寫進記憶體與磁碟快取
            let ct = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).and_then(|(_, v)| std::str::from_utf8(v).ok()).unwrap_or("").to_string();
            if cacheable && status == 200 && ct.starts_with("image/") && !bytes.is_empty() {
                if let Ok(mut m) = mem.lock() {
                    m.insert(uri.clone(), ct.clone(), bytes.clone());
                }
                if let Some(path) = cache {
                    let b = bytes.clone();
                    tokio::task::spawn_blocking(move || write_cache(&path, &ct, &b));
                }
            }
            Ok::<_, anyhow::Error>((status, headers, bytes))
        });
        Box::pin(async move {
            let (status, headers, bytes) = task.await??;
            let mut b = Response::builder().status(status);
            for (k, v) in headers {
                b = b.header(k, v);
            }
            Ok(b.body(AsyncBody::from_bytes(bytes))?)
        })
    }
}
