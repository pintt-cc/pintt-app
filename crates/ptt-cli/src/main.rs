//! ptt-cli：在命令列測試 ptt-core（實測階段用，不是給一般使用者的工具）。
//!
//!   ptt-cli probe                     連線、印出主機金鑰指紋與第一個畫面，不登入
//!   ptt-cli probe --pin SHA256:...    同上，但主機金鑰不符就中止
//!   ptt-cli login [--board Stock] [--read] [--pinned] [--older]
//!                                     登入（帳密取自環境變數 PTT_USER、PTT_PASS），
//!                                     成功後可進一個看板（--read 再打開最新一篇），印出畫面就斷線
//!   ptt-cli login --board Test --push-look
//!                                     看最新一篇的推文畫面：按 X 後空白 Enter 取消，不打字、不送出
//!   ptt-cli login --board Test --keys '\e[D'
//!                                     進板後像終端機模式一樣送鍵（\e = Esc、\r = Enter），印出畫面，再試著自動回到看板
//!   ptt-cli login --board Test --post-look
//!                                     看發文會出現哪些畫面：Ctrl-P，類別與標題都直接按 Enter（空標題 PTT 不發文），不打字
//!   ptt-cli login --mail             讀信箱列表（有信時再讀最新一封）
//!   ptt-cli login --favorites [--board Test]
//!                                     讀我的最愛（再從我的最愛直接進看板）
//!   ptt-cli login --step F --step '\r'
//!                                     登入後依序送每一段按鍵、每段之後印出畫面（錄製新畫面用；只送移動與進入的鍵）
//!   ptt-cli login --board Test --push 文字 [--kind push|boo|arrow] --yes-send
//!                                     真的推文到最新一篇（一定要加 --yes-send）
//!
//!   ptt-cli rules-keygen 私鑰檔      產生規則檔的簽章金鑰（私鑰檔權限 600，不會覆蓋已有的檔案），印出公鑰
//!   ptt-cli rules-sign 私鑰檔 規則檔 簽規則檔，寫出「規則檔.sig」
//!   ptt-cli rules-verify 公鑰 規則檔 用公鑰驗證「規則檔」與「規則檔.sig」（App 用同一段程式）
//!
//! 登入規則照 docs/design.md：只試一次、遇到意外畫面就停、不自動重試。
//! 兩步驟驗證碼從標準輸入讀。PTT_KICK=y 才會踢掉其他重複登入的連線（預設不踢）。
//! 密碼不會被印出；--record 會把收到的原始位元組存檔（畫面上會有帳號，分享前要遮掉）。

use anyhow::{bail, Context, Result};
use ptt_core::screen::Rules;
use ptt_core::ssh::{Session, HOST, PORT};
use ptt_core::term::{Encoding, Term, COLS, ROWS};
use std::io::Write;
use std::time::Duration;

/// 讀 www.ptt.cc 時的 User-Agent：照實標示是開發用工具
const WEB_UA: &str = "PinTT-dev/0.1 (+https://pintt.cc)";
const QUIET: Duration = Duration::from_millis(1200);
const MAX_WAIT: Duration = Duration::from_secs(12);

struct Probe {
    session: Session,
    term: Term,
    rules: Rules,
    record: Option<std::fs::File>,
    /// 每個畫面的文字也存一份（`--record x.raw` 時寫到 `x.txt`）
    screens: Option<std::fs::File>,
}

impl Probe {
    async fn settle(&mut self) -> Result<()> {
        let bytes = self.session.drain(QUIET, MAX_WAIT).await?;
        if let Some(f) = self.record.as_mut() {
            f.write_all(&bytes)?;
        }
        // 登入後 PTT 改送 UTF-8：整段能當 UTF-8 解、又含非 ASCII，就切換
        if self.term.encoding() == Encoding::Big5 && bytes.iter().any(|&b| b >= 0x80) && std::str::from_utf8(&bytes).is_ok() {
            eprintln!("（偵測到 UTF-8 輸出，切換解碼）");
            self.term.set_encoding(Encoding::Utf8);
        }
        self.term.feed(&bytes);
        // 伺服器的查詢（例如游標位置）要回覆
        let replies = self.term.take_replies();
        if !replies.is_empty() {
            self.session.send(&replies).await?;
        }
        Ok(())
    }

