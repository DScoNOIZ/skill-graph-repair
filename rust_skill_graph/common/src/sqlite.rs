//! Minimal zero-deps FFI wrapper around the system libsqlite3.
//! Replaces rusqlite for the handful of queries the skill-graph binaries run.
//! Only std + the OS library (libsqlite3.so) are used — no crates.

use crate::SkillGraphError;
use std::ffi::{c_char, c_int, CStr, CString};
use std::path::Path;

#[repr(C)]
struct Sqlite3;
type Db = *mut Sqlite3;
type Stmt = *mut std::ffi::c_void;

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_INTEGER: c_int = 1;
const SQLITE_TEXT: c_int = 3;
const SQLITE_NULL: c_int = 5;
/// SQLite's magic "make a copy now" destructor value (-1 as a function pointer).
const SQLITE_TRANSIENT: *const std::ffi::c_void = -1isize as *const _;

#[link(name = "sqlite3")]
extern "C" {
    fn sqlite3_open(filename: *const c_char, pp_db: *mut Db) -> c_int;
    fn sqlite3_close(db: Db) -> c_int;
    fn sqlite3_errmsg(db: Db) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: Db,
        sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut Stmt,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: Stmt,
        idx: c_int,
        val: *const c_char,
        len: c_int,
        dtor: *const std::ffi::c_void,
    ) -> c_int;
    fn sqlite3_bind_int64(stmt: Stmt, idx: c_int, val: i64) -> c_int;
    fn sqlite3_bind_null(stmt: Stmt, idx: c_int) -> c_int;
    fn sqlite3_step(stmt: Stmt) -> c_int;
    fn sqlite3_column_count(stmt: Stmt) -> c_int;
    fn sqlite3_column_type(stmt: Stmt, col: c_int) -> c_int;
    fn sqlite3_column_text(stmt: Stmt, col: c_int) -> *const std::ffi::c_uchar;
    fn sqlite3_column_int64(stmt: Stmt, col: c_int) -> i64;
    fn sqlite3_finalize(stmt: Stmt) -> c_int;
}

/// A single SQLite value for both binding parameters and reading columns.
#[derive(Debug, Clone)]
pub enum SqliteValue {
    Null,
    Text(String),
    Int(i64),
}

impl SqliteValue {
    pub fn as_i64(&self) -> i64 {
        match self {
            SqliteValue::Int(v) => *v,
            _ => 0,
        }
    }
    pub fn as_u64(&self) -> u64 {
        self.as_i64().max(0) as u64
    }
    pub fn as_str(&self) -> &str {
        match self {
            SqliteValue::Text(s) => s,
            _ => "",
        }
    }
}

/// A live SQLite connection. Closes the underlying handle on drop.
pub struct SqliteDb {
    db: Db,
}

impl SqliteDb {
    /// Open (creating if missing) a database, mirroring rusqlite's
    /// `Connection::open`. Fails if the parent directory does not exist
    /// (SQLITE_CANTOPEN), so callers must ensure directories exist first.
    pub fn open(path: &Path) -> Result<Self, SkillGraphError> {
        let os = path.as_os_str().to_str().unwrap_or("");
        let cpath = CString::new(os.as_bytes())
            .map_err(|_| SkillGraphError::Sqlite("path contains NUL byte".to_string()))?;
        let mut db: Db = std::ptr::null_mut();
        let rc = unsafe { sqlite3_open(cpath.as_ptr(), &mut db) };
        if rc != SQLITE_OK {
            let msg = unsafe { errmsg(db) };
            if !db.is_null() {
                unsafe { sqlite3_close(db) };
            }
            return Err(SkillGraphError::Sqlite(format!(
                "open {:?}: {}",
                path.display(),
                msg
            )));
        }
        Ok(SqliteDb { db })
    }

    /// Execute a statement with no bound parameters (DDL / no-arg SQL).
    pub fn execute(&self, sql: &str) -> Result<(), SkillGraphError> {
        self.exec(sql, &[])
    }

    /// Execute a statement with bound parameters.
    pub fn execute_params(&self, sql: &str, params: &[SqliteValue]) -> Result<(), SkillGraphError> {
        self.exec(sql, params)
    }

