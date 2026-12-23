//! 畫面辨識：依規則檔判斷目前是哪個畫面、畫面上有什麼提示。
//!
//! 規則只能對應到這裡列出的畫面與提示（`Page`、`Prompt`）；規則檔裡程式不認得的 id 會被略過，
//! 所以新版規則檔給舊版 App 也不會出錯。都不符合就是 `Page::Unknown`，App 改顯示終端機畫面。

use crate::term::Term;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    MainMenu,
    BoardList,
    BoardClass,
    ArticleList,
    Article,
    Editor,
    MailBox,
    /// 信件列表（【郵件選單】）
    MailList,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prompt {
    Account,
    Password,
    WrongPassword,
    NoSuchUser,
    TwoFactor,
    DuplicateLogin,
    DeleteFailedLogins,
    /// 選推／噓／→
    Push,
    /// 推文輸入列（新版留言框；舊版由程式依帳號判斷）
    CommentInput,
    /// 新版留言框的多行模式
    CommentArea,
    ConfirmSend,
    GiveUp,
    ForceComment,
    AngelAnonymous,
    /// 說明這次只能用 →
    ArrowOnly,
    /// 發文：選文章類別、輸入標題、編輯器存檔確認、選簽名檔、發文成功
    PostCategory,
    PostTitle,
    SaveFile,
    Signature,
    PostDone,
    /// 我的最愛加入看板、刪除確認（最愛或文章）、修文選單（文章／留言）、扣稿費／清潔費
    AddFavorite,
    EditChoice,
    EditTitleFee,
    DeleteFee,
    ConfirmDelete,
    /// 回文：回應到哪裡、要不要用原標題、要不要引用原文
    ReplyTo,
    KeepTitle,
    Quote,
    /// 信箱是空的（「您沒有來信」，也帶著按任意鍵繼續）
    NoMail,
    /// 看板內搜尋的輸入列（標題、作者、推文數、文章代碼）
    SearchInput,
    /// 寄信：收件人、主題、超過免費額度要付 Ptt 幣、要不要自存底稿、「信件已寄出」
    MailRecipient,
    MailTitle,
    MailQuota,
    MailBackup,
    MailSent,
    Overloaded,
    /// 過渡畫面（例如「登入中，請稍候」）：不按鍵，等下一個畫面
    PleaseWait,
    PressAnyKey,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Where {
    Top,
    Bottom,
}

#[derive(Clone, Debug, Deserialize)]
struct Match {
    contains: Option<String>,
    starts_with: Option<String>,
}

impl Match {
    fn hit(&self, line: &str) -> bool {
        let t = line.trim_start();
        self.contains.as_deref().is_some_and(|s| line.contains(s))
            || self.starts_with.as_deref().is_some_and(|s| t.starts_with(s))
    }
}

#[derive(Clone, Debug, Deserialize)]
struct PageRule {
    id: Page,
    #[serde(rename = "where")]
    at: Where,
    #[serde(flatten)]
    m: Match,
}

#[derive(Clone, Debug, Deserialize)]
struct PromptRule {
    id: Prompt,
    #[serde(flatten)]
    m: Match,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Rules {
    pub version: u32,
    #[serde(default)]
    page: Vec<PageRule>,
    #[serde(default)]
    prompt: Vec<PromptRule>,
    /// 水球（別人丟來的即時訊息）：畫在最下面一列、蓋掉原本的狀態列（mbbsd/chat.c format_write_alert()）。
    /// 舊的規則檔沒有這一項時用預設的「★ 開頭」
    #[serde(default = "default_water_ball")]
    water_ball: Match,
    /// 有新信：第一列中間換成「你有新信件」（mbbsd/menu.c redraw_title()）
    #[serde(default = "default_new_mail")]
    new_mail: Match,
}

fn default_new_mail() -> Match {
    Match { contains: Some("你有新信件".into()), starts_with: None }
}

fn default_water_ball() -> Match {
    Match { contains: None, starts_with: Some("★".into()) }
}

/// 內建規則（App 第一次啟動、還沒下載到線上規則時用）
pub const DEFAULT_RULES: &str = include_str!("../rules/default.toml");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recognized {
    pub page: Page,
    /// 最下面那個提示，以及它在第幾列
    pub prompt: Option<(Prompt, usize)>,
}

impl Rules {
    pub fn parse(src: &str) -> Result<Rules, toml::de::Error> {
        let mut r: Rules = toml::from_str(src)?;
        r.page.retain(|p| p.id != Page::Unknown && (p.m.contains.is_some() || p.m.starts_with.is_some()));
        r.prompt.retain(|p| p.id != Prompt::Unknown && (p.m.contains.is_some() || p.m.starts_with.is_some()));
        Ok(r)
    }

    /// 第一列是不是在說有新信
    pub fn says_new_mail(&self, top: &str) -> bool {
        self.new_mail.hit(top)
    }

    /// 這一列是不是水球
    pub fn is_water_ball(&self, line: &str) -> bool {
        self.water_ball.hit(line)
    }

    pub fn builtin() -> Rules {
        Rules::parse(DEFAULT_RULES).expect("內建規則必須合法")
    }

    pub fn recognize_lines(&self, lines: &[String]) -> Recognized {
        let top = lines.first().map(String::as_str).unwrap_or("");
        let bottom = lines.last().map(String::as_str).unwrap_or("");
        let page = self
            .page
            .iter()
            .find(|r| r.m.hit(if r.at == Where::Top { top } else { bottom }))
            .map(|r| r.id)
            .unwrap_or(Page::Unknown);
        let prompt = lines
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, line)| page != Page::ArticleList || crate::list::parse_row(line).is_none())
            .find_map(|(i, line)| self.prompt.iter().find(|r| r.m.hit(line)).map(|r| (r.id, i)));
        Recognized { page, prompt }
    }

    /// 畫面上有沒有某個提示（不只最下面那個）；回傳那一列
    pub fn find_prompt(&self, lines: &[String], id: Prompt) -> Option<usize> {
        let top = lines.first().map(String::as_str).unwrap_or("");
        let is_list = self.page.iter().any(|r| r.id == Page::ArticleList && r.at == Where::Top && r.m.hit(top));
        lines
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, line)| !is_list || crate::list::parse_row(line).is_none())
            .find_map(|(i, line)| self.prompt.iter().find(|r| r.m.hit(line)).filter(|r| r.id == id).map(|_| i))
    }

    pub fn recognize(&self, term: &Term) -> Recognized {
        let lines: Vec<String> = (0..term.rows()).map(|r| term.row_text(r)).collect();
        self.recognize_lines(&lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::ROWS;

    fn screen(top: &str, mid: &[(usize, &str)], bottom: &str) -> Vec<String> {
        let mut v = vec![String::new(); ROWS];
        v[0] = top.into();
        for (i, s) in mid {
            v[*i] = (*s).into();
        }
        v[ROWS - 1] = bottom.into();
        v
    }

    #[test]
    fn builtin_rules_parse() {
        let r = Rules::builtin();
        assert_eq!(r.version, 1);
        assert!(r.page.len() >= 8 && r.prompt.len() >= 10);
    }

    #[test]
    fn article_is_decided_by_the_bottom_row_first() {
        let r = Rules::builtin();
        let s = screen("作者 abc  看板 Stock", &[], "  瀏覽 第 1/3 頁 ( 33%)  目前顯示: 第 01~22 行");
        assert_eq!(r.recognize_lines(&s).page, Page::Article);
    }

    #[test]
    fn top_row_titles() {
        let r = Rules::builtin();
        assert_eq!(r.recognize_lines(&screen("【主功能表】   批踢踢實業坊", &[], "")).page, Page::MainMenu);
        assert_eq!(r.recognize_lines(&screen("【板主:abc】  股票  看板《Stock》", &[], "")).page, Page::ArticleList);
        assert_eq!(r.recognize_lines(&screen("nothing here", &[], "")).page, Page::Unknown);
    }

    #[test]
    fn bottom_most_prompt_wins() {
        let r = Rules::builtin();
        let s = screen("", &[(20, "請輸入代號，或以 guest 參觀，或以 new 註冊:"), (21, "請輸入您的密碼:")], "");
        assert_eq!(r.recognize_lines(&s).prompt, Some((Prompt::Password, 21)));
    }

    #[test]
    fn unknown_ids_are_ignored() {
        let r = Rules::parse(
            "version = 2\n[[page]]\nid = \"future_screen\"\nwhere = \"top\"\ncontains = \"x\"\n[[prompt]]\nid = \"new_prompt\"\ncontains = \"y\"\n",
        )
        .unwrap();
        assert!(r.page.is_empty() && r.prompt.is_empty());
    }

    #[test]
    fn article_title_mentioning_search_is_not_a_prompt() {
        let r = Rules::builtin();
        let s = screen(
            "【板主:abc】  臭蟲  看板《PttBug》",
            &[
                (8, "   3272 S 211/08 Melancholy23 □ [問題] 增加條件的搜尋標題功能故障了"),
                (9, "   3273 + 512/14 user01       □ [新聞] 兩階段左轉與請稍候政策討論"),
                (10, "   3274 + 112/14 user02       □ [問卦] 密碼不對跟按任意鍵繼續怎麼辦"),
            ],
            " 文章列表  (^P)發表 (y)回應 (X)留言 (%)評分 (d)刪除 (→)閱讀  (←)離開 (h)說明",
        );
        assert_eq!(r.recognize_lines(&s), Recognized { page: Page::ArticleList, prompt: None });
    }
}
