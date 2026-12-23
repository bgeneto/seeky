//! Deleted rows and the merges of the full-text index (ADR-0098).
//!
//! FTS5 merges segments a little at each flush. How much it may write is
//! `(pages written + rows deleted) x levels`, in units of 64 pages: a deleted
//! row counts as a written page. A large delete therefore allows a merge of the
//! whole index in one commit, and it makes one due as well.
//!
//! [`LexicalDeletes`] keeps all but the first rows out of that count, by running
//! the deletes with `automerge` at 0 inside the transaction. The merge that is
//! left runs in steps ([`run_step`]) while the engine is idle.

use crate::error::sqlite_to_store_error;
use crate::{Result, Store, StoreInner, writer};
use rusqlite::{Connection, params};
use seeky_core::IndexKind;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

/// Deleted rows that FTS5 may count: one of its units of work.
const COUNTED_ROWS: u32 = 64;

/// The default of FTS5, which every commit leaves in place.
const AUTOMERGE: i64 = 4;

/// The rows that one transaction deleted from each full-text table.
///
/// Every delete and every insert of a row goes through here, except where a
/// whole table is emptied or dropped.
#[derive(Clone, Debug, Default)]
pub(crate) struct LexicalDeletes {
    tables: BTreeMap<i64, Run>,
}

/// Deletes since the last insert.
#[derive(Clone, Copy, Debug, Default)]
struct Run {
    rows: u32,
    uncounted: bool,
}

impl LexicalDeletes {
    /// Call before a row of `instance` is deleted.
    pub(crate) fn before_delete(&mut self, conn: &Connection, instance: i64) -> Result<()> {
        let run = self.tables.entry(instance).or_default();
        if run.uncounted {
            return Ok(());
        }
        run.rows += 1;
        if run.rows > COUNTED_ROWS {
            // FTS5 flushes before it changes a setting, so the rows so far are
            // counted, and none after them.
            configure(conn, instance, "automerge", 0)?;
            run.uncounted = true;
        }
        Ok(())
    }

