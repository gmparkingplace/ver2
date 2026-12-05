//! 명시한 경로만 사용하는 공유 시장 저장소. 수집·설정·운영 경로 탐색은 하지 않는다.
use chart_json_compat::{dumps, Layout};
use chrono::{Datelike, Months, TimeZone, Utc};
mod source_time;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
pub use source_time::{epoch, epoch_micros, seconds_from_micros};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CALCULATION_VERSION: &str = "19d78485acc29f2f";
static IDENTITIES: AtomicU64 = AtomicU64::new(1);
pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
    Io(std::io::Error),
    UnsupportedSchema { version: i64, backup_required: bool },
    InvalidInput(&'static str),
    LockPoisoned,
}
impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::UnsupportedSchema {
                backup_required, ..
            } => f.write_str(if *backup_required {
                "market-cache-schema-unsupported; backup required"
            } else {
                "market-cache-schema-unsupported"
            }),
            Self::InvalidInput(e) => f.write_str(e),
            Self::LockPoisoned => f.write_str("market-store-lock-poisoned"),
        }
    }
}
impl std::error::Error for StoreError {}
impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}
impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}
impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub fn snapshot_key(provider: &str, symbol: &str, timeframe: &str) -> String {
    format!("{provider}|{symbol}|{timeframe}|adjusted|{CALCULATION_VERSION}")
}

fn schema(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}
fn read_only(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(1))?;
    Ok(db)
}
fn read_value(db: &Connection, query: &str, key: &str) -> Result<Option<Value>> {
    let row: Option<String> = db.query_row(query, [key], |r| r.get(0)).optional()?;
    row.map(|s| serde_json::from_str(&s).map_err(StoreError::from))
        .transpose()
}

