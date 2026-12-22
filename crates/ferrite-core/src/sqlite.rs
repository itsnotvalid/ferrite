// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;

#[repr(C)]
pub struct sqlite3 {
    _private: [u8; 0],
}

#[repr(C)]
pub struct sqlite3_stmt {
    _private: [u8; 0],
}

type SqliteDestructor = *const c_void;

fn sqlite_transient() -> SqliteDestructor {
    // SQLITE_TRANSIENT == ((sqlite3_destructor_type)-1), instructing SQLite to copy buffer immediately.
    (-1isize) as *const c_void
}

#[cfg_attr(target_os = "windows", link(name = "winsqlite3"))]
#[cfg_attr(
    all(not(target_os = "windows"), not(target_os = "android")),
    link(name = "sqlite3")
)]
extern "C" {
    fn sqlite3_open(filename: *const c_char, pp_db: *mut *mut sqlite3) -> c_int;
    fn sqlite3_close(db: *mut sqlite3) -> c_int;
    fn sqlite3_busy_timeout(db: *mut sqlite3, ms: c_int) -> c_int;
    fn sqlite3_errmsg(db: *mut sqlite3) -> *const c_char;
    fn sqlite3_exec(
        db: *mut sqlite3,
        sql: *const c_char,
        callback: Option<
            unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int,
        >,
        arg: *mut c_void,
        errmsg: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_free(ptr: *mut c_void);
    fn sqlite3_last_insert_rowid(db: *mut sqlite3) -> i64;
    fn sqlite3_changes(db: *mut sqlite3) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut sqlite3,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut sqlite3_stmt,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_reset(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_clear_bindings(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_finalize(stmt: *mut sqlite3_stmt) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut sqlite3_stmt, idx: c_int, val: i64) -> c_int;
    fn sqlite3_bind_null(stmt: *mut sqlite3_stmt, idx: c_int) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut sqlite3_stmt,
        idx: c_int,
        val: *const c_char,
        n_bytes: c_int,
        destructor: SqliteDestructor,
    ) -> c_int;
    fn sqlite3_column_int64(stmt: *mut sqlite3_stmt, col: c_int) -> i64;
    fn sqlite3_column_text(stmt: *mut sqlite3_stmt, col: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut sqlite3_stmt, col: c_int) -> c_int;
    fn sqlite3_column_type(stmt: *mut sqlite3_stmt, col: c_int) -> c_int;
}

const SQLITE_NULL: c_int = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteError {
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for SqliteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SQLite error ({}): {}", self.code, self.message)
    }
}

impl std::error::Error for SqliteError {}

pub type Result<T> = std::result::Result<T, SqliteError>;

pub struct Connection {
    raw: *mut sqlite3,
}

// Connection uses serialized or per-handle mutexes in standard OS builds and is not shared across threads unsynchronized.
unsafe impl Send for Connection {}

impl Connection {
    pub fn open(path: &Path) -> Result<Self> {
        let path_str = path.to_str().ok_or_else(|| SqliteError {
            code: -1,
            message: "Invalid UTF-8 database path".to_string(),
        })?;
        Self::open_raw(path_str)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::open_raw(":memory:")
    }

    fn open_raw(spec: &str) -> Result<Self> {
        let c_path = CString::new(spec).map_err(|_| SqliteError {
            code: -1,
            message: "Path contains interior NUL byte".to_string(),
        })?;
        let mut db: *mut sqlite3 = ptr::null_mut();
        let rc = unsafe { sqlite3_open(c_path.as_ptr(), &mut db) };
        if rc != SQLITE_OK {
            let msg = if db.is_null() {
                "Out of memory opening SQLite connection".to_string()
            } else {
                let s = unsafe { Self::errmsg_from_ptr(db) };
                unsafe { sqlite3_close(db) };
                s
            };
            return Err(SqliteError {
                code: rc,
                message: msg,
            });
        }
        unsafe { sqlite3_busy_timeout(db, 5000); }
        let conn = Self { raw: db };
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;",
        )?;
        Ok(conn)
    }

    unsafe fn errmsg_from_ptr(db: *mut sqlite3) -> String {
        let ptr = sqlite3_errmsg(db);
        if ptr.is_null() {
            "Unknown SQLite error".to_string()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }

    fn last_error(&self, code: c_int) -> SqliteError {
        let message = unsafe { Self::errmsg_from_ptr(self.raw) };
        SqliteError { code, message }
    }

    pub fn execute_batch(&self, sql: &str) -> Result<()> {
        let c_sql = CString::new(sql).map_err(|_| SqliteError {
            code: -1,
            message: "SQL contains interior NUL byte".to_string(),
        })?;
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe {
            sqlite3_exec(
                self.raw,
                c_sql.as_ptr(),
                None,
                ptr::null_mut(),
                &mut err_ptr,
            )
        };
        if rc != SQLITE_OK {
            let message = if !err_ptr.is_null() {
                let s = unsafe { CStr::from_ptr(err_ptr).to_string_lossy().into_owned() };
                unsafe { sqlite3_free(err_ptr as *mut c_void) };
                s
            } else {
                unsafe { Self::errmsg_from_ptr(self.raw) }
            };
            return Err(SqliteError { code: rc, message });
        }
        Ok(())
    }

    pub fn prepare<'a>(&'a self, sql: &str) -> Result<Statement<'a>> {
        let mut stmt: *mut sqlite3_stmt = ptr::null_mut();
        let len = i32::try_from(sql.len()).map_err(|_| SqliteError {
            code: -1,
            message: "SQL statement too large".to_string(),
        })?;
        let rc = unsafe {
            sqlite3_prepare_v2(
                self.raw,
                sql.as_ptr() as *const c_char,
                len,
                &mut stmt,
                ptr::null_mut(),
            )
        };
        if rc != SQLITE_OK {
            return Err(self.last_error(rc));
        }
        Ok(Statement { conn: self, stmt })
    }

    pub fn last_insert_rowid(&self) -> i64 {
        unsafe { sqlite3_last_insert_rowid(self.raw) }
    }

    pub fn changes(&self) -> i32 {
        unsafe { sqlite3_changes(self.raw) }
    }

    pub fn transaction<'a>(&'a mut self) -> Result<Transaction<'a>> {
        self.execute_batch("BEGIN IMMEDIATE;")?;
        Ok(Transaction {
            conn: self,
            committed: false,
        })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                sqlite3_close(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

pub struct Transaction<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl<'a> Transaction<'a> {
    pub fn conn(&self) -> &'a Connection {
        self.conn
    }

    pub fn commit(mut self) -> Result<()> {
        self.conn.execute_batch("COMMIT;")?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK;");
        }
    }
}