    /// Run a query and collect all rows as typed values.
    pub fn query(&self, sql: &str, params: &[SqliteValue]) -> Result<Vec<Vec<SqliteValue>>, SkillGraphError> {
        let stmt = self.prepare(sql)?;
        if let Err(e) = self.bind_all(stmt, params) {
            unsafe { sqlite3_finalize(stmt) };
            return Err(e);
        }
        let ncols = unsafe { sqlite3_column_count(stmt) };
        let mut rows = Vec::new();
        loop {
            let rc = unsafe { sqlite3_step(stmt) };
            if rc == SQLITE_ROW {
                let mut row = Vec::with_capacity(ncols as usize);
                for col in 0..ncols {
                    row.push(unsafe { read_col(stmt, col) });
                }
                rows.push(row);
            } else if rc == SQLITE_DONE {
                break;
            } else {
                let msg = self.errmsg();
                unsafe { sqlite3_finalize(stmt) };
                return Err(SkillGraphError::Sqlite(msg));
            }
        }
        unsafe { sqlite3_finalize(stmt) };
        Ok(rows)
    }

    fn exec(&self, sql: &str, params: &[SqliteValue]) -> Result<(), SkillGraphError> {
        let stmt = self.prepare(sql)?;
        if let Err(e) = self.bind_all(stmt, params) {
            unsafe { sqlite3_finalize(stmt) };
            return Err(e);
        }
        let rc = unsafe { sqlite3_step(stmt) };
        unsafe { sqlite3_finalize(stmt) };
        if rc != SQLITE_DONE && rc != SQLITE_ROW {
            return Err(SkillGraphError::Sqlite(self.errmsg()));
        }
        Ok(())
    }

    fn prepare(&self, sql: &str) -> Result<Stmt, SkillGraphError> {
        let csql = CString::new(sql.as_bytes())
            .map_err(|_| SkillGraphError::Sqlite("SQL contains NUL byte".to_string()))?;
        let mut stmt: *mut std::ffi::c_void = std::ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(self.db, csql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
        };
        if rc != SQLITE_OK {
            let msg = self.errmsg();
            if !stmt.is_null() {
                unsafe { sqlite3_finalize(stmt) };
            }
            return Err(SkillGraphError::Sqlite(format!("prepare: {msg}")));
        }
        Ok(stmt)
    }

    fn bind_all(&self, stmt: Stmt, params: &[SqliteValue]) -> Result<(), SkillGraphError> {
        for (i, p) in params.iter().enumerate() {
            let idx = (i + 1) as c_int;
            let rc = match p {
                SqliteValue::Text(s) => {
                    let c = CString::new(s.as_bytes()).map_err(|_| {
                        SkillGraphError::Sqlite("parameter contains NUL byte".to_string())
                    })?;
                    unsafe {
                        sqlite3_bind_text(stmt, idx, c.as_ptr(), s.len() as c_int, SQLITE_TRANSIENT)
                    }
                }
                SqliteValue::Int(v) => unsafe { sqlite3_bind_int64(stmt, idx, *v) },
                SqliteValue::Null => unsafe { sqlite3_bind_null(stmt, idx) },
            };
            if rc != SQLITE_OK {
                return Err(SkillGraphError::Sqlite(self.errmsg()));
            }
        }
        Ok(())
    }

    fn errmsg(&self) -> String {
        unsafe { errmsg(self.db) }
    }
}

impl Drop for SqliteDb {
    fn drop(&mut self) {
        unsafe { sqlite3_close(self.db) };
    }
}

unsafe fn errmsg(db: Db) -> String {
    let p = sqlite3_errmsg(db);
    if p.is_null() {
        return "unknown sqlite error".to_string();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

unsafe fn read_col(stmt: Stmt, col: c_int) -> SqliteValue {
    match sqlite3_column_type(stmt, col) {
        SQLITE_INTEGER => SqliteValue::Int(sqlite3_column_int64(stmt, col)),
        SQLITE_TEXT => {
            let p = sqlite3_column_text(stmt, col);
            if p.is_null() {
                SqliteValue::Null
            } else {
                SqliteValue::Text(CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned())
            }
        }
        _ => SqliteValue::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("sg_json_{tag}_{}_{}.db", std::process::id(), nanos))
    }

    #[test]
    fn create_insert_query() {
        let path = temp_path("create_insert");
        let _ = std::fs::remove_file(&path);
        let db = SqliteDb::open(&path).unwrap();
        db.execute("CREATE TABLE t (id INTEGER, name TEXT)").unwrap();
        db.execute_params(
            "INSERT INTO t VALUES (?1, ?2)",
            &[SqliteValue::Int(7), SqliteValue::Text("hello".into())],
        )
        .unwrap();
        let rows = db
            .query("SELECT name, id FROM t WHERE id >= ?1", &[SqliteValue::Int(0)])
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0].as_str(), "hello");
        assert_eq!(rows[0][1].as_i64(), 7);
        drop(db);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn open_missing_parent_fails() {
        let path = std::env::temp_dir().join("sg_no_such_dir_xyz/skill.db");
        assert!(SqliteDb::open(&path).is_err());
    }
}