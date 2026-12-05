use crate::{Error, Result, value::parse};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::Value;
use std::path::Path;

const SCHEMA:&str="CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS documents (doc_id TEXT PRIMARY KEY, payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS facts (fact_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events (event_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS excerpts (excerpt_id TEXT PRIMARY KEY, ticker TEXT NOT NULL, payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS evidence (id TEXT PRIMARY KEY, kind TEXT NOT NULL, ticker TEXT, published_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS hypotheses (ticker TEXT NOT NULL, hypothesis_id TEXT NOT NULL, version INTEGER NOT NULL,status TEXT NOT NULL, created_at TEXT NOT NULL, payload TEXT NOT NULL,PRIMARY KEY(ticker,hypothesis_id,version));
CREATE TABLE IF NOT EXISTS runs (run_id TEXT PRIMARY KEY,ticker TEXT NOT NULL,as_of TEXT NOT NULL,status TEXT NOT NULL,payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS results (run_id TEXT PRIMARY KEY,payload TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS source_checks (seq INTEGER PRIMARY KEY AUTOINCREMENT,source_id TEXT NOT NULL,checked_at TEXT NOT NULL,status TEXT NOT NULL,detail TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS audit (seq INTEGER PRIMARY KEY AUTOINCREMENT,at TEXT NOT NULL,action TEXT NOT NULL,detail TEXT NOT NULL);";
/// 생성·수정 없이 명시한 파일의 연구 스키마만 읽는다.
pub struct ResearchStore {
    db: Connection,
}
impl ResearchStore {
    pub fn open(path: &Path) -> Result<Self> {
        let source = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(Error::sqlite)?;
        source
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(Error::sqlite)?;
        let version: i64 = source
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(Error::sqlite)?;
        if ![0, 1].contains(&version) {
            return Err(Error::new(
                "StoreError",
                "research-store-schema-unsupported; backup required",
            ));
        }
        // 원본 생성자의 CREATE IF NOT EXISTS 효과는 메모리 복제에만 적용한다.
        // 입력 DB와 사용자 파일은 수정하지 않으면서 빈/부분 스키마 조회값을 보존한다.
        let mut db = Connection::open_in_memory().map_err(Error::sqlite)?;
        {
            let backup = rusqlite::backup::Backup::new(&source, &mut db).map_err(Error::sqlite)?;
            backup
                .run_to_completion(64, std::time::Duration::from_millis(1), None)
                .map_err(Error::sqlite)?;
        }
        db.execute_batch(SCHEMA).map_err(Error::sqlite)?;
        Ok(Self { db })
    }
    pub fn close(self) -> Result<()> {
        self.db.close().map_err(|(_, e)| Error::sqlite(e))
    }
    pub(crate) fn one(&self, sql: &str, args: &[&str]) -> Result<Option<Value>> {
        let s: Option<String> = self
            .db
            .query_row(sql, rusqlite::params_from_iter(args), |r| r.get(0))
            .optional()
            .map_err(Error::sqlite)?;
        s.map(|s| parse(&s)).transpose()
    }
    pub(crate) fn many(&self, sql: &str, args: &[&str]) -> Result<Vec<Value>> {
        let mut stmt = self.db.prepare(sql).map_err(Error::sqlite)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0))
            .map_err(Error::sqlite)?;
        rows.map(|r| parse(&r.map_err(Error::sqlite)?)).collect()
    }
    pub fn snapshot(&self, ticker: &str, as_of: &str) -> Result<Snapshot> {
        let facts=self.many("SELECT f.payload FROM facts f JOIN evidence e ON e.id=f.fact_id WHERE f.ticker=? AND e.published_at<=? ORDER BY e.published_at",&[ticker,as_of])?;
        let events=self.many("SELECT e.payload FROM events e JOIN evidence v ON v.id=e.event_id WHERE e.ticker=? AND v.published_at<=? ORDER BY v.published_at",&[ticker,as_of])?;
        let excerpts=self.many("SELECT x.payload FROM excerpts x JOIN evidence e ON e.id=x.excerpt_id WHERE x.ticker=? AND e.published_at<=? ORDER BY e.published_at",&[ticker,as_of])?;
        let hypotheses=self.many("SELECT payload FROM hypotheses WHERE ticker=? AND created_at<=? ORDER BY hypothesis_id,version",&[ticker,as_of])?;
        Ok(Snapshot {
            facts,
            events,
            excerpts,
            hypotheses: latest(hypotheses)?,
        })
    }
    pub(crate) fn meta(&self, key: &str) -> Result<Option<String>> {
        self.db
            .query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0))
            .optional()
            .map_err(Error::sqlite)
    }
    pub fn document(&self, id: &str) -> Result<Option<Value>> {
        self.one("SELECT payload FROM documents WHERE doc_id=?", &[id])
    }
    pub fn excerpts(&self, ticker: &str) -> Result<Vec<Value>> {
        self.many(
            "SELECT payload FROM excerpts WHERE ticker=? ORDER BY rowid",
            &[ticker],
        )
    }
    pub fn latest_run(&self, ticker: &str) -> Result<Option<Value>> {
        self.one("SELECT payload FROM runs WHERE ticker=? AND status='complete' ORDER BY as_of DESC,rowid DESC LIMIT 1",&[ticker])
    }
    pub fn runs(&self, ticker: &str) -> Result<Vec<Value>> {
        self.many("SELECT payload FROM runs WHERE ticker=? AND status='complete' ORDER BY as_of DESC,rowid DESC LIMIT 6",&[ticker])
    }
    pub fn result(&self, id: &str) -> Result<Option<Value>> {
        self.one("SELECT payload FROM results WHERE run_id=?", &[id])
    }
    pub(crate) fn hypotheses(&self, ticker: &str) -> Result<Vec<Value>> {
        self.many(
            "SELECT payload FROM hypotheses WHERE ticker=? ORDER BY hypothesis_id,version",
            &[ticker],
        )
    }
    pub(crate) fn latest_hypotheses(&self, ticker: &str) -> Result<Vec<Value>> {
        latest(self.hypotheses(ticker)?)
    }
    pub(crate) fn resolve(&self, id: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "SELECT published_at FROM evidence WHERE id=?",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::sqlite)
    }
}
#[derive(Debug)]
pub struct Snapshot {
    pub facts: Vec<Value>,
    pub events: Vec<Value>,
    pub excerpts: Vec<Value>,
    pub hypotheses: Vec<Value>,
}
fn latest(rows: Vec<Value>) -> Result<Vec<Value>> {
    let mut map = std::collections::BTreeMap::new();
    for row in rows {
        let id = crate::value::get(&row, "hypothesis_id")?.clone();
        map.insert(crate::value::text(&id).to_owned(), row);
    }
    Ok(map.into_values().collect())
}
