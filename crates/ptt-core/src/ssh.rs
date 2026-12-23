//! SSH 連線：連 `bbs@ptt.cc:22`。SSH 這層不用密碼，PTT 帳密是進去後在 BBS 畫面上輸入的。
//!
//! 主機金鑰一定要比對：`pins` 是已知的 PTT 主機金鑰指紋（SHA256），不符就拒絕連線。
//! `pins` 為空時只在探測工具裡允許（首次取得指紋用），App 不允許。

use russh::client;
use russh::keys::{HashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const HOST: &str = "ptt.cc";
pub const PORT: u16 = 22;
pub const USER: &str = "bbs";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("主機金鑰不符（{0}），可能有人攔截連線，已中止")]
    HostKey(String),
    #[error("SSH 認證被拒")]
    Auth,
    #[error("連線已關閉")]
    Closed,
    /// 連不上 SSH 的埠（逾時或被拒）。ptt.cc 的 SSH 只開在 22 埠（2026-12-12 實測 443、3000、8888 都沒有），
    /// 學校、公司、公共 Wi-Fi 常擋這個埠
    #[error("連不上 {0} 的 SSH（{1} 埠）。有些學校、公司或公共 Wi-Fi 會擋這個埠，可以換個網路再試；也可以先用「不登入，瀏覽 ptt.cc（唯讀）」")]
    Unreachable(String, u16),
    #[error(transparent)]
    Ssh(#[from] russh::Error),
}

struct Handler {
    pins: Vec<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Handler {
    type Error = Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        // PTT 用一般主機金鑰；憑證形式一律不接受
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Err(Error::HostKey("伺服器送來憑證而不是主機金鑰".into()));
        };
        let fp = key.fingerprint(HashAlg::Sha256).to_string();
        *self.seen.lock().expect("lock") = Some(fp.clone());
        if self.pins.is_empty() || self.pins.iter().any(|p| p == &fp) {
            Ok(true)
        } else {
            Err(Error::HostKey(fp))
        }
    }
}

pub struct Session {
    handle: client::Handle<Handler>,
    channel: russh::Channel<client::Msg>,
    /// 伺服器主機金鑰的 SHA256 指紋
    pub fingerprint: String,
}

/// 建立 TCP 連線最多等多久
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

impl Session {
    pub async fn connect(host: &str, port: u16, pins: &[String], cols: u32, rows: u32) -> Result<Session, Error> {
        let seen = Arc::new(Mutex::new(None));
        let handler = Handler { pins: pins.to_vec(), seen: seen.clone() };
        let config = Arc::new(client::Config {
            inactivity_timeout: Some(Duration::from_secs(600)),
            // 每 30 秒確認一次對方還在：手機切到背景、換網路時連線常被默默掐掉，
            // 連續 3 次沒回應就當成斷線（App 會自動重新登入），不必等到下一個操作逾時
            keepalive_interval: Some(Duration::from_secs(30)),
            keepalive_max: 3,
            ..Default::default()
        });
        // 自己先建 TCP 連線並限時：被防火牆默默丟掉封包時，系統預設要等兩分鐘才放棄
        let stream = match tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect((host, port))).await {
            Ok(Ok(s)) => s,
            Ok(Err(_)) | Err(_) => return Err(Error::Unreachable(host.to_string(), port)),
        };
        let mut handle = client::connect_stream(config, stream, handler).await?;
        let fingerprint = seen.lock().expect("lock").clone().unwrap_or_default();
        let ok = handle.authenticate_none(USER).await?.success()
            || handle.authenticate_password(USER, "").await?.success();
        if !ok {
            return Err(Error::Auth);
        }
        let channel = handle.channel_open_session().await?;
        channel.request_pty(false, "vt100", cols, rows, 0, 0, &[]).await?;
        channel.request_shell(false).await?;
        Ok(Session { handle, channel, fingerprint })
    }

    pub async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.channel.data(bytes).await?;
        Ok(())
    }

    /// 等下一段資料；`None` = 這段時間內沒有新資料
    pub async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        loop {
            match tokio::time::timeout(wait, self.channel.wait()).await {
                Err(_) => return Ok(None),
                Ok(None) | Ok(Some(ChannelMsg::Eof)) | Ok(Some(ChannelMsg::Close)) => return Err(Error::Closed),
                Ok(Some(ChannelMsg::Data { data })) => return Ok(Some(data.to_vec())),
                Ok(Some(_)) => continue,
            }
        }
    }

    /// 收資料直到安靜 `quiet` 這麼久（畫面畫完）或超過 `max`
    pub async fn drain(&mut self, quiet: Duration, max: Duration) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + max;
        while tokio::time::Instant::now() < deadline {
            match self.recv(quiet).await? {
                Some(chunk) => out.extend_from_slice(&chunk),
                None if !out.is_empty() => break,
                None => {}
            }
        }
        Ok(out)
    }

    pub async fn close(self) {
        let _ = self.channel.eof().await;
        let _ = self.handle.disconnect(Disconnect::ByApplication, "", "zh-TW").await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn closed_port_gives_a_clear_message() {
        // 本機 1 埠沒有服務：連線被拒 → 說明可能是網路擋了 SSH
        match Session::connect("127.0.0.1", 1, &[], 80, 24).await {
            Err(e @ Error::Unreachable(..)) => assert!(e.to_string().contains("唯讀"), "{e}"),
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("不該連得上"),
        }
    }
}
