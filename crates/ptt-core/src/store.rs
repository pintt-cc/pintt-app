//! 本機快取（SQLite）：看過的文章列表與文章存起來，App 打開時先顯示快取、背景再更新。
//! 同時減少對 PTT 的請求。
//!
//! 只存已解析好的資料（JSON），介面拿來直接顯示，不用重算。時間由呼叫端傳入（Unix 秒），方便測試。
//! 文章最多保留 `MAX_ARTICLES` 篇，超過時刪最久沒看的。

use crate::article::Article;
use crate::list::ArticleList;
use rusqlite::{params, Connection, OptionalExtension};

pub const MAX_ARTICLES: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// 快取裡的資料與它抓取的時間
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cached<T> {
    pub value: T,
    pub fetched_at: i64,
}

pub struct Store {
    db: Connection,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS lists (
    site TEXT NOT NULL, board TEXT NOT NULL, data TEXT NOT NULL, fetched_at INTEGER NOT NULL,
    PRIMARY KEY (site, board)
);
CREATE TABLE IF NOT EXISTS articles (
    site TEXT NOT NULL, board TEXT NOT NULL, number INTEGER NOT NULL,
    data TEXT NOT NULL, fetched_at INTEGER NOT NULL, read_at INTEGER NOT NULL,
    PRIMARY KEY (site, board, number)
);
CREATE INDEX IF NOT EXISTS articles_read_at ON articles (read_at);
CREATE TABLE IF NOT EXISTS host_keys (
    site TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, first_seen INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS rules (
    id INTEGER PRIMARY KEY CHECK (id = 1), toml TEXT NOT NULL, signature TEXT NOT NULL, saved_at INTEGER NOT NULL
);
";

impl Store {
    pub fn open(path: &std::path::Path) -> Result<Store> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(db)
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Store> {
        db.execute_batch(SCHEMA)?;
        Ok(Store { db })
    }

    /// 看板名稱不分大小寫（PTT 也不分）
    fn key(board: &str) -> String {
        board.to_ascii_lowercase()
    }

    pub fn put_list(&self, site: &str, list: &ArticleList, now: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO lists (site, board, data, fetched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (site, board) DO UPDATE SET data = excluded.data, fetched_at = excluded.fetched_at",
            params![site, Self::key(&list.board), serde_json::to_string(list)?, now],
        )?;
        Ok(())
    }

    pub fn list(&self, site: &str, board: &str) -> Result<Option<Cached<ArticleList>>> {
        let row: Option<(String, i64)> = self
            .db
            .query_row("SELECT data, fetched_at FROM lists WHERE site = ?1 AND board = ?2", params![site, Self::key(board)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        row.map(|(data, fetched_at)| Ok(Cached { value: serde_json::from_str(&data)?, fetched_at })).transpose()
    }

    /// 存一篇組合好的文章。存完順便清掉超過上限的舊文章。
    pub fn put_article(&self, site: &str, board: &str, number: u32, article: &Article, now: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO articles (site, board, number, data, fetched_at, read_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT (site, board, number) DO UPDATE SET data = excluded.data, fetched_at = excluded.fetched_at, read_at = excluded.read_at",
            params![site, Self::key(board), number, serde_json::to_string(article)?, now],
        )?;
        self.prune(MAX_ARTICLES)
    }

    /// 讀一篇文章；`now` 給了就更新「最後看的時間」（清理時保留常看的）
    pub fn article(&self, site: &str, board: &str, number: u32, now: Option<i64>) -> Result<Option<Cached<Article>>> {
        let row: Option<(String, i64)> = self
            .db
            .query_row(
                "SELECT data, fetched_at FROM articles WHERE site = ?1 AND board = ?2 AND number = ?3",
                params![site, Self::key(board), number],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let (Some(_), Some(t)) = (&row, now) {
            self.db.execute(
                "UPDATE articles SET read_at = ?4 WHERE site = ?1 AND board = ?2 AND number = ?3",
                params![site, Self::key(board), number, t],
            )?;
        }
        row.map(|(data, fetched_at)| Ok(Cached { value: serde_json::from_str(&data)?, fetched_at })).transpose()
    }

    /// 第一次連線時記下的主機金鑰指紋（之後連線比對；不符就拒絕）
    pub fn host_key(&self, site: &str) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT fingerprint FROM host_keys WHERE site = ?1", params![site], |r| r.get(0)).optional()?)
    }

    /// 只在還沒有紀錄時寫入：已記下的指紋不會被覆蓋
    pub fn remember_host_key(&self, site: &str, fingerprint: &str, now: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO host_keys (site, fingerprint, first_seen) VALUES (?1, ?2, ?3) ON CONFLICT (site) DO NOTHING",
            params![site, fingerprint, now],
        )?;
        Ok(())
    }

    /// 上次下載、驗證過的規則檔與簽章（啟動時要再驗一次才用）
    pub fn rules(&self) -> Result<Option<(String, String, i64)>> {
        Ok(self.db.query_row("SELECT toml, signature, saved_at FROM rules WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?)
    }

    pub fn put_rules(&self, toml: &str, signature: &str, now: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO rules (id, toml, signature, saved_at) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET toml = excluded.toml, signature = excluded.signature, saved_at = excluded.saved_at",
            params![toml, signature, now],
        )?;
        Ok(())
    }

    pub fn prune(&self, keep: usize) -> Result<()> {
        self.db.execute(
            "DELETE FROM articles WHERE rowid IN (SELECT rowid FROM articles ORDER BY read_at DESC LIMIT -1 OFFSET ?1)",
            params![keep as i64],
        )?;
        Ok(())
    }

    pub fn article_count(&self) -> Result<usize> {
        Ok(self.db.query_row("SELECT count(*) FROM articles", [], |r| r.get::<_, i64>(0))? as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::article::{Article, Line};
    use crate::list::ListItem;

    fn list() -> ArticleList {
        ArticleList {
            board: "Test".into(),
            items: vec![ListItem {
                number: Some(1),
                pid: None,
                pinned: false,
                cursor: false,
                mark: '+',
                net: 100,
                date: "12/11".into(),
                author: "abc".into(),
                kind: "□".into(),
                title: "標題".into(),
            }],
        }
    }

    fn page() -> Article {
        Article { header: None, body: vec![Line::Body("內文".into())], replies: vec![], pid: None }
    }

    #[test]
    fn lists_round_trip_and_ignore_board_case() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.list("ptt2.cc", "Test").unwrap().is_none());
        s.put_list("ptt2.cc", &list(), 100).unwrap();
        let c = s.list("ptt2.cc", "test").unwrap().unwrap();
        assert_eq!((c.value, c.fetched_at), (list(), 100));
        assert!(s.list("ptt.cc", "Test").unwrap().is_none());
    }

    #[test]
    fn host_keys_are_remembered_once() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.host_key("ptt.cc").unwrap(), None);
        s.remember_host_key("ptt.cc", "SHA256:aaa", 1).unwrap();
        s.remember_host_key("ptt.cc", "SHA256:bbb", 2).unwrap();
        assert_eq!(s.host_key("ptt.cc").unwrap().as_deref(), Some("SHA256:aaa"));
    }

    #[test]
    fn articles_round_trip_and_prune_least_recently_read() {
        let s = Store::open_in_memory().unwrap();
        for n in 1..=3 {
            s.put_article("ptt2.cc", "Test", n, &page(), n as i64).unwrap();
        }
        // 看一下第 1 篇：它變成最近看的
        assert_eq!(s.article("ptt2.cc", "Test", 1, Some(10)).unwrap().unwrap().value, page());
        s.prune(2).unwrap();
        assert_eq!(s.article_count().unwrap(), 2);
        assert!(s.article("ptt2.cc", "Test", 2, None).unwrap().is_none());
        assert!(s.article("ptt2.cc", "Test", 1, None).unwrap().is_some());
    }
}
