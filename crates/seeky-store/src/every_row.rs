//! Every row of the index, for a test of another crate that has to see that
//! nothing changed. Only this crate opens the database (SPEC-0001-R13), and only
//! the feature `every-row` has this in it.

use crate::Result;
use crate::error::sqlite_to_store_error;
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;
use std::path::Path;

/// What [`every_row`] read.
#[derive(Debug)]
pub struct EveryRow {
    /// For each table by its name, its rows in a fixed order: the path of the
    /// file that the row belongs to, when it belongs to one, and its values.
    pub tables: BTreeMap<String, Vec<(Option<String>, String)>>,
    /// How many transactions have written to the store.
    pub writes: i64,
}

/// Read every table of the index in `data_dir`, without changing it.
///
/// The shadow tables of a full-text table are left out. So are two values that
/// every write counts up, also the write of a setting: `store_meta.commit_seq`,
/// given as [`EveryRow::writes`], and `index_instances.applied_through`.
///
/// # Errors
///
/// Typed store errors only.
#[doc(hidden)]
pub fn every_row(data_dir: &Path) -> Result<EveryRow> {
    let database = data_dir.join("seeky.db");
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_to_store_error)?;
    read(&connection).map_err(sqlite_to_store_error)
}

fn read(connection: &Connection) -> rusqlite::Result<EveryRow> {
    let names: Vec<(String, bool)> = connection
        .prepare(
            "SELECT name, sql LIKE 'CREATE VIRTUAL%' FROM sqlite_master
              WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let shadow = |name: &str| {
        names.iter().any(|(table, full_text)| {
            *full_text
                && name
                    .strip_prefix(table.as_str())
                    .is_some_and(|rest| rest.starts_with('_'))
        })
    };
    let mut tables = BTreeMap::new();
    for (table, full_text) in names.iter().filter(|(name, _)| !shadow(name)) {
        tables.insert(table.clone(), rows(connection, table, *full_text)?);
    }
    let writes = connection.query_row(
        "SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = 'commit_seq'",
        [],
        |row| row.get(0),
    )?;
    Ok(EveryRow { tables, writes })
}

fn rows(
    connection: &Connection,
    table: &str,
    full_text: bool,
) -> rusqlite::Result<Vec<(Option<String>, String)>> {
    // A full-text table keeps no text; its rows are the passages that it has.
    let columns = if full_text { "t.rowid" } else { "t.*" };
    let without = if table == "store_meta" {
        " WHERE t.key <> 'commit_seq'"
    } else {
        ""
    };
    let mut statement = connection.prepare(&format!(
        "SELECT {}, {columns} FROM {table} t{without}",
        owner(table, full_text)
    ))?;
    let compared: Vec<usize> = statement
        .column_names()
        .enumerate()
        .skip(1)
        .filter(|(_, name)| *name != "applied_through")
        .map(|(index, _)| index)
        .collect();
    let mut rows = statement
        .query_map([], |row| {
            let values = compared
                .iter()
                .map(|index| row.get::<_, Value>(*index))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((row.get(0)?, format!("{values:?}")))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.sort();
    Ok(rows)
}

/// The path of the file of a row, as an SQL expression over the row `t`.
fn owner(table: &str, full_text: bool) -> String {
    let of_passage = |condition: &str| {
        format!(
            "(SELECT f.rel_path FROM passages p JOIN files f ON f.id = p.file_id
               WHERE p.id = t.{condition})"
        )
    };
    match table {
        "files" | "jobs" => "t.rel_path".into(),
        "passages" | "ocr_files" | "ocr_pages" | "file_coverage" | "file_semantic" => {
            "(SELECT rel_path FROM files f WHERE f.id = t.file_id)".into()
        }
        "vector_entries" | "index_outbox" => of_passage("unit_id AND t.unit_kind = 'passage'"),
        _ if full_text => of_passage("rowid"),
        _ => "NULL".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Store, StoreConfig, VolumeDiskSpace, WriteCommand};
    use std::sync::Arc;

    #[test]
    fn a_row_that_changes_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_path_buf();
        let store = Store::open(
            StoreConfig::new(data.clone()),
            Arc::new(VolumeDiskSpace::new(data.clone())),
        )
        .unwrap();
        let before = every_row(&data).unwrap();
        store
            .writer()
            .submit(WriteCommand::Settings(vec![("key".into(), "value".into())]))
            .unwrap()
            .wait()
            .unwrap();
        let after = every_row(&data).unwrap();

        assert_ne!(after.tables["settings"], before.tables["settings"]);
        assert_eq!(after.tables["store_meta"], before.tables["store_meta"]);
        assert_eq!(after.writes, before.writes + 1);
        store.shutdown().unwrap();
    }
}
