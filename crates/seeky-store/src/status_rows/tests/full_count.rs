//! What the status rows replaced: every number counted from the stored files,
//! passages, vectors, and jobs, as Seeky 0.7.7 did for each status read. The
//! reference for the rows (SPEC-0006-R64).

use crate::Result;
use crate::db::{is_code_extension, vector_instances};
use crate::error::sqlite_to_store_error;
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{JobErrorKind, PartialReason, PartialReasonCount, SkippedReasonCount};

pub(super) fn counts(conn: &Connection) -> Result<seeky_core::Counts> {
    let one = |sql: &str| -> Result<i64> {
        conn.query_row(sql, [], |row| row.get(0))
            .map_err(sqlite_to_store_error)
    };
    Ok(seeky_core::Counts {
        documents: one("SELECT COUNT(*) FROM files")?,
        chunks: one("SELECT COUNT(*) FROM passages")?,
        roots: one("SELECT COUNT(*) FROM roots")?,
        embeddings: one("SELECT COUNT(*) FROM vector_entries")?,
    })
}

/// Per-root coverage of the active semantic generation (SPEC-0013-R19).
///
/// The counts are exact and come from the committed store, never an estimate.
/// Every root appears, including one with no file: a root with nothing to embed
/// is complete (`1.0`). A text generation that declares no embedding space is
/// not a semantic generation, so before the first model the result names no
/// generation and reports `0.0` — a reading, not an error.
///
/// A single-root installation — the common case and the shape the R19 budget is
/// stated for — is answered by two scalar counts, so one poll stays in the low
/// milliseconds at a hundred thousand passages. Several roots need the per-file
/// split, which costs a proportional scan; it is exact either way.
pub(super) fn root_coverage(
    conn: &Connection,
    channel: &seeky_core::ChannelId,
) -> Result<Vec<seeky_core::RootCoverage>> {
    let active: Option<(i64, Option<i64>)> = conn
        .query_row(
            "SELECT id, chunking_id FROM generations
             WHERE channel_id = ?1 AND state = 'active' AND space_key IS NOT NULL
             LIMIT 1",
            params![channel.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;

    let roots = root_ids(conn)?;
    let Some((generation, Some(chunking))) = active else {
        return Ok(roots
            .into_iter()
            .map(|root_id| seeky_core::RootCoverage::new(root_id, None, 0, 0))
            .collect());
    };
    let instances = vector_instances(conn, generation)?;

    let mut counts: std::collections::HashMap<String, (u64, u64)> =
        std::collections::HashMap::new();
    if let [root_id] = roots.as_slice() {
        counts.insert(
            root_id.clone(),
            (
                count_passages(conn, chunking)?,
                count_embedded(conn, generation, &instances)?,
            ),
        );
    } else {
        let file_roots = file_roots(conn)?;
        let mut add = |root_id: &str, total: bool, count: u64| {
            let entry = counts.entry(root_id.to_owned()).or_insert((0, 0));
            if total {
                entry.0 = entry.0.saturating_add(count);
            } else {
                entry.1 = entry.1.saturating_add(count);
            }
        };
        for (file, count) in passages_per_file(conn, chunking)? {
            if let Some(root_id) = file_roots.get(&file) {
                add(root_id, true, count);
            }
        }
        for (file, count) in embedded_per_file(conn, generation, chunking, &instances)? {
            if let Some(root_id) = file_roots.get(&file) {
                add(root_id, false, count);
            }
        }
    }

    if !instances.is_empty() {
        for (root_id, left_out) in semantic_complete_code_files(conn, generation, chunking)? {
            if let Some((total, _)) = counts.get_mut(&root_id) {
                *total -= left_out;
            }
        }
    }
    for (root_id, left_out) in data_files(conn, generation, chunking)? {
        if let Some((total, _)) = counts.get_mut(&root_id) {
            *total -= left_out;
        }
    }

    Ok(roots
        .into_iter()
        .map(|root_id| {
            let (total, embedded) = counts.get(&root_id).copied().unwrap_or((0, 0));
            seeky_core::RootCoverage::new(root_id, Some(generation), total, embedded)
        })
        .collect())
}

fn root_ids(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn
        .prepare("SELECT id FROM roots ORDER BY id")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

fn file_roots(conn: &Connection) -> Result<std::collections::HashMap<i64, String>> {
    let mut statement = conn
        .prepare("SELECT id, root_id FROM files")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
        .map_err(sqlite_to_store_error)
}

fn count_passages(conn: &Connection, chunking: i64) -> Result<u64> {
    conn.query_row(
        "SELECT COUNT(*) FROM passages WHERE chunking_id = ?1",
        params![chunking],
        |row| row.get::<_, i64>(0),
    )
    .map(|count| u64::try_from(count).unwrap_or(0))
    .map_err(sqlite_to_store_error)
}

/// Passages embedded for the generation, counted from its vector entries.
///
/// One instance holds at most one entry per passage, so its row count is exact.
/// A generation that names several instances (one flat and one approximate, for
/// example) is deduplicated by passage ID.
fn count_embedded(conn: &Connection, generation: i64, instances: &[i64]) -> Result<u64> {
    let count = match instances {
        [] => 0,
        [instance] => conn
            .query_row(
                "SELECT COUNT(*) FROM vector_entries
                 WHERE instance_id = ?1 AND unit_kind = 'passage'",
                params![instance],
                |row| row.get::<_, i64>(0),
            )
            .map_err(sqlite_to_store_error)?,
        _ => conn
            .query_row(
                "SELECT COUNT(DISTINCT ve.unit_id) FROM generation_components gc
                 JOIN vector_entries ve
                   ON ve.instance_id = gc.instance_id AND ve.unit_kind = 'passage'
                 WHERE gc.generation_id = ?1",
                params![generation],
                |row| row.get::<_, i64>(0),
            )
            .map_err(sqlite_to_store_error)?,
    };
    Ok(u64::try_from(count).unwrap_or(0))
}

/// Passages of the generation's chunking per file, from the covering index.
fn passages_per_file(conn: &Connection, chunking: i64) -> Result<Vec<(i64, u64)>> {
    let mut statement = conn
        .prepare("SELECT file_id, COUNT(*) FROM passages WHERE chunking_id = ?1 GROUP BY file_id")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map(params![chunking], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Embedded passages per file, exact when a generation names several instances.
fn embedded_per_file(
    conn: &Connection,
    generation: i64,
    chunking: i64,
    instances: &[i64],
) -> Result<Vec<(i64, u64)>> {
    let (sql, key) = match instances {
        [] => return Ok(Vec::new()),
        [instance] => ("SELECT p.file_id, COUNT(*)
         FROM vector_entries ve
         JOIN passages p ON p.id = ve.unit_id AND p.chunking_id = ?2
         WHERE ve.instance_id = ?1 AND ve.unit_kind = 'passage'
         GROUP BY p.file_id", *instance),
        _ => ("SELECT p.file_id, COUNT(DISTINCT ve.unit_id)
         FROM generation_components gc
         JOIN index_instances i ON i.id = gc.instance_id AND i.kind = 'vector' AND i.modality = 'text'
         JOIN vector_entries ve
           ON ve.instance_id = gc.instance_id AND ve.unit_kind = 'passage'
         JOIN passages p ON p.id = ve.unit_id AND p.chunking_id = ?2
         WHERE gc.generation_id = ?1
         GROUP BY p.file_id", generation),
    };
    let mut statement = conn.prepare(sql).map_err(sqlite_to_store_error)?;
    statement
        .query_map(params![key, chunking], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Coverage of every live generation, active first (SPEC-0007-R14, R17).
///
/// Coverage counts only passages present in this committed state, so a deleted
/// file never counts.
pub(super) fn coverage(conn: &Connection) -> Result<Vec<seeky_core::ChannelCoverage>> {
    let generations: Vec<(i64, String, String, Option<i64>)> = {
        let mut statement = conn
            .prepare(
                "SELECT id, channel_id, state, chunking_id FROM generations
                 WHERE state IN ('active', 'building')
                 ORDER BY (state = 'active') DESC, id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut coverage = Vec::with_capacity(generations.len());
    for (generation, channel, state, chunking) in generations {
        let mut entry = seeky_core::ChannelCoverage {
            channel: seeky_core::ChannelId(channel),
            generation: seeky_core::GenerationId(generation),
            active: state == "active",
            counting: false,
            files_total: 0,
            files_complete: 0,
            files_partial: 0,
            files_truncated: 0,
            truncated_reasons: Vec::new(),
            files_skipped: 0,
            skipped_reasons: Vec::new(),
            passages_total: 0,
            passages_embedded: 0,
        };
        if let Some(chunking) = chunking {
            let instances = vector_instances(conn, generation)?;
            let (files_total, passages_total, passages_embedded, files_complete): (
                i64,
                i64,
                i64,
                i64,
            ) = match instances.as_slice() {
                [] => conn
                    .query_row(
                        "SELECT COUNT(DISTINCT file_id), COUNT(*), 0, 0
                         FROM passages
                         WHERE chunking_id = ?1",
                        params![chunking],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(sqlite_to_store_error)?,
                [instance] => conn
                    .query_row(
                        "SELECT COUNT(*),
                                COALESCE(SUM(total), 0),
                                COALESCE(SUM(embedded), 0),
                                COALESCE(SUM(CASE WHEN embedded = total AND total > 0 THEN 1 ELSE 0 END), 0)
                         FROM (
                           SELECT COUNT(*) AS total,
                                  COUNT(ve.unit_id) AS embedded
                           FROM passages p
                           LEFT JOIN vector_entries ve
                             ON ve.instance_id = ?1
                            AND ve.unit_kind = 'passage'
                            AND ve.unit_id = p.id
                           WHERE p.chunking_id = ?2
                           GROUP BY p.file_id
                         )",
                        params![instance, chunking],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(sqlite_to_store_error)?,
                _ => conn
                    .query_row(
                        "SELECT COUNT(*),
                                COALESCE(SUM(total), 0),
                                COALESCE(SUM(embedded), 0),
                                COALESCE(SUM(CASE WHEN embedded = total AND total > 0 THEN 1 ELSE 0 END), 0)
                         FROM (
                           SELECT COUNT(DISTINCT p.id) AS total,
                                  COUNT(DISTINCT ve.unit_id) AS embedded
                           FROM passages p
                           LEFT JOIN vector_entries ve
                             ON ve.unit_kind = 'passage'
                            AND ve.unit_id = p.id
                            AND ve.instance_id IN (
                              SELECT gc.instance_id
                              FROM generation_components gc
                              JOIN index_instances i ON i.id = gc.instance_id
                              WHERE gc.generation_id = ?1
                                AND i.kind = 'vector'
                                AND i.modality = 'text')
                           WHERE p.chunking_id = ?2
                           GROUP BY p.file_id
                         )",
                        params![generation, chunking],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(sqlite_to_store_error)?,
            };
            entry.files_total = u64::try_from(files_total).unwrap_or(0);
            entry.passages_total = u64::try_from(passages_total).unwrap_or(0);
            entry.passages_embedded = u64::try_from(passages_embedded).unwrap_or(0);
            entry.files_complete = u64::try_from(files_complete).unwrap_or(0);
            // ADR-0075/SPEC-0008-R31: a code file whose semantic job is done is
            // complete even though its pure-body passages have no vector.
            // What it leaves out is not owed (SPEC-0013-R19).
            if !instances.is_empty() {
                for (_, left_out) in semantic_complete_code_files(conn, generation, chunking)? {
                    entry.files_complete += 1;
                    entry.passages_total -= left_out;
                }
            }
            // ADR-0116: a data file is complete and owes only the vectors
            // that it has, with a model or without one.
            for (_, left_out) in data_files(conn, generation, chunking)? {
                if left_out > 0 || instances.is_empty() {
                    entry.files_complete += 1;
                    entry.passages_total -= left_out;
                }
            }
            entry.files_partial = entry.files_total.saturating_sub(entry.files_complete);
            // ADR-0058 decision 9: one reason per incomplete file, so the
            // breakdown always sums to `files_truncated`. Extraction coverage
            // wins over an OCR page budget when both apply.
            entry.truncated_reasons = {
                let mut statement = conn
                    .prepare(
                        "SELECT reason, COUNT(*) FROM (
                           SELECT f.id AS file_id,
                             CASE
                               WHEN EXISTS(SELECT 1 FROM ocr_files o
                                           WHERE o.file_id = f.id
                                             AND o.outcome = 'ocred')
                                 THEN NULL
                               WHEN COALESCE(fc.complete, 1) = 0
                                 THEN COALESCE(fc.reason, 'hard_skip')
                               WHEN EXISTS(SELECT 1 FROM ocr_files o
                                           WHERE o.file_id = f.id
                                             AND o.outcome = 'partial_ocred')
                                 THEN 'ocr_page_budget'
                             END AS reason
                           FROM files f
                           LEFT JOIN file_coverage fc ON fc.file_id = f.id
                           WHERE EXISTS(SELECT 1 FROM passages p
                                        WHERE p.file_id = f.id
                                          AND p.chunking_id = ?1)
                              OR EXISTS(SELECT 1 FROM ocr_files o
                                        WHERE o.file_id = f.id
                                          AND o.outcome = 'partial_ocred')
                         ) AS partial_files
                         WHERE reason IS NOT NULL
                         GROUP BY reason
                         ORDER BY reason",
                    )
                    .map_err(sqlite_to_store_error)?;
                statement
                    .query_map(params![chunking], |row| {
                        let label: String = row.get(0)?;
                        let files: i64 = row.get(1)?;
                        Ok(PartialReasonCount {
                            reason: PartialReason::parse(&label).unwrap_or(PartialReason::HardSkip),
                            files: u64::try_from(files).unwrap_or(0),
                        })
                    })
                    .map_err(sqlite_to_store_error)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_to_store_error)?
            };
            entry.files_truncated = entry
                .truncated_reasons
                .iter()
                .map(|count| count.files)
                .sum();
            // SPEC-0008-R26/R29: every file the fast lane skipped with no
            // indexable content is counted once under its typed job result.
            // A completed or partial OCR pass supplies content, so it is not a
            // skip; those files belong to the partial-coverage breakdown.
            entry.skipped_reasons = {
                let mut statement = conn
                    .prepare(
                        "SELECT j.last_error_kind, COUNT(*)
                         FROM jobs j
                         JOIN files f
                           ON f.root_id = j.root_id AND f.rel_path = j.rel_path
                         WHERE j.lane = 'fast' AND j.generation_id = 0
                           AND j.state = 'skipped'
                           AND j.last_error_kind IS NOT NULL
                           AND NOT EXISTS(SELECT 1 FROM passages p
                                          WHERE p.file_id = f.id)
                           AND NOT EXISTS(SELECT 1 FROM ocr_files o
                                          WHERE o.file_id = f.id
                                            AND o.outcome IN ('ocred', 'partial_ocred'))
                         GROUP BY j.last_error_kind
                         ORDER BY j.last_error_kind",
                    )
                    .map_err(sqlite_to_store_error)?;
                let rows = statement
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                    })
                    .map_err(sqlite_to_store_error)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_to_store_error)?;
                rows.into_iter()
                    .filter_map(|(label, files)| {
                        JobErrorKind::parse(&label).map(|reason| SkippedReasonCount {
                            reason,
                            files: u64::try_from(files).unwrap_or(0),
                        })
                    })
                    .collect()
            };
            entry.files_skipped = entry.skipped_reasons.iter().map(|count| count.files).sum();
        }
        coverage.push(entry);
    }
    Ok(coverage)
}

/// The `FileClass::Code` files that still lack a vector only because their
/// pure-body passages were intentionally skipped, and whose semantic job has
/// completed (ADR-0075, SPEC-0008-R31): the root of each, and how many of its
/// passages have no vector.
fn semantic_complete_code_files(
    conn: &Connection,
    generation: i64,
    chunking: i64,
) -> Result<Vec<(String, u64)>> {
    let mut statement = conn
        .prepare_cached(
            "SELECT f.ext, f.root_id, COUNT(*)
             FROM passages p
             JOIN files f ON f.id = p.file_id
             WHERE p.chunking_id = ?2
               AND NOT EXISTS (
                   SELECT 1 FROM vector_entries ve
                   WHERE ve.instance_id IN (
                           SELECT gc.instance_id
                           FROM generation_components gc
                           JOIN index_instances i ON i.id = gc.instance_id
                           WHERE gc.generation_id = ?1
                             AND i.kind = 'vector' AND i.modality = 'text')
                     AND ve.unit_kind = 'passage' AND ve.unit_id = p.id)
               AND EXISTS (
                   SELECT 1 FROM jobs j
                   WHERE j.root_id = f.root_id AND j.rel_path = f.rel_path
                     AND j.lane = 'semantic' AND j.state = 'done'
                     AND (j.generation_id = ?1
                          OR (j.generation_id = 0
                              AND EXISTS (
                                  SELECT 1 FROM passages p2
                                  JOIN vector_entries ve2
                                    ON ve2.unit_kind = 'passage' AND ve2.unit_id = p2.id
                                  WHERE p2.file_id = f.id AND p2.chunking_id = ?2
                                    AND ve2.instance_id IN (
                                        SELECT gc.instance_id
                                        FROM generation_components gc
                                        JOIN index_instances i ON i.id = gc.instance_id
                                        WHERE gc.generation_id = ?1
                                          AND i.kind = 'vector'
                                          AND i.modality = 'text')))))
             GROUP BY p.file_id",
        )
        .map_err(sqlite_to_store_error)?;
    let files = statement
        .query_map(params![generation, chunking], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(files
        .into_iter()
        .filter(|(extension, _, _)| is_code_extension(extension))
        .map(|(_, root_id, left_out)| (root_id, left_out))
        .collect())
}

/// The data files with a passage (ADR-0116, SPEC-0006-R81): the root of each,
/// and how many of its passages have no vector.
fn data_files(conn: &Connection, generation: i64, chunking: i64) -> Result<Vec<(String, u64)>> {
    let mut statement = conn
        .prepare(
            "SELECT f.ext, f.root_id, SUM(NOT EXISTS (
                   SELECT 1 FROM vector_entries ve
                   WHERE ve.instance_id IN (
                           SELECT gc.instance_id
                           FROM generation_components gc
                           JOIN index_instances i ON i.id = gc.instance_id
                           WHERE gc.generation_id = ?1
                             AND i.kind = 'vector' AND i.modality = 'text')
                     AND ve.unit_kind = 'passage' AND ve.unit_id = p.id))
             FROM passages p
             JOIN files f ON f.id = p.file_id
             WHERE p.chunking_id = ?2
             GROUP BY p.file_id",
        )
        .map_err(sqlite_to_store_error)?;
    let files = statement
        .query_map(params![generation, chunking], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(files
        .into_iter()
        .filter(|(extension, _, _)| seeky_core::is_data_extension(extension))
        .map(|(_, root_id, left_out)| (root_id, left_out))
        .collect())
}
