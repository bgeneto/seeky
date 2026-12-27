//! Conversions from dependency errors to the typed store errors
//! (SPEC-0006-R12, R13). No SQL text, bound value, or path survives.

use seeky_core::{EntityKind, StoreComponent, StoreError};

/// Map a `rusqlite` failure to a typed store error.
///
/// Corrupt/not-a-database and conversion failures become
/// [`StoreError::Corrupt`], a full volume becomes [`StoreError::DiskFull`], and
/// everything else keeps only the extended result code.
pub(crate) fn sqlite_to_store_error(error: rusqlite::Error) -> StoreError {
    use rusqlite::ErrorCode;
    match error {
        rusqlite::Error::SqliteFailure(failure, _) => match failure.code {
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => {
                // The typed error has no room for the code, so it is logged
                // here (SPEC-0006-R18).
                tracing::warn!(
                    target: "seeky::store",
                    sqlite_code = failure.extended_code,
                    "SQLite reports corruption"
                );
                StoreError::Corrupt {
                    component: StoreComponent::Database,
                }
            }
            ErrorCode::DiskFull => StoreError::DiskFull,
            _ => StoreError::Sqlite(failure.extended_code),
        },
        rusqlite::Error::InvalidColumnType(..)
        | rusqlite::Error::FromSqlConversionFailure(..)
        | rusqlite::Error::InvalidQuery => StoreError::Corrupt {
            component: StoreComponent::Database,
        },
        rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound(EntityKind::Setting),
        other => {
            let _ = other;
            StoreError::Sqlite(-1)
        }
    }
}
