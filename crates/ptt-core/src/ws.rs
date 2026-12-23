//! WebSocket（`wss://ws.ptt.cc/bbs`、`wss://ws.ptt2.cc/bbs`）備援連線：
//! 當學校、公司或公共 Wi-Fi 封鎖 SSH 22 埠時，自動改走 HTTPS 443 埠的官方 WebSocket 連線，
//! 透過 TLS（`webpki-roots`）驗證伺服器憑證並以 Telnet NAWS 協商 80×80 終端機視窗大小。
//!
//! 實作輕量 RFC 6455 WebSocket 與 Telnet IAC 處理，完全重用現有的 `rustls`／`tokio-rustls`／`base64`，
//! 不增加任何外部 crate 依賴。

use base64::Engine;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

// Telnet 指令常數（RFC 854 / RFC 1073 / RFC 1091）
const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;
const OPT_BINARY: u8 = 0;
const OPT_ECHO: u8 = 1;
const OPT_SGA: u8 = 3;
const OPT_TTYPE: u8 = 24;
const OPT_NAWS: u8 = 31;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("不支援這個站台的 WebSocket 備援連線（{0}）")]
    Unsupported(String),
    #[error("連不上 {0} 的 WebSocket（443 埠）")]
    Unreachable(String),
    #[error("WebSocket TLS 設定失敗：{0}")]
    Tls(String),
    #[error("WebSocket 握手失敗：{0}")]
    Handshake(String),
    #[error("連線已關閉")]
    Closed,
    #[error("WebSocket 傳輸錯誤：{0}")]
    Io(#[from] std::io::Error),
}

/// 已知支援官方 WebSocket 443 連線的站台：（WS 主機, 路徑, Origin）
pub fn endpoint(site: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match site.to_ascii_lowercase().as_str() {
        "ptt.cc" => Some(("ws.ptt.cc", "/bbs", "https://term.ptt.cc")),
        "ptt2.cc" => Some(("ws.ptt2.cc", "/bbs", "https://term.ptt.cc")),
        _ => None,
    }
}

pub struct Session {
    stream: TlsStream<TcpStream>,
    read_buf: Vec<u8>,
    cols: u16,
    rows: u16,
    telnet: TelnetState,
    mask_seed: u64,
    last_tx: Instant,
}

impl Session {
    pub async fn connect(site: &str, cols: u16, rows: u16) -> Result<Session, Error> {
        let (ws_host, path, origin) = endpoint(site).ok_or_else(|| Error::Unsupported(site.to_string()))?;
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let tls_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Tls(e.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let tcp = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((ws_host, 443))).await {
            Ok(Ok(s)) => s,
            Ok(Err(_)) | Err(_) => return Err(Error::Unreachable(ws_host.to_string())),
        };
        let _ = tcp.set_nodelay(true);
        let server_name = rustls::pki_types::ServerName::try_from(ws_host.to_string()).map_err(|e| Error::Tls(e.to_string()))?;
        let connector = TlsConnector::from(Arc::new(tls_cfg));
        let mut stream = tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(server_name, tcp))
            .await
            .map_err(|_| Error::Unreachable(ws_host.to_string()))?
            .map_err(|e| Error::Tls(e.to_string()))?;

