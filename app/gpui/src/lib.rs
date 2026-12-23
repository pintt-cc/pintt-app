//! pintt_ui：PTT 客戶端的 GPUI 介面（桌面與手機共用）。資料都來自 ptt-service（連線 actor），畫面只負責顯示。
//!
//! - 登入 → 我的最愛 → 文章列表 → 文章（推文、回文）；列表可以搜尋、發文、載入更早的
//! - 信箱（讀信、寫信）、終端機（直接按鍵操作 PTT）
//! - 不登入瀏覽：網頁版（www.ptt.cc，只能看）
//! - `--demo`：不連線，用範例資料（ui/src/data）顯示文章列表與文章；比較效能、檢查排版用
//!
//! 每個畫面只把動作（例如「推文」）交給 Root；Root 呼叫 ptt-service、更新畫面、管理上一頁。
//! Esc 或左上角的返回鍵回上一頁。PTT 主動送來的水球、新信顯示在最上面的通知列。
//! 寫入 PTT 的動作（推文、發文、回文、寄信）都要在畫面上再按一次確認才送出。
//!
//! 進入點：桌面版 `main.rs` 呼叫 [`run_desktop`]；Android 由 gpui-mobile 載入 .so 後呼叫 [`android_main`]。

mod accounts;
#[cfg(target_os = "android")]
mod android;
mod article;
mod boards;
mod compose;
mod crash;
mod telemetry;
mod http;
mod list;
mod login;
mod mail;
mod preview;
mod search;
mod terminal;
mod theme;
mod viewer;
mod board_search;
mod home;
mod library;
mod shelf;
mod cover;
mod settings;
mod drafts;
mod diag;
mod pinch;
mod spot;
mod settings_view;

use gpui::{App, Context, Entity, FocusHandle, KeyBinding, SharedString, WeakEntity, Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, size};
use ptt_core::article::Article;
use ptt_core::list::{ArticleList, ListItem};
use ptt_core::session::{Search, Target};
use ptt_service::{Event, ReadEvent, Service, WEB_SITE};
use std::rc::Rc;
use theme::Theme;

actions!(pintt, [Back, ViewerPrev, ViewerNext, ViewerZoomIn, ViewerZoomOut, ViewerResetZoom, ViewerToggleLoupe, ListNext, ListPrev, ListOpen]);

/// Root 的把手（全域）：畫面上的返回鍵直接找 Root，不靠焦點傳遞
/// （換畫面後焦點可能還在上一頁的輸入框，動作就傳不到 Root）
struct RootHandle(WeakEntity<Root>);
impl gpui::Global for RootHandle {}

/// 回上一頁（返回鍵、Esc、Android 的返回手勢都走這裡）
pub fn go_back(window: &mut Window, cx: &mut App) {
    match cx.try_global::<RootHandle>().and_then(|h| h.0.upgrade()) {
        Some(r) => r.update(cx, |r, cx| r.pop(cx)),
        None => window.dispatch_action(Box::new(Back), cx),
    }
}

/// 列表是哪一種（點文章、載入更早的時候怎麼做）
#[derive(Clone)]
pub enum ListKind {
    Board,
    SearchResults,
    Web { over18: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Hot,
    Boards,
    Search,
    Mine,
}

#[derive(Clone)]
pub enum Screen {
    Login(Entity<login::LoginView>),
    Boards(Entity<boards::BoardsView>),
    List(Entity<list::ListView>),
    Article(Entity<article::ArticleView>),
    Search(Entity<search::SearchView>),
    Mail(Entity<mail::MailView>),
    Compose(Entity<compose::ComposeView>),
    Terminal(Entity<terminal::TerminalView>),
    Home(Entity<home::HomeView>),
    BoardSearch(Entity<board_search::BoardSearchView>),
    Shelf(Entity<shelf::ShelfView>),
    Cover(Entity<cover::CoverView>),
    Settings(Entity<settings_view::SettingsView>),
}

impl Screen {
    fn tag(&self) -> &'static str {
        match self {
            Screen::Login(_) => "login",
            Screen::Boards(_) => "boards",
            Screen::List(_) => "list",
            Screen::Article(_) => "article",
            Screen::Search(_) => "search",
            Screen::Mail(_) => "mail",
            Screen::Compose(_) => "compose",
            Screen::Terminal(_) => "terminal",
            Screen::Home(_) => "home",
            Screen::BoardSearch(_) => "board_search",
            Screen::Shelf(_) => "shelf",
            Screen::Cover(_) => "cover",
            Screen::Settings(_) => "settings",
        }
    }
}

pub struct Root {
    stack: Vec<Screen>,
    /// 每次主動切換畫面／返回／登出就遞增，避免非同步回傳把舊畫面推到錯的地方
    nav_gen: u64,
    /// 底部四分頁目前在哪一頁與各分頁快取
    tab: Tab,
    tab_hot: Option<Entity<cover::CoverView>>,
    tab_boards: Option<Screen>,
    tab_search: Option<Entity<cover::CoverView>>,
    tab_mine: Option<Entity<home::HomeView>>,
    focus: FocusHandle,
    svc: Option<Service>,
    /// 目前的看板（讀文章要用）
    board: Option<String>,
    /// 登入的站台（快取依站台分開）與帳號（判斷自己的文章可修改／刪除）
    site: Option<String>,
    user: Option<String>,
    /// 目前我的最愛看板名稱清單（看板列表切換「加最愛／已最愛」用）
    favorites: Vec<String>,
    /// 推文一行最多幾欄（登入後向 ptt-service 問）
    push_room: usize,
    /// 開著的終端機畫面（收畫面推送）
    terminal: Option<Entity<terminal::TerminalView>>,
    /// 載入中、錯誤
    notice: Option<SharedString>,
    /// 水球、新信、驗證提醒
    banner: Option<SharedString>,
    demo_article: Option<Article>,
    /// 上次閃退的記錄（還沒看過的話）
    crash: Option<SharedString>,
    /// 往右滑回上一頁：手指拖動中的位移（邏輯像素）與最近一步的速度
    swipe: Option<f32>,
    /// 手指往右的速度（邏輯像素／秒）與上一步的時間：放開時甩得夠快也算
    swipe_speed: f32,
    swipe_at: std::time::Instant,
    /// 放開後的動畫：從哪裡滑到哪裡（滑到底 = 回上一頁）
    swipe_anim: Option<SwipeAnim>,
    /// 視窗寬度（上一次畫面）
    width: f32,
    /// 上一次畫面時有幾頁：變多了 = 開了新的一頁，從右邊滑進來
    last_len: usize,
    push_anim: Option<std::time::Instant>,
    /// 全螢幕看圖
    viewer: Option<viewer::Viewer>,
    /// 長按後的「複製文字」面板
    copy: Option<CopySheet>,
}

/// 長按段落、推文要複製的東西
pub struct CopyReq {
    /// 面板標題（「複製段落」「複製推文」）
    pub title: SharedString,
    /// 預設放進文字框的（可以先刪掉不要的再複製）
    pub text: String,
    /// 其他一鍵複製的：（按鈕文字, 內容）
    pub extras: Vec<(SharedString, String)>,
}

struct CopySheet {
    req: CopyReq,
    area: Entity<gpui_kit::component::input::TextareaState>,
    /// 打開的時間（從下面滑上來的動畫）
    at: std::time::Instant,
}

/// 浮動提示（兩秒後收起），畫面上任何地方都可以叫
pub fn toast(msg: &str, cx: &mut App) {
    if let Some(r) = cx.try_global::<RootHandle>().and_then(|h| h.0.upgrade()) {
        let msg = msg.to_string();
        r.update(cx, |r, cx| r.toast(&msg, cx));
    }
}

/// 打開「複製文字」面板（文章頁長按時）
pub fn show_copy(req: CopyReq, window: &mut Window, cx: &mut App) {
    if let Some(r) = cx.try_global::<RootHandle>().and_then(|h| h.0.upgrade()) {
        r.update(cx, |r, cx| r.open_copy(req, window, cx));
    }
}

/// 手機輕震回饋（長按複製等）
pub fn haptic() {
    #[cfg(target_os = "android")]
    android::haptic();
}

