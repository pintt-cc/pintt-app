//! App 外殼：把 ptt-core 的功能包成介面可以呼叫的指令。這裡只放平台相關的東西（資料夾位置、系統鑰匙圈、視窗），
//! 連線、解析、快取都在 ptt-core。
//!
//! 介面的用法：先呼叫 cached_* 立刻顯示快取，再呼叫 open_* 向 PTT 取最新的（取到後也會存進快取）。

use ptt_core::article::Article;
use ptt_core::list::{pinned_key, ArticleList};
use ptt_core::term::CellView;
use ptt_core::screen::Rules;
use ptt_core::session::{Client, Error as SessionError};
use ptt_core::store::Store;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::Manager;

/// 已知的主機金鑰（ED25519）。PTT 沒有公布官方指紋；這兩個是 2026-12-12 從兩個不同的網路
/// 用 ssh-keyscan 看到的，結果一致。不符就中止連線。
const KNOWN_HOST_KEYS: &[(&str, &str)] = &[
    ("ptt.cc", "SHA256:oTf7wY7klc9gi0FHhYQNHQu7aJfYGz/bFLSpdOxhbxg"),
    ("ptt2.cc", "SHA256:DhJ2aNRkA3deP3Ua/bVvcDrGF6ORxfLcGpco8CbaIsc"),
];
const SITES: &[&str] = &["ptt.cc", "ptt2.cc"];
mod brand;
mod rules;
mod secret;
use brand::BRAND;
/// 網頁版在本機快取裡的站台名稱
const WEB_SITE: &str = "www.ptt.cc";

struct Conn {
    client: Client,
    site: String,
    /// 目前所在的看板（換看板才需要重新進板）
    board: Option<String>,
    kick: bool,
}

struct AppState {
    store: Mutex<Store>,
    conn: tokio::sync::Mutex<Option<Conn>>,
    web: ptt_core::web::Fetcher,
    /// 畫面辨識規則：新連線用目前這一份（見 rules.rs）
    rules: Mutex<Rules>,
    rules_info: Mutex<rules::RulesInfo>,
    /// 推給介面的事件（見 spawn_pump）
    events: Mutex<Events>,
}

/// PTT 主動送來、要推給介面的東西。用 tauri::ipc::Channel 送：有序，不用輪詢
#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AppEvent {
    /// 別人丟來的水球（核心已經按鍵關掉，這裡只是給人看）
    WaterBall { from: String, text: String },
    /// 第一列出現「你有新信件」（同一批新信只通知一次，讀信箱後重來）
    NewMail,
    /// 終端機畫面變了（只在介面打開終端機畫面時送）
    Screen { view: TermView },
}

#[derive(Default)]
struct Events {
    channel: Option<tauri::ipc::Channel<AppEvent>>,
    watch_screen: bool,
    last_generation: u64,
    mail_notified: bool,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    user: String,
    pass: String,
}

/// 給介面的錯誤：`kind` 是固定的英文種類（核心的錯誤見 `ptt_core::session::Error::kind`，其他一律 "other"），
/// `message` 是給人看的說明。介面依 `kind` 決定怎麼顯示，不用比對字串
#[derive(Debug, Serialize)]
pub struct AppError {
    kind: &'static str,
    message: String,
}

impl From<String> for AppError {
    fn from(message: String) -> Self {
        AppError { kind: "other", message }
    }
}

impl From<&str> for AppError {
    fn from(message: &str) -> Self {
        AppError { kind: "other", message: message.to_string() }
    }
}