pub struct Statement<'a> {
    conn: &'a Connection,
    stmt: *mut sqlite3_stmt,
}

impl<'a> Statement<'a> {
    pub fn reset(&mut self) -> Result<()> {
        let rc = unsafe { sqlite3_reset(self.stmt) };
        if rc != SQLITE_OK {
            return Err(self.conn.last_error(rc));
        }
        let rc2 = unsafe { sqlite3_clear_bindings(self.stmt) };
        if rc2 != SQLITE_OK {
            return Err(self.conn.last_error(rc2));
        }
        Ok(())
    }

    pub fn bind_int64(&mut self, idx: i32, val: i64) -> Result<()> {
        let rc = unsafe { sqlite3_bind_int64(self.stmt, idx, val) };
        if rc != SQLITE_OK {
            return Err(self.conn.last_error(rc));
        }
        Ok(())
    }

    pub fn bind_text(&mut self, idx: i32, val: &str) -> Result<()> {
        let len = i32::try_from(val.len()).map_err(|_| SqliteError {
            code: -1,
            message: "Bound text exceeds i32::MAX".to_string(),
        })?;
        let rc = unsafe {
            sqlite3_bind_text(
                self.stmt,
                idx,
                val.as_ptr() as *const c_char,
                len,
                sqlite_transient(),
            )
        };
        if rc != SQLITE_OK {
            return Err(self.conn.last_error(rc));
        }
        Ok(())
    }

    pub fn bind_opt_text(&mut self, idx: i32, val: Option<&str>) -> Result<()> {
        match val {
            Some(s) if !s.is_empty() => self.bind_text(idx, s),
            _ => {
                let rc = unsafe { sqlite3_bind_null(self.stmt, idx) };
                if rc != SQLITE_OK {
                    return Err(self.conn.last_error(rc));
                }
                Ok(())
            }
        }
    }

    /// Advances the statement by one row. Returns `Ok(true)` if a row is ready, `Ok(false)` on `SQLITE_DONE`.
    pub fn step(&mut self) -> Result<bool> {
        let rc = unsafe { sqlite3_step(self.stmt) };
        match rc {
            SQLITE_ROW => Ok(true),
            SQLITE_DONE => Ok(false),
            other => Err(self.conn.last_error(other)),
        }
    }

    pub fn column_is_null(&self, col: i32) -> bool {
        unsafe { sqlite3_column_type(self.stmt, col) == SQLITE_NULL }
    }

    pub fn column_int64(&self, col: i32) -> i64 {
        unsafe { sqlite3_column_int64(self.stmt, col) }
    }

    pub fn column_text(&self, col: i32) -> String {
        self.column_opt_text(col).unwrap_or_default()
    }

    pub fn column_opt_text(&self, col: i32) -> Option<String> {
        unsafe {
            if sqlite3_column_type(self.stmt, col) == SQLITE_NULL {
                return None;
            }
            let ptr = sqlite3_column_text(self.stmt, col);
            if ptr.is_null() {
                return None;
            }
            let len = sqlite3_column_bytes(self.stmt, col);
            if len <= 0 {
                return Some(String::new());
            }
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            Some(String::from_utf8_lossy(slice).into_owned())
        }
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        if !self.stmt.is_null() {
            unsafe {
                sqlite3_finalize(self.stmt);
            }
            self.stmt = ptr::null_mut();
        }
    }
}
