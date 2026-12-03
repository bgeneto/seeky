//! The log's desktop surface (SPEC-0017 R6, R14, R15; WP-8.6): UI error keys
//! into the log, "Open logs folder", "Copy diagnostics", and the
//! "Detailed logging" switch. Nothing here sends anything anywhere (R16):
//! the diagnostics text goes to the webview, which copies it to the
//! clipboard only when the user clicks.

use crate::logging;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The en catalog, for the keys the UI may log (R14).
const EN_CATALOG: &str = include_str!("../../src/i18n/locales/en.json");

/// How many `warn`/`error` lines "Copy diagnostics" carries (R15).
const WARN_LINES: usize = 200;

/// The catalog keys R14 accepts: `errors.*` and `folders.notice.*`.
fn loggable_keys() -> &'static HashSet<String> {
    static KEYS: OnceLock<HashSet<String>> = OnceLock::new();
    KEYS.get_or_init(|| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(EN_CATALOG)
            .map(|catalog| {
                catalog
                    .into_iter()
                    .map(|(key, _)| key)
                    .filter(|key| key.starts_with("errors.") || key.starts_with("folders.notice."))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Validate and write one UI event (R14). Only a known key at a known level
/// is written; anything else is rejected and nothing is written.
pub(crate) fn ui_event(level: &str, key: &str) -> Result<(), String> {
    if !loggable_keys().contains(key) {
        return Err("unknown log key".into());
    }
    match level {
        "info" => tracing::info!(target: "seeky::ui", event = "ui.notice", key, "ui notice"),
        "warn" => tracing::warn!(target: "seeky::ui", event = "ui.notice", key, "ui notice"),
        "error" => tracing::error!(target: "seeky::ui", event = "ui.notice", key, "ui notice"),
        _ => return Err("unknown log level".into()),
    }
    Ok(())
}

/// The log files in `dir`, oldest first (`seeky.<date>[.N].log` sorts by
/// name within a day; crash files are not part of the text).
fn log_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("seeky.") && name.ends_with(".log"))
                })
                .map(|path| {
                    let modified = std::fs::metadata(&path)
                        .and_then(|metadata| metadata.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    (modified, path)
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files.into_iter().map(|(_, path)| path).collect()
}

/// The "Copy diagnostics" text (R15): the latest startup record, the latest
/// indexing and search summaries, and the last 200 `warn`/`error` lines.
/// Every line is read back from the log, so it is already redacted (R5).
pub(crate) fn diagnostics_text(dir: &Path) -> String {
    let mut startup = None;
    let mut index_summary = None;
    let mut search_summary = None;
    let mut warnings: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    for file in log_files(dir) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for line in text.lines() {
            if line.contains("event=\"startup\"") {
                startup = Some(line.to_string());
            } else if line.contains("event=\"index.summary\"") {
                index_summary = Some(line.to_string());
            } else if line.contains("event=\"search.summary\"") {
                search_summary = Some(line.to_string());
            }
            if line.contains(" WARN ") || line.contains(" ERROR ") {
                if warnings.len() == WARN_LINES {
                    warnings.pop_front();
                }
                warnings.push_back(line.to_string());
            }
        }
    }
    let none = || "(none)".to_string();
    let mut out = String::new();
    out.push_str(&format!(
        "Seeky {} diagnostics\n\n",
        env!("CARGO_PKG_VERSION")
    ));
    out.push_str("## Startup record\n");
    out.push_str(&startup.unwrap_or_else(none));
    out.push_str("\n\n## Latest indexing summary\n");
    out.push_str(&index_summary.unwrap_or_else(none));
    out.push_str("\n\n## Latest search summary\n");
    out.push_str(&search_summary.unwrap_or_else(none));
    out.push_str(&format!(
        "\n\n## Last {} warnings and errors\n",
        warnings.len()
    ));
    if warnings.is_empty() {
        out.push_str(&none());
        out.push('\n');
    }
    for line in warnings {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// The newest log file, or the directory when there is none yet.
fn reveal_target(dir: &Path) -> PathBuf {
    log_files(dir).pop().unwrap_or_else(|| dir.to_path_buf())
}

/// SPEC-0017-R14: write one UI error or notice key to the log.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri deserializes owned arguments
pub(crate) fn log_ui_event(level: String, key: String) -> Result<(), String> {
    ui_event(&level, &key)
}

/// SPEC-0017-R15: the diagnostics text for the clipboard.
#[tauri::command]
pub(crate) async fn get_diagnostics_text() -> Result<String, String> {
    let dir = logging::handle()
        .map(|handle| handle.dir.clone())
        .ok_or_else(|| "file logging is off".to_string())?;
    // Make what was just logged part of the text.
    logging::flush(std::time::Duration::from_secs(1));
    crate::run_blocking("get_diagnostics_text", move || Ok(diagnostics_text(&dir))).await
}

/// SPEC-0017-R15: reveal the log folder (never open a file; SPEC-0014-R52).
#[tauri::command]
pub(crate) async fn open_logs_folder() -> Result<(), String> {
    let dir = logging::handle()
        .map(|handle| handle.dir.clone())
        .ok_or_else(|| "file logging is off".to_string())?;
    logging::flush(std::time::Duration::from_secs(1));
    crate::run_blocking("open_logs_folder", move || {
        tauri_plugin_opener::reveal_item_in_dir(reveal_target(&dir))
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0017-R6: whether "Detailed logging" is on for this run.
#[tauri::command]
pub(crate) fn get_detailed_logging() -> bool {
    logging::handle().is_some_and(logging::LogHandle::detailed)
}

/// SPEC-0017-R6: turn "Detailed logging" on or off for this run only.
#[tauri::command]
pub(crate) fn set_detailed_logging(enabled: bool) -> bool {
    let state = logging::handle().is_some_and(|handle| handle.set_detailed(enabled));
    tracing::info!(
        target: "seeky::ui",
        event = "log.detailed",
        enabled = state,
        "detailed logging changed"
    );
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::{LogLimits, Redactor, build, filter_from};
    use std::sync::Arc;
    use std::time::Duration;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("seeky-log-commands-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // SPEC-0017-R14: only catalog error/notice keys at a known level are
    // written; anything else is rejected and writes nothing.
    #[test]
    fn ui_event_accepts_only_catalog_keys() {
        let scratch = Scratch::new("ui");
        let (subscriber, handle) = build(
            &scratch.0,
            LogLimits::default(),
            Arc::new(Redactor::new([5; 32])),
            filter_from(None),
            false,
        )
        .expect("subscriber");
        let key = loggable_keys()
            .iter()
            .find(|key| key.starts_with("errors."))
            .cloned()
            .expect("an errors.* key in the catalog");
        let notice = loggable_keys()
            .iter()
            .find(|key| key.starts_with("folders.notice."))
            .cloned()
            .expect("a folders.notice.* key in the catalog");
        tracing::subscriber::with_default(subscriber, || {
            assert_eq!(ui_event("error", &key), Ok(()));
            assert_eq!(ui_event("info", &notice), Ok(()));
            assert!(
                ui_event("error", "settings.title").is_err(),
                "not an error key"
            );
            assert!(
                ui_event("warn", "errors.SNTLmadeup").is_err(),
                "not in the catalog"
            );
            assert!(ui_event("warn", "C:\\Users\\SNTLuser\\file.txt").is_err());
            assert!(ui_event("fatal", &key).is_err(), "unknown level");
        });
        handle.flush(Duration::from_secs(5));
        let text = diagnostics_text(&scratch.0);
        let all: String = log_files(&scratch.0)
            .iter()
            .map(|path| std::fs::read_to_string(path).unwrap_or_default())
            .collect();
        assert!(all.contains(&format!("key=\"{key}\"")), "{all}");
        assert!(all.contains(&format!("key=\"{notice}\"")), "{all}");
        assert_eq!(all.matches("event=\"ui.notice\"").count(), 2, "{all}");
        assert!(!all.contains("SNTL"), "{all}");
        assert!(!all.contains("settings.title"), "{all}");
        assert!(text.contains(&key), "the error line is a diagnostics line");
    }

    // SPEC-0017-R15: the latest startup record and summaries, and the last
    // 200 warn/error lines, read back from the (already redacted) files.
    #[test]
    fn diagnostics_text_carries_the_latest_records_and_last_warnings() {
        let scratch = Scratch::new("text");
        let mut first = String::new();
        first.push_str("2026-12-01T10:00:00Z  INFO main seeky::diagnostics: startup record event=\"startup\" app_version=\"old\"\n");
        for index in 0..150 {
            first.push_str(&format!(
                "2026-12-01T10:00:01Z  WARN t seeky_engine: old warning {index}\n"
            ));
        }
        std::fs::write(scratch.0.join("seeky.2026-12-01.log"), first).expect("log");
        let mut second = String::new();
        second.push_str("2026-12-02T10:00:00Z  INFO main seeky::diagnostics: startup record event=\"startup\" app_version=\"new\"\n");
        second.push_str("2026-12-02T10:01:00Z  INFO t seeky_engine::diagnostics: indexing summary event=\"index.summary\" fast_pending=3\n");
        for index in 0..100 {
            second.push_str(&format!(
                "2026-12-02T10:02:00Z ERROR t seeky_engine: new error {index}\n"
            ));
        }
        second.push_str("2026-12-02T10:03:00Z  INFO t seeky_engine: plain info line\n");
        std::fs::write(scratch.0.join("seeky.2026-12-02.log"), second).expect("log");
        // A crash file is not a log file.
        std::fs::write(scratch.0.join("crash-1.log"), "ERROR crash text").expect("crash");
        // The second file is the newer one.
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(scratch.0.join("seeky.2026-12-02.log"))
            .and_then(|file| file.set_modified(later))
            .expect("mtime");

        let text = diagnostics_text(&scratch.0);
        assert!(text.contains("app_version=\"new\""), "{text}");
        assert!(!text.contains("app_version=\"old\""), "{text}");
        assert!(text.contains("fast_pending=3"), "{text}");
        assert!(text.contains("## Latest search summary\n(none)"), "{text}");
        assert!(text.contains("## Last 200 warnings and errors"), "{text}");
        assert!(text.contains("old warning 149"), "{text}");
        assert!(
            !text.contains("old warning 49\n"),
            "only the last 200: {text}"
        );
        assert!(text.contains("old warning 50\n"), "{text}");
        assert!(text.contains("new error 99"), "{text}");
        assert!(!text.contains("plain info line"), "{text}");
        assert!(!text.contains("crash text"), "{text}");
        assert_eq!(
            reveal_target(&scratch.0),
            scratch.0.join("seeky.2026-12-02.log")
        );
        let empty = Scratch::new("empty");
        assert_eq!(reveal_target(&empty.0), empty.0);
        assert!(diagnostics_text(&empty.0).contains("## Startup record\n(none)"));
    }
}
