//! 用 2026-12-11 在 PTT2 實測錄下的畫面（已遮蔽帳號與 IP）測試畫面辨識與解析。

use ptt_core::article::{self, Comment, Line};
use ptt_core::list;
use ptt_core::screen::{Page, Rules};

fn screen(name: &str) -> Vec<String> {
    let s = std::fs::read_to_string(format!("{}/tests/fixtures/screens/{name}.txt", env!("CARGO_MANIFEST_DIR"))).expect("fixture");
    let lines: Vec<String> = s.lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 24, "{name}");
    lines
}

#[test]
fn recognizes_real_screens() {
    let r = Rules::builtin();
    let page = |n: &str| r.recognize_lines(&screen(n)).page;
    assert_eq!(page("ptt2-main-menu"), Page::MainMenu);
    // 主選單第一列右邊也會出現「看板《Test》」，不能被當成文章列表
    assert_eq!(page("ptt2-main-menu-board-name"), Page::MainMenu);
    assert_eq!(page("ptt2-article-list"), Page::ArticleList);
    assert_eq!(page("ptt2-article-list-pinned-cursor"), Page::ArticleList);
    assert_eq!(page("ptt2-article-new-comments"), Page::Article);
}

#[test]
fn article_list() {
    let l = list::parse(&screen("ptt2-article-list")).unwrap();
    assert_eq!(l.board, "Test");
    assert_eq!(l.items.len(), 20);
    assert_eq!(l.items.iter().filter(|i| i.pinned).count(), 3);
    assert_eq!(l.cursor().and_then(|i| i.number), Some(20024));
    // 按 $ 會跳到置底文章，不是最新一篇：最新一篇要排除置底
    let l2 = list::parse(&screen("ptt2-article-list-pinned-cursor")).unwrap();
    assert!(l2.cursor().unwrap().pinned);
    assert_eq!(l2.newest().and_then(|i| i.number), Some(20024));
    let i = l.items.iter().find(|i| i.number == Some(20014)).unwrap();
    assert_eq!((i.mark, i.net, i.date.as_str(), i.author.as_str()), ('+', 2, "12/08", "ptt00004"));
    assert_eq!(i.title, "[再測] 247564854424");
    let v = l.items.iter().find(|i| i.number == Some(20009)).unwrap();
    assert_eq!(v.kind, "ˇ");
    assert!(list::parse(&screen("ptt2-main-menu")).is_none() || list::parse(&screen("ptt2-main-menu")).unwrap().items.is_empty());
}

#[test]
fn article_with_new_style_comments() {
    let p = article::parse(&screen("ptt2-article-new-comments")).unwrap();
    let h = p.header.clone().unwrap();
    assert_eq!((h.author.as_str(), h.board.as_str(), h.title.as_str()), ("ptt000001", "Test", "[么吉] 推文管理測試"));
    assert_eq!(h.time, "Thu Dec 10 19:04:47 2026");
    assert_eq!((p.position.page, p.position.pages, p.position.percent), (1, 1, 100));
    assert!(p.position.is_last_page());
    let comments: Vec<&Comment> = p.lines.iter().filter_map(|l| if let Line::Comment(c) = l { Some(c) } else { None }).collect();
    assert_eq!(comments.len(), 5);
    assert!(matches!(comments[0], Comment::Reply { removed: true, floor: 1, .. }));
    assert!(matches!(comments[1], Comment::Reply { removed: false, floor: 2, user, .. } if user == "ptt000001"));
    assert!(matches!(comments[3], Comment::Continued { text } if text.starts_with("連續推文的話")));
    assert!(matches!(comments[4], Comment::Reply { floor: 4, text, .. } if text.starts_with(">>2")));
    assert!(p.lines.iter().any(|l| matches!(l, Line::Meta(s) if s.starts_with("※ 發信站"))));
    assert!(p.lines.iter().any(|l| matches!(l, Line::Body(s) if s == "發在這邊的推文會被板主無情管理")));

    // 組合成整篇：後續列接回第 3 樓
    let a = article::assemble(&[p]);
    assert_eq!(a.replies.len(), 4);
    assert!(a.replies[0].removed);
    assert_eq!(a.replies[2].floor, Some(3));
    assert!(a.replies[2].text.ends_with("要重新登入後推文會再次計算"), "{}", a.replies[2].text);
    assert!(matches!(a.body.last(), Some(Line::Meta(s)) if s.starts_with("※ 發信站")));
}
