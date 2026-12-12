//! 用真實錄下的 PTT 位元組測試（不連線）。錄製方式：`sh scripts/cli.sh probe --host ptt2.cc --record 檔名`。
//! 錄下的檔案只放不含帳號資料的畫面（例如登入前的歡迎畫面）。

use ptt_core::screen::{Prompt, Rules};
use ptt_core::term::Term;

fn replay(name: &str) -> Term {
    let bytes = std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).expect("fixture");
    let mut t = Term::new();
    t.feed(&bytes);
    t
}

#[test]
fn ptt2_welcome_screen() {
    let mut t = replay("ptt2-welcome.raw");
    let rec = Rules::builtin().recognize(&t);
    assert_eq!(rec.prompt.map(|p| p.0), Some(Prompt::Account));
    let text = t.text();
    assert!(text.iter().any(|l| l.contains("批踢踢兔")), "{text:#?}");
    // 全形圖案不能錯位：每一列的寬度都不超過 80 欄
    for r in 0..ptt_core::term::ROWS {
        assert!(t.row_text(r).chars().count() <= 80);
    }
    // 連線後 PTT 會問游標位置
    assert!(!t.take_replies().is_empty());
    assert!(t.take_unknown().is_empty(), "{:?}", t.take_unknown());
}