impl From<SessionError> for AppError {
    fn from(e: SessionError) -> Self {
        AppError { kind: e.kind(), message: e.to_string() }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// 一般錯誤（鎖、資料庫、檔案…）轉成給介面的錯誤，種類是 "other"。
/// 核心（PTT 連線）的錯誤用 `AppError::from`，保留種類
fn err(e: impl std::fmt::Display) -> AppError {
    AppError { kind: "other", message: e.to_string() }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn check_site(site: &str) -> Result<(), AppError> {
    if SITES.contains(&site) { Ok(()) } else { Err(format!("不支援的站台：{site}").into()) }
}

/// 這個平台能不能記住密碼（桌面版：系統鑰匙圈；Android：Keystore。見 secret.rs）
const CAN_REMEMBER: bool = secret::AVAILABLE;

#[tauri::command]
fn can_remember() -> bool {
    CAN_REMEMBER
}

/// 記住的帳號（密碼只存在這台裝置上，不經過任何伺服器）。
/// 用 async：Android 要呼叫 Kotlin 外掛，不能在主執行緒上等
#[tauri::command]
async fn saved_account(app: tauri::AppHandle, site: String) -> Option<String> {
    if !CAN_REMEMBER {
        return None;
    }
    let s: Saved = serde_json::from_str(&secret::get(&app, &site)?).ok()?;
    Some(s.user)
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum LoginResult {
    Ok,
    NeedOtp,
}

/// 登入。pass 為空字串時用系統鑰匙圈裡記住的密碼。
#[tauri::command]
async fn login(app: tauri::AppHandle, state: tauri::State<'_, AppState>, site: String, user: String, pass: String, kick: bool, remember: bool) -> Result<LoginResult, AppError> {
    check_site(&site)?;
    let pass = if pass.is_empty() {
        let s: Saved = serde_json::from_str(&secret::get(&app, &site).ok_or("沒有記住的密碼")?).map_err(err)?;
        if !s.user.eq_ignore_ascii_case(&user) {
            return Err("沒有記住這個帳號的密碼".into());
        }
        s.pass
    } else {
        pass
    };
    let mut guard = state.conn.lock().await;
    if let Some(old) = guard.take() {
        drop(old);
    }
    let pins: Vec<String> = match KNOWN_HOST_KEYS.iter().find(|(s, _)| *s == site) {
        Some((_, fp)) => vec![fp.to_string()],
        None => state.store.lock().map_err(err)?.host_key(&site).map_err(err)?.into_iter().collect(),
    };
    // 先複製目前的規則再連線（鎖不能跨過 await）
    let rules = state.rules.lock().map_err(err)?.clone();
    let (mut client, fp) = Client::connect(&site, &pins, rules).await.map_err(AppError::from)?;
    state.store.lock().map_err(err)?.remember_host_key(&site, &fp, now()).map_err(err)?;
    let result = client.login(&user, &pass, kick).await;
    let remember = remember && CAN_REMEMBER;
    if remember && matches!(result, Ok(()) | Err(SessionError::NeedOtp)) {
        // 只有帳密正確才記住；系統沒有鑰匙圈服務時略過
        let saved = serde_json::to_string(&Saved { user: user.clone(), pass: pass.clone() }).map_err(err)?;
        let _ = secret::set(&app, &site, &saved);
    } else if !remember && CAN_REMEMBER {
        secret::delete(&app, &site);
    }
    let r = match result {
        Ok(()) => LoginResult::Ok,
        Err(SessionError::NeedOtp) => LoginResult::NeedOtp,
        Err(e) => return Err(AppError::from(e)),
    };
    *guard = Some(Conn { client, site, board: None, kick });
    Ok(r)
}

#[tauri::command]
async fn submit_otp(state: tauri::State<'_, AppState>, code: String) -> Result<(), AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒連線")?;
    let kick = c.kick;
    c.client.submit_otp(&code, kick).await.map_err(AppError::from)
}

#[tauri::command]
async fn logout(state: tauri::State<'_, AppState>) -> Result<(), AppError> {
    state.conn.lock().await.take();
    Ok(())
}

#[tauri::command]
fn cached_list(state: tauri::State<'_, AppState>, site: String, board: String) -> Result<Option<ArticleList>, AppError> {
    Ok(state.store.lock().map_err(err)?.list(&site, &board).map_err(err)?.map(|c| c.value))
}

#[tauri::command]
async fn open_board(state: tauri::State<'_, AppState>, board: String) -> Result<ArticleList, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    let list = c.client.enter_board(&board).await.map_err(AppError::from)?;
    c.board = Some(list.board.clone());
    state.store.lock().map_err(err)?.put_list(&c.site, &list, now()).map_err(err)?;
    Ok(list)
}

/// 文章的快取鍵：一般文章用編號；網頁版用文章代碼算；置底文章沒有編號，用標題算
fn article_key(number: Option<u32>, title: &Option<String>, pid: &Option<String>) -> Result<u32, AppError> {
    match (number, pid, title) {
        (Some(n), _, _) => Ok(n),
        (None, Some(p), _) => Ok(pinned_key(&format!("pid:{p}"))),
        (None, None, Some(t)) => Ok(pinned_key(t)),
        _ => Err("缺少文章編號、代碼或標題".into()),
    }
}

/// 要操作哪一篇。有文章代碼（pid，從搜尋結果打開的文章）就用文章代碼：
/// 搜尋模式的編號是「搜尋結果的第幾篇」，離開搜尋就會指到別篇
fn target_of(number: Option<u32>, title: Option<String>, pid: Option<String>) -> Result<ptt_core::session::Target, AppError> {
    use ptt_core::session::Target;
    if let Some(p) = pid {
        return ptt_core::aid::from_pid(&p).map(Target::Aid).ok_or_else(|| format!("不是文章代碼：{p}").into());
    }
    match (number, title) {
        (Some(n), _) => Ok(Target::Number(n)),
        (None, Some(t)) => Ok(Target::Pinned(t)),
        _ => Err("缺少文章編號、代碼或標題".into()),
    }
}

/// 重新讀一篇（推文後更新畫面用）
async fn read_target(client: &mut Client, target: &ptt_core::session::Target) -> Result<Article, SessionError> {
    use ptt_core::session::Target;
    match target {
        Target::Number(n) => client.read_article(*n).await,
        Target::Pinned(t) => client.read_pinned(t).await,
        Target::Aid(a) => client.read_aid(a).await,
    }
}

/// 確定目前在這個看板（換看板才重新進板）
async fn ensure_board(c: &mut Conn, board: &str) -> Result<(), AppError> {
    if !c.board.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(board)) {
        let list = c.client.enter_board(board).await.map_err(AppError::from)?;
        c.board = Some(list.board);
    }
    Ok(())
}

#[tauri::command]
fn cached_article(
    state: tauri::State<'_, AppState>,
    site: String,
    board: String,
    number: Option<u32>,
    title: Option<String>,
    pid: Option<String>,
) -> Result<Option<Article>, AppError> {
    let key = article_key(number, &title, &pid)?;
    Ok(state.store.lock().map_err(err)?.article(&site, &board, key, Some(now())).map_err(err)?.map(|c| c.value))
}

/// 讀文章：number 給了讀那一篇；沒給就是置底文章，用 title 找
#[tauri::command]
async fn open_article(state: tauri::State<'_, AppState>, board: String, number: Option<u32>, title: Option<String>) -> Result<Article, AppError> {
    let key = article_key(number, &title, &None)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    let article = match (number, &title) {
        (Some(n), _) => c.client.read_article(n).await,
        (None, Some(t)) => c.client.read_pinned(t).await,
        _ => unreachable!("article_key 已檢查"),
    }
    .map_err(AppError::from)?;
    state.store.lock().map_err(err)?.put_article(&c.site, &board, key, &article, now()).map_err(err)?;
    Ok(article)
}

/// 推文（使用者按下確定送出後才呼叫）。number 給了推那一篇；沒給就是置底文章，用 title 找。
/// 成功後重讀文章回傳（含剛推的那則），並更新快取
#[tauri::command]
async fn push(
    state: tauri::State<'_, AppState>,
    board: String,
    number: Option<u32>,
    title: Option<String>,
    pid: Option<String>,
    kind: ptt_core::session::PushKind,
    text: String,
) -> Result<Article, AppError> {
    BRAND.require(BRAND.features.push)?;
    // 有文章代碼時，快取也用文章代碼當鍵（搜尋結果的編號不能當鍵）
    let key = if pid.is_some() { article_key(None, &title, &pid)? } else { article_key(number, &title, &None)? };
    let target = target_of(number, title, pid)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    c.client.push(&target, kind, &text).await.map_err(AppError::from)?;
    let article = read_target(&mut c.client, &target).await.map_err(|e| format!("推文已送出，但重新讀取文章失敗：{e}"))?;
    state.store.lock().map_err(err)?.put_article(&c.site, &board, key, &article, now()).map_err(err)?;
    Ok(article)
}

/// 發文（使用者按下確定發文後才呼叫）。回傳發出的文章編號（列表上找得到時）
#[tauri::command]
async fn post(state: tauri::State<'_, AppState>, board: String, title: String, body: String) -> Result<Option<u32>, AppError> {
    BRAND.require(BRAND.features.post)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    c.board = None;
    let n = c.client.post(&board, &title, &body).await.map_err(AppError::from)?;
    c.board = Some(board);
    Ok(n)
}

/// 回文到看板（不引用原文、用原標題）。number 給了回那一篇；沒給就是置底文章，用 title 找
#[tauri::command]
async fn reply(state: tauri::State<'_, AppState>, board: String, number: Option<u32>, title: Option<String>, pid: Option<String>, body: String) -> Result<Option<u32>, AppError> {
    BRAND.require(BRAND.features.post)?;
    let target = target_of(number, title, pid)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    c.client.reply(&target, &body).await.map_err(AppError::from)
}

/// 評分（PTT2）。回傳 PTT 的結果訊息（例如「已推」）；評分可以再用 clear 取消
#[tauri::command]
async fn rate(state: tauri::State<'_, AppState>, board: String, number: Option<u32>, title: Option<String>, pid: Option<String>, rating: ptt_core::session::Rating) -> Result<String, AppError> {
    BRAND.require(BRAND.features.push)?;
    let target = target_of(number, title, pid)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    c.client.rate(&target, rating).await.map_err(AppError::from)
}

/// 發文的長度限制（介面顯示用；核心同一組常數）
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PostLimits {
    title_cols: usize,
    line_cols: usize,
    max_lines: usize,
}

#[tauri::command]
fn post_limits() -> PostLimits {
    use ptt_core::session::{POST_LINE_COLS, POST_MAX_LINES, TITLE_COLS};
    PostLimits { title_cols: TITLE_COLS, line_cols: POST_LINE_COLS, max_lines: POST_MAX_LINES }
}

/// 推文一行最多幾欄（依登入的帳號；中文字 2 欄）；介面用來顯示還剩多少
#[tauri::command]
async fn push_room(state: tauri::State<'_, AppState>) -> Result<usize, AppError> {
    let guard = state.conn.lock().await;
    let c = guard.as_ref().ok_or("還沒登入")?;
    Ok(ptt_core::session::push_room(c.client.user().unwrap_or_default()))
}

/// 我的最愛（只回傳看板，目錄與分隔線先略過）。之後 PTT 停在我的最愛，讀文章前會重新進板
#[tauri::command]
async fn favorites(state: tauri::State<'_, AppState>) -> Result<Vec<ptt_core::boards::BoardRow>, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    c.board = None;
    let rows = c.client.favorites().await.map_err(AppError::from)?;
    Ok(rows.into_iter().filter(|r| r.is_board()).collect())
}

/// 信箱：信件列表的一頁（最新的在後面）；沒有信是空清單
#[tauri::command]
async fn mailbox(state: tauri::State<'_, AppState>) -> Result<Vec<ptt_core::mail::MailItem>, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    c.board = None;
    c.client.mailbox().await.map_err(AppError::from)
}

/// 讀一封信（信不存進快取：只放在這台裝置的 PTT 信箱裡）
#[tauri::command]
async fn read_mail(state: tauri::State<'_, AppState>, number: u32) -> Result<Article, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    c.board = None;
    c.client.read_mail(number).await.map_err(AppError::from)
}

/// 寄站內信。只在使用者按下「確定寄出」後呼叫；寄出後回到信箱選單
#[tauri::command]
async fn send_mail(state: tauri::State<'_, AppState>, to: String, title: String, body: String) -> Result<(), AppError> {
    BRAND.require(BRAND.features.post)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    c.board = None;
    c.client.send_mail(&to, &title, &body).await.map_err(AppError::from)
}

/// 看板內搜尋（標題、作者、推文數）。回傳搜尋結果，PTT 停在搜尋模式；結果的編號只能用來打開那篇
#[tauri::command]
async fn search(state: tauri::State<'_, AppState>, board: String, query: ptt_core::session::Search) -> Result<ArticleList, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    c.client.search(&query).await.map_err(AppError::from)
}

/// 打開搜尋結果的第 number 篇（必須還在搜尋模式）。快取用文章代碼當鍵
#[tauri::command]
async fn open_search_result(state: tauri::State<'_, AppState>, board: String, number: u32) -> Result<Article, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    if !c.board.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&board)) || !c.client.searching() {
        return Err("搜尋結果已經不在畫面上，請重新搜尋".into());
    }
    let article = c.client.read_article(number).await.map_err(AppError::from)?;
    cache_by_pid(&state, &c.site, &board, &article)?;
    Ok(article)
}

/// 用文章代碼打開文章（搜尋「文章代碼」）
#[tauri::command]
async fn open_by_aid(state: tauri::State<'_, AppState>, board: String, aid: String) -> Result<Article, AppError> {
    let aid = aid.trim().trim_start_matches('#').to_string();
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    let article = c.client.read_aid(&aid).await.map_err(AppError::from)?;
    cache_by_pid(&state, &c.site, &board, &article)?;
    Ok(article)
}

/// 文章有文章代碼時存進快取（以代碼為鍵）
fn cache_by_pid(state: &AppState, site: &str, board: &str, article: &Article) -> Result<(), AppError> {
    if article.pid.is_some() {
        let key = article_key(None, &None, &article.pid)?;
        state.store.lock().map_err(err)?.put_article(site, board, key, article, now()).map_err(err)?;
    }
    Ok(())
}

/// 介面訂閱事件（水球、新信、終端機畫面）。再訂閱一次會取代前一個
#[tauri::command]
fn subscribe(state: tauri::State<'_, AppState>, channel: tauri::ipc::Channel<AppEvent>) -> Result<(), AppError> {
    let mut ev = state.events.lock().map_err(err)?;
    ev.channel = Some(channel);
    ev.last_generation = 0;
    Ok(())
}

/// 終端機畫面打開時，畫面一變就推給介面
#[tauri::command]
fn watch_screen(state: tauri::State<'_, AppState>, on: bool) -> Result<(), AppError> {
    let mut ev = state.events.lock().map_err(err)?;
    ev.watch_screen = on;
    ev.last_generation = 0;
    Ok(())
}

/// 背景工作：連線閒著的時候（鎖沒有被指令拿走）收下 PTT 主動送來的資料，
/// 把水球、新信、終端機畫面的變化推給介面。終端機畫面打開時每 0.3 秒看一次，其他時候每 2 秒。
/// 水球本身在核心收資料時就會被按鍵關掉（PTT 會等一個鍵），這裡只負責通知
fn spawn_pump(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let state = app.state::<AppState>();
            let watching = state.events.lock().map(|e| e.watch_screen).unwrap_or(false);
            tokio::time::sleep(std::time::Duration::from_millis(if watching { 300 } else { 2000 })).await;
            let mut out = Vec::new();
            if let Ok(mut guard) = state.conn.try_lock() {
                if let Some(c) = guard.as_mut().filter(|c| c.client.is_logged_in()) {
                    let _ = c.client.pump().await;
                    for b in c.client.take_water_balls() {
                        out.push(AppEvent::WaterBall { from: b.from, text: b.text });
                    }
                    if let Ok(mut ev) = state.events.lock() {
                        // 同一批新信只通知一次；標題列不再說有新信（讀過了）才重來
                        match c.client.has_new_mail() {
                            Some(true) if !ev.mail_notified => {
                                ev.mail_notified = true;
                                out.push(AppEvent::NewMail);
                            }
                            Some(false) => ev.mail_notified = false,
                            _ => {}
                        }
                        if ev.watch_screen && c.client.generation() != ev.last_generation {
                            ev.last_generation = c.client.generation();
                            out.push(AppEvent::Screen { view: term_view(&c.client) });
                        }
                    }
                }
            }
            if out.is_empty() {
                continue;
            }
            let channel = state.events.lock().ok().and_then(|e| e.channel.clone());
            if let Some(ch) = channel {
                for e in out {
                    let _ = ch.send(e);
                }
            }
        }
    });
}

