//! App 的設定：存在這台裝置（App 資料夾的 settings.json），改了馬上生效。
//!
//! - 主題：跟系統／淺色／深色／純黑（OLED 省電、像 PTT 的黑底）
//! - 字級：整個 App 一起放大縮小（GPUI 的 rem）
//! - 開 App 先看：我的最愛或封面故事（登入時）
//! - 看板：隱藏置底文、標出看過的文章
//! - 文章：自動載入內文的圖片（關掉的話只顯示連結，省流量）
//! - 網頁版：我已滿 18 歲（八卦等成人看板要先同意）

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
    Black,
}

/// 免費自訂主題強調色
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccentColor {
    #[default]
    Coral,
    Teal,
    Emerald,
    Blue,
    Amber,
    Violet,
}

impl AccentColor {
    pub const ALL: [AccentColor; 6] = [
        AccentColor::Coral,
        AccentColor::Teal,
        AccentColor::Emerald,
        AccentColor::Blue,
        AccentColor::Amber,
        AccentColor::Violet,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AccentColor::Coral => "珊瑚紅",
            AccentColor::Teal => "PTT 青",
            AccentColor::Emerald => "翡翠綠",
            AccentColor::Blue => "星夜藍",
            AccentColor::Amber => "琥珀金",
            AccentColor::Violet => "極光紫",
        }
    }

    pub fn hex(self, dark: bool) -> u32 {
        match (self, dark) {
            (AccentColor::Coral, true) => 0xff6457,
            (AccentColor::Coral, false) => 0xe0412e,
            (AccentColor::Teal, true) => 0x2dd4bf,
            (AccentColor::Teal, false) => 0x0d9488,
            (AccentColor::Emerald, true) => 0x34d399,
            (AccentColor::Emerald, false) => 0x059669,
            (AccentColor::Blue, true) => 0x60a5fa,
            (AccentColor::Blue, false) => 0x2563eb,
            (AccentColor::Amber, true) => 0xfbbf24,
            (AccentColor::Amber, false) => 0xd97706,
            (AccentColor::Violet, true) => 0xa78bfa,
            (AccentColor::Violet, false) => 0x7c3aed,
        }
    }
}

/// 文章頁可以自訂開關與順序的工具按鈕
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArticleTool {
    Track,
    Bookmark,
    Reply,
    SameTitle,
    SameAuthor,
    CopyFull,
    Mono,
    JumpButtons,
}

impl ArticleTool {
    pub const ALL: [ArticleTool; 8] = [
        ArticleTool::Track,
        ArticleTool::Bookmark,
        ArticleTool::Reply,
        ArticleTool::SameTitle,
        ArticleTool::SameAuthor,
        ArticleTool::CopyFull,
        ArticleTool::Mono,
        ArticleTool::JumpButtons,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ArticleTool::Track => "追蹤",
            ArticleTool::Bookmark => "收藏",
            ArticleTool::Reply => "回文",
            ArticleTool::SameTitle => "同標題",
            ArticleTool::SameAuthor => "同作者",
            ArticleTool::CopyFull => "複製整篇",
            ArticleTool::Mono => "等寬字體",
            ArticleTool::JumpButtons => "右下角 頂／底 鈕",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ArticleTool::Track => "頂端列顯示追蹤按鈕（有新推文通知）",
            ArticleTool::Bookmark => "頂端列顯示收藏按鈕",
            ArticleTool::Reply => "頂端列顯示回文按鈕（登入看板文章時）",
            ArticleTool::SameTitle => "頂端列快速搜尋同標題文章",
            ArticleTool::SameAuthor => "頂端列快速搜尋同作者文章",
            ArticleTool::CopyFull => "頂端列一鍵複製整篇文章本文",
            ArticleTool::Mono => "頂端列一鍵切換等寬字體（對齊股市表格／ANSI 圖）",
            ArticleTool::JumpButtons => "文章頁右下角顯示快速跳到開頭／最後的浮動鈕",
        }
    }
}

