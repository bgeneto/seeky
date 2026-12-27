//! `window-state.json`: where the main window was, read, checked, and written (ADR-0124,
//! SPEC-0014 R154). A file of its own: an older Seeky rewrites `shell-settings.json` without
//! the fields it does not know.

use crate::window_placement::Remembered;
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The file in the data directory.
pub(crate) const WINDOW_STATE_FILE: &str = "window-state.json";
const WINDOW_STATE_VERSION: u32 = 1;
/// The state is about 100 bytes; a longer file is not ours.
const MAX_FILE_BYTES: usize = 4 * 1024;
/// No window comes near this.
const MAX_LENGTH: f64 = 100_000.0;

/// The file's shape.
#[derive(Serialize, Deserialize)]
struct StoredState {
    version: u32,
    width: f64,
    height: f64,
    x: i32,
    y: i32,
    maximized: bool,
}

/// The file and what it holds, so an unchanged state is not written again.
pub(crate) struct WindowStateFile {
    data_dir: PathBuf,
    written: Mutex<Option<Remembered>>,
}

impl WindowStateFile {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            written: Mutex::new(None),
        }
    }

    /// What the file says, or `None` for a missing, broken, or absurd one.
    pub(crate) fn load(&self) -> Option<Remembered> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        *written = match read(&self.data_dir.join(WINDOW_STATE_FILE)) {
            Ok(state) => Some(state),
            // A first start has no file.
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(_) => {
                tracing::warn!(
                    target: "seeky::shell",
                    event = "window_state.unreadable",
                    "window-state.json could not be used; nothing is remembered"
                );
                None
            }
        };
        *written
    }

    /// Writes what `latest` gives, if it differs from the file. The lock is taken before
    /// `latest` is asked, so of two writes the last one always has the newest state.
    pub(crate) fn store(&self, latest: impl FnOnce() -> Option<Remembered>) {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(state) = latest() else {
            return;
        };
        if *written == Some(state) {
            return;
        }
        match write(&self.data_dir, state) {
            Ok(()) => *written = Some(state),
            Err(err) => tracing::warn!(
                target: "seeky::shell",
                event = "window_state.write_failed",
                kind = ?err.kind(),
                "failed to persist the window state"
            ),
        }
    }
}

/// The state in the file at `path`. Anything that is not a state is `InvalidData`.
fn read(path: &Path) -> io::Result<Remembered> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    parse(&bytes).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn parse(bytes: &[u8]) -> Option<Remembered> {
    // serde would also take the fields of a struct from an array, in order.
    if bytes.len() > MAX_FILE_BYTES || !bytes.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let stored: StoredState = serde_json::from_slice(bytes).ok()?;
    let possible = |length: f64| length > 0.0 && length <= MAX_LENGTH;
    (stored.version == WINDOW_STATE_VERSION && possible(stored.width) && possible(stored.height))
        .then_some(Remembered {
            width: stored.width,
            height: stored.height,
            x: stored.x,
            y: stored.y,
            maximized: stored.maximized,
        })
}