    /// Call before a row of `instance` is inserted.
    pub(crate) fn before_insert(&mut self, conn: &Connection, instance: i64) -> Result<()> {
        match self.tables.get_mut(&instance) {
            Some(run) if run.uncounted => {
                configure(conn, instance, "automerge", AUTOMERGE)?;
                *run = Run::default();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Call before the commit: no transaction leaves a setting changed.
    pub(crate) fn before_commit(&mut self, conn: &Connection) -> Result<()> {
        let instances: Vec<i64> = self.tables.keys().copied().collect();
        for instance in instances {
            self.before_insert(conn, instance)?;
        }
        Ok(())
    }

    /// Whether the transaction deleted a row, so that a merge may be due.
    pub(crate) fn any(&self) -> bool {
        !self.tables.is_empty()
    }
}

impl Store {
    /// Whether [`crate::WriteCommand::MergeLexical`] may find something to do
    /// (SPEC-0006-R67): after an open and after rows were deleted, until a step
    /// finds nothing. `false` while a store check is owed or writes are paused.
    #[must_use]
    pub fn lexical_merge_due(&self) -> bool {
        self.inner.lexical_merge_due.load(Ordering::SeqCst) && possible(&self.inner)
    }
}

/// A damaged or unchecked index must not be rewritten (SPEC-0006-R61).
fn possible(inner: &StoreInner) -> bool {
    inner.checks.settled() && !inner.paused.load(Ordering::SeqCst)
}

/// One step for each live full-text table (SPEC-0006-R67).
pub(crate) fn run_step(inner: &StoreInner, conn: &Connection, pages: u32) -> Result<()> {
    if !possible(inner) {
        return Ok(());
    }
    if let Some(steps) = &inner.hooks.lexical_merge_steps {
        steps.fetch_add(1, Ordering::SeqCst);
    }
    let merged = merge_live_tables(conn, pages);
    if !matches!(merged, Ok(true)) {
        // Trying again cannot help after an error; the next delete or the next
        // open looks again.
        inner.lexical_merge_due.store(false, Ordering::SeqCst);
    }
    if let Err(error) = &merged {
        crate::checks::mark_if_damage(&inner.data_dir, error);
    }
    merged.map(|_| ())
}

fn merge_live_tables(conn: &Connection, pages: u32) -> Result<bool> {
    let mut merged = false;
    for instance in writer::live_instances(conn)? {
        if instance.kind == IndexKind::Lexical && instance.location == "sqlite" && !instance.invalid
        {
            merged |= merge_step(conn, instance.id, pages)?;
        }
    }
    Ok(merged)
}

/// Merge about `pages` pages of one table; `false` when nothing was due.
fn merge_step(conn: &Connection, instance: i64, pages: u32) -> Result<bool> {
    // FTS5 writes at least two rows when it merges and one when it does not.
    let before = conn.total_changes();
    configure(conn, instance, "merge", i64::from(pages))?;
    Ok(conn.total_changes() - before >= 2)
}

fn configure(conn: &Connection, instance: i64, command: &str, value: i64) -> Result<()> {
    let table = crate::lexical_table_name(instance);
    conn.prepare_cached(&format!(
        "INSERT INTO {table}({table}, rank) VALUES (?1, ?2)"
    ))
    .and_then(|mut statement| statement.execute(params![command, value]))
    .map(|_| ())
    .map_err(sqlite_to_store_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: i64 = 6_000;

    /// An index of two instances, each a few thousand pages in several
    /// segments. The pages are small, so one unit of work is a small share.
    fn index() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for instance in [1, 2] {
            let table = crate::lexical_table_name(instance);
            conn.execute_batch(&format!(
                "CREATE VIRTUAL TABLE {table} USING fts5(
                   text, content='', contentless_delete=1,
                   tokenize='unicode61 remove_diacritics 2');
                 INSERT INTO {table}({table}, rank) VALUES ('pgsz', 128);"
            ))
            .unwrap();
            for part in 0..3 {
                insert(&conn, instance, part * ROWS / 3 + 1..=(part + 1) * ROWS / 3);
            }
        }
        conn
    }

    fn insert(conn: &Connection, instance: i64, rows: std::ops::RangeInclusive<i64>) {
        let table = crate::lexical_table_name(instance);
        conn.execute_batch("BEGIN").unwrap();
        for row in rows {
            let words: Vec<String> = (0..12)
                .map(|n| format!("w{}", row * 31 * (n + 7) % 9_973))
                .collect();
            conn.execute(
                &format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)"),
                params![row, format!("common {}", words.join(" "))],
            )
            .unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
    }

    fn delete(
        conn: &Connection,
        deletes: &mut LexicalDeletes,
        instance: i64,
        rows: std::ops::RangeInclusive<i64>,
    ) {
        let table = crate::lexical_table_name(instance);
        for row in rows {
            deletes.before_delete(conn, instance).unwrap();
            conn.execute(&format!("DELETE FROM {table} WHERE rowid = ?1"), [row])
                .unwrap();
        }
    }

    fn pages(conn: &Connection, instance: i64) -> i64 {
        let table = crate::lexical_table_name(instance);
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}_data"), [], |row| {
            row.get(0)
        })
        .unwrap()
    }

    /// The stored settings that are not the defaults of FTS5.
    fn changed_settings(conn: &Connection, instance: i64) -> Vec<(String, i64)> {
        let table = crate::lexical_table_name(instance);
        conn.prepare(&format!(
            "SELECT k, v FROM {table}_config
             WHERE NOT (k = 'version' OR k = 'pgsz' OR (k = 'automerge' AND v = 4))"
        ))
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    fn matches(conn: &Connection, instance: i64, query: &str) -> Vec<(i64, String)> {
        let table = crate::lexical_table_name(instance);
        conn.prepare(&format!(
            "SELECT rowid, printf('%.9f', bm25({table})) FROM {table}
             WHERE {table} MATCH ?1 ORDER BY bm25({table}), rowid"
        ))
        .unwrap()
        .query_map([query], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    /// Index pages written while `body` runs. The pages of a segment that is
    /// done are dropped all at once, which is not counted.
    fn written(conn: &mut Connection, body: impl FnOnce(&Connection)) -> u64 {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU64, Ordering};
        let count = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&count);
        conn.update_hook(Some(move |action, _: &str, table: &str, _| {
            if table.ends_with("_data") && action == rusqlite::hooks::Action::SQLITE_INSERT {
                seen.fetch_add(1, Ordering::Relaxed);
            }
        }))
        .unwrap();
        body(conn);
        conn.update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>)
            .unwrap();
        count.load(Ordering::Relaxed)
    }

    /// Delete two thirds of the first instance, and return what the commit wrote.
    fn commit_of_a_large_delete(conn: &mut Connection, guarded: bool) -> u64 {
        let mut deletes = LexicalDeletes::default();
        conn.execute_batch("BEGIN").unwrap();
        if guarded {
            delete(conn, &mut deletes, 1, 1..=ROWS * 2 / 3);
            deletes.before_commit(conn).unwrap();
        } else {
            let table = crate::lexical_table_name(1);
            for row in 1..=ROWS * 2 / 3 {
                conn.execute(&format!("DELETE FROM {table} WHERE rowid = ?1"), [row])
                    .unwrap();
            }
        }
        written(conn, |conn| conn.execute_batch("COMMIT").unwrap())
    }

    #[test]
    fn large_delete_commits_without_merging() {
        // SPEC-0006-R66. The first index shows that a merge is due.
        let merged = commit_of_a_large_delete(&mut index(), false);
        let mut conn = index();
        let before = pages(&conn, 1);
        let guarded = commit_of_a_large_delete(&mut conn, true);

        assert!(merged > 1_000, "FTS5 alone wrote {merged} pages");
        assert!(guarded < 20, "the commit wrote {guarded} pages");
        assert!(pages(&conn, 1) >= before, "nothing was merged");
        assert!(matches(&conn, 1, "common").len() == usize::try_from(ROWS / 3).unwrap());
    }

    #[test]
    fn many_small_deletes_in_one_transaction_do_not_merge() {
        // SPEC-0006-R66: the count belongs to the transaction, not to a command.
        let mut conn = index();
        let mut deletes = LexicalDeletes::default();
        conn.execute_batch("BEGIN").unwrap();
        for command in 0..ROWS * 2 / 3 / 10 {
            conn.execute_batch("SAVEPOINT cmd").unwrap();
            let mut applied = deletes.clone();
            delete(&conn, &mut applied, 1, command * 10 + 1..=command * 10 + 10);
            conn.execute_batch("RELEASE cmd").unwrap();
            deletes = applied;
        }
        deletes.before_commit(&conn).unwrap();
        let wrote = written(&mut conn, |conn| conn.execute_batch("COMMIT").unwrap());
        assert!(wrote < 20, "the commit wrote {wrote} pages");
        assert!(changed_settings(&conn, 1).is_empty());
    }

    #[test]
    fn merge_setting_is_restored_after_each_transaction() {
        // SPEC-0006-R66: after a commit and after a rollback, in both tables.
        let conn = index();
        for end in ["COMMIT", "ROLLBACK"] {
            let mut deletes = LexicalDeletes::default();
            conn.execute_batch("BEGIN").unwrap();
            delete(&conn, &mut deletes, 1, 1..=200);
            delete(&conn, &mut deletes, 2, 1..=200);
            assert_eq!(changed_settings(&conn, 1), [("automerge".to_owned(), 0)]);
            assert_eq!(changed_settings(&conn, 2), [("automerge".to_owned(), 0)]);
            if end == "COMMIT" {
                deletes.before_commit(&conn).unwrap();
            }
            conn.execute_batch(end).unwrap();
            assert!(changed_settings(&conn, 1).is_empty(), "{end}");
            assert!(changed_settings(&conn, 2).is_empty(), "{end}");
        }
    }

    #[test]
    fn failed_command_restores_the_merge_setting() {
        // SPEC-0006-R66: the second command sets the default again and fails.
        // The savepoint brings the other value back, so the third must set it.
        let conn = index();
        let mut deletes = LexicalDeletes::default();
        conn.execute_batch("BEGIN; SAVEPOINT cmd").unwrap();
        delete(&conn, &mut deletes, 1, 1..=200);
        conn.execute_batch("RELEASE cmd; SAVEPOINT cmd").unwrap();

        let mut failed = deletes.clone();
        failed.before_insert(&conn, 1).unwrap();
        assert!(changed_settings(&conn, 1).is_empty());
        conn.execute_batch("ROLLBACK TO cmd; RELEASE cmd; SAVEPOINT cmd")
            .unwrap();
        assert_eq!(changed_settings(&conn, 1), [("automerge".to_owned(), 0)]);

        deletes.before_insert(&conn, 1).unwrap();
        assert!(changed_settings(&conn, 1).is_empty());
        conn.execute_batch("RELEASE cmd").unwrap();
        deletes.before_commit(&conn).unwrap();
        conn.execute_batch("COMMIT").unwrap();
        assert!(changed_settings(&conn, 1).is_empty());
    }

    #[test]
    fn insert_after_a_large_delete_still_merges() {
        // SPEC-0006-R66: rows that are written pay for the merge that waits.
        let mut conn = index();
        let mut deletes = LexicalDeletes::default();
        conn.execute_batch("BEGIN").unwrap();
        delete(&conn, &mut deletes, 1, 1..=ROWS * 2 / 3);
        deletes.before_insert(&conn, 1).unwrap();
        let table = crate::lexical_table_name(1);
        for row in 1..=600_i64 {
            let words: Vec<String> = (0..12)
                .map(|n| format!("n{}", row * 17 * (n + 3)))
                .collect();
            conn.execute(
                &format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)"),
                params![ROWS + row, words.join(" ")],
            )
            .unwrap();
        }
        deletes.before_commit(&conn).unwrap();
        let wrote = written(&mut conn, |conn| conn.execute_batch("COMMIT").unwrap());
        let own = {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.execute_batch(
                "CREATE VIRTUAL TABLE t USING fts5(text, content='', contentless_delete=1);
                 INSERT INTO t(t, rank) VALUES ('pgsz', 128); BEGIN",
            )
            .unwrap();
            for row in 1..=600_i64 {
                let words: Vec<String> = (0..12)
                    .map(|n| format!("n{}", row * 17 * (n + 3)))
                    .collect();
                conn.execute(
                    "INSERT INTO t(rowid, text) VALUES (?1, ?2)",
                    params![row, words.join(" ")],
                )
                .unwrap();
            }
            written(&mut conn, |conn| conn.execute_batch("COMMIT").unwrap())
        };
        assert!(
            wrote > own + own / 2,
            "wrote {wrote} pages, {own} of its own"
        );
    }

    #[test]
    fn merge_steps_are_bounded_and_finish() {
        // SPEC-0006-R67.
        const STEP: u32 = 64;
        let mut conn = index();
        commit_of_a_large_delete(&mut conn, true);
        let before = pages(&conn, 1);
        let mut steps = 0;
        loop {
            let mut merged = false;
            let wrote = written(&mut conn, |conn| {
                merged = merge_step(conn, 1, STEP).unwrap();
            });
            // A term is never split between two steps.
            assert!(wrote < u64::from(STEP) * 4, "one step wrote {wrote} pages");
            if !merged {
                break;
            }
            steps += 1;
            assert!(steps < 1_000, "the steps must come to an end");
        }
        assert!(steps > 1, "one step does not do it all");
        assert!(pages(&conn, 1) < before / 2, "the deleted rows are gone");
        assert!(!merge_step(&conn, 1, STEP).unwrap(), "nothing is due twice");
    }

    #[test]
    fn merge_step_changes_no_match() {
        let mut conn = index();
        commit_of_a_large_delete(&mut conn, true);
        let queries = ["common", "w31", "w62 OR w93 OR w4000", "w1*"];
        let before: Vec<_> = queries.map(|query| matches(&conn, 1, query)).into();
        while merge_step(&conn, 1, 64).unwrap() {
            let now: Vec<_> = queries.map(|query| matches(&conn, 1, query)).into();
            assert!(now == before);
        }
    }
}