/// 파일이 없으면 None. 기존 v2만 읽으며 생성·이관하지 않는다.
pub fn read_snapshot(
    path: &Path,
    provider: &str,
    symbol: &str,
    timeframe: &str,
) -> Result<Option<Value>> {
    if !path.is_file() {
        return Ok(None);
    }
    let db = read_only(path)?;
    let version = schema(&db)?;
    if version != 2 {
        return Err(StoreError::UnsupportedSchema {
            version,
            backup_required: false,
        });
    }
    read_value(
        &db,
        "SELECT value FROM entries WHERE key=?",
        &snapshot_key(provider, symbol, timeframe),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicationStamp {
    pub identity: u64,
    pub total_changes: u64,
    pub data_version: i64,
}

pub struct MarketStore {
    db: Mutex<Connection>,
    identity: u64,
}
impl MarketStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let version = schema(&db)?;
        if ![0, 1, 2].contains(&version) {
            return Err(StoreError::UnsupportedSchema {
                version,
                backup_required: true,
            });
        }
        if version == 1 {
            backup_schema_one(&db, path)?;
        }
        db.pragma_update(None, "journal_mode", "WAL")?;
        let tx = db.transaction()?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS entries (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS revisions (key TEXT, revision TEXT, value TEXT NOT NULL, PRIMARY KEY(key,revision));
CREATE TABLE IF NOT EXISTS pattern_results (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pattern_snapshots (id TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pattern_events (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT UNIQUE NOT NULL, symbol TEXT NOT NULL, value TEXT NOT NULL);
PRAGMA user_version=2;")?;
        tx.commit()?;
        Ok(Self {
            db: Mutex::new(db),
            identity: IDENTITIES.fetch_add(1, Ordering::Relaxed),
        })
    }
    fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|_| StoreError::LockPoisoned)
    }
    /// 읽기·대조·게시를 하나의 잠금과 트랜잭션으로 묶을 때 사용한다.
    pub fn transaction<T>(&self, run: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut db = self.lock()?;
        let tx = db.transaction()?;
        let out = run(&tx)?;
        tx.commit()?;
        Ok(out)
    }
    pub fn publication_stamp(&self) -> Result<PublicationStamp> {
        let db = self.lock()?;
        Ok(PublicationStamp {
            identity: self.identity,
            total_changes: db.total_changes(),
            data_version: db.query_row("PRAGMA data_version", [], |r| r.get(0))?,
        })
    }
    pub fn get(&self, key: &str) -> Result<Option<Value>> {
        read_value(&*self.lock()?, "SELECT value FROM entries WHERE key=?", key)
    }
    pub fn put(&self, key: &str, value: &Value) -> Result<()> {
        let body = dumps(value, Layout::Body)?;
        self.transaction(|tx| {
            tx.execute("INSERT OR REPLACE INTO entries VALUES (?,?)", params![key, body])?;
            let rev = value.get("dataRevision").ok_or(StoreError::InvalidInput("dataRevision-required"))?;
            tx.execute("INSERT OR REPLACE INTO revisions VALUES (?,?,?)", params![key, sql_value(rev)?, body])?;
            tx.execute("DELETE FROM revisions WHERE key=? AND rowid NOT IN (SELECT rowid FROM revisions WHERE key=? ORDER BY rowid DESC LIMIT 10)", params![key, key])?;
            Ok(())
        })
    }
    pub fn pattern_result(&self, key: &str) -> Result<Option<Value>> {
        read_value(
            &*self.lock()?,
            "SELECT value FROM pattern_results WHERE key=?",
            key,
        )
    }
    /// 중복 사건은 보존된 사건으로 pairs와 result.events를 되돌린다.
    pub fn pattern_publish(
        &self,
        key: &str,
        result: &mut Value,
        pairs: &mut [(Value, Value)],
    ) -> Result<()> {
        self.transaction(|tx| pattern_publish(tx, key, result, pairs))
    }
    pub fn pattern_events(
        &self,
        symbol: Option<&str>,
        cursor: i64,
        limit: i64,
        with_symbol: bool,
    ) -> Result<Vec<Value>> {
        let db = self.lock()?;
        let mut stmt = db.prepare("SELECT seq,symbol,value FROM pattern_events WHERE seq>?1 AND (?2 IS NULL OR symbol=?2) ORDER BY seq LIMIT ?3")?;
        let rows = stmt.query_map(
            params![cursor, symbol.filter(|s| !s.is_empty()), limit],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (seq, symbol, body) = row?;
            let mut v: Value = serde_json::from_str(&body)?;
            object(&mut v)?.insert("cursor".into(), seq.into());
            if with_symbol {
                object(&mut v)?.insert("symbol".into(), symbol.into());
            }
            Ok(v)
        })
        .collect()
    }
    pub fn pattern_recent(
        &self,
        symbol: &str,
        limit: i64,
        rule: Option<&str>,
        reference: Option<&Value>,
    ) -> Result<Vec<Value>> {
        let db = self.lock()?;
        let first = "COALESCE(json_extract(value,'$.poleStartTime'),json_extract(value,'$.structureStartTime'),json_extract(value,'$.adjustmentStartTime'),json_extract(value,'$.anchorTime'),json_extract(value,'$.confirmedBarTime'),json_extract(value,'$.barTime'))";
        let event = format!("COALESCE(json_extract(value,'$.confirmedBarTime'),json_extract(value,'$.barTime'),{first})");
        let mut query = "SELECT seq,value FROM pattern_events WHERE symbol=?".to_owned();
        let mut args = vec![rusqlite::types::Value::Text(symbol.into())];
        if let Some(rule) = rule.filter(|s| !s.is_empty()) {
            query.push_str(" AND json_extract(value,'$.ruleVersion')=?");
            args.push(rule.to_owned().into());
        }
        if let Some(reference) = reference.filter(|v| match v {
            Value::Null => false,
            Value::Bool(v) => *v,
            Value::Number(v) => v.as_f64().is_some_and(|n| n != 0.0),
            Value::String(v) => !v.is_empty(),
            Value::Array(v) => !v.is_empty(),
            Value::Object(v) => !v.is_empty(),
        }) {
            let begin = pattern_window_start(reference)?;
            query.push_str(&format!(
                " AND {first}>=? AND {first}<={event} AND {event} BETWEEN ? AND ?"
            ));
            args.extend([
                sql_value(&begin)?,
                sql_value(&begin)?,
                sql_value(reference)?,
            ]);
        }
        query.push_str(" ORDER BY seq DESC LIMIT ?");
        args.push(limit.into());
        let mut stmt = db.prepare(&query)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.map(|r| {
            let (seq, body) = r?;
            let mut v: Value = serde_json::from_str(&body)?;
            object(&mut v)?.insert("cursor".into(), seq.into());
            Ok(v)
        })
        .collect()
    }
    pub fn pattern_event(&self, id: &str) -> Result<Option<Value>> {
        read_value(
            &*self.lock()?,
            "SELECT value FROM pattern_events WHERE id=?",
            id,
        )
    }
    pub fn pattern_snapshot(&self, id: &str) -> Result<Option<Value>> {
        read_value(
            &*self.lock()?,
            "SELECT value FROM pattern_snapshots WHERE id=?",
            id,
        )
    }
    pub fn pattern_latest_date(&self, symbol: &str, timeframe: &str) -> Result<Option<Value>> {
        let db = self.lock()?;
        let value = db.query_row("SELECT max(json_extract(value,'$.timeline[#-1].barTime')) FROM pattern_results WHERE json_extract(value,'$.symbol')=? AND COALESCE(json_extract(value,'$.timeframe'),'D')=?", params![symbol, timeframe], |r| r.get::<_, rusqlite::types::Value>(0))?;
        match value {
            rusqlite::types::Value::Null => Ok(None),
            rusqlite::types::Value::Text(s) => Ok(Some(s.into())),
            rusqlite::types::Value::Integer(n) => Ok(Some(n.into())),
            rusqlite::types::Value::Real(n) => Ok(Some(Value::from(n))),
            _ => Err(StoreError::InvalidInput("pattern-time-invalid")),
        }
    }
}
fn object(value: &mut Value) -> Result<&mut Map<String, Value>> {
    value
        .as_object_mut()
        .ok_or(StoreError::InvalidInput("object-required"))
}
fn required<'a>(value: &'a Value, field: &'static str) -> Result<&'a Value> {
    value.get(field).ok_or(StoreError::InvalidInput(field))
}
fn sql_value(v: &Value) -> Result<rusqlite::types::Value> {
    Ok(match v {
        Value::Null => rusqlite::types::Value::Null,
        Value::String(s) => s.clone().into(),
        Value::Bool(b) => i64::from(*b).into(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.into()
            } else if n.as_str().contains(['.', 'e', 'E']) {
                n.as_f64()
                    .filter(|f| f.is_finite())
                    .ok_or(StoreError::InvalidInput("sqlite-number-invalid"))?
                    .into()
            } else {
                // Python sqlite3는 정수 바인딩이 i64를 넘으면 REAL로 바꾸지 않고 실패한다.
                return Err(StoreError::InvalidInput("sqlite-integer-overflow"));
            }
        }
        _ => return Err(StoreError::InvalidInput("sqlite-scalar-required")),
    })
}
pub fn pattern_publish(
    tx: &Transaction<'_>,
    key: &str,
    result: &mut Value,
    pairs: &mut [(Value, Value)],
) -> Result<()> {
    for (event, snapshot) in pairs {
        let id = sql_value(required(event, "eventId")?)?;
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO pattern_events(id,symbol,value) VALUES (?,?,?)",
            params![
                id,
                sql_value(required(result, "symbol")?)?,
                dumps(event, Layout::Body)?
            ],
        )?;
        if inserted != 0 {
            tx.execute(
                "INSERT INTO pattern_snapshots VALUES (?,?)",
                params![
                    sql_value(required(snapshot, "snapshotId")?)?,
                    dumps(snapshot, Layout::Body)?
                ],
            )?;
        } else {
            let stored: String =
                tx.query_row("SELECT value FROM pattern_events WHERE id=?", [id], |r| {
                    r.get(0)
                })?;
            let retained: Value = serde_json::from_str(&stored)?;
            if let Some(events) = result.get_mut("events").and_then(Value::as_array_mut) {
                for item in events {
                    if item.get("eventId") == event.get("eventId") {
                        *item = retained.clone();
                    }
                }
            }
            *event = retained;
        }
    }
    tx.execute(
        "INSERT OR REPLACE INTO pattern_results VALUES (?,?)",
        params![key, dumps(result, Layout::Body)?],
    )?;
    Ok(())
}
fn backup_schema_one(db: &Connection, path: &Path) -> Result<()> {
    let mut counter = 0u64;
    let backup = loop {
        let mut target = path.as_os_str().to_os_string();
        if counter == 0 {
            target.push(".schema1.bak");
        } else {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| StoreError::InvalidInput("system-time-invalid"))?
                .as_nanos();
            target.push(format!(".schema1.{nanos}-{counter}.bak"));
        }
        let target = PathBuf::from(target);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(_) => break target,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => counter += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let mut target = Connection::open(backup)?;
    let backup = rusqlite::backup::Backup::new(db, &mut target)?;
    backup.run_to_completion(100, Duration::from_millis(10), None)?;
    Ok(())
}