/// 列表往前翻：回傳第 before 篇之前的那一頁（介面自己合併、去重）
#[tauri::command]
async fn older_list(state: tauri::State<'_, AppState>, board: String, before: u32) -> Result<ArticleList, AppError> {
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒登入")?;
    ensure_board(c, &board).await?;
    c.client.older(before).await.map_err(AppError::from)
}

/// 網頁版看板列表（不用登入）；page = None 是最新一頁，也只有最新一頁存進快取
#[tauri::command]
async fn web_board(state: tauri::State<'_, AppState>, board: String, page: Option<u32>, over18: bool) -> Result<ptt_core::web::IndexPage, AppError> {
    BRAND.require(BRAND.features.web)?;
    let p = state.web.board(&board, page, over18).await.map_err(err)?;
    if page.is_none() {
        state.store.lock().map_err(err)?.put_list(WEB_SITE, &p.list, now()).map_err(err)?;
    }
    Ok(p)
}

/// 網頁版文章（不用登入）
#[tauri::command]
async fn web_article(state: tauri::State<'_, AppState>, board: String, pid: String, over18: bool) -> Result<Article, AppError> {
    BRAND.require(BRAND.features.web)?;
    let a = state.web.article(&board, &pid, over18).await.map_err(err)?;
    let key = article_key(None, &None, &Some(pid))?;
    state.store.lock().map_err(err)?.put_article(WEB_SITE, &board, key, &a, now()).map_err(err)?;
    Ok(a)
}