fn default_article_tools() -> Vec<ArticleTool> {
    vec![ArticleTool::Track, ArticleTool::Bookmark, ArticleTool::Reply, ArticleTool::JumpButtons]
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub accent: AccentColor,
    /// FONT_SCALES 的第幾個
    pub font: usize,
    /// 登入後先看封面故事（不是我的最愛）
    pub cover_first: bool,
    pub hide_pinned: bool,
    pub mark_read: bool,
    /// 看板文章列表右側顯示預覽縮圖（動態牆模式）
    #[serde(default = "default_true")]
    pub list_thumbs: bool,
    /// 看板文章列表緊湊密度（單行標題、較小行高，單頁可顯示更多文章）
    #[serde(default)]
    pub compact_list: bool,
    pub images: bool,
    /// 文章推文顯示 IP（關閉時僅顯示樓層與時間）
    #[serde(default = "default_true")]
    pub show_push_ip: bool,
    /// 文章內文以等寬字體顯示（對齊表格／ANSI 美術字）
    #[serde(default)]
    pub mono_body: bool,
    /// 無痕模式：不記錄新的瀏覽記錄
    #[serde(default)]
    pub incognito: bool,
    /// 黑名單 ID（不分大小寫；隱藏這些帳號的文章與推文）
    #[serde(default)]
    pub blocked_users: Vec<String>,
    /// 關鍵字過濾（不分大小寫；隱藏標題或推文含指定詞的內容）
    #[serde(default)]
    pub muted_keywords: Vec<String>,
    /// 自訂發文／回文簽名檔（最多 4 行，留空則不附加）
    #[serde(default)]
    pub custom_signature: String,
    /// 發文／回文結尾附上「※ Sent from PinTT」來源標記（預設關閉，尊重隱私）
    #[serde(default)]
    pub sent_from_tag: bool,
    pub over18: bool,
    /// 文章頁工具列顯示與順序
    #[serde(default = "default_article_tools")]
    pub article_tools: Vec<ArticleTool>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeMode::System,
            accent: AccentColor::Coral,
            font: 1,
            cover_first: false,
            hide_pinned: false,
            mark_read: true,
            list_thumbs: true,
            compact_list: false,
            images: true,
            show_push_ip: true,
            mono_body: false,
            incognito: false,
            blocked_users: Vec::new(),
            muted_keywords: Vec::new(),
            custom_signature: String::new(),
            sent_from_tag: false,
            over18: false,
            article_tools: default_article_tools(),
        }
    }
}

pub const FONT_SCALES: [(f32, &str); 4] = [(0.9, "小"), (1.0, "標準"), (1.12, "大"), (1.25, "特大")];

impl Settings {
    pub fn font_scale(&self) -> f32 {
        FONT_SCALES[self.font.min(FONT_SCALES.len() - 1)].0
    }

    pub fn has_tool(&self, tool: ArticleTool) -> bool {
        self.article_tools.contains(&tool)
    }

    pub fn toggle_tool(&mut self, tool: ArticleTool) {
        if let Some(ix) = self.article_tools.iter().position(|&t| t == tool) {
            self.article_tools.remove(ix);
        } else {
            self.article_tools.push(tool);
        }
    }

    /// 調整工具在文章頂端列的順序（-1 往前、+1 往後）
    pub fn move_tool(&mut self, tool: ArticleTool, delta: isize) {
        let Some(ix) = self.article_tools.iter().position(|&t| t == tool) else { return };
        let next = ix as isize + delta;
        if next < 0 || next as usize >= self.article_tools.len() {
            return;
        }
        self.article_tools.swap(ix, next as usize);
    }

    pub fn is_blocked(&self, user: &str) -> bool {
        let u = user.trim();
        !u.is_empty() && self.blocked_users.iter().any(|b| b.eq_ignore_ascii_case(u))
    }

    /// 加入黑名單；已存在或為空回傳 false
    pub fn block_user(&mut self, user: &str) -> bool {
        let u = user.trim();
        if u.is_empty() || self.is_blocked(u) {
            return false;
        }
        self.blocked_users.push(u.to_string());
        true
    }