/// UTC 시각을 유지하면서 달력 세 달을 빼고 월말을 보정한다.
pub fn pattern_window_start(reference: &Value) -> Result<Value> {
    if let Some(seconds) = reference
        .as_i64()
        .filter(|_| reference.is_i64() || reference.is_u64())
    {
        let stamp = Utc
            .timestamp_opt(seconds, 0)
            .single()
            .filter(|t| (1..=9999).contains(&t.year()))
            .ok_or(StoreError::InvalidInput("pattern-reference-invalid"))?;
        let begin = stamp
            .checked_sub_months(Months::new(3))
            .filter(|s| s.year() >= 1 && s.year() <= 9999)
            .ok_or(StoreError::InvalidInput("pattern-reference-invalid"))?;
        return Ok(begin.timestamp().into());
    }
    let source = reference
        .as_str()
        .ok_or(StoreError::InvalidInput("pattern-reference-invalid"))?;
    let date =
        source_time::date(source).ok_or(StoreError::InvalidInput("pattern-reference-invalid"))?;
    let date = date
        .checked_sub_months(Months::new(3))
        .filter(|d| d.year() >= 1 && d.year() <= 9999)
        .ok_or(StoreError::InvalidInput("pattern-reference-invalid"))?;
    Ok(date.format("%Y-%m-%d").to_string().into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotStamp {
    Absent {
        version: &'static str,
        path: PathBuf,
    },
    Disk {
        version: &'static str,
        identity: u64,
        data_version: i64,
    },
}
#[derive(Debug, PartialEq, Eq)]
struct FileIdentity {
    path: PathBuf,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}
fn file_identity(path: &Path, metadata: &fs::Metadata) -> FileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileIdentity {
            path: path.into(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        FileIdentity {
            path: path.into(),
            created: metadata.created().ok(),
        }
    }
}
/// 같은 읽기 연결을 유지해야 data_version 비교가 의미를 갖는다.
#[derive(Default)]
pub struct SnapshotReader {
    reader: Option<(FileIdentity, Connection, u64)>,
}
impl SnapshotReader {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn close(&mut self) {
        self.reader = None;
    }
    pub fn snapshot_stamp(&mut self, path: &Path) -> Result<SnapshotStamp> {
        let metadata = match fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.close();
                return Ok(SnapshotStamp::Absent {
                    version: CALCULATION_VERSION,
                    path: path.into(),
                });
            }
            Err(e) => return Err(e.into()),
        };
        let identity = file_identity(path, &metadata);
        if self
            .reader
            .as_ref()
            .is_none_or(|(old, _, _)| *old != identity)
        {
            self.close();
            self.reader = Some((
                identity,
                read_only(path)?,
                IDENTITIES.fetch_add(1, Ordering::Relaxed),
            ));
        }
        let (_, db, id) = self
            .reader
            .as_ref()
            .ok_or(StoreError::InvalidInput("snapshot-reader-missing"))?;
        Ok(SnapshotStamp::Disk {
            version: CALCULATION_VERSION,
            identity: *id,
            data_version: db.query_row("PRAGMA data_version", [], |r| r.get(0))?,
        })
    }
}

/// Python json.dumps(sort_keys=True,separators=(',',':'),ensure_ascii=True)의 지문.
pub fn revision(value: &Value) -> Result<String> {
    let text = dumps(value, Layout::Revision)?;
    Ok(format!("{:x}", Sha256::digest(text.as_bytes())))
}