        let mut seed = init_seed();
        let key_bytes = next_16_bytes(&mut seed);
        let key_b64 = base64::engine::general_purpose::STANDARD.encode(key_bytes);
        let req = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: {ws_host}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key_b64}\r\n\
             Sec-WebSocket-Version: 13\r\n\
             Origin: {origin}\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await?;
        stream.flush().await?;

        // 讀取 HTTP 101 握手回應，保留 \r\n\r\n 之後可能緊接送來的第一個 WebSocket 訊框
        let mut buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 1024];
        let header_end = loop {
            if let Some(pos) = find_crlf2(&buf) {
                break pos;
            }
            if buf.len() > 16 * 1024 {
                return Err(Error::Handshake("回應標頭過長".into()));
            }
            let n = tokio::time::timeout(CONNECT_TIMEOUT, stream.read(&mut tmp))
                .await
                .map_err(|_| Error::Handshake("握手逾時".into()))??;
            if n == 0 {
                return Err(Error::Closed);
            }
            buf.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..header_end]);
        let status_line = head.lines().next().unwrap_or("");
        if !status_line.contains(" 101 ") {
            return Err(Error::Handshake(format!("伺服器拒絕升級：{status_line}")));
        }
        let expected_accept = ws_accept(&key_b64);
        let accept_ok = head.lines().skip(1).any(|line| {
            let Some((k, v)) = line.split_once(':') else { return false };
            k.trim().eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == expected_accept
        });
        if !accept_ok {
            return Err(Error::Handshake("Sec-WebSocket-Accept 驗證不符".into()));
        }
        let leftover = buf[header_end + 4..].to_vec();
        let mut session = Session {
            stream,
            read_buf: leftover,
            cols,
            rows,
            telnet: TelnetState::default(),
            mask_seed: seed,
            last_tx: Instant::now(),
        };
        // 主動告知終端機視窗大小（80×80）
        let mut init_naws = vec![IAC, WILL, OPT_NAWS];
        init_naws.extend_from_slice(&naws_subnegotiation(cols, rows));
        session.write_frame(0x2, &init_naws).await?;
        Ok(session)
    }

    pub async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.contains(&IAC) {
            let mut escaped = Vec::with_capacity(bytes.len() + 4);
            for &b in bytes {
                escaped.push(b);
                if b == IAC {
                    escaped.push(IAC);
                }
            }
            self.write_frame(0x2, &escaped).await
        } else {
            self.write_frame(0x2, bytes).await
        }
    }

    /// 等下一段 BBS 畫面資料；`None` = 這段時間內沒有新資料
    pub async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        let deadline = tokio::time::Instant::now() + wait;
        // 閒置超過 30 秒送一次 WebSocket Ping，避免 NAT／代理伺服器默默切斷 443 連線
        if self.last_tx.elapsed() >= Duration::from_secs(30) {
            self.write_frame(0x9, b"ptt").await?;
        }
        loop {
            if let Some((opcode, payload)) = try_decode_frame(&mut self.read_buf)? {
                match opcode {
                    0x0 | 0x1 | 0x2 => {
                        let (out, reply) = self.telnet.feed(&payload, self.cols, self.rows);
                        if !reply.is_empty() {
                            self.write_frame(0x2, &reply).await?;
                        }
                        if !out.is_empty() {
                            return Ok(Some(out));
                        }
                        continue;
                    }
                    0x8 => return Err(Error::Closed),
                    0x9 => {
                        self.write_frame(0xA, &payload).await?;
                        continue;
                    }
                    0xA => continue,
                    _ => continue,
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let mut tmp = [0u8; 4096];
            match tokio::time::timeout(deadline - now, self.stream.read(&mut tmp)).await {
                Err(_) => return Ok(None),
                Ok(Ok(0)) => return Err(Error::Closed),
                Ok(Ok(n)) => self.read_buf.extend_from_slice(&tmp[..n]),
                Ok(Err(e)) => return Err(Error::Io(e)),
            }
        }
    }

    async fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), Error> {
        let mask = next_mask(&mut self.mask_seed);
        let frame = encode_client_frame(opcode, payload, mask);
        self.stream.write_all(&frame).await?;
        self.stream.flush().await?;
        self.last_tx = Instant::now();
        Ok(())
    }
}

fn find_crlf2(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn init_seed() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().hash(&mut h);
    (&h as *const _ as usize).hash(&mut h);
    h.finish() | 1
}

fn xorshift64(seed: &mut u64) -> u64 {
    let mut x = *seed;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *seed = x;
    x
}

fn next_mask(seed: &mut u64) -> [u8; 4] {
    (xorshift64(seed) as u32).to_be_bytes()
}

fn next_16_bytes(seed: &mut u64) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&xorshift64(seed).to_be_bytes());
    out[8..].copy_from_slice(&xorshift64(seed).to_be_bytes());
    out
}

/// 編碼 RFC 6455 客戶端訊框（含 FIN 與 4-byte 遮罩）
pub(crate) fn encode_client_frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let len = payload.len();
    let mut out = Vec::with_capacity(len + 14);
    out.push(0x80 | (opcode & 0x0f));
    if len < 126 {
        out.push(0x80 | (len as u8));
    } else if len <= 65535 {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        out.push(b ^ mask[i & 3]);
    }
    out
}

/// 嘗試從緩衝區解碼一個完整的 RFC 6455 訊框；資料不足時回傳 `Ok(None)`
pub(crate) fn try_decode_frame(buf: &mut Vec<u8>) -> Result<Option<(u8, Vec<u8>)>, Error> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let opcode = buf[0] & 0x0f;
    let masked = (buf[1] & 0x80) != 0;
    let len7 = (buf[1] & 0x7f) as usize;
    let (payload_len, mut pos) = if len7 < 126 {
        (len7, 2)
    } else if len7 == 126 {
        if buf.len() < 4 {
            return Ok(None);
        }
        (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4)
    } else {
        if buf.len() < 10 {
            return Ok(None);
        }
        let n = u64::from_be_bytes(buf[2..10].try_into().unwrap()) as usize;
        if n > 8 * 1024 * 1024 {
            return Err(Error::Handshake("訊框過大".into()));
        }
        (n, 10)
    };
    let mask = if masked {
        if buf.len() < pos + 4 {
            return Ok(None);
        }
        let m = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
        pos += 4;
        Some(m)
    } else {
        None
    };
    if buf.len() < pos + payload_len {
        return Ok(None);
    }
    let mut payload = buf[pos..pos + payload_len].to_vec();
    buf.drain(..pos + payload_len);
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok(Some((opcode, payload)))
}

