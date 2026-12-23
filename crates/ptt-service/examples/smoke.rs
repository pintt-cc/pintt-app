//! 實機冒煙測試（會連到 PTT）：登入 → 我的最愛 → 進看板 → 讀最新一篇。只讀，不推文、不發文。
//! 帳密從環境變數 PTT_USER／PTT_PASS 讀（scripts/service-smoke.sh 從 PTT_ENV_FILE 轉進來），不印出。
//! 用法：PTT_SITE=ptt2.cc PTT_BOARD=Test cargo run -p ptt-service --example smoke

use ptt_core::session::Target;
use ptt_service::{Config, Login, Service};
use std::time::Instant;

fn main() {
    let site = std::env::var("PTT_SITE").unwrap_or_else(|_| "ptt2.cc".into());
    let board = std::env::var("PTT_BOARD").unwrap_or_else(|_| "Test".into());
    let user = std::env::var("PTT_USER").expect("PTT_USER");
    let pass = std::env::var("PTT_PASS").expect("PTT_PASS");
    let (svc, _events) = Service::start(Config::default()).expect("start");
    // 呼叫端用自己的小 runtime（和 actor 的 runtime 分開，模擬 GPUI 那樣的外部 executor）
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let t = Instant::now();
        match svc.login(&site, &user, &pass, false).await {
            Ok(Login::Ok) => println!("login ok ({} ms)", t.elapsed().as_millis()),
            Ok(Login::NeedOtp) => {
                println!("need otp; stop");
                return;
            }
            Err(e) => {
                println!("login failed: {} ({})", e.kind, e.message);
                return;
            }
        }
        let t = Instant::now();
        match svc.favorites().await {
            Ok(rows) => println!("favorites: {} rows ({} ms)", rows.len(), t.elapsed().as_millis()),
            Err(e) => {
                println!("favorites failed: {} ({})", e.kind, e.message);
                return;
            }
        }
        let t = Instant::now();
        let list = match svc.open_board(&board).await {
            Ok(l) => l,
            Err(e) => {
                println!("open board failed: {} ({})", e.kind, e.message);
                return;
            }
        };
        println!("board {}: {} items ({} ms)", list.board, list.items.len(), t.elapsed().as_millis());
        // 推文最多的一篇（通常比較長、要翻好幾頁）
        let Some(newest) = list.items.iter().filter(|i| !i.pinned).max_by_key(|i| i.net).and_then(|i| i.number) else {
            println!("no articles");
            return;
        };
        let t = Instant::now();
        match svc.read(&board, Target::Number(newest)).await {
            Ok(a) => println!("article #{newest}: {} body lines, {} replies ({} ms)", a.body.len(), a.replies.len(), t.elapsed().as_millis()),
            Err(e) => println!("read failed: {} ({})", e.kind, e.message),
        }
        let _ = svc.logout().await;
        println!("done");
    });
}