/// 長按 `el`（約半秒）就呼叫 `f`：手機輕震一下。長按不會再算成點擊
#[allow(dead_code)]
pub fn long_press(el: gpui::AnyElement, f: impl Fn(&mut Window, &mut App) + 'static) -> gpui::AnyElement {
    let f = Rc::new(f);
    div()
        .relative()
        .child(el)
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let f = f.clone();
                    window.on_mouse_event(move |e: &gpui::LongPressEvent, phase, window, cx| {
                        if phase.bubble() && e.phase == gpui::TouchPhase::Started && bounds.contains(&e.start_position) && !window.default_prevented() {
                            window.prevent_default();
                            cx.stop_propagation();
                            #[cfg(target_os = "android")]
                            android::haptic();
                            f(window, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

#[derive(Clone, Copy)]
struct SwipeAnim {
    from: f32,
    to: f32,
    start: std::time::Instant,
}

/// 放開後的滑動動畫長度
const SWIPE_ANIM: f32 = 0.18;
/// 新的一頁滑進來的動畫長度
const PUSH_ANIM: f32 = 0.2;

/// 每個畫面的元素
fn screen_el(s: &Screen) -> gpui::AnyElement {
    match s {
        Screen::Login(v) => v.clone().into_any_element(),
        Screen::Boards(v) => v.clone().into_any_element(),
        Screen::List(v) => v.clone().into_any_element(),
        Screen::Article(v) => v.clone().into_any_element(),
        Screen::Search(v) => v.clone().into_any_element(),
        Screen::Mail(v) => v.clone().into_any_element(),
        Screen::Compose(v) => v.clone().into_any_element(),
        Screen::Terminal(v) => v.clone().into_any_element(),
        Screen::Home(v) => v.clone().into_any_element(),
        Screen::BoardSearch(v) => v.clone().into_any_element(),
        Screen::Shelf(v) => v.clone().into_any_element(),
        Screen::Cover(v) => v.clone().into_any_element(),
        Screen::Settings(v) => v.clone().into_any_element(),
    }
}

fn demo_list() -> ArticleList {
    serde_json::from_str(include_str!("../../../ui/src/data/ptt2-list.json")).expect("範例列表")
}

/// 網頁版請求的 User-Agent：品牌設定裡的（標明是哪個 App）
fn user_agent() -> String {
    let brand: serde_json::Value = serde_json::from_str(include_str!("../../../brand/brand.json")).unwrap_or_default();
    brand["userAgent"].as_str().unwrap_or("ptt-service").to_string()
}

/// 從畫面的回呼回到 Root（畫面只拿到 App，不能直接改 Root）
fn to_root<A: 'static>(root: WeakEntity<Root>, f: impl Fn(&mut Root, A, &mut Window, &mut Context<Root>) + 'static) -> impl Fn(A, &mut Window, &mut App) + 'static {
    let f = Rc::new(f);
    move |a, window, cx| {
        if let Some(r) = root.upgrade() {
            let f = f.clone();
            r.update(cx, |r, cx| f(r, a, window, cx));
        }
    }
}

impl Root {
    fn new(demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.set_global(RootHandle(cx.entity().downgrade()));
        let init_w = f32::from(window.viewport_size().width).max(400.0);
        let mut root = Root { stack: Vec::new(), nav_gen: 0, tab: Tab::Hot, tab_hot: None, tab_boards: None, tab_search: None, tab_mine: None, focus, svc: None, board: None, site: None, user: None, favorites: Vec::new(), push_room: 60, terminal: None, notice: None, banner: None, demo_article: None, crash: crash::last().map(SharedString::from), swipe: None, swipe_speed: 0.0, swipe_at: std::time::Instant::now(), swipe_anim: None, width: init_w, last_len: 0, push_anim: None, viewer: None, copy: None };
        if demo {
            root.demo_article = Some(serde_json::from_str(include_str!("../../../ui/src/data/ptt2-article.json")).expect("範例文章"));
            let list = root.list_view(demo_list(), ListKind::Board, list::ListOptions::default(), cx);
            root.board = Some("Test".into());
            root.stack.push(Screen::List(list));
            return root;
        }
        // 快取（看過的看板與文章）存在 App 的資料夾，重開 App 還在
        let store = data_dir().and_then(|d| std::fs::create_dir_all(&d).ok().map(|_| d.join("cache.sqlite")));
        match Service::start(ptt_service::Config { store, user_agent: user_agent(), ..Default::default() }) {
            Ok((svc, mut events)) => {
                // PTT 主動送來的東西：一直收，直到視窗關掉
                cx.spawn(async move |this, cx| {
                    while let Some(e) = events.recv().await {
                        if this.update(cx, |r, cx| r.on_event(e, cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                root.svc = Some(svc);
                root.start_tracking(cx);
                // 網頁版（沒有存帳號、不會自動登入）剛被收掉：接回剛剛看的
                if accounts::list().is_empty() {
                    cx.defer_in(window, |this: &mut Root, window, cx| {
                        if let Some(sp) = spot::take_recent().filter(|s| s.site.is_none()) {
                            diag::log(&format!("接回（網頁版）{} {}", sp.board, sp.pid.as_deref().unwrap_or("")));
                            this.open_web_home(window, cx);
                            this.open_web_board_at(sp.board, settings::get().over18, sp.pid, window, cx);
                        }
                    });
                }
                let login = root.login_view(true, window, cx);
                root.stack.push(Screen::Login(login));
            }
            Err(e) => root.notice = Some(format!("無法啟動連線服務：{e}").into()),
        }
        root
    }

    /// `auto`：用最近一次的帳號自動登入（打開 App 時）
    fn login_view(&self, auto: bool, window: &mut Window, cx: &mut Context<Self>) -> Entity<login::LoginView> {
        let svc = self.svc.clone().expect("有連線服務");
        let root = cx.entity().downgrade();
        let on_done = to_root(root.clone(), |r: &mut Root, (site, user): (String, String), window, cx| r.logged_in(site, user, window, cx));
        let on_web = to_root(root, |r: &mut Root, (): (), window, cx| r.open_web_home(window, cx));
        cx.new(|cx| login::LoginView::new(svc, auto, window, cx, on_done, move |window, cx| on_web((), window, cx)))
    }

    fn on_event(&mut self, e: Event, cx: &mut Context<Self>) {
        let msg: SharedString = match e {
            Event::WaterBall { from, text } => format!("★{from}：{text}").into(),
            Event::NewMail => "你有新信件".into(),
            // 跳出 App 再回來造成的斷線重連全部在背景默默完成，不顯示通知列打擾使用者
            Event::Disconnected { .. } => {
                if self.site.is_some() {
                    self.reconnect(cx);
                }
                return;
            }
            Event::Reconnecting | Event::Reconnected => {
                return;
            }
            // 只有真正需要使用者介入（例如密碼改了、需要驗證碼）時才顯示通知列
            Event::ReconnectFailed { message } => message.into(),
            Event::Screen(v) => {
                if let Some(t) = &self.terminal {
                    t.update(cx, |t, cx| t.set_view(v, cx));
                }
                return;
            }
        };
        self.banner = Some(msg);
        cx.notify();
    }

    /// 追蹤的文章：App 開著時每 10 分鐘看一次有沒有新推文（讀網頁版，不用登入、不佔 PTT 連線）。
    /// 有新的就在上方通知列說，Android 也發系統通知
    fn start_tracking(&mut self, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        cx.spawn(async move |this, cx| {
            // 開 App 先等一下，不要和登入、讀我的最愛搶
            cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
            let mut notified = 0u32;
            loop {
                let list = library::list(library::Kind::Tracking);
                let over18 = settings::get().over18;
                for e in &list {
                    // 每篇間隔幾秒（網頁版本來就有每秒一次的限制，這裡再放慢）
                    cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                    if let Ok(a) = svc.web_article(&e.board, &e.pid, over18).await {
                        let n = a.replies.iter().filter(|r| ["push", "boo", "arrow"].contains(&r.kind.as_str())).count() as u32;
                        library::track_update(&e.board, &e.pid, n);
                    }
                }
                let unseen = library::unseen_total();
                if unseen > notified {
                    let fresh: Vec<library::Entry> = library::list(library::Kind::Tracking).into_iter().filter(|e| e.unseen() > 0).collect();
                    let title = match fresh.as_slice() {
                        [one] => one.title.clone(),
                        _ => format!("{} 篇追蹤的文章有新推文", fresh.len()),
                    };
                    let text = format!("{unseen} 則新推文（主選單 → 追蹤的文章）");
                    #[cfg(target_os = "android")]
                    android::notify(&title, &text);
                    let msg = format!("追蹤的文章有 {unseen} 則新推文");
                    let _ = this.update(cx, |this, cx| {
                        this.banner = Some(msg.into());
                        cx.notify();
                    });
                    let _ = (title, text);
                }
                notified = unseen;
                if this.upgrade().is_none() {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_secs(600)).await;
            }
        })
        .detach();
    }

    /// 要求 ptt-service 用記住的帳密重新登入（背景靜默執行）
    fn reconnect(&mut self, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        cx.spawn(async move |_, _| {
            let _ = svc.reconnect().await;
        })
        .detach();
    }

    fn list_view(&self, list: ArticleList, kind: ListKind, opts: list::ListOptions, cx: &mut Context<Self>) -> Entity<list::ListView> {
        let root = cx.entity().downgrade();
        cx.new(|lcx| {
            let me = lcx.entity().downgrade();
            list::ListView::new(list, opts, move |a, window, cx| {
                if let (Some(r), Some(me)) = (root.upgrade(), me.upgrade()) {
                    let kind = kind.clone();
                    r.update(cx, |r, cx| r.list_action(kind, me, a, window, cx));
                }
            })
        })
    }

    fn bump_nav(&mut self) -> u64 {
        self.nav_gen = self.nav_gen.wrapping_add(1);
        self.nav_gen
    }

    fn open_viewer(&mut self, v: viewer::Viewer, cx: &mut Context<Self>) {
        self.viewer = Some(v);
        pinch::set_viewer_active(true);
        cx.notify();
    }

    fn close_viewer(&mut self, cx: &mut Context<Self>) {
        self.viewer = None;
        pinch::set_viewer_active(false);
        cx.notify();
    }

    fn make_board_search(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<board_search::BoardSearchView> {
        let web = self.site.is_none();
        let open = to_root(cx.entity().downgrade(), |r: &mut Root, (b, o): (String, bool), window, cx| {
            if r.site.is_some() { r.open_board(b, window, cx) } else { r.open_web_board(b, o, window, cx) }
        });
        let view = cx.new(|cx| board_search::BoardSearchView::new(web, window, cx, move |b, o, window, cx| open((b, o), window, cx)));
        if let Some(svc) = self.svc.clone() {
            let v = view.clone();
            cx.spawn(async move |_, cx| {
                let r = svc.hot_boards().await.map_err(|e| e.message);
                let _ = v.update(cx, |v, cx| v.set_hot(r, cx));
            })
            .detach();
        }
        view
    }

    fn tab_screen(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        match tab {
            Tab::Hot => {
                if let Some(v) = &self.tab_hot {
                    return Screen::Cover(v.clone());
                }
                let open = self.cover_opener(cx);
                let v = cx.new(|cx| cover::CoverView::new(open, cx));
                self.tab_hot = Some(v.clone());
                Screen::Cover(v)
            }
            Tab::Boards => {
                if let Some(s) = &self.tab_boards {
                    return s.clone();
                }
                let s = if self.site.is_some() {
                    let root = cx.entity().downgrade();
                    let open = to_root(root.clone(), |r: &mut Root, name: String, window, cx| r.open_board(name, window, cx));
                    let act = to_root(root, |r: &mut Root, a: boards::BoardsAction, window, cx| r.boards_action(a, window, cx));
                    let view = cx.new(|cx| boards::BoardsView::new(window, cx, open, act));
                    self.load_favorites(view.clone(), cx);
                    Screen::Boards(view)
                } else {
                    Screen::BoardSearch(self.make_board_search(window, cx))
                };
                self.tab_boards = Some(s.clone());
                s
            }
            Tab::Search => {
                if let Some(v) = &self.tab_search {
                    return Screen::Cover(v.clone());
                }
                let open = self.cover_opener(cx);
                let v = cx.new(|cx| cover::CoverView::searching(open, window, cx));
                self.tab_search = Some(v.clone());
                Screen::Cover(v)
            }
            Tab::Mine => {
                if let Some(v) = &self.tab_mine {
                    return Screen::Home(v.clone());
                }
                let who = self.site.as_ref().zip(self.user.as_ref()).map(|(s, u)| format!("{u} @ {s}"));
                let v = self.home_view(who, cx);
                self.tab_mine = Some(v.clone());
                Screen::Home(v)
            }
        }
    }

    /// 是否使用桌面橫向多欄介面（Windows / macOS / Linux 預設 1240×820；視窗縮窄於 860px 以下自動退回單欄）
    fn is_wide(&self) -> bool {
        self.width >= 860.0
    }

    /// 畫面上目前可供鍵盤導覽（j/k/↑/↓/Enter）的文章列表
    fn active_list(&self) -> Option<Entity<list::ListView>> {
        let n = self.stack.len();
        match self.stack.last() {
            Some(Screen::List(v)) => Some(v.clone()),
            Some(Screen::Article(_)) if self.is_wide() && n >= 2 => match &self.stack[n - 2] {
                Screen::List(v) => Some(v.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// 寬螢幕閱讀文章時若右側已經開著另一篇文章，直接就地替換而不是疊多層
    fn push_article(&mut self, view: Entity<article::ArticleView>) {
        if self.is_wide() && matches!(self.stack.last(), Some(Screen::Article(_))) {
            if let Some(last) = self.stack.last_mut() {
                *last = Screen::Article(view);
            }
        } else {
            self.stack.push(Screen::Article(view));
        }
    }

    /// 從桌面左側欄直接切換看板（回到看板根層再開新看板，避免堆疊多層舊看板）
    fn open_board_from_sidebar(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.demo_article.is_some() {
            return;
        }
        self.tab = Tab::Boards;
        let root = self.tab_screen(Tab::Boards, window, cx);
        self.stack = vec![root];
        self.last_len = 1;
        self.push_anim = None;
        if self.site.is_some() {
            self.open_board(name, window, cx);
        } else {
            self.open_web_board(name, settings::get().over18, window, cx);
        }
    }

    fn select_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.bump_nav();
        self.tab = tab;
        self.notice = None;
        spot::clear();
        let screen = self.tab_screen(tab, window, cx);
        self.stack = vec![screen];
        self.last_len = 1;
        self.push_anim = None;
        cx.notify();
    }

    fn logged_in(&mut self, site: String, user: String, window: &mut Window, cx: &mut Context<Self>) {
        self.bump_nav();
        let who = format!("{user} @ {site}");
        self.site = Some(site);
        self.user = Some(user);
        self.tab_hot = None;
        self.tab_search = None;
        let root = cx.entity().downgrade();
        let open = to_root(root.clone(), |r: &mut Root, name: String, window, cx| r.open_board(name, window, cx));
        let act = to_root(root, |r: &mut Root, a: boards::BoardsAction, window, cx| r.boards_action(a, window, cx));
        let view = cx.new(|cx| boards::BoardsView::new(window, cx, open, act));
        self.tab_boards = Some(Screen::Boards(view.clone()));
        self.tab_mine = Some(self.home_view(Some(who), cx));
        // 底部四分頁：依設定先停在「熱門」或「看板（我的最愛）」
        self.tab = if settings::get().cover_first { Tab::Hot } else { Tab::Boards };
        let initial = self.tab_screen(self.tab, window, cx);
        self.stack = vec![initial];
        self.last_len = 1;
        // App 剛被系統收掉或意外重開：接回剛剛看的看板、文章
        let cur = self.site.clone();
        if let Some(sp) = spot::take_recent().filter(|s| s.site == cur) {
            diag::log(&format!("接回 {} {}", sp.board, sp.pid.as_deref().unwrap_or("")));
            self.open_board_at(sp.board, sp.pid.map(|p| (p, sp.title)), window, cx);
        }
        cx.notify();
        let Some(svc) = self.svc.clone() else { return };
        // 上次的我的最愛先放上去（PTT 回得慢、連線不順時不會一直停在「讀取中」）
        let site = self.site.clone().unwrap_or_default();
        if let Some(rows) = cached_favorites(&site) {
            self.favorites = rows.iter().map(|r| r.name.clone()).collect();
            view.update(cx, |v, cx| v.set_rows(rows, cx));
        }
        cx.spawn(async move |this, cx| {
            // 快取只留最近讀過的 500 篇
            let _ = svc.prune(500).await;
            if let Ok(room) = svc.push_room().await {
                let _ = this.update(cx, |this, _| this.push_room = room);
            }
            let r = svc.favorites().await;
            match r {
                Ok(rows) => {
                    let _ = this.update(cx, |this, cx| this.sync_favorites(rows, cx));
                }
                Err(e) => {
                    let _ = view.update(cx, |v, cx| v.set_status(format!("讀不到最新的我的最愛：{}", e.message), cx));
                }
            }
        })
        .detach();
    }

    fn is_favorite(&self, board: &str) -> bool {
        self.favorites.iter().any(|b| b.eq_ignore_ascii_case(board))
    }

    /// 同步最新的我的最愛：存快取、更新記憶體清單，以及畫面上的我的最愛與看板列表按鈕
    fn sync_favorites(&mut self, rows: Vec<ptt_core::boards::BoardRow>, cx: &mut Context<Self>) {
        if let Some(site) = self.site.as_deref() {
            save_favorites(site, &rows);
        }
        self.favorites = rows.iter().map(|r| r.name.clone()).collect();
        if let Some(Screen::Boards(v)) = &self.tab_boards {
            v.update(cx, |v, cx| v.set_rows(rows.clone(), cx));
        }
        for s in &self.stack {
            match s {
                Screen::Boards(v) => v.update(cx, |v, cx| v.set_rows(rows.clone(), cx)),
                Screen::List(v) => {
                    let b = v.read(cx).board();
                    let on = self.is_favorite(&b);
                    v.update(cx, |v, cx| v.set_favorite(on, cx));
                }
                _ => {}
            }
        }
    }

    /// 向 PTT 讀我的最愛，放進這個畫面
    fn load_favorites(&mut self, view: Entity<boards::BoardsView>, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let site = self.site.clone().unwrap_or_default();
        if let Some(rows) = cached_favorites(&site) {
            self.favorites = rows.iter().map(|r| r.name.clone()).collect();
            view.update(cx, |v, cx| v.set_rows(rows, cx));
        }
        cx.spawn(async move |this, cx| {
            let r = svc.favorites().await;
            match r {
                Ok(rows) => {
                    let _ = this.update(cx, |this, cx| this.sync_favorites(rows, cx));
                }
                Err(e) => {
                    let _ = view.update(cx, |v, cx| v.set_status(format!("讀不到我的最愛：{}", e.message), cx));
                }
            }
        })
        .detach();
    }

    fn boards_action(&mut self, a: boards::BoardsAction, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            boards::BoardsAction::Mail => self.open_mail(window, cx),
            boards::BoardsAction::Terminal => self.open_terminal(window, cx),
            boards::BoardsAction::Logout => self.logout(window, cx),
        }
    }

    fn logout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bump_nav();
        if let Some(svc) = self.svc.clone() {
            cx.spawn(async move |_, _| {
                let _ = svc.logout().await;
            })
            .detach();
        }
        let was_logged_in = self.site.take().is_some();
        self.user = None;
        self.favorites.clear();
        self.board = None;
        self.tab_hot = None;
        self.tab_boards = None;
        self.tab_search = None;
        self.tab_mine = None;
        self.viewer = None;
        pinch::set_viewer_active(false);
        self.copy = None;
        let login = self.login_view(false, window, cx);
        self.stack = vec![Screen::Login(login)];
        if was_logged_in {
            self.notice = Some("已登出".into());
        }
        cx.notify();
    }

    /// 主選單（`who`：登入的帳號；網頁版是 None）
    fn home_view(&self, who: Option<String>, cx: &mut Context<Self>) -> Entity<home::HomeView> {
        let act = to_root(cx.entity().downgrade(), |r: &mut Root, a: home::HomeAction, window, cx| r.home_action(a, window, cx));
        cx.new(|_| home::HomeView::new(who, act))
    }

    fn home_action(&mut self, a: home::HomeAction, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            home::HomeAction::SearchBoards => {
                let view = self.make_board_search(window, cx);
                self.stack.push(Screen::BoardSearch(view));
                cx.notify();
            }
            home::HomeAction::Mail => self.open_mail(window, cx),
            home::HomeAction::Terminal => self.open_terminal(window, cx),
            home::HomeAction::Bookmarks | home::HomeAction::History | home::HomeAction::Tracking => {
                let kind = match a {
                    home::HomeAction::History => library::Kind::History,
                    home::HomeAction::Tracking => library::Kind::Tracking,
                    _ => library::Kind::Bookmarks,
                };
                let open = to_root(cx.entity().downgrade(), |r: &mut Root, e: library::Entry, window, cx| r.open_entry(e, window, cx));
                let view = cx.new(|_| shelf::ShelfView::new(kind, open));
                self.stack.push(Screen::Shelf(view));
                cx.notify();
            }
            home::HomeAction::Account => self.logout(window, cx),
            home::HomeAction::Settings => {
                let view = cx.new(|cx| settings_view::SettingsView::new(window, cx));
                self.stack.push(Screen::Settings(view));
                cx.notify();
            }
        }
    }

    /// 封面故事、搜尋爆文的文章都是 ptt.cc 的：登入 ptt.cc 時先用網頁版秒開（仍保留推文／回文等 BBS 操作），其他情況讀網頁版
    fn cover_opener(&self, cx: &mut Context<Self>) -> cover::OnOpen {
        Rc::new(to_root(cx.entity().downgrade(), |r: &mut Root, (board, pid, title): (String, String, String), window, cx| {
            r.board = Some(board.clone());
            match (r.site.as_deref(), ptt_core::aid::from_pid(&pid)) {
                (Some("ptt.cc"), Some(aid)) => r.show_ptt_fast(board, pid, Target::Aid(aid), Some(title), window, cx),
                _ => r.open_web_article(board, pid, settings::get().over18, window, cx),
            }
        }))
    }

    /// 從瀏覽記錄、收藏打開：登入 ptt.cc 時先用網頁版秒開（仍可推文／回文），其他登入站台用文章代碼，網頁版用文章檔名
    fn open_entry(&mut self, e: library::Entry, window: &mut Window, cx: &mut Context<Self>) {
        self.board = Some(e.board.clone());
        match (self.site.as_deref(), ptt_core::aid::from_pid(&e.pid)) {
            (Some("ptt.cc"), Some(aid)) => self.show_ptt_fast(e.board, e.pid, Target::Aid(aid), Some(e.title), window, cx),
            (Some(_), Some(aid)) => self.show_article(Target::Aid(aid), Some(e.title), window, cx),
            _ => self.open_web_article(e.board, e.pid, settings::get().over18, window, cx),
        }
    }

    fn open_board(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_board_at(name, None, window, cx);
    }

    /// 進看板；`then`：進去之後接著打開這篇（文章檔名, 標題）——App 重開後接回原處用
    fn open_board_at(&mut self, name: String, then: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let nav = self.bump_nav();
        let site = self.site.clone().unwrap_or_default();
        self.notice = Some(format!("進入 {name}…").into());
        cx.notify();
        // 計時寫進記錄（logcat 標籤 pintt），量手機上實際的速度
        let t0 = std::time::Instant::now();
        let opts = list::ListOptions { search: true, post: true, favorite: Some(self.is_favorite(&name)) };
        cx.spawn_in(window, async move |this, cx| {
            // 1. 看過的看板：先顯示上次的列表
            let mut shown: Option<Entity<list::ListView>> = None;
            if let Ok(Some(cached)) = svc.cached_list(&site, &name) {
                let _ = this.update(cx, |this, cx| {
                    if this.nav_gen != nav {
                        return;
                    }
                    this.board = Some(cached.board.clone());
                    let v = this.list_view(cached, ListKind::Board, opts, cx);
                    this.stack.push(Screen::List(v.clone()));
                    this.notice = Some("更新中…".into());
                    shown = Some(v);
                    cx.notify();
                });
                log::info!("看板 {name}：快取 {} ms", t0.elapsed().as_millis());
            }
            // 2. 向 PTT 拿最新的，到了就換上（ptt-service 已內建畫面復原與靜默重連重試）
            let r = svc.open_board(&name).await;
            log::info!("看板 {name}：最新 {} ms（{}）", t0.elapsed().as_millis(), if r.is_ok() { "成功" } else { "失敗" });
            if let Err(e) = &r
                && matches!(e.kind, "unexpected" | "not_here" | "timeout")
            {
                let screen = svc.screen().await.map(|v| diag::screen_text(&v)).unwrap_or_default();
                diag::log(&format!("進看板失敗（{}）：{name}\n{screen}", e.message));
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::List(x) if x == v)));
                if this.nav_gen != nav && !still_in_stack {
                    return;
                }
                match r {
                    Ok(list) => {
                        if this.nav_gen == nav {
                            this.notice = None;
                            this.board = Some(list.board.clone());
                            spot::save(this.site.as_deref(), &list.board, None, "");
                        }
                        match &shown {
                            Some(v) => v.update(cx, |v, cx| v.set_list(list, cx)),
                            None => {
                                let v = this.list_view(list, ListKind::Board, opts, cx);
                                this.stack.push(Screen::List(v));
                            }
                        }
                        if this.nav_gen == nav
                            && let Some((pid, title)) = then
                            && let Some(aid) = ptt_core::aid::from_pid(&pid)
                        {
                            if this.site.as_deref() == Some("ptt.cc") {
                                this.show_ptt_fast(name.clone(), pid, Target::Aid(aid), Some(title), window, cx);
                            } else {
                                this.show_article(Target::Aid(aid), Some(title), window, cx);
                            }
                        }
                    }
                    Err(e) if this.nav_gen == nav => {
                        if shown.is_some() {
                            // 畫面上已經有上次的快取列表，靜默保留不彈嚇人的錯誤
                            this.notice = None;
                        } else if matches!(e.kind, "unexpected" | "not_here") {
                            this.notice = Some("暫時無法開啟看板，請再點一次重試".into());
                        } else {
                            this.notice = Some(e.message.into());
                        }
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn list_action(&mut self, kind: ListKind, view: Entity<list::ListView>, a: list::ListAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(board) = self.board.clone() else { return };
        if let list::ListAction::Open(item) = &a
            && item.deleted()
        {
            self.notice = Some("這篇文章已被刪除，讀不到內容".into());
            cx.notify();
            return;
        }
        match (a, kind) {
            (list::ListAction::Open(item), ListKind::Board) => self.open_article(item, window, cx),
            (list::ListAction::Open(item), ListKind::SearchResults) => {
                if let Some(n) = item.number {
                    self.open_search_result(board, n, window, cx);
                }
            }
            (list::ListAction::Open(item), ListKind::Web { over18 }) => {
                if let Some(pid) = item.pid {
                    self.open_web_article(board, pid, over18, window, cx);
                }
            }
            (list::ListAction::Older(before), kind) => {
                let Some(svc) = self.svc.clone() else { return };
                cx.spawn(async move |_this, cx| {
                    match kind {
                        ListKind::Web { over18 } => match svc.web_board(&board, Some(before), over18).await {
                            Ok(p) => {
                                let _ = view.update(cx, |v, cx| v.append_older(p.list, Some(p.prev_page), cx));
                            }
                            Err(_) => {
                                let _ = view.update(cx, |v, cx| v.older_failed(cx));
                            }
                        },
                        _ => match svc.older(&board, before).await {
                            Ok(more) => {
                                let _ = view.update(cx, |v, cx| v.append_older(more, None, cx));
                            }
                            Err(_) => {
                                let _ = view.update(cx, |v, cx| v.older_failed(cx));
                            }
                        },
                    }
                })
                .detach();
            }
            (list::ListAction::Search, _) => {
                let root = cx.entity().downgrade();
                let on = to_root(root, |r: &mut Root, q: search::Query, window, cx| r.search(q, window, cx));
                let view = cx.new(|cx| search::SearchView::new(board, window, cx, on));
                self.stack.push(Screen::Search(view));
                cx.notify();
            }
            (list::ListAction::Post, _) => {
                let root = cx.entity().downgrade();
                let b = board.clone();
                let on = to_root(root, move |r: &mut Root, d: compose::Draft, window, cx| r.submit_post(b.clone(), d, window, cx));
                let view = cx.new(|cx| compose::ComposeView::new(compose::Mode::Post { board }, window, cx, on));
                self.stack.push(Screen::Compose(view));
                cx.notify();
            }
            (list::ListAction::ToggleFavorite, _) => {
                let Some(svc) = self.svc.clone() else { return };
                let removing = self.is_favorite(&board);
                self.notice = Some(if removing { format!("正在將 {board} 移出我的最愛…") } else { format!("正在將 {board} 加入我的最愛…") }.into());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let r = if removing { svc.remove_favorite(&board).await } else { svc.add_favorite(&board).await };
                    let _ = this.update(cx, |this, cx| {
                        match r {
                            Ok(rows) => {
                                this.sync_favorites(rows, cx);
                                this.notice = None;
                                this.toast(
                                    &if removing { format!("已將 {board} 移出我的最愛") } else { format!("已將 {board} 加入我的最愛") },
                                    cx,
                                );
                            }
                            Err(e) => this.notice = Some(e.message.into()),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// 打開看板文章：先顯示快取，再向 PTT 拿最新的
    fn open_article(&mut self, item: ListItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(demo) = &self.demo_article {
            let mut a = demo.clone();
            if let Some(h) = a.header.as_mut() {
                h.title = item.title.clone();
                h.author = item.author.clone();
            }
            let links = self.links(cx);
            let view = cx.new(|_| article::ArticleView::new(a).with_links(links));
            self.push_article(view);
            cx.notify();
            return;
        }
        let target = match item.number.filter(|_| !item.pinned) {
            Some(n) => Target::Number(n),
            None => Target::Pinned(item.title.clone()),
        };
        self.show_article(target, Some(item.title.clone()), window, cx);
    }

    /// 登入 ptt.cc 且已知文章檔名（封面故事、收藏、瀏覽記錄、文章連結、文章代碼）：
    /// 先以網頁版 1 次 HTTP 請求秒開整篇與全部推文，仍保留完整的 BBS 推文／回文／修改／刪除能力；
    /// 若網頁版讀不到（尚未同步或權限限制）再自動退回 BBS 串流讀取
    fn show_ptt_fast(&mut self, board: String, pid: String, target: Target, title: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let nav = self.bump_nav();
        self.board = Some(board.clone());
        self.notice = Some("讀取文章…".into());
        cx.notify();
        let t0 = std::time::Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            let mut shown: Option<Entity<article::ArticleView>> = None;
            if let Ok(Some(cached)) = svc.cached_web_article(&board, &pid).or_else(|_| svc.cached_article("ptt.cc", &board, &target)) {
                let (b, tg, ti) = (board.clone(), target.clone(), title.clone());
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.nav_gen != nav {
                        return;
                    }
                    let v = this.article_view(cached, b, tg, ti, window, cx);
                    this.push_article(v.clone());
                    this.notice = Some("更新中…".into());
                    shown = Some(v);
                    cx.notify();
                });
            }
            // 已登入 ptt.cc 帳號本身就能進成人看板，網頁版帶 over18=true 避免多跑一次十幾秒的 BBS 翻頁
            let r = svc.web_article(&board, &pid, true).await;
            log::info!("文章（網頁秒開）{board}: {} ms（{}）", t0.elapsed().as_millis(), if r.is_ok() { "成功" } else { "退回 BBS" });
            let _ = this.update_in(cx, |this, window, cx| {
                let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::Article(x) if x == v)));
                if this.nav_gen != nav && !still_in_stack {
                    return;
                }
                match r {
                    Ok(a) => {
                        if this.nav_gen == nav {
                            this.notice = None;
                            let t = a.header.as_ref().map(|h| h.title.clone()).or(title.clone()).unwrap_or_default();
                            spot::save(this.site.as_deref(), &board, Some(&pid), &t);
                        }
                        match &shown {
                            Some(v) => v.update(cx, |v, cx| v.set_article(a, cx)),
                            None => {
                                let v = this.article_view(a, board.clone(), target.clone(), title.clone(), window, cx);
                                this.push_article(v);
                            }
                        }
                        cx.notify();
                    }
                    Err(_) if this.nav_gen == nav => {
                        if shown.is_none() {
                            this.show_article(target.clone(), title.clone(), window, cx);
                        } else {
                            this.notice = None;
                            cx.notify();
                        }
                    }
                    Err(_) => {}
                }
            });
        })
        .detach();
    }

    /// 打開看板文章（已知怎麼找到它）：快取 → 第 1 頁秒顯 → 串流補齊剩餘頁面；可以推文、回文
    fn show_article(&mut self, target: Target, title: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(svc), Some(board)) = (self.svc.clone(), self.board.clone()) else { return };
        let nav = self.bump_nav();
        let site = self.site.clone().unwrap_or_default();
        self.notice = Some("讀取文章…".into());
        cx.notify();
        let t0 = std::time::Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            // 1. 讀過的文章：先顯示快取
            let mut shown: Option<Entity<article::ArticleView>> = None;
            if let Ok(Some(cached)) = svc.cached_article(&site, &board, &target) {
                let (b, tg, ti) = (board.clone(), target.clone(), title.clone());
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.nav_gen != nav {
                        return;
                    }
                    let v = this.article_view(cached, b, tg, ti, window, cx);
                    this.push_article(v.clone());
                    this.notice = Some("更新中…".into());
                    shown = Some(v);
                    cx.notify();
                });
                log::info!("文章 {board}：快取 {} ms", t0.elapsed().as_millis());
            }
            // 2. 向 PTT 串流拿最新的：讀到第 1 頁就立刻顯示，後續頁面邊翻邊補
            let mut rx = svc.read_stream(&board, target.clone());
            let mut first_partial_logged = false;
            while let Some(ev) = rx.recv().await {
                match ev {
                    ReadEvent::Partial { article: a, more } => {
                        if !first_partial_logged {
                            first_partial_logged = true;
                            log::info!("文章 {board}：首頁 {} ms（more={more}）", t0.elapsed().as_millis());
                        }
                        let (b, tg, ti) = (board.clone(), target.clone(), title.clone());
                        let _ = this.update_in(cx, |this, window, cx| {
                            let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::Article(x) if x == v)));
                            if this.nav_gen != nav && !still_in_stack {
                                return;
                            }
                            if this.nav_gen == nav {
                                this.notice = more.then(|| "載入剩餘內容…".into());
                            }
                            match &shown {
                                Some(v) => v.update(cx, |v, cx| v.set_article(a, cx)),
                                None => {
                                    let v = this.article_view(a, b, tg, ti, window, cx);
                                    this.push_article(v.clone());
                                    shown = Some(v);
                                }
                            }
                            cx.notify();
                        });
                    }
                    ReadEvent::Done(r) => {
                        log::info!("文章 {board}：最新 {} ms（{}）", t0.elapsed().as_millis(), if r.is_ok() { "成功" } else { "失敗" });
                        // PTT 的畫面跟預期不同：把當下的畫面記進診斷記錄（之後才查得出是哪一步）。
                        // ptt.cc 用文章代碼開的（封面故事、文章連結）改讀網頁版，使用者不會卡在錯誤上
                        let mut fallback: Option<String> = None;
                        if let Err(e) = &r
                            && matches!(e.kind, "unexpected" | "not_here" | "search_mode")
                        {
                            let screen = svc.screen().await.map(|v| diag::screen_text(&v)).unwrap_or_default();
                            diag::log(&format!("讀文章失敗（{}）：{board} {target:?}\n{screen}", e.message));
                            if let (true, Target::Aid(aid)) = (site == "ptt.cc", &target) {
                                fallback = ptt_core::rich::aid_to_pid(aid);
                            }
                        }
                        let _ = this.update_in(cx, |this, window, cx| {
                            let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::Article(x) if x == v)));
                            if this.nav_gen != nav && !still_in_stack {
                                return;
                            }
                            if this.nav_gen == nav
                                && let (Some(pid), None) = (fallback, &shown)
                            {
                                this.notice = None;
                                this.open_web_article(board.clone(), pid, settings::get().over18, window, cx);
                                return;
                            }
                            match r {
                                Ok(a) => {
                                    if this.nav_gen == nav {
                                        this.notice = None;
                                        if let Some(pid) = a.pid.as_deref() {
                                            let t = a.header.as_ref().map(|h| h.title.clone()).or(title.clone()).unwrap_or_default();
                                            spot::save(this.site.as_deref(), &board, Some(pid), &t);
                                        }
                                    }
                                    match &shown {
                                        Some(v) => v.update(cx, |v, cx| v.set_article(a, cx)),
                                        None => {
                                            let v = this.article_view(a, board.clone(), target.clone(), title.clone(), window, cx);
                                            this.push_article(v);
                                        }
                                    }
                                }
                                Err(e) if this.nav_gen == nav => this.notice = Some(if shown.is_some() { format!("顯示的是上次的內容（{}）", e.message) } else { e.message }.into()),
                                Err(_) => {}
                            }
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// 可以推文、回文的文章畫面
    fn article_view(&self, a: Article, board: String, target: Target, title: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Entity<article::ArticleView> {
        let room = self.push_room;
        let title = title.or_else(|| a.header.as_ref().map(|h| h.title.clone())).unwrap_or_default();
        let root = cx.entity().downgrade();
        let links = self.links(cx);
        let owner = self.user.clone();
        cx.new(|acx| {
            let me = acx.entity().downgrade();
            article::ArticleView::with_actions(a, room, window, acx, move |act, window, cx| {
                if let (Some(r), Some(me)) = (root.upgrade(), me.upgrade()) {
                    let (board, target, title) = (board.clone(), target.clone(), title.clone());
                    r.update(cx, |r, cx| r.article_action(board, target, title, me, act, window, cx));
                }
            })
            .with_links(links)
            .with_owner(owner.as_deref())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn article_action(&mut self, board: String, target: Target, title: String, view: Entity<article::ArticleView>, act: article::ArticleAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        match act {
            article::ArticleAction::Push { kind, text } => {
                cx.spawn_in(window, async move |_this, cx| {
                    let r = svc.push(&board, target, kind, &text).await;
                    let _ = view.update_in(cx, |v, window, cx| match r {
                        Ok(a) => {
                            v.set_article(a, cx);
                            v.push_done(Ok(()), window, cx);
                        }
                        Err(e) => v.push_done(Err(e.message), window, cx),
                    });
                })
                .detach();
            }
            article::ArticleAction::Reply => {
                let root = cx.entity().downgrade();
                let b = board.clone();
                let on = to_root(root, move |r: &mut Root, d: compose::Draft, window, cx| r.submit_reply(b.clone(), target.clone(), d, window, cx));
                let v = cx.new(|cx| compose::ComposeView::new(compose::Mode::Reply { board, title }, window, cx, on));
                self.stack.push(Screen::Compose(v));
                cx.notify();
            }
            article::ArticleAction::Edit { body } => {
                let root = cx.entity().downgrade();
                let b = board.clone();
                let on = to_root(root, move |r: &mut Root, d: compose::Draft, window, cx| r.submit_edit(b.clone(), target.clone(), view.clone(), d, window, cx));
                let v = cx.new(|cx| compose::ComposeView::new(compose::Mode::Edit { board, title, initial: body }, window, cx, on));
                self.stack.push(Screen::Compose(v));
                cx.notify();
            }
            article::ArticleAction::Delete => {
                self.notice = Some("正在刪除文章…".into());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let r = svc.delete_article(&board, target).await;
                    let _ = this.update(cx, |this, cx| {
                        this.notice = None;
                        match r {
                            Ok(list) => {
                                if matches!(this.stack.last(), Some(Screen::Article(_))) {
                                    this.stack.pop();
                                }
                                if let Some(Screen::List(lv)) = this.stack.last() {
                                    lv.update(cx, |v, cx| v.set_list(list, cx));
                                }
                                this.toast("已刪除文章", cx);
                            }
                            Err(e) => {
                                view.update(cx, |v, cx| v.delete_failed(e.message, cx));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    fn submit_edit(&mut self, board: String, target: Target, view: Entity<article::ArticleView>, d: compose::Draft, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        cx.spawn(async move |this, cx| {
            let r = svc.edit_article(&board, target, &d.body).await;
            let _ = this.update(cx, |this, cx| match r {
                Ok(a) => {
                    view.update(cx, |v, cx| v.set_article(a, cx));
                    this.compose_finished(Ok("已修改文章".into()), cx);
                }
                Err(e) => this.compose_finished(Err(e.message), cx),
            });
        })
        .detach();
    }

    /// 撰寫畫面送出後：成功就關掉撰寫畫面並顯示訊息；失敗留在撰寫畫面顯示原因
    fn compose_finished(&mut self, r: Result<String, String>, cx: &mut Context<Self>) {
        let Some(Screen::Compose(v)) = self.stack.last() else { return };
        let v = v.clone();
        match r {
            Ok(msg) => {
                v.read(cx).sent();
                self.stack.pop();
                self.notice = Some(msg.into());
            }
            Err(e) => v.update(cx, |v, cx| v.done(Some(e), cx)),
        }
        cx.notify();
    }

    fn submit_post(&mut self, board: String, d: compose::Draft, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        cx.spawn(async move |this, cx| {
            let r = svc.post(&board, &d.title, &d.body).await;
            let _ = this.update(cx, |this, cx| {
                this.compose_finished(r.map(|n| n.map_or("已發文".to_string(), |n| format!("已發文（第 {n} 篇）"))).map_err(|e| e.message), cx)
            });
        })
        .detach();
    }

    fn submit_reply(&mut self, board: String, target: Target, d: compose::Draft, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        cx.spawn(async move |this, cx| {
            let r = svc.reply(&board, target, &d.body).await;
            let _ = this.update(cx, |this, cx| {
                this.compose_finished(r.map(|n| n.map_or("已回文".to_string(), |n| format!("已回文（第 {n} 篇）"))).map_err(|e| e.message), cx)
            });
        })
        .detach();
    }

    fn search(&mut self, query: search::Query, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(svc), Some(board)) = (self.svc.clone(), self.board.clone()) else { return };
        let Some(Screen::Search(sv)) = self.stack.last() else { return };
        let sv = sv.clone();
        let (title_f, author_f, pushes_f) = match query {
            search::Query::Aid(value) => {
                // 文章代碼：直接打開那篇
                let aid = value.trim().trim_start_matches('#').to_string();
                if !ptt_core::aid::is_aid(&aid) {
                    sv.update(cx, |v, cx| v.done(Some("文章代碼是 8 個英數字，例如 #1h6HI5wa".into()), cx));
                    return;
                }
                sv.update(cx, |v, cx| v.done(None, cx));
                if self.site.as_deref() == Some("ptt.cc")
                    && let Some(pid) = ptt_core::rich::aid_to_pid(&aid)
                {
                    self.show_ptt_fast(board, pid, Target::Aid(aid), None, window, cx);
                } else {
                    self.show_article(Target::Aid(aid), None, window, cx);
                }
                return;
            }
            search::Query::Combined { title, author, pushes } => (title, author, pushes),
        };
        // 優先把最具選擇性的條件交給 PTT 伺服器搜尋，其餘條件再於本機疊加過濾
        let (primary, mut parts): (Search, Vec<String>) = if let Some(ref a) = author_f {
            (Search::Author(a.clone()), vec![format!("作者 {a}")])
        } else if let Some(ref t) = title_f {
            (Search::Title(t.clone()), vec![format!("標題「{t}」")])
        } else if let Some(n) = pushes_f {
            (Search::Pushes(n), vec![if n < 0 { format!("至少 {} 噓", -n) } else { format!("至少 {n} 推") }])
        } else {
            return;
        };
        if author_f.is_some()
            && let Some(ref t) = title_f
        {
            parts.push(format!("標題「{t}」"));
        }
        if (author_f.is_some() || title_f.is_some())
            && let Some(n) = pushes_f
        {
            parts.push(if n < 0 { format!("至少 {} 噓", -n) } else { format!("至少 {n} 推") });
        }
        let label = parts.join(" ＋ ");
        let nav = self.bump_nav();
        cx.spawn(async move |this, cx| {
            let r = svc.search(&board, primary).await;
            let _ = this.update(cx, |this, cx| {
                if this.nav_gen != nav {
                    return;
                }
                match r {
                    Ok(mut list) => {
                        let title_low = title_f.as_deref().map(str::to_lowercase);
                        let author_low = author_f.as_deref().map(str::to_lowercase);
                        list.items.retain(|it| {
                            if let Some(ref tl) = title_low
                                && !it.title.to_lowercase().contains(tl)
                            {
                                return false;
                            }
                            if let Some(ref al) = author_low
                                && !it.author.to_lowercase().contains(al)
                            {
                                return false;
                            }
                            if let Some(n) = pushes_f {
                                if n >= 0 && it.net < n {
                                    return false;
                                }
                                if n < 0 && it.net > n {
                                    return false;
                                }
                            }
                            true
                        });
                        let matched = list.items.len();
                        sv.update(cx, |v, cx| v.done(None, cx));
                        let v = this.list_view(list, ListKind::SearchResults, list::ListOptions::default(), cx);
                        v.update(cx, |v, cx| v.set_subtitle(format!("搜尋結果：{label}（{matched} 篇）"), cx));
                        this.stack.push(Screen::List(v));
                    }
                    Err(e) => sv.update(cx, |v, cx| v.done(Some(e.message), cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 同標題（同主題串）、同作者的文章：登入時用 PTT 的搜尋，網頁版用 www.ptt.cc 的搜尋
    fn open_same(&mut self, board: String, author: bool, value: String, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let nav = self.bump_nav();
        let label = if author { format!("{value} 的文章") } else { format!("同標題：{}", ptt_core::web::base_title(&value)) };
        self.notice = Some("搜尋中…".into());
        cx.notify();
        let logged_in = self.site.is_some();
        let over18 = settings::get().over18;
        cx.spawn(async move |this, cx| {
            let r = if logged_in {
                let q = if author { Search::Author(value.clone()) } else { Search::Title(ptt_core::web::base_title(&value).to_string()) };
                svc.search(&board, q).await.map(|l| (l, ListKind::SearchResults))
            } else {
                let q = if author { ptt_core::web::WebQuery::Author(value.clone()) } else { ptt_core::web::WebQuery::Thread(value.clone()) };
                svc.web_search(&board, q, 1, over18).await.map(|p| (p.list, ListKind::Web { over18 }))
            };
            let _ = this.update(cx, |this, cx| {
                if this.nav_gen != nav {
                    return;
                }
                match r {
                    Ok((list, kind)) => {
                        this.notice = None;
                        this.board = Some(board.clone());
                        let v = this.list_view(list, kind, list::ListOptions::default(), cx);
                        v.update(cx, |v, cx| v.set_subtitle(label, cx));
                        this.stack.push(Screen::List(v));
                    }
                    Err(e) => this.notice = Some(format!("搜尋失敗：{}", e.message).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_search_result(&mut self, board: String, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let nav = self.bump_nav();
        self.notice = Some("讀取文章…".into());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let mut rx = svc.open_search_result_stream(&board, number);
            let mut shown: Option<Entity<article::ArticleView>> = None;
            while let Some(ev) = rx.recv().await {
                match ev {
                    ReadEvent::Partial { article: a, more } => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::Article(x) if x == v)));
                            if this.nav_gen != nav && !still_in_stack {
                                return;
                            }
                            if this.nav_gen == nav {
                                this.notice = more.then(|| "載入剩餘內容…".into());
                            }
                            match &shown {
                                Some(v) => v.update(cx, |v, cx| v.set_article(a, cx)),
                                None => {
                                    let v = match a.pid.as_deref().and_then(ptt_core::aid::from_pid) {
                                        Some(aid) => this.article_view(a, board.clone(), Target::Aid(aid), None, window, cx),
                                        None => { let links = this.links(cx); cx.new(|_| article::ArticleView::new(a).with_links(links)) },
                                    };
                                    this.push_article(v.clone());
                                    shown = Some(v);
                                }
                            }
                            cx.notify();
                        });
                    }
                    ReadEvent::Done(r) => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::Article(x) if x == v)));
                            if this.nav_gen != nav && !still_in_stack {
                                return;
                            }
                            match r {
                                Ok(a) => {
                                    if this.nav_gen == nav {
                                        this.notice = None;
                                    }
                                    // 搜尋結果的編號離開搜尋就會指到別篇：推文、回文用文章代碼
                                    let full_v = match a.pid.as_deref().and_then(ptt_core::aid::from_pid) {
                                        Some(aid) => Some(this.article_view(a.clone(), board.clone(), Target::Aid(aid), None, window, cx)),
                                        None => None,
                                    };
                                    match (&shown, full_v) {
                                        // 剛才首頁還沒讀到結尾的 pid（沒有推文列）：換成有推文列的完整畫面
                                        (Some(old_v), Some(nv)) => {
                                            if let Some(slot) = this.stack.iter_mut().find(|s| matches!(s, Screen::Article(x) if x == old_v)) {
                                                *slot = Screen::Article(nv);
                                            }
                                        }
                                        (Some(v), None) => v.update(cx, |v, cx| v.set_article(a, cx)),
                                        (None, Some(nv)) => this.push_article(nv),
                                        (None, None) => {
                                            let links = this.links(cx);
                                            let v = cx.new(|_| article::ArticleView::new(a).with_links(links));
                                            this.push_article(v);
                                        }
                                    }
                                }
                                Err(e) if this.nav_gen == nav => this.notice = Some(e.message.into()),
                                Err(_) => {}
                            }
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn open_mail(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let root = cx.entity().downgrade();
        let act = to_root(root, |r: &mut Root, a: mail::MailAction, window, cx| r.mail_action(a, window, cx));
        let view = cx.new(|_| mail::MailView::new(act));
        self.stack.push(Screen::Mail(view.clone()));
        cx.notify();
        cx.spawn(async move |_this, cx| {
            let r = svc.mailbox().await;
            let _ = view.update(cx, |v, cx| match r {
                Ok(items) => v.set_items(items, cx),
                Err(e) => v.set_status(e.message, cx),
            });
        })
        .detach();
    }

    fn mail_action(&mut self, a: mail::MailAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        match a {
            mail::MailAction::Open(n) => {
                let nav = self.bump_nav();
                self.notice = Some("讀信…".into());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let r = svc.read_mail(n).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.nav_gen != nav {
                            return;
                        }
                        match r {
                            Ok(a) => {
                                this.notice = None;
                                let v = { let links = this.links(cx); cx.new(|_| article::ArticleView::new(a).with_links(links)) };
                                this.push_article(v);
                            }
                            Err(e) => this.notice = Some(e.message.into()),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            mail::MailAction::Compose => {
                let root = cx.entity().downgrade();
                let on = to_root(root, |r: &mut Root, d: compose::Draft, window, cx| r.submit_mail(d, window, cx));
                let v = cx.new(|cx| compose::ComposeView::new(compose::Mode::Mail, window, cx, on));
                self.stack.push(Screen::Compose(v));
                cx.notify();
            }
        }
    }

    fn submit_mail(&mut self, d: compose::Draft, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        cx.spawn(async move |this, cx| {
            let r = svc.send_mail(&d.to, &d.title, &d.body).await;
            let _ = this.update(cx, |this, cx| this.compose_finished(r.map(|_| "信已寄出".to_string()).map_err(|e| e.message), cx));
        })
        .detach();
    }

    fn open_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let root = cx.entity().downgrade();
        let keys = to_root(root, |r: &mut Root, bytes: Vec<u8>, _window, cx| r.terminal_keys(bytes, cx));
        let view = cx.new(|cx| terminal::TerminalView::new(window, cx, keys));
        self.terminal = Some(view.clone());
        self.stack.push(Screen::Terminal(view.clone()));
        svc.watch_screen(true);
        cx.notify();
        cx.spawn(async move |_this, cx| {
            if let Ok(v) = svc.screen().await {
                let _ = view.update(cx, |t, cx| t.set_view(v, cx));
            }
        })
        .detach();
    }

    fn terminal_keys(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let (Some(svc), Some(view)) = (self.svc.clone(), self.terminal.clone()) else { return };
        // 使用者在終端機裡離開看板的話，ptt-service 會記得之後讀文章要重新進板
        cx.spawn(async move |_this, cx| {
            if let Ok(v) = svc.terminal_keys(&bytes).await {
                let _ = view.update(cx, |t, cx| t.set_view(v, cx));
            }
        })
        .detach();
    }

    /// 網頁版（不登入）：進底部四分頁，預設停在「熱門（封面故事）」
    fn open_web_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bump_nav();
        self.site = None;
        self.user = None;
        self.tab_hot = None;
        self.tab_boards = None;
        self.tab_search = None;
        self.tab_mine = Some(self.home_view(None, cx));
        self.tab = Tab::Hot;
        let initial = self.tab_screen(Tab::Hot, window, cx);
        self.stack = vec![initial];
        self.last_len = 1;
        cx.notify();
    }

    fn open_web_board(&mut self, name: String, over18: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_web_board_at(name, over18, None, window, cx);
    }

    /// 網頁版的看板；`then`：接著打開這篇（文章檔名）
    fn open_web_board_at(&mut self, name: String, over18: bool, then: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let nav = self.bump_nav();
        self.notice = Some(format!("讀取 {name}…").into());
        cx.notify();
        let kind = ListKind::Web { over18 };
        cx.spawn_in(window, async move |this, cx| {
            let mut shown: Option<Entity<list::ListView>> = None;
            if let Ok(Some(cached)) = svc.cached_list(WEB_SITE, &name) {
                let _ = this.update(cx, |this, cx| {
                    if this.nav_gen != nav {
                        return;
                    }
                    this.board = Some(name.clone());
                    let v = this.list_view(cached, kind.clone(), list::ListOptions::default(), cx);
                    this.stack.push(Screen::List(v.clone()));
                    this.notice = Some("更新中…".into());
                    shown = Some(v);
                    cx.notify();
                });
            }
            let r = svc.web_board(&name, None, over18).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::List(x) if x == v)));
                if this.nav_gen != nav && !still_in_stack {
                    return;
                }
                match r {
                    Ok(p) => {
                        if this.nav_gen == nav {
                            this.notice = None;
                            this.board = Some(name.clone());
                            spot::save(None, &name, None, "");
                        }
                        let prev = p.prev_page;
                        match &shown {
                            Some(v) => v.update(cx, |v, cx| {
                                v.set_list(p.list, cx);
                                v.set_older_page(prev, cx);
                            }),
                            None => {
                                let v = this.list_view(p.list, kind.clone(), list::ListOptions::default(), cx);
                                v.update(cx, |v, cx| v.set_older_page(prev, cx));
                                this.stack.push(Screen::List(v));
                            }
                        }
                        if this.nav_gen == nav
                            && let Some(pid) = then.clone()
                        {
                            this.open_web_article(name.clone(), pid, over18, window, cx);
                        }
                    }
                    Err(e) if this.nav_gen == nav => this.notice = Some(if shown.is_some() { format!("顯示的是上次的內容（{}）", e.message) } else { e.message }.into()),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_web_article(&mut self, board: String, pid: String, over18: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(svc) = self.svc.clone() else { return };
        let nav = self.bump_nav();
        self.notice = Some("讀取文章…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut shown: Option<Entity<article::ArticleView>> = None;
            if let Ok(Some(cached)) = svc.cached_web_article(&board, &pid) {
                let _ = this.update(cx, |this, cx| {
                    if this.nav_gen != nav {
                        return;
                    }
                    let v = { let links = this.links(cx); cx.new(|_| article::ArticleView::new(cached).with_links(links)) };
                    this.push_article(v.clone());
                    this.notice = Some("更新中…".into());
                    shown = Some(v);
                    cx.notify();
                });
            }
            let r = svc.web_article(&board, &pid, over18).await;
            let _ = this.update(cx, |this, cx| {
                let still_in_stack = shown.as_ref().is_some_and(|v| this.stack.iter().any(|s| matches!(s, Screen::Article(x) if x == v)));
                if this.nav_gen != nav && !still_in_stack {
                    return;
                }
                match r {
                    Ok(a) => {
                        if this.nav_gen == nav {
                            this.notice = None;
                            if this.site.is_none() {
                                let t = a.header.as_ref().map(|h| h.title.clone()).unwrap_or_default();
                                spot::save(None, &board, Some(&pid), &t);
                            }
                        }
                        match &shown {
                            Some(v) => v.update(cx, |v, cx| v.set_article(a, cx)),
                            None => {
                                let v = { let links = this.links(cx); cx.new(|_| article::ArticleView::new(a).with_links(links)) };
                                this.push_article(v);
                            }
                        }
                    }
                    Err(e) if this.nav_gen == nav => this.notice = Some(if shown.is_some() { format!("顯示的是上次的內容（{}）", e.message) } else { e.message }.into()),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 文章裡的連結交給 Root
    fn links(&self, cx: &mut Context<Self>) -> article::OnLink {
        Rc::new(to_root(cx.entity().downgrade(), |r: &mut Root, l: article::Link, window, cx| r.open_link(l, window, cx)))
    }

    /// 點了文章裡的連結：一般網址交給系統瀏覽器；PTT 文章網址與文章代碼在 App 裡開
    fn open_link(&mut self, l: article::Link, window: &mut Window, cx: &mut Context<Self>) {
        let (board, aid, pid) = match l {
            article::Link::Image { items, index } => {
                self.open_viewer(viewer::Viewer::new(items, index), cx);
                return;
            }
            article::Link::Url(u) => {
                open_url(&u, cx);
                return;
            }
            article::Link::Same { board, author, value } => {
                self.open_same(board, author, value, cx);
                return;
            }
            article::Link::PttArticle { board, pid } => (Some(board), ptt_core::aid::from_pid(&pid), Some(pid)),
            article::Link::Aid { board, aid } => {
                let pid = ptt_core::rich::aid_to_pid(&aid);
                (board, Some(aid), pid)
            }
        };
        let Some(board) = board.or_else(|| self.board.clone()) else {
            self.notice = Some("不知道這篇文章在哪個看板".into());
            cx.notify();
            return;
        };
        if self.site.as_deref() == Some("ptt.cc")
            && let (Some(aid), Some(pid)) = (aid.clone(), pid.clone())
        {
            self.board = Some(board.clone());
            self.show_ptt_fast(board, pid, Target::Aid(aid), None, window, cx);
        } else if self.site.is_some() {
            // 登入中：用文章代碼直接開（可以推文、回文）
            let Some(aid) = aid else { return };
            self.board = Some(board);
            self.show_article(Target::Aid(aid), None, window, cx);
        } else if let Some(pid) = pid {
            // 網頁版
            self.board = Some(board.clone());
            self.open_web_article(board, pid, settings::get().over18, window, cx);
        }
    }

    fn back(&mut self, _: &Back, _window: &mut Window, cx: &mut Context<Self>) {
        self.pop(cx);
    }

    fn pop(&mut self, cx: &mut Context<Self>) {
        // 看圖中、複製面板：先關掉
        if self.copy.take().is_some() {
            cx.notify();
            return;
        }
        if self.viewer.is_some() {
            self.close_viewer(cx);
            return;
        }
        if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Screen::Login(_))) {
            return;
        }
        self.bump_nav();
        if let Some(Screen::Terminal(_)) = self.stack.pop() {
            self.terminal = None;
            if let Some(svc) = &self.svc {
                svc.watch_screen(false);
            }
        }
        // 回到收藏、瀏覽記錄：文章頁可能收藏或取消了，重新讀
        if let Some(Screen::Shelf(v)) = self.stack.last() {
            v.update(cx, |v, cx| v.reload(cx));
        }
        // 從別的看板的文章（點了文章代碼）回來：目前的看板改回這個列表的
        if let Some(Screen::List(v)) = self.stack.last() {
            let b = v.read(cx).board();
            if !b.is_empty() {
                spot::save(self.site.as_deref(), &b, None, "");
                self.board = Some(b);
            }
        }
        // 回到主選單、我的最愛、封面故事：不用接回哪裡
        if matches!(self.stack.last(), Some(Screen::Home(_) | Screen::Boards(_) | Screen::Cover(_) | Screen::Login(_))) {
            spot::clear();
        }
        self.notice = None;
        cx.notify();
    }
}

impl Root {
    /// 全螢幕看圖：黑底整張圖；支援兩指縮放／平移、雙擊放大、放大後單指拖曳移動；
    /// 上方是張數、縮放倍率、開原圖、關閉；兩側是上一張／下一張
    fn viewer_el(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use gpui_kit::component::button::Button;
        let v = self.viewer.as_ref()?;
        let (orig, src) = v.current()?.clone();
        let (w, h) = (self.width.max(1.0), f32::from(window.viewport_size().height).max(1.0));
        let (inset_top, inset_bottom) = platform_insets();
        let img_top = inset_top + 52.0;
        let img_h = (h - inset_top - inset_bottom - 52.0).max(1.0);
        let viewport = (w, img_h);
        let white = gpui::rgb(0xffffff);
        let count = v.items.len();
        let (has_prev, has_next) = (v.index > 0, v.index + 1 < count);
        let zoomed = v.zoomed();
        let scale = v.factor();
        let pos = format!("{} / {count}", v.index + 1);
        // 打開時淡入；1x 時手指拖動跟著走，往上下拖越遠背景越淡（放開就換圖或關閉）
        let fade = (v.opened.elapsed().as_secs_f32() / 0.16).min(1.0);
        if fade < 1.0 {
            window.request_animation_frame();
        }
        let (fx, fy) = if v.dragging && !zoomed { v.drag } else { (0.0, 0.0) };
        let vertical = fy.abs() > fx.abs();
        let (fx, fy) = if vertical { (0.0, fy) } else { (fx, 0.0) };
        let backdrop = fade * if vertical { (1.0 - fy.abs() / 500.0).max(0.35) } else { 1.0 };
        let (img_w, img_hh, left, top) = if zoomed {
            let iw = w * scale;
            let ih = img_h * scale;
            (iw, ih, (w - iw) * 0.5 + v.pan.0, (img_h - ih) * 0.5 + v.pan.1)
        } else {
            (w, img_h, fx, fy)
        };
        // 單一 img 元件：縮放時不重建節點，避免閃爍與 GIF 重播；原圖載入前先顯示內文小圖
        let small = SharedString::from(cover::small_image(&src));
        let image = gpui::img(SharedString::from(src.clone()))
            .id("viewer-img")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(img_w))
            .h(px(img_hh))
            .object_fit(gpui::ObjectFit::Contain)
            .with_loading(move || gpui::img(small.clone()).size_full().object_fit(gpui::ObjectFit::Contain).into_any_element())
            .with_fallback(move || div().size_full().flex().items_center().justify_center().text_color(white).child("圖片載入失敗").into_any_element());
        let loupe_on = v.loupe;
        let loupe_el: Option<gpui::AnyElement> = if loupe_on {
            v.pointer.map(|(mx, my)| {
                let lens = 220.0_f32;
                let k = if zoomed { 2.0_f32 } else { 2.5_f32 };
                let lens_left = (mx - lens * 0.5).clamp(8.0, (w - lens - 8.0).max(8.0));
                let lens_top = (my - lens * 0.5).clamp(8.0, (img_h - lens - 8.0).max(8.0));
                let inner_w = img_w * k;
                let inner_h = img_hh * k;
                let inner_left = lens * 0.5 - (mx - left) * k;
                let inner_top = lens * 0.5 - (my - top) * k;
                div()
                    .id("viewer-loupe-lens")
                    .absolute()
                    .left(px(lens_left))
                    .top(px(lens_top))
                    .size(px(lens))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(gpui::rgb(0x0b0b0c))
                    .border_2()
                    .border_color(gpui::rgba(0xffffffcc))
                    .shadow_lg()
                    .child(
                        gpui::img(SharedString::from(src.clone()))
                            .id("viewer-loupe-img")
                            .absolute()
                            .left(px(inner_left))
                            .top(px(inner_top))
                            .w(px(inner_w))
                            .h(px(inner_h))
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                    // 放大鏡中心細準星
                    .child(div().absolute().left(px(lens * 0.5 - 8.0)).top(px(lens * 0.5 - 0.5)).w(px(16.0)).h(px(1.0)).bg(gpui::rgba(0xffffff88)))
                    .child(div().absolute().left(px(lens * 0.5 - 0.5)).top(px(lens * 0.5 - 8.0)).w(px(1.0)).h(px(16.0)).bg(gpui::rgba(0xffffff88)))
                    .into_any_element()
            })
        } else {
            None
        };
        let zoom_pct = format!("{}%", (scale * 100.0).round() as i32);
        let is_mobile = cfg!(any(target_os = "android", target_os = "ios"));
        // 兩側的 ‹ ›（同網站）
        let arrow = |id: &'static str, label: &'static str, by: i32, left: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(if by < 0 { "上一張" } else { "下一張" })
                .absolute()
                .top(gpui::relative(0.5))
                .mt(px(-28.))
                .when(left, |d| d.left_2())
                .when(!left, |d| d.right_2())
                .size(px(56.))
                .rounded_full()
                .bg(gpui::rgba(0x00000088))
                .text_color(white)
                .text_2xl()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    // 不要再算成「點了左右半邊」（會一次換兩張）
                    cx.stop_propagation();
                    if let Some(v) = this.viewer.as_mut() {
                        v.step(by);
                    }
                    cx.notify();
                }))
                .child(label)
        };
        Some(
            div()
                .id("viewer")
                .role(gpui::Role::Dialog)
                .aria_label(format!("看圖 {pos}"))
                // 擋住下面的畫面：點這裡不會點到後面的按鈕
                .occlude()
                .pt(px(inset_top))
                .pb(px(inset_bottom))
                .absolute()
                .inset_0()
                .bg(gpui::Hsla::black().opacity(backdrop))
                .opacity(fade.max(0.01))
                .flex()
                .flex_col()
                // 兩指縮放／平移；放大時單指拖曳移動；1x 時左右滑換圖、上下滑關閉
                .on_scroll(cx.listener(move |this, e: &gpui::ScrollEvent, _, cx| {
                    let updates = pinch::drain();
                    if !updates.is_empty() {
                        if let Some(v) = this.viewer.as_mut() {
                            for u in updates {
                                v.pinch(u.scale_factor, (u.focus.0, u.focus.1 - img_top), u.delta, viewport);
                            }
                            cx.notify();
                        }
                        return;
                    }
                    let Some(v) = this.viewer.as_mut() else { return };
                    // 桌面滾輪：以滑鼠游標位置為中心平滑放大／縮小（同 PinTT 網站）
                    if e.source != gpui::ScrollSource::Touch {
                        let dy = match e.delta {
                            gpui::ScrollDelta::Lines(d) => d.y,
                            gpui::ScrollDelta::Pixels(d) => f32::from(d.y) / 40.0,
                        };
                        if dy.abs() > 0.01 {
                            let factor = if dy > 0.0 { 1.2 } else { 1.0 / 1.2 };
                            let focus = (f32::from(e.position.x), (f32::from(e.position.y) - img_top).clamp(0.0, img_h));
                            v.pinch(factor, focus, (0.0, 0.0), viewport);
                            cx.notify();
                        }
                        return;
                    }
                    if v.zoomed() {
                        match e.touch_phase {
                            gpui::TouchPhase::Started => v.dragging = true,
                            _ if !v.dragging => return,
                            gpui::TouchPhase::Moved => {
                                if let gpui::ScrollDelta::Pixels(d) = e.delta {
                                    v.pan_by(f32::from(d.x), f32::from(d.y), viewport);
                                    cx.notify();
                                }
                            }
                            _ => v.dragging = false,
                        }
                        return;
                    }
                    match e.touch_phase {
                        gpui::TouchPhase::Started => {
                            v.dragging = true;
                            v.drag = (0.0, 0.0);
                        }
                        // 放開後的慣性捲動：不算
                        _ if !v.dragging => return,
                        gpui::TouchPhase::Moved => {}
                        _ => {
                            v.dragging = false;
                            let (dx, dy) = std::mem::take(&mut v.drag);
                            if dx.abs() >= dy.abs() && dx.abs() > viewer::SWIPE {
                                // 手指往右：上一張；往左：下一張
                                v.step(if dx > 0.0 { -1 } else { 1 });
                            } else if dy.abs() > dx.abs() && dy.abs() > viewer::SWIPE {
                                this.close_viewer(cx);
                                return;
                            }
                            cx.notify();
                            return;
                        }
                    }
                    if let gpui::ScrollDelta::Pixels(d) = e.delta {
                        v.drag.0 += f32::from(d.x);
                        v.drag.1 += f32::from(d.y);
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .flex_none()
                        .h(px(52.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .text_color(white)
                        .child(div().flex_1().child(pos))
                        .child(
                            div()
                                .id("viewer-loupe-btn")
                                .role(gpui::Role::Button)
                                .aria_label("放大鏡")
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(if loupe_on { gpui::rgba(0xe05a47ff) } else { gpui::rgba(0xffffff22) })
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(white)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(v) = this.viewer.as_mut() {
                                        v.loupe = !v.loupe;
                                    }
                                    cx.notify();
                                }))
                                .child(if loupe_on { "放大鏡：開" } else { "放大鏡" }),
                        )
                        .child(
                            div()
                                .id("viewer-reset-zoom")
                                .role(gpui::Role::Button)
                                .aria_label("還原縮放")
                                .px_2()
                                .py_1()
                                .rounded_full()
                                .bg(if zoomed { gpui::rgba(0xffffff33) } else { gpui::rgba(0xffffff18) })
                                .text_xs()
                                .text_color(white)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(v) = this.viewer.as_mut() {
                                        v.reset_zoom();
                                    }
                                    cx.notify();
                                }))
                                .child(zoom_pct),
                        )
                        .child(Button::new("viewer-zoom-out").label("－").on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(v) = this.viewer.as_mut() {
                                v.zoom(-1, viewport);
                            }
                            cx.notify();
                        })))
                        .child(Button::new("viewer-zoom-in").label("＋").on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(v) = this.viewer.as_mut() {
                                v.zoom(1, viewport);
                            }
                            cx.notify();
                        })))
                        .child(Button::new("viewer-original").label("原圖").on_click(move |_, _, cx| open_url(&orig, cx)))
                        .child(Button::new("viewer-close").label("關閉").on_click(cx.listener(|this, _, _, cx| {
                            this.close_viewer(cx);
                        }))),
                )
                .child(
                    div()
                        .id("viewer-image")
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .overflow_hidden()
                        .cursor_pointer()
                        .child(image)
                        .children(loupe_el)
                        // 桌面滑鼠移動：更新放大鏡位置；放大後按住左鍵即可拖曳移動檢視任意區域
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let Some(v) = this.viewer.as_mut() else { return };
                            let p = (f32::from(e.position.x), (f32::from(e.position.y) - img_top).clamp(0.0, img_h));
                            v.pointer = Some(p);
                            v.suppress_click = false;
                            if v.zoomed() {
                                v.mouse_pan = Some((p, v.pan, false));
                            }
                            if v.loupe {
                                cx.notify();
                            }
                        }))
                        .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                            let Some(v) = this.viewer.as_mut() else { return };
                            let p = (f32::from(e.position.x), (f32::from(e.position.y) - img_top).clamp(0.0, img_h));
                            v.pointer = Some(p);
                            if let Some((start, start_pan, moved)) = v.mouse_pan.as_mut() {
                                let dx = p.0 - start.0;
                                let dy = p.1 - start.1;
                                if dx.abs() > 4.0 || dy.abs() > 4.0 {
                                    *moved = true;
                                }
                                v.pan = (start_pan.0 + dx, start_pan.1 + dy);
                                v.clamp_pan(viewport);
                                cx.notify();
                                return;
                            }
                            if v.loupe {
                                cx.notify();
                            }
                        }))
                        .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| {
                            let Some(v) = this.viewer.as_mut() else { return };
                            if let Some((_, _, moved)) = v.mouse_pan.take() {
                                v.suppress_click = moved;
                            }
                        }))
                        // 桌面：單擊想要的位置立刻放大 2.5×，再點還原（同 PinTT 網站）；手機：雙擊放大／還原
                        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                            let Some(v) = this.viewer.as_mut() else { return };
                            if v.suppress_click {
                                v.suppress_click = false;
                                return;
                            }
                            if !crate::is_tap(e) {
                                return;
                            }
                            let pos = (f32::from(e.position().x), f32::from(e.position().y));
                            let focus = (pos.0, (pos.1 - img_top).clamp(0.0, img_h));
                            if !is_mobile {
                                v.toggle_double_tap(focus, viewport);
                                cx.notify();
                                return;
                            }
                            let now = std::time::Instant::now();
                            let is_double = v.last_tap.is_some_and(|(at, (lx, ly))| {
                                now.duration_since(at) < std::time::Duration::from_millis(320)
                                    && (pos.0 - lx).abs() < 36.0
                                    && (pos.1 - ly).abs() < 36.0
                            });
                            if is_double {
                                v.last_tap = None;
                                v.toggle_double_tap(focus, viewport);
                                cx.notify();
                                return;
                            }
                            v.last_tap = Some((now, pos));
                            if !v.zoomed() {
                                if pos.0 < w * 0.28 {
                                    v.step(-1);
                                } else if pos.0 > w * 0.72 {
                                    v.step(1);
                                }
                                cx.notify();
                            }
                        }))
                        .when(has_prev && !zoomed, |d| d.child(arrow("viewer-prev", "‹", -1, true, cx)))
                        .when(has_next && !zoomed, |d| d.child(arrow("viewer-next", "›", 1, false, cx))),
                )
                .into_any_element(),
        )
    }

    /// 桌面橫向模式左側導覽列（寬度 >= 860px 且非登入畫面時顯示）
    fn sidebar_el(&self, t: Theme, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.is_wide() || matches!(self.stack.last(), Some(Screen::Login(_))) {
            return None;
        }
        let unseen = library::unseen_total();
        let is_demo = self.demo_article.is_some();
        let status_line: SharedString = match (&self.user, &self.site) {
            (Some(u), Some(s)) => format!("{u} @ {s}").into(),
            _ if is_demo => "示範模式".into(),
            _ => "網頁瀏覽模式".into(),
        };
        let tabs: [(Tab, &'static str, &'static str, &'static str); 4] = [
            (Tab::Hot, "side-tab-hot", "★", "熱門"),
            (Tab::Boards, "side-tab-boards", "≡", "看板"),
            (Tab::Search, "side-tab-search", "◎", "搜尋"),
            (Tab::Mine, "side-tab-mine", "●", "我的"),
        ];
        const WEB_QUICK_BOARDS: &[&str] = &["Gossiping", "C_Chat", "Stock", "NBA", "Baseball", "Lifeismoney", "Tech_Job", "PC_Shopping"];
        let quick_title = if !self.favorites.is_empty() { "我的最愛" } else { "熱門看板" };
        let quick_boards: Vec<String> = if is_demo {
            vec!["Test".into()]
        } else if !self.favorites.is_empty() {
            self.favorites
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && !s.starts_with("----"))
                .map(String::from)
                .collect()
        } else {
            WEB_QUICK_BOARDS.iter().map(|s| (*s).to_string()).collect()
        };
        let active_board = self.board.clone();
        let in_root_tab = self.stack.len() == 1;

        Some(
            div()
                .id("desktop-sidebar")
                .flex_none()
                .w(px(216.))
                .h_full()
                .bg(t.surface)
                .border_r_1()
                .border_color(t.line)
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_none()
                        .px_4()
                        .pt_4()
                        .pb_3()
                        .border_b_1()
                        .border_color(t.line)
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).child("PinTT"))
                        .child(div().text_xs().text_color(t.muted).truncate().child(status_line)),
                )
                .when(!is_demo, |d| {
                    d.child(
                        div()
                            .id("desktop-nav")
                            .role(gpui::Role::TabList)
                            .flex_none()
                            .px_2()
                            .py_2()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .children(tabs.into_iter().map(|(tab, id, icon, label)| {
                                let active = self.tab == tab && in_root_tab;
                                let show_dot = tab == Tab::Mine && unseen > 0;
                                div()
                                    .id(id)
                                    .role(gpui::Role::Tab)
                                    .aria_label(if active { format!("{label}（目前分頁）") } else { label.to_string() })
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .cursor_pointer()
                                    .when(active, |el| el.bg(gpui::Hsla::from(t.accent).opacity(0.16)).text_color(t.accent).font_weight(gpui::FontWeight::BOLD))
                                    .when(!active, |el| el.text_color(t.text).hover(|h| h.bg(t.chip)))
                                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                                        if is_tap(e) && (this.tab != tab || this.stack.len() > 1) {
                                            this.select_tab(tab, window, cx);
                                        }
                                    }))
                                    .child(div().w(px(18.)).text_center().text_sm().child(icon))
                                    .child(div().flex_1().text_sm().child(label))
                                    .when(show_dot, |el| el.child(div().size(px(7.)).rounded_full().bg(t.accent)))
                            })),
                    )
                })
                .child(div().flex_none().mx_3().my_1().h(px(1.)).bg(t.line))
                .child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.muted)
                        .child(quick_title),
                )
                .child(
                    div()
                        .id("desktop-quick-boards")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px_2()
                        .pb_3()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(quick_boards.into_iter().enumerate().map(|(ix, name)| {
                                    let is_cur = active_board.as_deref() == Some(name.as_str()) && self.stack.iter().any(|s| matches!(s, Screen::List(_) | Screen::Article(_)));
                                    let board_name = name.clone();
                                    div()
                                        .id(("side-board", ix))
                                        .flex_none()
                                        .h(px(32.))
                                        .w_full()
                                        .px_3()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_sm()
                                        .when(is_cur, |el| el.bg(t.chip).text_color(t.accent).font_weight(gpui::FontWeight::BOLD))
                                        .when(!is_cur, |el| el.text_color(t.text).hover(|h| h.bg(t.chip)))
                                        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                                            if is_tap(e) {
                                                this.open_board_from_sidebar(board_name.clone(), window, cx);
                                            }
                                        }))
                                        .child(div().flex_1().min_w_0().truncate().child(name))
                                })),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(t.line)
                        .text_xs()
                        .text_color(t.muted)
                        .child("j/k 選文 · Enter 開啟 · Esc 返回"),
                )
                .into_any_element(),
        )
    }

    /// 桌面橫向主工作區：列表＋文章並排分欄；單頁（熱門／看板／設定）則置中適讀寬度
    fn wide_workspace_el(&self, t: Theme) -> Option<gpui::AnyElement> {
        let n = self.stack.len();
        let top = self.stack.last()?;
        let master_w = if self.width >= 1220.0 { 420.0 } else { 350.0 };

        // 1. 主從分欄：左側為文章列表／熱門／搜尋／收藏／信箱，右側為文章或發文編輯器
        if n >= 2
            && matches!(top, Screen::Article(_) | Screen::Compose(_))
            && matches!(&self.stack[n - 2], Screen::List(_) | Screen::Cover(_) | Screen::Search(_) | Screen::Shelf(_) | Screen::Mail(_))
        {
            return Some(
                div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(master_w))
                            .flex_none()
                            .h_full()
                            .border_r_1()
                            .border_color(t.line)
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(screen_el(&self.stack[n - 2])),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(screen_el(top)),
                    )
                    .into_any_element(),
            );
        }

        // 2. 已開啟看板列表或信箱但尚未點選文章：維持左側固定寬度，右側顯示空白閱讀區（點文章時版面不跳動）
        if matches!(top, Screen::List(_) | Screen::Mail(_)) {
            let heading = self.board.clone().unwrap_or_else(|| "文章列表".into());
            return Some(
                div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(master_w))
                            .flex_none()
                            .h_full()
                            .border_r_1()
                            .border_color(t.line)
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(screen_el(top)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(t.bg)
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .px_6()
                            .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).text_color(t.text).child(heading))
                            .child(div().text_sm().text_color(t.muted).child("從左側列表點選一篇文章開始閱讀"))
                            .child(div().text_xs().text_color(t.muted).child("點擊左側看板可快速切換 · 按 Esc 可關閉目前文章")),
                    )
                    .into_any_element(),
            );
        }

        // 3. 終端機全寬呈現；其餘單頁（熱門／看板／我的／設定）置中於舒適寬度內
        if matches!(top, Screen::Terminal(_)) {
            return Some(div().size_full().flex().flex_col().overflow_hidden().child(screen_el(top)).into_any_element());
        }
        Some(
            div()
                .size_full()
                .flex()
                .justify_center()
                .overflow_hidden()
                .child(div().w_full().max_w(px(920.)).h_full().flex().flex_col().overflow_hidden().child(screen_el(top)))
                .into_any_element(),
        )
    }

    /// 底部四分頁（熱門／看板／搜尋／我的）：窄螢幕停在頂層分頁且軟鍵盤未彈出時顯示
    fn tab_bar_el(&self, t: Theme, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.is_wide() || self.stack.len() != 1 || matches!(self.stack.last(), Some(Screen::Login(_))) || self.demo_article.is_some() || keyboard_open() {
            return None;
        }
        let unseen = library::unseen_total();
        let tabs: [(Tab, &'static str, &'static str, &'static str); 4] = [
            (Tab::Hot, "tab-hot", "★", "熱門"),
            (Tab::Boards, "tab-boards", "≡", "看板"),
            (Tab::Search, "tab-search", "◎", "搜尋"),
            (Tab::Mine, "tab-mine", "●", "我的"),
        ];
        Some(
            div()
                .id("bottom-tabs")
                .role(gpui::Role::TabList)
                .flex_none()
                .h(px(62.))
                .w_full()
                .px_2()
                .bg(t.surface)
                .border_t_1()
                .border_color(t.line)
                .flex()
                .items_center()
                .children(tabs.into_iter().map(|(tab, id, icon, label)| {
                    let active = self.tab == tab;
                    let show_dot = tab == Tab::Mine && unseen > 0;
                    div()
                        .id(id)
                        .role(gpui::Role::Tab)
                        .aria_label(if active { format!("{label}（目前分頁）") } else { label.to_string() })
                        .flex_1()
                        .h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                            if is_tap(e) && this.tab != tab {
                                this.select_tab(tab, window, cx);
                            }
                        }))
                        .child(
                            div()
                                .relative()
                                .w(px(52.))
                                .h(px(28.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(active, |d| d.bg(gpui::Hsla::from(t.accent).opacity(0.16)).text_color(t.accent))
                                .when(!active, |d| d.text_color(t.muted))
                                .text_sm()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(icon)
                                .when(show_dot, |d| {
                                    d.child(div().absolute().top(px(3.)).right(px(10.)).size(px(7.)).rounded_full().bg(t.accent))
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .when(active, |d| d.font_weight(gpui::FontWeight::BOLD).text_color(t.accent))
                                .when(!active, |d| d.text_color(t.muted))
                                .child(label),
                        )
                }))
                .into_any_element(),
        )
    }

    /// 現在可以回上一頁嗎（登入畫面、最底層不行；看圖時往右滑是換圖）
    fn can_go_back(&self) -> bool {
        self.viewer.is_none() && self.copy.is_none() && self.stack.len() > 1 && !matches!(self.stack.last(), Some(Screen::Login(_)))
    }

    /// 手指的拖動（捕捉階段，比列表先看到）：開始時往右、而且明顯是水平的，就是「往右滑回上一頁」，
    /// 之後這次拖動都歸這裡（回傳 true：不再交給列表）。放開時滑過三分之一或甩得夠快就回上一頁，否則彈回
    fn on_swipe(&mut self, e: &gpui::ScrollEvent, cx: &mut Context<Self>) -> bool {
        let gpui::ScrollDelta::Pixels(d) = e.delta else { return false };
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        match e.touch_phase {
            gpui::TouchPhase::Started => {
                if self.swipe_anim.is_none() && self.can_go_back() && dx > 0.0 && dx > dy.abs() * 1.5 {
                    self.swipe = Some(dx);
                    SWIPE_ACTIVE.with(|c| c.set(true));
                    self.swipe_speed = 0.0;
                    self.swipe_at = std::time::Instant::now();
                    cx.notify();
                    return true;
                }
                false
            }
            gpui::TouchPhase::Moved => match self.swipe.as_mut() {
                Some(off) => {
                    *off = (*off + dx).max(0.0);
                    let dt = self.swipe_at.elapsed().as_secs_f32().max(0.001);
                    self.swipe_speed = dx / dt;
                    self.swipe_at = std::time::Instant::now();
                    cx.notify();
                    true
                }
                None => false,
            },
            _ => match self.swipe.take() {
                Some(off) => {
                    SWIPE_ACTIVE.with(|c| c.set(false));
                    // 放開前最後一步超過 0.1 秒就不算「甩」（手指停住了）
                    let speed = if self.swipe_at.elapsed().as_secs_f32() > 0.1 { 0.0 } else { self.swipe_speed };
                    let go = off > self.width / 3.0 || speed > 900.0;
                    self.swipe_anim = Some(SwipeAnim { from: off, to: if go { self.width } else { 0.0 }, start: std::time::Instant::now() });
                    cx.notify();
                    true
                }
                None => false,
            },
        }
    }

    fn open_copy(&mut self, req: CopyReq, window: &mut Window, cx: &mut Context<Self>) {
        let text = req.text.clone();
        let area = cx.new(|cx| {
            let mut s = gpui_kit::component::input::TextareaState::new(window, cx).auto_grow(3, 9);
            s.set_value(text, window, cx);
            s
        });
        self.copy = Some(CopySheet { req, area, at: std::time::Instant::now() });
        cx.notify();
    }

    /// 浮動提示，兩秒後自己收起
    fn toast(&mut self, msg: &str, cx: &mut Context<Self>) {
        let msg: SharedString = msg.to_string().into();
        self.notice = Some(msg.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice.as_ref() == Some(&msg) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 複製文字的面板：從下面滑上來；文字框裡可以先刪掉不要的再按「複製」
    fn copy_el(&self, t: Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use gpui_kit::component::button::{Button, ButtonVariants};
        let c = self.copy.as_ref()?;
        let p = (c.at.elapsed().as_secs_f32() / 0.2).min(1.0);
        let slide = 320. * (1.0 - p).powi(3);
        if p < 1.0 {
            window.request_animation_frame();
        }
        let area = c.area.clone();
        let (_, inset_bottom) = platform_insets();
        Some(
            div()
                .id("copy-sheet")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .justify_end()
                .bg(gpui::Hsla::black().opacity(0.35 * p))
                .on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                    if crate::is_tap(e) {
                        this.copy = None;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .id("copy-panel")
                        .relative()
                        .top(px(slide))
                        .w_full()
                        .bg(t.surface)
                        .rounded_t_lg()
                        .px_4()
                        .pt_4()
                        .pb(px(16. + inset_bottom))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .shadow_lg()
                        // 面板裡的點擊不要穿到背景（背景點了是關閉）
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().font_weight(gpui::FontWeight::BOLD).child(c.req.title.clone()))
                        .child(div().text_xs().text_color(t.muted).child("可以先刪掉不要的部分，再按「複製」"))
                        .child(gpui_kit::component::input::Textarea::new(&area))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(Button::new("copy-main").primary().label("複製").on_click(cx.listener(move |this, _, _, cx| {
                                    let text = area.read(cx).value().to_string();
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                    this.copy = None;
                                    this.toast("已複製", cx);
                                })))
                                .children(c.req.extras.iter().enumerate().map(|(i, (label, text))| {
                                    let text = text.clone();
                                    Button::new(("copy-extra", i)).label(label.clone()).on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                                        this.copy = None;
                                        this.toast("已複製", cx);
                                    }))
                                }))
                                .child(Button::new("copy-close").label("關閉").on_click(cx.listener(|this, _, _, cx| {
                                    this.copy = None;
                                    cx.notify();
                                }))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// 上一次閃退的提示：可以複製原因回報；看過就刪掉記錄
    fn crash_card(&self, text: SharedString, t: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::button::{Button, ButtonVariants};
        let first = text.lines().take(4).collect::<Vec<_>>().join("\n");
        div()
            .flex_none()
            .px_4()
            .py_3()
            .bg(t.chip)
            .border_b_1()
            .border_color(t.line)
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(gpui::FontWeight::BOLD).child("上次 App 意外關閉了"))
            .child(div().text_sm().text_color(t.muted).child("按「複製原因」，把內容貼給開發者。不含帳號、密碼或輸入的文字。"))
            .child(div().text_xs().text_color(t.muted).child(first))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Button::new("crash-copy").label("複製原因").primary().on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
                        this.notice = Some("已複製".into());
                        cx.notify();
                    })))
                    .child(Button::new("crash-close").label("關閉").on_click(cx.listener(|this, _, _, cx| {
                        crash::clear();
                        this.crash = None;
                        cx.notify();
                    }))),
            )
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // App 從背景回到前景：在背景靜默檢查連線，斷了就悄悄重連，不干擾畫面
        if pinch::take_resumed()
            && self.site.is_some()
            && let Some(svc) = &self.svc
        {
            svc.ensure_connected();
        }
        // 換畫面時原本有焦點的元件可能不見了：焦點掉到空處時，「返回」（左上角、Esc）沿著焦點傳不到 Root。
        // 沒有焦點就交回給 Root
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let t = Theme::for_appearance(window.appearance());
        // 輸入框、按鈕（gpui-kit）跟著 App 的深淺色（設定可以和系統不同）
        let dark = t.is_dark();
        if gpui_kit::component::Theme::global(cx).mode.is_dark() != dark {
            gpui_kit::component::Theme::change(if dark { gpui_kit::component::ThemeMode::Dark } else { gpui_kit::component::ThemeMode::Light }, None, cx);
        }
        // 字級（設定）：整個 App 的 rem 一起變
        let rem = px(16. * settings::get().font_scale());
        if window.rem_size() != rem {
            window.set_rem_size(rem);
        }
        self.width = f32::from(window.viewport_size().width);
        let wide = self.is_wide() && !matches!(self.stack.last(), Some(Screen::Login(_)));
        // 往右滑回上一頁：拖動中照手指的位置；放開後的動畫逐格推進，滑到底就回上一頁
        let mut offset = self.swipe.unwrap_or(0.0);
        if let Some(a) = self.swipe_anim {
            let p = (a.start.elapsed().as_secs_f32() / SWIPE_ANIM).min(1.0);
            let eased = 1.0 - (1.0 - p).powi(3);
            offset = a.from + (a.to - a.from) * eased;
            if p >= 1.0 {
                self.swipe_anim = None;
                offset = 0.0;
                if a.to > 0.0 {
                    self.pop(cx);
                }
            } else {
                window.request_animation_frame();
            }
        }
        let n = self.stack.len();
        // 開了新的一頁：從右邊滑進來（寬螢幕分欄、手指拖動、返回動畫進行中時不做）
        if !wide && n > self.last_len && self.last_len > 0 && self.swipe.is_none() && self.swipe_anim.is_none() {
            self.push_anim = Some(std::time::Instant::now());
        }
        self.last_len = n;
        if wide {
            self.push_anim = None;
        } else if let Some(at) = self.push_anim {
            let p = (at.elapsed().as_secs_f32() / PUSH_ANIM).min(1.0);
            if p >= 1.0 || self.swipe.is_some() {
                self.push_anim = None;
            } else {
                offset = offset.max(self.width * (1.0 - p).powi(3));
                window.request_animation_frame();
            }
        }
        let sliding = !wide && offset > 0.0 && n >= 2;
        let sidebar = if wide { self.sidebar_el(t, cx) } else { None };
        let screen: Option<gpui::AnyElement> = if wide {
            self.wide_workspace_el(t)
        } else {
            match self.stack.last() {
                None => None,
                Some(top) if !sliding => Some(screen_el(top)),
                // 滑動中：上一頁在下面（稍微變暗），目前這頁跟著手指往右
                Some(top) => {
                    let dim = 0.25 * (1.0 - offset / self.width.max(1.0));
                    Some(
                        div()
                            .size_full()
                            .relative()
                            .overflow_hidden()
                            // 每一層都要有底色：有些畫面（例如文章列表）本身是透明的，會透出下面那頁
                            .child(div().absolute().inset_0().flex().flex_col().bg(t.bg).child(screen_el(&self.stack[n - 2])))
                            .child(div().absolute().inset_0().bg(gpui::Hsla::black().opacity(dim)))
                            .child(div().absolute().top_0().bottom_0().left(px(offset)).w(px(self.width)).flex().flex_col().bg(t.bg).shadow_lg().child(screen_el(top)))
                            .into_any_element(),
                    )
                }
            }
        };
        let me = cx.entity().downgrade();
        let cur_screen = self.stack.last().map(Screen::tag).unwrap_or("empty");
        let swipe_listener = gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                crate::telemetry::on_paint_frame(cur_screen);
                let me = me.clone();
                window.on_mouse_event(move |e: &gpui::ScrollEvent, phase, _window, cx| {
                    if phase != gpui::DispatchPhase::Capture || e.source != gpui::ScrollSource::Touch {
                        return;
                    }
                    // 垂直滑動列表時跳過 Root entity 更新，減少每格捲動開銷
                    if !SWIPE_ACTIVE.with(|c| c.get()) {
                        if e.touch_phase != gpui::TouchPhase::Started {
                            return;
                        }
                        let gpui::ScrollDelta::Pixels(d) = e.delta else { return };
                        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
                        if dx <= 0.0 || dx <= dy.abs() * 1.5 {
                            return;
                        }
                    }
                    if let Some(r) = me.upgrade()
                        && r.update(cx, |r, cx| r.on_swipe(e, cx))
                    {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0();
        let viewer = self.viewer_el(window, cx);
        let viewer_open = viewer.is_some();
        let copy = self.copy_el(t, window, cx);
        let tab_bar = self.tab_bar_el(t, cx);
        let (vp_w, vp_h) = (self.width.max(1.0), (f32::from(window.viewport_size().height) - 52.0).max(1.0));
        let list_keys = !viewer_open && copy.is_none() && self.focus.is_focused(window) && self.active_list().is_some();
        let key_ctx = if viewer_open {
            "Pintt PinttViewer"
        } else if list_keys {
            "Pintt PinttList"
        } else {
            "Pintt"
        };
        CAN_BACK.with(|c| c.set(self.stack.len() > 1));
        let (inset_top, inset_bottom) = platform_insets();
        div()
            .id("root")
            .key_context(key_ctx)
            .pt(px(inset_top))
            .pb(px(inset_bottom))
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(|this, _: &ListNext, _, cx| {
                if let Some(lv) = this.active_list() {
                    lv.update(cx, |v, cx| v.step_selection(1, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ListPrev, _, cx| {
                if let Some(lv) = this.active_list() {
                    lv.update(cx, |v, cx| v.step_selection(-1, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ListOpen, window, cx| {
                if let Some(lv) = this.active_list() {
                    lv.update(cx, |v, cx| v.open_selected(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ViewerPrev, _, cx| {
                if let Some(v) = this.viewer.as_mut() {
                    v.step(-1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ViewerNext, _, cx| {
                if let Some(v) = this.viewer.as_mut() {
                    v.step(1);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(move |this, _: &ViewerZoomIn, _, cx| {
                if let Some(v) = this.viewer.as_mut() {
                    v.zoom(1, (vp_w, vp_h));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(move |this, _: &ViewerZoomOut, _, cx| {
                if let Some(v) = this.viewer.as_mut() {
                    v.zoom(-1, (vp_w, vp_h));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ViewerResetZoom, _, cx| {
                if let Some(v) = this.viewer.as_mut() {
                    v.reset_zoom();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ViewerToggleLoupe, _, cx| {
                if let Some(v) = this.viewer.as_mut() {
                    v.loupe = !v.loupe;
                    cx.notify();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(theme::ui_font())
            .when_some(self.banner.clone(), |d, b| {
                d.child(
                    div()
                        .id("banner")
                        .role(gpui::Role::Alert)
                        .aria_label(b.clone())
                        .flex_none()
                        .px_4()
                        .py_2()
                        .bg(t.chip)
                        .text_sm()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.banner = None;
                            cx.notify();
                        }))
                        .child(b),
                )
            })
            .child(swipe_listener)
            .when_some(self.crash.clone(), |d, text| d.child(self.crash_card(text, t, cx)))
            // 主工作區（寬螢幕：左側欄＋右側分欄；窄螢幕：單頁）＋浮動提示
            .child(
                div().flex_1().min_h_0().w_full().flex().flex_row().overflow_hidden().children(sidebar).child(
                    div().flex_1().min_w_0().h_full().relative().flex().flex_col().children(screen).when_some(self.notice.clone(), |d, n| {
                        d.child(
                            // 下方：不蓋住上面的標題列、頁籤
                            div().absolute().bottom(px(28.)).left_0().right_0().flex().justify_center().px_4().child(
                                div()
                                    .id("notice")
                                    .role(gpui::Role::Status)
                                    .aria_label(n.clone())
                                    .px_4()
                                    .py_2()
                                    .rounded_full()
                                    .bg(t.text)
                                    .text_color(t.surface)
                                    .text_sm()
                                    .shadow_md()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.notice = None;
                                        cx.notify();
                                    }))
                                    .child(n),
                            ),
                        )
                    }),
                ),
            )
            .children(tab_bar)
            // 全螢幕看圖、複製面板蓋在最上面（最後畫）
            .children(viewer)
            .children(copy)
    }
}

/// 上次讀到的我的最愛（依站台）
fn cached_favorites(site: &str) -> Option<Vec<ptt_core::boards::BoardRow>> {
    let p = data_dir()?.join(format!("favorites-{site}.json"));
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

fn save_favorites(site: &str, rows: &[ptt_core::boards::BoardRow]) {
    let Some(p) = data_dir().map(|d| d.join(format!("favorites-{site}.json"))) else { return };
    if let Ok(json) = serde_json::to_string(rows) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// App 的資料夾（快取等）：Android 是 App 私有的內部空間；桌面是系統的應用程式資料位置
fn data_dir() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "android")]
    {
        return ANDROID_DATA.get().cloned();
    }
    #[allow(unreachable_code)]
    {
        let base = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
        };
        base.map(|b| b.join("PinTT"))
    }
}

#[cfg(target_os = "android")]
static ANDROID_DATA: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// 手機上要讓開的空間（邏輯像素）：(頂端狀態列, 底部導覽列或鍵盤)。鍵盤出現時底部改用鍵盤高度，
/// 內容整個往上擠，輸入框與按鈕不會被蓋住。桌面版都是 0。
fn platform_insets() -> (f32, f32) {
    #[cfg(target_os = "android")]
    {
        let kb = gpui_mobile::keyboard_height();
        if let Some(win) = gpui_mobile::android::jni::platform().and_then(|p| p.primary_window()) {
            let i = win.safe_area_insets_logical();
            return (i.top, if kb > 0.0 { kb } else { i.bottom });
        }
        return (0.0, kb);
    }
    #[allow(unreachable_code)]
    (0.0, 0.0)
}

fn keyboard_open() -> bool {
    #[cfg(target_os = "android")]
    {
        return gpui_mobile::keyboard_height() > 0.0;
    }
    #[allow(unreachable_code)]
    false
}

thread_local! {
    /// 目前畫面是否能返回上一頁（底部分頁根畫面為 false，不顯示多餘的 ← 按鈕）
    static CAN_BACK: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// 是否正在右滑返回手勢中（垂直滑動時略過 Root::on_swipe 更新）
    static SWIPE_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 列表最後一次捲動的時間（手指拖動或放開後的慣性，每一格都會記）
    static LAST_SCROLL: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// 列表正在捲動時，碰一下是「停住」不是「點擊」：在這段時間內的點擊不算
const SCROLL_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// 列表的每一列都掛這個（`.on_scroll(|_, _, _| crate::mark_scrolled())`），記下捲動的時間
pub fn mark_scrolled() {
    LAST_SCROLL.with(|c| c.set(Some(std::time::Instant::now())));
}

thread_local! {
    /// 剛被點的那一列（呼叫端自訂的代號）與時間：短暫加底色，讓使用者知道有點到
    static FLASH: std::cell::Cell<Option<(u64, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

/// 點擊回饋的長度
const FLASH_MS: f32 = 280.0;

/// 記下「這一列剛被點了」
pub fn flash(key: u64) {
    FLASH.with(|c| c.set(Some((key, std::time::Instant::now()))));
}

/// 目前有沒有點擊回饋動畫在進行中（沒有時列表每列不必計算雜湊）
pub fn flash_active() -> bool {
    FLASH.with(|c| match c.get() {
        Some((_, at)) if at.elapsed().as_secs_f32() * 1000.0 < FLASH_MS => true,
        Some(_) => {
            c.set(None);
            false
        }
        None => false,
    })
}

/// 這一列的點擊回饋強度（1 → 0 淡出）；還在淡出就要求下一格畫面
pub fn flash_level(key: u64, window: &mut Window) -> f32 {
    match FLASH.with(|c| c.get()) {
        Some((k, at)) if k == key => {
            let p = at.elapsed().as_secs_f32() * 1000.0 / FLASH_MS;
            if p < 1.0 {
                window.request_animation_frame();
                1.0 - p
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

/// 字串（看板名、文章代碼）當點擊回饋的代號
pub fn flash_key(parts: &[&str]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// 用系統瀏覽器（或對應的 App）開網址。gpui-mobile 在 Android 上還沒實作 open_url，改走自己的 Java 方法
pub fn open_url(url: &str, cx: &mut App) {
    #[cfg(target_os = "android")]
    {
        if !android::open_url(url) {
            log::warn!("無法開啟網址");
        }
        let _ = cx;
    }
    #[cfg(not(target_os = "android"))]
    cx.open_url(url);
}

/// 列表剛剛還在捲動（這時候碰一下是停住，不是點擊）
pub fn recently_scrolled() -> bool {
    LAST_SCROLL.with(|c| c.get()).is_some_and(|t| t.elapsed() < SCROLL_SETTLE)
}

/// 是不是「點一下」，避免滑動時誤觸進入看板或文章：
/// - 滑鼠式的點擊（手機上觸控也被當成滑鼠）按下到放開移動超過 8 點：在滑動，不算
/// - 列表還在捲動（慣性）時碰一下：是要停住列表，不算。GPUI 的觸控判斷把「碰一下停住慣性」當成點擊，
///   但 Android、iOS 原生的列表都不會，使用者會在滑看板時誤觸進去
pub fn is_tap(e: &gpui::ClickEvent) -> bool {
    if recently_scrolled() {
        return false;
    }
    match e {
        gpui::ClickEvent::Mouse(m) => {
            let d = m.up.position - m.down.position;
            f32::from(d.x).abs() < 8.0 && f32::from(d.y).abs() < 8.0
        }
        _ => true,
    }
}

/// 畫面頂端：返回按鈕（手機沒有 Esc；自動化工具也按得到）＋標題
pub fn top_bar(id: &'static str, title: Option<SharedString>, t: Theme) -> impl IntoElement {
    top_bar_with::<()>(id, title, t, Vec::new(), std::rc::Rc::new(|_, _, _| {}))
}

/// 畫面頂端＋右邊的動作按鈕（id, 文字, 動作）
pub fn top_bar_with<A: Clone + 'static>(
    id: &'static str,
    title: Option<SharedString>,
    t: Theme,
    actions: Vec<(&'static str, &'static str, A)>,
    on: std::rc::Rc<dyn Fn(A, &mut Window, &mut App)>,
) -> impl IntoElement {
    let show_back = CAN_BACK.with(|c| c.get());
    let compact = actions.len() > 3;
    div()
        .flex_none()
        .h(px(52.))
        .px_2()
        .flex()
        .items_center()
        .gap_1()
        .border_b_1()
        .border_color(t.line)
        .bg(t.surface)
        .when(show_back, |d| {
            d.child(
                div()
                    .id(id)
                    .role(gpui::Role::Button)
                    .aria_label("返回")
                    .size(px(44.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.chip))
                    .text_lg()
                    .child("←")
                    .on_click(|_, window, cx| go_back(window, cx)),
            )
        })
        .child(
            div().flex_1().min_w_0().when(!show_back, |d| d.pl_2()).when_some(title, |d, title| {
                d.child(div().id("screen-title").role(gpui::Role::Heading).aria_label(title.clone()).text_lg().font_weight(gpui::FontWeight::BOLD).truncate().child(title))
            }),
        )
        .children(actions.into_iter().map(move |(aid, label, a)| {
            let on = on.clone();
            div()
                .id(aid)
                .role(gpui::Role::Button)
                .aria_label(label)
                .flex_none()
                .min_w(px(if compact { 36. } else { 44. }))
                .h(px(44.))
                .px(px(if compact { 8. } else { 12. }))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(t.chip))
                .text_sm()
                .child(label)
                .on_click(move |e, window, cx| {
                    if is_tap(e) {
                        on(a.clone(), window, cx)
                    }
                })
        }))
}

/// 開主視窗（桌面與手機共用）
pub fn open_main_window(demo: bool, cx: &mut App) {
    gpui_kit::init(cx);
    // 文章裡的圖片、YouTube 預覽圖
    match http::Client::new(&user_agent(), data_dir().map(|d| d.join("images"))) {
        Ok(c) => cx.set_http_client(std::sync::Arc::new(c)),
        Err(e) => log::warn!("圖片下載停用：{e:#}"),
    }
    cx.bind_keys([
        KeyBinding::new("escape", Back, Some("Pintt")),
        KeyBinding::new("left", ViewerPrev, Some("PinttViewer")),
        KeyBinding::new("right", ViewerNext, Some("PinttViewer")),
        KeyBinding::new("=", ViewerZoomIn, Some("PinttViewer")),
        KeyBinding::new("shift-=", ViewerZoomIn, Some("PinttViewer")),
        KeyBinding::new("-", ViewerZoomOut, Some("PinttViewer")),
        KeyBinding::new("0", ViewerResetZoom, Some("PinttViewer")),
        KeyBinding::new("m", ViewerToggleLoupe, Some("PinttViewer")),
        KeyBinding::new("j", ListNext, Some("PinttList")),
        KeyBinding::new("down", ListNext, Some("PinttList")),
        KeyBinding::new("k", ListPrev, Some("PinttList")),
        KeyBinding::new("up", ListPrev, Some("PinttList")),
        KeyBinding::new("enter", ListOpen, Some("PinttList")),
    ]);
    let mobile = cfg!(any(target_os = "android", target_os = "ios"));
    let options = WindowOptions {
        // 手機是全螢幕，不指定大小；桌面版（Windows / macOS / Linux）預設橫向寬螢幕尺寸
        window_bounds: if mobile { None } else { Some(WindowBounds::centered(size(px(1240.), px(820.)), cx)) },
        titlebar: Some(gpui::TitlebarOptions { title: Some("PinTT".into()), ..Default::default() }),
        ..Default::default()
    };
    let r = cx.open_window(options, move |window, cx| {
        let root = cx.new(|cx| Root::new(demo, window, cx));
        cx.new(|cx| gpui_kit::component::Root::new(root, window, cx))
    });
    if let Err(e) = r {
        log::error!("開視窗失敗：{e:#}");
    }
    cx.activate(true);
}

/// 桌面版
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn run_desktop(demo: bool) {
    crash::install();
    gpui_kit::application().run(move |cx: &mut App| open_main_window(demo, cx));
}

/// iOS：由原生 main.m 呼叫，使用官方 gpui-pre-ios（UIKit + Metal）啟動事件迴圈
#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn pintt_ios_main() {
    crash::install();
    gpui::Application::with_platform(gpui_ios::current_platform(false))
        .run(|cx: &mut App| open_main_window(false, cx));
}

/// Android：android-activity 在原生執行緒上呼叫；回傳表示 App 要結束了
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    use gpui_mobile::android::jni;
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("pintt"));
    // 系統在同一個程序裡重建 Activity、又呼叫一次 android_main（例如按返回離開後馬上再打開，舊的程序還沒結束）：
    // GPUI 只能建立一次（再建會 panic「must construct App on main thread」）。改成重新開一個乾淨的 App
    static ENTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if let Some(p) = app.internal_data_path() {
        let _ = ANDROID_DATA.set(p);
    }
    if ENTERED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        log::warn!("同一個程序裡第二次進入：重新開一個乾淨的 App");
        diag::log("同一個程序裡第二次進入 android_main：重新開一個乾淨的 App");
        android::relaunch(&app);
        // 由另一個程序結束這個程序後重新打開；萬一沒有，自己結束（下次打開就是新的程序）
        std::thread::sleep(std::time::Duration::from_secs(3));
        std::process::exit(0);
    }
    jni::install_panic_hook();
    // 閃退記錄（接在 gpui-mobile 的 panic hook 前面）
    crash::install();
    let _platform = jni::init_platform(&app);
    let Some(shared) = jni::shared_platform() else {
        log::error!("gpui-mobile 平台沒有起來");
        return;
    };
    // run 會一直跑 Android 的事件迴圈；視窗在系統給出畫布（InitWindow）之後才開
    // 包一層 pinch::wrap：全螢幕看圖時攔截多指觸控（兩指縮放與平移），不依賴外部 fork
    gpui::Application::with_platform(pinch::wrap(shared.into_rc())).run(|cx: &mut App| open_main_window(false, cx));
    // 事件迴圈結束 = Activity 被銷毀。系統可能在同一個行程裡重建 Activity、再呼叫一次 android_main，
    // 但 GPUI 只能在第一次的執行緒上建立（否則 panic「must construct App on main thread」）。
    // 直接結束行程，下次打開就是全新的行程。
    log::info!("事件迴圈結束，結束行程");
    diag::log("事件迴圈結束（Activity 銷毀），結束程序");
    std::process::exit(0);
}