    pub fn unblock_user(&mut self, user: &str) {
        let u = user.trim();
        self.blocked_users.retain(|b| !b.eq_ignore_ascii_case(u));
    }

    pub fn is_muted_text(&self, text: &str) -> bool {
        if self.muted_keywords.is_empty() || text.is_empty() {
            return false;
        }
        let low = text.to_lowercase();
        self.muted_keywords.iter().any(|k| !k.is_empty() && low.contains(&k.to_lowercase()))
    }

    pub fn mute_keyword(&mut self, kw: &str) -> bool {
        let k = kw.trim();
        if k.is_empty() || self.muted_keywords.iter().any(|x| x.eq_ignore_ascii_case(k)) {
            return false;
        }
        self.muted_keywords.push(k.to_string());
        true
    }

    pub fn unmute_keyword(&mut self, kw: &str) {
        let k = kw.trim();
        self.muted_keywords.retain(|x| !x.eq_ignore_ascii_case(k));
    }

    /// 供文章／列表判斷過濾規則是否變更（黑名單＋關鍵字）
    pub fn filter_version(&self) -> usize {
        self.blocked_users.len() * 1024 + self.muted_keywords.len()
    }

    /// 組合發文／回文結尾的簽名檔與來源標記（皆未啟用時回傳 None）
    pub fn compose_footer(&self) -> Option<String> {
        let mut lines: Vec<String> = self
            .custom_signature
            .lines()
            .map(|l| l.trim_end().to_string())
            .filter(|l| !l.is_empty())
            .take(4)
            .collect();
        if self.sent_from_tag {
            lines.push("※ Sent from PinTT".to_string());
        }
        if lines.is_empty() {
            return None;
        }
        Some(format!("\n--\n{}", lines.join("\n")))
    }
}

/// 計算本機圖片磁碟快取總大小（位元組）
pub fn image_cache_bytes() -> u64 {
    let Some(dir) = crate::data_dir().map(|d| d.join("images")) else {
        return 0;
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

/// 清除本機圖片磁碟快取，回傳刪除的檔案數
pub fn clear_image_cache() -> usize {
    let Some(dir) = crate::data_dir().map(|d| d.join("images")) else {
        return 0;
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in rd.flatten() {
        if entry.path().is_file() && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Settings>>> = const { RefCell::new(None) };
}

fn path() -> Option<std::path::PathBuf> {
    crate::data_dir().map(|d| d.join("settings.json"))
}

/// 目前的設定（第一次讀檔；用 Rc 避免每格滑動都複製整個結構與 Vec）
pub fn get() -> Rc<Settings> {
    CURRENT.with(|c| {
        c.borrow_mut()
            .get_or_insert_with(|| {
                Rc::new(path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
            })
            .clone()
    })
}

/// 改設定並存檔（存不了也照樣生效，只是重開 App 會回到原本的）
pub fn update(f: impl FnOnce(&mut Settings)) {
    let mut s = (*get()).clone();
    f(&mut s);
    CURRENT.with(|c| *c.borrow_mut() = Some(Rc::new(s.clone())));
    if let Some(p) = path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_string_pretty(&s)
            && std::fs::write(&tmp, json).is_ok()
        {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_file_keeps_defaults() {
        // 之後加的欄位：舊的設定檔沒有，用預設值
        let s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(s.theme, ThemeMode::Dark);
        assert!(s.images);
        assert!(s.list_thumbs);
        assert!(!s.mono_body);
        assert!(!s.incognito);
        assert_eq!(s.font, 1);
        assert!(s.has_tool(ArticleTool::Bookmark));
        assert!(s.has_tool(ArticleTool::JumpButtons));
    }

    #[test]
    fn block_list_is_case_insensitive() {
        let mut s = Settings::default();
        assert!(s.block_user("TrollUser"));
        assert!(!s.block_user("trolluser"));
        assert!(s.is_blocked("TROLLUSER"));
        s.unblock_user("trolluser");
        assert!(!s.is_blocked("TrollUser"));
    }
}
