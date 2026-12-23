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

#[test]
fn hot_boards() {
    let html = r#"<div class="b-list-container"><div class="b-ent">
        <a class="board" href="/bbs/Gossiping/index.html">
            <div class="board-name">Gossiping</div>
            <div class="board-nuser"><span class="hl">1799</span></div>
            <div class="board-class">綜合</div>
            <div class="board-title">&#9678;[八又翻] 台股壞了</div>
        </a></div>
        <div class="b-ent"><a class="board" href="/bbs/C_Chat/index.html">
            <div class="board-name">C_Chat</div><div class="board-nuser"><span class="hl">1326</span></div>
            <div class="board-class">閒談</div><div class="board-title">&#9678;[希洽] GOTY</div></a></div></div>"#;
    let b = ptt_core::web::parse_hotboards(html);
    assert_eq!(b.len(), 2);
    assert_eq!(b[0], ptt_core::web::HotBoard { name: "Gossiping".into(), users: 1799, class: "綜合".into(), title: "◎[八又翻] 台股壞了".into() });
    assert_eq!(b[1].users, 1326);
}

#[test]
fn web_query() {
    use ptt_core::web::{WebQuery, base_title, query_encode};
    assert_eq!(base_title("Re: Re: [問卦] 有沒有"), "[問卦] 有沒有");
    assert_eq!(base_title("Fw: [新聞] x"), "[新聞] x");
    assert_eq!(base_title("[問卦] Re:play"), "[問卦] Re:play");
    assert_eq!(WebQuery::Author("jack1990 (Jack)".into()).q(), "author:jack1990");
    assert_eq!(WebQuery::Thread("Re: [問卦] 台積電".into()).q(), "thread:[問卦] 台積電");
    assert_eq!(query_encode("thread:[問] a"), "thread%3A%5B%E5%95%8F%5D%20a");
}

#[test]
fn meta_line_between_pushes_is_one_line() {
    // 轉錄紀錄：好幾個 <span> 組成一行
    let html = r#"<div id="main-content" class="bbs-screen bbs-content"><div class="article-metaline"><span class="article-meta-tag">作者</span><span class="article-meta-value">abc (A)</span></div>內文
--
<div class="push"><span class="hl push-tag">推 </span><span class="f3 hl push-userid">u1</span><span class="f3 push-content">: 好</span><span class="push-ipdatetime"> 12/13 08:31
</span></div><span class="f2">※ </span><span class="f2"><span class="f3 hl">steven183</span>:轉錄至看板 G-S-WARRIORS</span>                         12/13 08:41
<div class="push"><span class="f1 hl push-tag">→ </span><span class="f3 hl push-userid">u2</span><span class="f3 push-content">: 嗯</span><span class="push-ipdatetime"> 12/13 08:43
</span></div></div>"#;
    let a = ptt_core::web::parse_article(html).unwrap();
    let metas: Vec<&str> = a.replies.iter().filter(|r| r.kind == "meta").map(|r| r.text.as_str()).collect();
    assert_eq!(metas, vec!["※ steven183:轉錄至看板 G-S-WARRIORS  12/13 08:41"]);
    assert_eq!(a.replies.len(), 3);
}
