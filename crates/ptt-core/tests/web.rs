//! 用 2026-12-12 錄下的 www.ptt.cc 網頁（推文的帳號與 IP 已遮蔽）測試網頁版解析。

use ptt_core::web::{is_over18_gate, parse_article, parse_index};

fn page(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/web/{name}", env!("CARGO_MANIFEST_DIR"))).expect("fixture")
}

#[test]
fn board_index() {
    let p = parse_index(&page("test-index.html"), "Test");
    assert_eq!(p.list.board, "Test");
    assert_eq!(p.prev_page, Some(23));
    assert_eq!(p.list.items.len(), 5);
    // 一般文章在前（新的在上），置底文章在後
    let first = &p.list.items[0];
    assert!(!first.pinned);
    assert_eq!(first.pid.as_deref(), Some("M.1797046427.A.724"));
    assert_eq!(first.number, None);
    assert_eq!(p.list.items.iter().filter(|i| i.pinned).count(), 4);
    let push_area = p.list.items.iter().find(|i| i.title == "[公告] 測試推文區").unwrap();
    assert_eq!((push_area.net, push_area.author.as_str(), push_area.date.as_str()), (13, "ptt00010", "9/25"));
    assert!(!is_over18_gate(&page("test-index.html")));
}

#[test]
fn article_with_pushes() {
    let a = parse_article(&page("test-article.html")).unwrap();
    let h = a.header.unwrap();
    assert_eq!((h.author.as_str(), h.nick.as_str(), h.board.as_str()), ("ptt00010", "nick", "Test"));
    assert_eq!(h.title, "[公告] 測試推文區");
    assert_eq!(h.time, "Sat Sep 25 01:31:13 2021");
    let count = |k: &str| a.replies.iter().filter(|r| r.kind == k).count();
    assert_eq!((count("push"), count("boo"), count("arrow")), (14, 1, 26));
    assert!(a.replies.iter().filter(|r| ["push", "boo", "arrow"].contains(&r.kind.as_str())).all(|r| r.user.starts_with("user") && !r.time.is_empty()));
    assert!(!a.body.is_empty());
}