/// PTT 官方網頁版：網路擋了 SSH（22 埠）時，改用它登入操作（走 443 埠）。
/// 這是 PTT 自己的網頁在跑，不是冒充。電腦版開在 App 的新視窗裡（只能停留在 term.ptt.cc，
/// 也不能呼叫 App 的任何指令，見 run() 的 invoke_handler）；手機版用系統瀏覽器開
const TERM_PTT: &str = "https://term.ptt.cc/";

#[tauri::command]
async fn open_term_ptt(app: tauri::AppHandle) -> Result<(), AppError> {
    #[cfg(desktop)]
    {
        if let Some(w) = app.get_webview_window("term") {
            return w.set_focus().map_err(err);
        }
        tauri::WebviewWindowBuilder::new(&app, "term", tauri::WebviewUrl::External(TERM_PTT.parse().map_err(err)?))
            .title("PTT 官方網頁版（term.ptt.cc）")
            .inner_size(960.0, 680.0)
            .on_navigation(|url| url.scheme() == "https" && url.host_str() == Some("term.ptt.cc"))
            .build()
            .map_err(err)?;
        Ok(())
    }
    #[cfg(mobile)]
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_url(TERM_PTT, None::<&str>).map_err(err)
    }
}

/// 目前用的畫面辨識規則版本與來源（設定頁顯示）
#[tauri::command]
fn rules_info(state: tauri::State<'_, AppState>) -> Result<rules::RulesInfo, AppError> {
    Ok(state.rules_info.lock().map_err(err)?.clone())
}

