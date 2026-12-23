//! The structural page check, without the FTS5 integrity method (ADR-0096).
//!
//! `PRAGMA quick_check` ends with the integrity method of every virtual table,
//! and the one of FTS5 reads the whole inverted index. On a connection without
//! virtual-table modules SQLite skips those tables and still checks every
//! B-tree, the shadow tables, the freelist, and unreferenced pages.
//!
//! This module holds one audited `unsafe` call (SPEC-0001 §5.3): the binding
//! crate has no safe wrapper for `sqlite3_drop_modules`.

use crate::error::sqlite_to_store_error;
use crate::{Result, StoreError};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// A read-only connection that knows no virtual-table module.
pub(crate) fn open(path: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_to_store_error)?;
    connection
        .execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")
        .map_err(sqlite_to_store_error)?;
    drop_modules(&connection)?;
    Ok(connection)
}

fn drop_modules(connection: &Connection) -> Result<()> {
    // SAFETY: the handle comes from a live `Connection` that this call borrows,
    // so it is open and stays open for the whole call. A null list means "keep
    // none" and is the documented form. SQLite takes the connection's own mutex,
    // and no virtual table of this connection has been used yet.
    #[allow(unsafe_code)]
    let code =
        unsafe { rusqlite::ffi::sqlite3_drop_modules(connection.handle(), std::ptr::null_mut()) };
    if code == rusqlite::ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(StoreError::Sqlite(code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0006-R61: damage inside the inverted index is not page damage. The
    // full check reports it, so the difference is the FTS5 method alone.
    #[test]
    fn page_check_skips_the_fts_integrity_method() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("seeky.db");
        let connection = Connection::open(&path).expect("database");
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE t USING fts5(text, content='', contentless_delete=1);
                 INSERT INTO t(rowid, text) VALUES (1, 'alpha beta'), (2, 'beta gamma');
                 UPDATE t_data SET block = zeroblob(length(block)) WHERE id > 10;",
            )
            .expect("a damaged inverted index");

        assert!(crate::quick_check(&connection).is_err(), "the full check");
        let checker = open(&path).expect("checker");
        crate::quick_check(&checker).expect("the pages are sound");
        assert!(
            checker.prepare("SELECT rowid FROM t").is_err(),
            "the checker cannot read a virtual table"
        );
    }
}