    fn show(&mut self, label: &str) {
        let rec = self.rules.recognize(&self.term);
        let mut out = format!("── {label}：畫面 {:?}，提示 {:?}，編碼 {:?} {}\n", rec.page, rec.prompt.map(|p| p.0), self.term.encoding(), "─".repeat(16));
        for (i, line) in self.term.text().iter().enumerate() {
            out.push_str(&format!("{i:>2}│{line}\n"));
        }
        let unknown = self.term.take_unknown();
        if !unknown.is_empty() {
            out.push_str(&format!("認不得的控制序列：{unknown:?}\n"));
        }
        print!("{out}");
        if let Some(f) = self.screens.as_mut() {
            let _ = f.write_all(out.as_bytes());
        }
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("");
    // 不連線：把錄下的畫面文字（24 列）解析成 JSON，給介面當範例資料
    if let Some(r) = rules_tools(cmd, &args)? {
        return Ok(r);
    }
    if cmd == "parse" {
        let kind = args.get(1).map(String::as_str).unwrap_or("");
        let file = args.get(2).context("用法：ptt-cli parse list|article 畫面檔")?;
        let lines: Vec<String> = std::fs::read_to_string(file)?.lines().map(str::to_string).collect();
        let json = match kind {
            "list" => serde_json::to_string_pretty(&ptt_core::list::parse(&lines).context("不是文章列表")?)?,
            "article" => {
                let page = ptt_core::article::parse(&lines).context("不是文章畫面")?;
                serde_json::to_string_pretty(&ptt_core::article::assemble(&[page]))?
            }
            _ => bail!("只支援 list、article"),
        };
        println!("{json}");
        return Ok(());
    }
    // 讀 www.ptt.cc 網頁版（不用登入）：web-board 看板 [--page N] [--save 檔名]、web-article 看板 文章代碼 [--save 檔名]
    if cmd == "web-board" || cmd == "web-article" {
        let f = ptt_core::web::Fetcher::new(WEB_UA)?;
        let over18 = args.iter().any(|a| a == "--over18");
        let board = args.get(1).context("缺少看板名稱")?;
        if cmd == "web-board" {
            let page: Option<u32> = arg(&args, "--page").and_then(|p| p.parse().ok());
            if let Some(path) = arg(&args, "--save") {
                let p = match page { Some(n) => format!("/bbs/{board}/index{n}.html"), None => format!("/bbs/{board}/index.html") };
                std::fs::write(&path, f.raw(&p, over18).await?)?;
                println!("已存 {path}");
                return Ok(());
            }
            let ip = f.board(board, page, over18).await?;
            println!("看板 {}，上頁 {:?}，{} 篇（置底 {}）", ip.list.board, ip.prev_page, ip.list.items.len(), ip.list.items.iter().filter(|i| i.pinned).count());
            for i in ip.list.items.iter().take(8) {
                println!("  {:>4} {} {:<12} {:?} {}", i.net, i.date, i.author, i.pid, i.title);
            }
        } else {
            let pid = args.get(2).context("缺少文章代碼")?;
            if let Some(path) = arg(&args, "--save") {
                std::fs::write(&path, f.raw(&format!("/bbs/{board}/{pid}.html"), over18).await?)?;
                println!("已存 {path}");
                return Ok(());
            }
            let a = f.article(board, pid, over18).await?;
            println!("{:?}", a.header);
            println!("內文 {} 列、推文 {} 則", a.body.len(), a.replies.len());
            for r in a.replies.iter().take(5) {
                println!("  {} {}: {} ({})", r.kind, r.user, r.text, r.time);
            }
        }
        return Ok(());
    }
    if cmd != "probe" && cmd != "login" {
        bail!("用法：ptt-cli probe [--pin SHA256:...] | ptt-cli login [--pin ...] [--board 看板] [--record 檔名]");
    }
    let pins: Vec<String> = arg(&args, "--pin").into_iter().collect();
    if cmd == "login" && pins.is_empty() {
        bail!("登入一定要指定 --pin（先用 probe 取得並核對主機金鑰指紋）");
    }
    // --host ptt2.cc：PTT2 跑同一套伺服器程式，ptt.cc 的 SSH 連不上時可以拿來測
    let host = arg(&args, "--host").unwrap_or_else(|| HOST.to_string());
    if host != "ptt.cc" && host != "ptt2.cc" {
        bail!("只支援 ptt.cc 與 ptt2.cc");
    }
    if cmd == "login" {
        let flag = |f: &str| args.iter().any(|a| a == f);
        let push = match (arg(&args, "--push"), flag("--yes-send")) {
            (Some(text), true) => {
                let kind = match arg(&args, "--kind").as_deref().unwrap_or("arrow") {
                    "push" => ptt_core::session::PushKind::Push,
                    "boo" => ptt_core::session::PushKind::Boo,
                    "arrow" => ptt_core::session::PushKind::Arrow,
                    k => bail!("不認得的 --kind {k}"),
                };
                Some((kind, text))
            }
            (Some(_), false) => bail!("真的要送出推文請加 --yes-send"),
            (None, _) => None,
        };
        let unescape = |k: &str| k.replace("\\e", "\x1b").replace("\\r", "\r");
        let keys = arg(&args, "--keys").map(|k| unescape(&k));
        let steps: Vec<String> = args.windows(2).filter(|w| w[0] == "--step").map(|w| unescape(&w[1])).collect();
        let post_look = flag("--post-look");
        let opts = Opts { post_look, keys, steps, favorites: flag("--favorites"), mail: flag("--mail"), read: flag("--read"), older: flag("--older"), pinned: flag("--pinned"), push_look: flag("--push-look"), push };
        return login(&host, &pins, arg(&args, "--board"), opts).await;
    }
    println!("連線到 {host}:{PORT}");
    let session = Session::connect(&host, PORT, &pins, COLS as u32, ROWS as u32).await.context("連線失敗")?;
    println!("主機金鑰指紋：{}", session.fingerprint);
    if pins.is_empty() {
        println!("（沒有指定 --pin：這次沒有驗證主機金鑰，只用來取得指紋）");
    }
    let (record, screens) = match arg(&args, "--record") {
        Some(p) => {
            let txt = std::path::Path::new(&p).with_extension("txt");
            (
                Some(std::fs::File::create(&p).with_context(|| format!("無法建立 {p}"))?),
                Some(std::fs::File::create(&txt).with_context(|| format!("無法建立 {}", txt.display()))?),
            )
        }
        None => (None, None),
    };
    let mut p = Probe { session, term: Term::new(), rules: Rules::builtin(), record, screens };
    p.settle().await?;
    p.show("連線後");

    p.session.close().await;
    Ok(())
}

/// 登入、進看板、讀最新一篇：全部用 ptt-core 的 session（App 用的同一套流程）
struct Opts {
    post_look: bool,
    keys: Option<String>,
    steps: Vec<String>,
    favorites: bool,
    mail: bool,
    read: bool,
    older: bool,
    pinned: bool,
    push_look: bool,
    push: Option<(ptt_core::session::PushKind, String)>,
}

async fn login(host: &str, pins: &[String], board: Option<String>, o: Opts) -> Result<()> {
    use ptt_core::session::{Client, Error, Target};
    let Opts { post_look, keys, steps, favorites, mail, read, older, pinned, push_look, push } = o;
    let user = std::env::var("PTT_USER").context("請設定環境變數 PTT_USER")?;
    let pass = std::env::var("PTT_PASS").context("請設定環境變數 PTT_PASS")?;
    let kick = std::env::var("PTT_KICK").map(|v| v == "y").unwrap_or(false);
    println!("連線到 {host}");
    let (mut c, fp) = Client::connect(host, pins, Rules::builtin()).await?;
    println!("主機金鑰指紋：{fp}");
    let show = |c: &Client, label: &str| {
        println!("── {label}：{:?} {}", c.recognize().page, "─".repeat(20));
        for (i, l) in c.screen().iter().enumerate() {
            println!("{i:>2}│{l}");
        }
    };
    let result = async {
        match c.login(&user, &pass, kick).await {
            Err(Error::NeedOtp) => {
                eprint!("請輸入兩步驟驗證碼：");
                let mut code = String::new();
                std::io::stdin().read_line(&mut code)?;
                c.submit_otp(code.trim(), kick).await?;
            }
            other => other?,
        }
        show(&c, "登入成功");
        if favorites {
            let favs = c.favorites().await?;
            println!("我的最愛 {} 個：", favs.len());
            for f in &favs {
                println!("  {:>3} {:<13} {} {} 人氣[{}] 板主[{}]{}", f.number, f.name, f.class, f.title, f.popularity, f.moderators, if f.unread { " 有新文章" } else { "" });
            }
        }
        if mail {
            let box_ = c.mailbox().await?;
            println!("信箱 {} 封", box_.len());
            for m in &box_ {
                println!("  {:>4} {} {} {:<12} {} {}", m.number, m.mark, m.date, m.author, m.kind, m.title);
            }
            if let Some(last) = box_.last() {
                let a = c.read_mail(last.number).await?;
                println!("第 {} 封：{:?}，內文 {} 列", last.number, a.header.as_ref().map(|h| &h.title), a.body.len());
            }
            show(&c, "信箱之後");
        }
        for (i, k) in steps.iter().enumerate() {
            c.terminal_keys(k.as_bytes()).await?;
            show(&c, &format!("第 {} 段按鍵 {:?} 之後", i + 1, k));
        }
        if let Some(b) = board {
            let list = c.enter_board(&b).await?;
            show(&c, &format!("看板 {}", list.board));
            println!("解析出 {} 篇（置底 {} 篇），最新一篇 {:?}", list.items.len(), list.items.iter().filter(|i| i.pinned).count(), list.newest().map(|i| (i.number, &i.title)));
            if read {
                if let Some(n) = list.newest().and_then(|i| i.number) {
                    let a = c.read_article(n).await?;
                    println!("第 {n} 篇：{:?}", a.header.as_ref().map(|h| &h.title));
                    println!("內文 {} 列、推文 {} 則", a.body.len(), a.replies.len());
                    for r in a.replies.iter().take(5) {
                        println!("  {} {}: {}", r.kind, r.user, r.text);
                    }
                    show(&c, "讀完回到列表");
                }
            }
            if pinned {
                if let Some(p) = list.items.iter().find(|i| i.pinned) {
                    let a = c.read_pinned(&p.title).await?;
                    println!("置底「{}」：內文 {} 列、推文 {} 則", p.title, a.body.len(), a.replies.len());
                }
            }
            if let Some(k) = &keys {
                c.terminal_keys(k.as_bytes()).await?;
                show(&c, "送鍵之後");
                match c.enter_board(&b).await {
                    Ok(l) => println!("自動回到看板 {}：成功", l.board),
                    Err(e) => println!("自動回到看板：停下來（{e}）"),
                }
            }
            if post_look {
                for (i, screen) in c.look_at_post().await?.iter().enumerate() {
                    println!("── 發文畫面 {} {}", i + 1, "─".repeat(20));
                    for (j, l) in screen.iter().enumerate() {
                        println!("{j:>2}│{l}");
                    }
                }
            }
            if push_look || push.is_some() {
                let n = list.newest().and_then(|i| i.number).context("看板沒有文章")?;
                if push_look {
                    for (i, screen) in c.look_at_push(&Target::Number(n)).await?.iter().enumerate() {
                        println!("── 推文畫面 {} {}", i + 1, "─".repeat(20));
                        for (j, l) in screen.iter().enumerate() {
                            println!("{j:>2}│{l}");
                        }
                    }
                }
                if let Some((kind, text)) = &push {
                    c.push(&Target::Number(n), *kind, text).await?;
                    println!("已送出推文到第 {n} 篇");
                    let a = c.read_article(n).await?;
                    for r in a.replies.iter().rev().take(3) {
                        println!("  {} {}: {} ({})", r.kind, r.user, r.text, r.time);
                    }
                }
            }
            if older {
                if let Some(min) = list.items.iter().filter_map(|i| i.number).min() {
                    let l = c.older(min).await?;
                    let nums: Vec<u32> = l.items.iter().filter_map(|i| i.number).collect();
                    println!("前一頁：{} 篇，編號 {:?}～{:?}", nums.len(), nums.iter().min(), nums.iter().max());
                    show(&c, "前一頁");
                }
            }
        }
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = &result {
        show(&c, "停在這個畫面");
        eprintln!("中止：{e}");
    }
    result
}

/// 規則檔的金鑰與簽章工具；不是這幾個指令就回 None
fn rules_tools(cmd: &str, args: &[String]) -> Result<Option<()>> {
    use ptt_core::rules_update::{public_key, secret_from_seed, sign, verify};
    use std::io::Read;
    match cmd {
        "rules-keygen" => {
            let out = args.get(1).context("用法：ptt-cli rules-keygen 私鑰檔")?;
            let mut seed = [0u8; 32];
            std::fs::File::open("/dev/urandom")?.read_exact(&mut seed)?;
            let secret = secret_from_seed(seed);
            {
                use std::os::unix::fs::OpenOptionsExt;
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(out)
                    .with_context(|| format!("無法建立 {out}（已存在的檔案不會覆蓋）"))?;
                writeln!(f, "{secret}")?;
            }
            println!("私鑰已存到 {out}（權限 600）。請離線備份，不要放進 git。");
            println!("公鑰（填進 brand/brand.json 的 rulesPublicKey）：{}", public_key(&secret)?);
        }
        "rules-sign" => {
            let (key, file) = (args.get(1).context("用法：ptt-cli rules-sign 私鑰檔 規則檔")?, args.get(2).context("缺少規則檔")?);
            let secret = std::fs::read_to_string(key)?;
            let toml = std::fs::read(file)?;
            let rules = ptt_core::screen::Rules::parse(std::str::from_utf8(&toml)?).context("規則檔格式錯誤，不簽")?;
            let sig = sign(&toml, secret.trim())?;
            std::fs::write(format!("{file}.sig"), format!("{sig}\n"))?;
            println!("已簽第 {} 版，寫出 {file}.sig", rules.version);
        }
        "rules-verify" => {
            let (pk, file) = (args.get(1).context("用法：ptt-cli rules-verify 公鑰 規則檔")?, args.get(2).context("缺少規則檔")?);
            let toml = std::fs::read(file)?;
            let sig = std::fs::read_to_string(format!("{file}.sig"))?;
            let rules = verify(&toml, &sig, pk, 1)?;
            println!("簽章正確，第 {} 版", rules.version);
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}