/// 目前的 PTT 畫面，每一格含顏色（終端機模式照格子畫）
#[tauri::command]
async fn screen(state: tauri::State<'_, AppState>) -> Result<TermView, AppError> {
    let mut guard = state.conn.lock().await;
    match guard.as_mut() {
        Some(c) => {
            c.client.pump().await.map_err(AppError::from)?;
            Ok(term_view(&c.client))
        }
        None => Ok(TermView { rows: vec![], cursor: (0, 0) }),
    }
}

#[derive(Clone, Serialize)]
struct TermView {
    rows: Vec<Vec<CellView>>,
    cursor: (usize, usize),
}

fn term_view(c: &Client) -> TermView {
    TermView { rows: c.snapshot(), cursor: c.cursor() }
}

/// 終端機模式：送出使用者按的鍵（字串以 UTF-8 送出，控制鍵由介面轉成跳脫序列），回傳新的畫面
#[tauri::command]
async fn terminal_keys(state: tauri::State<'_, AppState>, keys: String) -> Result<TermView, AppError> {
    BRAND.require(BRAND.features.terminal)?;
    let mut guard = state.conn.lock().await;
    let c = guard.as_mut().ok_or("還沒連線")?;
    // 使用者可能離開了看板：之後讀文章要重新進板（進板前會確認畫面在主選單或列表）
    c.board = None;
    c.client.terminal_keys(keys.as_bytes()).await.map_err(AppError::from)?;
    Ok(term_view(&c.client))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(secret::init())
        .setup(|app| {
            // 本機快取放在系統給 App 的資料夾（各平台位置不同，由 Tauri 決定）
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let store = Store::open(&dir.join("cache.sqlite"))?;
            let web = ptt_core::web::Fetcher::new(&BRAND.user_agent)?;
            let (rules, rules_info) = rules::initial(&store);
            app.manage(AppState {
                store: Mutex::new(store),
                conn: tokio::sync::Mutex::new(None),
                web,
                rules: Mutex::new(rules),
                rules_info: Mutex::new(rules_info),
                events: Mutex::new(Events::default()),
            });
            spawn_pump(app.handle().clone());
            rules::spawn_updates(app.handle().clone());
            #[cfg(all(debug_assertions, target_os = "android"))]
            secret::self_test(app.handle().clone(), dir);
            Ok(())
        })
        // 只有主視窗能呼叫 App 的指令；官方網頁版（term 視窗）等其他視窗一律拒絕
        .invoke_handler({
            let handler: Box<dyn Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync> = Box::new(tauri::generate_handler![
            saved_account,
            can_remember,
            login,
            submit_otp,
            logout,
            cached_list,
            open_board,
            cached_article,
            open_article,
            older_list,
            web_board,
            web_article,
            push,
            push_room,
            post,
            post_limits,
            reply,
            rate,
            favorites,
            mailbox,
            read_mail,
            send_mail,
            search,
            subscribe,
            watch_screen,
            open_search_result,
            open_by_aid,
            rules_info,
            open_term_ptt,
            screen,
            terminal_keys
        ]);
            move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
                if invoke.message.webview_ref().label() != "main" {
                    invoke.resolver.reject("只有主視窗可以使用 App 的功能");
                    return true;
                }
                handler(invoke)
            }
        })
        .run(tauri::generate_context!())
        .expect("App 啟動失敗");
}