/// Writes to a temporary file and renames it over the state file.
fn write(data_dir: &Path, state: Remembered) -> io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let target = data_dir.join(WINDOW_STATE_FILE);
    let tmp = data_dir.join(format!("{WINDOW_STATE_FILE}.tmp.{}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(&StoredState {
        version: WINDOW_STATE_VERSION,
        width: state.width,
        height: state.height,
        x: state.x,
        y: state.y,
        maximized: state.maximized,
    })
    .map_err(io::Error::other)?;
    let renamed = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &target));
    if renamed.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    renamed
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A directory of one test, removed when the test ends.
    pub(crate) struct TempDir(pub(crate) PathBuf);

    impl TempDir {
        pub(crate) fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "seeky-window-state-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join(WINDOW_STATE_FILE)
        }

        fn names(&self) -> Vec<String> {
            std::fs::read_dir(&self.0)
                .expect("list temp dir")
                .map(|entry| entry.expect("entry").file_name().to_string_lossy().into())
                .collect()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const KEPT: Remembered = Remembered {
        width: 1280.0,
        height: 860.0,
        x: 960,
        y: 380,
        maximized: false,
    };

    const GOOD: &str =
        r#"{"version":1,"width":1280,"height":860,"x":960,"y":380,"maximized":false}"#;

    fn load_from(dir: &Path) -> Option<Remembered> {
        WindowStateFile::new(dir.to_path_buf()).load()
    }

    // SPEC-0014-R154
    #[test]
    fn window_state_round_trips() {
        let dir = TempDir::new("round-trip");
        // The data directory does not exist yet.
        let data_dir = dir.0.join("data");
        let file = WindowStateFile::new(data_dir.clone());
        let states = [
            KEPT,
            Remembered {
                x: -1920,
                y: -12,
                ..KEPT
            },
            Remembered {
                maximized: true,
                ..KEPT
            },
            Remembered {
                width: 1145.6,
                height: 844.8,
                ..KEPT
            },
        ];
        for state in states {
            file.store(|| Some(state));
            assert_eq!(load_from(&data_dir), Some(state));
        }
        let names: Vec<_> = std::fs::read_dir(&data_dir)
            .expect("list data dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, [WINDOW_STATE_FILE], "no temporary file stays");
        let text = std::fs::read_to_string(data_dir.join(WINDOW_STATE_FILE)).expect("read");
        let json: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(json["version"], 1);
    }

    // SPEC-0014-R154
    #[test]
    fn a_broken_window_state_is_as_none() {
        let dir = TempDir::new("broken");
        assert_eq!(load_from(&dir.0), None, "missing");

        let long = GOOD.replace('{', &format!("{{\"note\":\"{}\",", "a".repeat(4096)));
        let mut broken: Vec<String> = [
            "",
            &GOOD[..GOOD.len() / 2],
            "not json",
            "[]",
            "[1,1280,860,960,380,false]",
            "null",
        ]
        .map(String::from)
        .into();
        for (from, to) in [
            ("1280", "0"),
            ("860", "0"),
            ("1280", "-1280"),
            ("860", "-860"),
            ("1280", "1e9"),
            ("860", "100001"),
            ("1280", "1e999"),
            ("1280", "NaN"),
            ("1280", "\"NaN\""),
            ("1280", "null"),
            ("\"version\":1", "\"version\":2"),
            ("\"version\":1", "\"version\":0"),
            ("\"version\":1,", ""),
            ("\"width\":1280,", ""),
            ("\"height\":860,", ""),
            ("\"x\":960,", ""),
            ("\"y\":380,", ""),
            (",\"maximized\":false", ""),
            ("960", "2147483648"),
            ("380", "-2147483649"),
        ] {
            let text = GOOD.replace(from, to);
            assert_ne!(text, GOOD, "{from} -> {to} changes nothing");
            broken.push(text);
        }
        broken.push(long);
        for text in broken {
            std::fs::write(dir.file(), &text).expect("write");
            assert_eq!(load_from(&dir.0), None, "{text}");
        }

        std::fs::write(dir.file(), [0xff, 0xfe, b'{']).expect("write");
        assert_eq!(load_from(&dir.0), None, "not UTF-8");

        for fine in [
            GOOD.to_string(),
            GOOD.replace('{', "  \n{\"later\":[1,2],"),
            GOOD.replace("1280", "1280.0"),
        ] {
            std::fs::write(dir.file(), &fine).expect("write");
            assert_eq!(load_from(&dir.0), Some(KEPT), "{fine}");
        }
    }

    // SPEC-0014-R154
    #[test]
    fn a_failed_write_does_not_stop_the_window() {
        let dir = TempDir::new("failed");
        // The data directory path is a file.
        let data_dir = dir.0.join("data");
        std::fs::write(&data_dir, "in the way").expect("write");
        let file = WindowStateFile::new(data_dir.clone());
        assert_eq!(file.load(), None);
        file.store(|| Some(KEPT));
        assert_eq!(std::fs::read(&data_dir).expect("read"), b"in the way");

        std::fs::remove_file(&data_dir).expect("remove");
        file.store(|| Some(KEPT));
        assert_eq!(
            load_from(&data_dir),
            Some(KEPT),
            "the next store tries again"
        );

        // The rename fails: a directory has the name of the file.
        std::fs::create_dir_all(dir.file().join("child")).expect("create");
        let file = WindowStateFile::new(dir.0.clone());
        file.store(|| Some(KEPT));
        let mut names = dir.names();
        names.sort();
        assert_eq!(
            names,
            ["data", WINDOW_STATE_FILE],
            "no temporary file stays"
        );
    }

    // SPEC-0014-R154
    #[test]
    fn an_unchanged_state_is_not_written() {
        let dir = TempDir::new("unchanged");
        let read = || std::fs::read_to_string(dir.file()).expect("read");
        let file = WindowStateFile::new(dir.0.clone());

        file.store(|| None);
        assert!(dir.names().is_empty(), "nothing to remember writes nothing");

        file.store(|| {
            assert!(file.written.try_lock().is_err(), "asked under the lock");
            Some(KEPT)
        });
        std::fs::write(dir.file(), "replaced").expect("write");
        file.store(|| Some(KEPT));
        file.store(|| None);
        assert_eq!(read(), "replaced");

        let moved = Remembered { x: 0, ..KEPT };
        file.store(|| Some(moved));
        assert_eq!(load_from(&dir.0), Some(moved));

        // Right after a load, the same state writes nothing.
        std::fs::write(dir.file(), GOOD).expect("write");
        let file = WindowStateFile::new(dir.0.clone());
        assert_eq!(file.load(), Some(KEPT));
        file.store(|| Some(KEPT));
        assert_eq!(read(), GOOD);
    }
}