fn naws_subnegotiation(cols: u16, rows: u16) -> Vec<u8> {
    let mut out = vec![IAC, SB, OPT_NAWS];
    for b in cols.to_be_bytes().into_iter().chain(rows.to_be_bytes()) {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out.extend_from_slice(&[IAC, SE]);
    out
}

#[derive(Default)]
enum TelnetMode {
    #[default]
    Data,
    Iac,
    Cmd(u8),
    Sb(Vec<u8>),
    SbIac(Vec<u8>),
}

#[derive(Default)]
pub(crate) struct TelnetState {
    mode: TelnetMode,
}

impl TelnetState {
    /// 過濾 Telnet IAC 控制碼並回應 NAWS／TTYPE／ECHO／SGA，回傳（純畫面位元組, 要回傳給伺服器的協商位元組）
    pub(crate) fn feed(&mut self, input: &[u8], cols: u16, rows: u16) -> (Vec<u8>, Vec<u8>) {
        let mut out = Vec::with_capacity(input.len());
        let mut reply = Vec::new();
        for &b in input {
            let mode = std::mem::take(&mut self.mode);
            self.mode = match mode {
                TelnetMode::Data => {
                    if b == IAC {
                        TelnetMode::Iac
                    } else {
                        out.push(b);
                        TelnetMode::Data
                    }
                }
                TelnetMode::Iac => match b {
                    IAC => {
                        out.push(IAC);
                        TelnetMode::Data
                    }
                    DO | DONT | WILL | WONT => TelnetMode::Cmd(b),
                    SB => TelnetMode::Sb(Vec::new()),
                    _ => TelnetMode::Data,
                },
                TelnetMode::Cmd(cmd) => {
                    match cmd {
                        DO => match b {
                            OPT_NAWS => {
                                reply.extend_from_slice(&[IAC, WILL, OPT_NAWS]);
                                reply.extend_from_slice(&naws_subnegotiation(cols, rows));
                            }
                            OPT_TTYPE | OPT_BINARY | OPT_SGA => reply.extend_from_slice(&[IAC, WILL, b]),
                            _ => reply.extend_from_slice(&[IAC, WONT, b]),
                        },
                        WILL => match b {
                            OPT_BINARY | OPT_ECHO | OPT_SGA => reply.extend_from_slice(&[IAC, DO, b]),
                            _ => reply.extend_from_slice(&[IAC, DONT, b]),
                        },
                        _ => {}
                    }
                    TelnetMode::Data
                }
                TelnetMode::Sb(mut sb) => {
                    if b == IAC {
                        TelnetMode::SbIac(sb)
                    } else {
                        if sb.len() < 64 {
                            sb.push(b);
                        }
                        TelnetMode::Sb(sb)
                    }
                }
                TelnetMode::SbIac(mut sb) => {
                    if b == SE {
                        // TTYPE SEND (24, 1) → 回覆 vt100
                        if sb.as_slice() == [OPT_TTYPE, 1] {
                            reply.extend_from_slice(&[IAC, SB, OPT_TTYPE, 0]);
                            reply.extend_from_slice(b"vt100");
                            reply.extend_from_slice(&[IAC, SE]);
                        }
                        TelnetMode::Data
                    } else if b == IAC {
                        if sb.len() < 64 {
                            sb.push(IAC);
                        }
                        TelnetMode::Sb(sb)
                    } else {
                        TelnetMode::Data
                    }
                }
            };
        }
        (out, reply)
    }
}

/// RFC 6455 Sec-WebSocket-Accept 計算（SHA-1 + Base64）
pub(crate) fn ws_accept(key: &str) -> String {
    let mut input = key.as_bytes().to_vec();
    input.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let digest = sha1(&input);
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// RFC 3174 SHA-1（僅供 RFC 6455 握手驗證 Sec-WebSocket-Accept）
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_accept_vector() {
        // RFC 6455 Section 1.3 官方測試向量
        assert_eq!(ws_accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn frame_round_trip_short_and_extended() {
        let mut buf = encode_client_frame(0x2, b"hello ptt", [0x12, 0x34, 0x56, 0x78]);
        let (op, data) = try_decode_frame(&mut buf).unwrap().unwrap();
        assert_eq!(op, 0x2);
        assert_eq!(data, b"hello ptt");
        assert!(buf.is_empty());

        let big = vec![b'A'; 300];
        let mut buf = encode_client_frame(0x2, &big, [0xAA, 0xBB, 0xCC, 0xDD]);
        let (op, data) = try_decode_frame(&mut buf).unwrap().unwrap();
        assert_eq!(op, 0x2);
        assert_eq!(data, big);
    }

    #[test]
    fn telnet_strips_iac_and_answers_naws_and_ttype() {
        let mut t = TelnetState::default();
        let mut input = vec![IAC, DO, OPT_NAWS, IAC, SB, OPT_TTYPE, 1, IAC, SE];
        input.extend_from_slice(b"PTT");
        let (out, reply) = t.feed(&input, 80, 80);
        assert_eq!(out, b"PTT");
        assert!(reply.windows(7).any(|w| w == [IAC, SB, OPT_NAWS, 0, 80, 0, 80]));
        assert!(reply.windows(5).any(|w| w == b"vt100"));
    }
}
