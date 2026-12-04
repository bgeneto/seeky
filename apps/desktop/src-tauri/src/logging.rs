//! Local diagnostics: the shell's log subscriber (SPEC-0017, WP-8.6).
//!
//! The engine crates only emit `tracing` events (SPEC-0002 §9.5.3); this
//! module is the one subscriber. It writes one line per event to a rotating
//! file in the platform log directory, through a bounded channel so no
//! emitting thread ever waits on disk (R2), redacts every path that reaches
//! it as defense in depth (R5), and captures panics to a crash file (R9).
//! Nothing here touches the network (R16).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{Layer, Registry};

/// The bundle identifier, from `tauri.conf.json` (a test keeps them equal).
pub(crate) const IDENTIFIER: &str = "ai.seeky.desktop";

/// The override for the log filter (SPEC-0017 §4.2).
pub(crate) const LOG_ENV: &str = "SEEKY_LOG";

/// Seeky crates at `info`, every dependency at `warn` (R6). `Targets` matches
/// by prefix, so `seeky` covers `seeky_engine`, `seeky_lib`, `seeky::startup`.
pub(crate) const DEFAULT_FILTER: &str = "warn,seeky=info";

/// Events buffered between the emitting threads and the file writer (R2).
const CHANNEL_CAPACITY: usize = 4096;

/// Retention limits (R3, SPEC-0017 §7 Q3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct LogLimits {
    /// A file rolls over before it would exceed this size.
    pub max_file_bytes: u64,
    /// Files whose day is older than this many days are deleted.
    pub max_age_days: u64,
    /// The directory is kept at or below this many bytes, oldest first.
    pub max_total_bytes: u64,
}

impl Default for LogLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 10 * 1024 * 1024,
            max_age_days: 7,
            max_total_bytes: 50 * 1024 * 1024,
        }
    }
}

// ---------------------------------------------------------------------------
// Directories
// ---------------------------------------------------------------------------

/// The platform log and data directories, resolved without an `AppHandle` so
/// the subscriber is in place before Tauri and the engine start (R1). They
/// match Tauri's `app_log_dir()` and `app_data_dir()` (SPEC-0017 §4.1).
pub(crate) fn default_dirs() -> Option<(PathBuf, PathBuf)> {
    #[cfg(target_os = "windows")]
    {
        let local = std::env::var_os("LOCALAPPDATA")?;
        let roaming = std::env::var_os("APPDATA")?;
        Some((
            PathBuf::from(local).join(IDENTIFIER).join("logs"),
            PathBuf::from(roaming).join(IDENTIFIER),
        ))
    }
    #[cfg(target_os = "macos")]
    {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        Some((
            home.join("Library").join("Logs").join(IDENTIFIER),
            home.join("Library")
                .join("Application Support")
                .join(IDENTIFIER),
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })?;
        Some((data.join(IDENTIFIER).join("logs"), data.join(IDENTIFIER)))
    }
}

// ---------------------------------------------------------------------------
// Redaction (R5)
// ---------------------------------------------------------------------------

/// Replaces paths with stable keyed tokens: `<path:1a2b3c4d.pdf>`.
///
/// The key is random per install and lives in the data directory, not next to
/// the logs, so a shared log folder cannot be brute-forced back to paths.
pub(crate) struct Redactor {
    key: [u8; 32],
}

impl Redactor {
    pub(crate) fn new(key: [u8; 32]) -> Self {
        Self { key }
    }

    /// Read `<data_dir>/log-key`, creating it with 32 random bytes once.
    pub(crate) fn load_or_create(data_dir: &Path) -> io::Result<Self> {
        let path = data_dir.join("log-key");
        if let Ok(bytes) = fs::read(&path)
            && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
        {
            return Ok(Self::new(key));
        }
        let mut key = [0_u8; 32];
        getrandom::fill(&mut key).map_err(|error| io::Error::other(error.to_string()))?;
        fs::create_dir_all(data_dir)?;
        fs::write(&path, key)?;
        Ok(Self::new(key))
    }

    /// The line with every absolute path replaced by its token.
    pub(crate) fn redact(&self, line: &str) -> String {
        let bytes = line.as_bytes();
        let mut out = String::with_capacity(line.len());
        let mut copied = 0;
        let mut index = 0;
        while index < bytes.len() {
            if let Some(end) = path_end(bytes, index) {
                out.push_str(&line[copied..index]);
                out.push_str(&self.token(&line[index..end]));
                copied = end;
                index = end;
            } else {
                index += 1;
            }
        }
        out.push_str(&line[copied..]);
        out
    }

    fn token(&self, path: &str) -> String {
        // Debug formatting doubles backslashes; hash the path as written so
        // the Display and Debug forms of one path share a token.
        let normalized = path.replace("\\\\", "\\");
        let hash = blake3::keyed_hash(&self.key, normalized.as_bytes());
        let hex = hash.to_hex();
        let name = normalized.rsplit(['\\', '/']).next().unwrap_or_default();
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension)
            .filter(|extension| {
                (1..=8).contains(&extension.len())
                    && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
        match extension {
            Some(extension) => format!("<path:{}.{extension}>", &hex.as_str()[..8]),
            None => format!("<path:{}>", &hex.as_str()[..8]),
        }
    }
}

/// Where a path starting at `start` ends, when one starts there.
///
/// A path starts at a drive (`C:\`, `C:/`, or Debug's `C:\\`), a UNC or
/// verbatim prefix (`\\`), or a POSIX absolute path (`/a/b`) at a token
/// boundary. Inside double quotes it runs to the closing quote, so a path
/// with spaces is caught whole; otherwise it runs to whitespace or a
/// delimiter.
fn path_end(bytes: &[u8], start: usize) -> Option<usize> {
    let previous = start.checked_sub(1).map(|index| bytes[index]);
    let at_boundary = previous.is_none_or(|byte| {
        byte.is_ascii_whitespace()
            || matches!(byte, b'=' | b'"' | b'\'' | b'(' | b'[' | b'<' | b':')
    });
    if !at_boundary {
        return None;
    }
    let rest = &bytes[start..];
    let drive = rest.len() >= 3
        && rest[0].is_ascii_alphabetic()
        && rest[1] == b':'
        && matches!(rest[2], b'\\' | b'/');
    // A drive letter glued to a word ("ab:\x") is not a path; `at_boundary`
    // checked the byte before the letter, and the letter must be alone.
    let unc = rest.len() >= 3 && rest[0] == b'\\' && rest[1] == b'\\';
    let posix = rest.len() >= 3
        && rest[0] == b'/'
        && (rest[1].is_ascii_alphanumeric() || matches!(rest[1], b'.' | b'_' | b'~'))
        && rest[1..]
            .iter()
            .take_while(|byte| !is_path_terminator(**byte))
            .any(|byte| *byte == b'/');
    if !(drive || unc || posix) {
        return None;
    }
    let quoted = previous == Some(b'"');
    let mut end = start;
    while end < bytes.len() {
        let byte = bytes[end];
        if quoted {
            // Stop at a closing quote that Debug did not escape. A quote is
            // escaped only when preceded by an odd number of backslashes, so a
            // trailing Debug backslash (`\\`) ends the path cleanly.
            if byte == b'"' && !is_escaped_quote(bytes, start, end) {
                break;
            }
        } else if byte == b' ' && unquoted_space_continues_path(bytes, end) {
            end += 1;
            continue;
        } else if is_path_terminator(byte) {
            break;
        }
        end += 1;
    }
    // A trailing sentence period or colon belongs to the text, not the path.
    while end > start + 3 && matches!(bytes[end - 1], b'.' | b':') {
        end -= 1;
    }
    Some(end)
}

fn is_escaped_quote(bytes: &[u8], start: usize, quote_pos: usize) -> bool {
    let mut backslashes = 0usize;
    let mut cursor = quote_pos;
    while cursor > start && bytes[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

/// Whether a single ASCII space inside an unquoted path is followed by another
/// path segment (containing `/` or `\` or a filename extension like `.pdf`)
/// before the next hard delimiter.
fn unquoted_space_continues_path(bytes: &[u8], space_pos: usize) -> bool {
    let next = space_pos + 1;
    if next >= bytes.len() || bytes[next].is_ascii_whitespace() {
        return false;
    }
    let mut cursor = next;
    let mut saw_dot = false;
    let mut ext_len = 0usize;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if matches!(byte, b'\\' | b'/') {
            return true;
        }
        if is_path_terminator(byte) {
            break;
        }
        if byte == b'.' && cursor > next {
            saw_dot = true;
            ext_len = 0;
        } else if saw_dot {
            if byte.is_ascii_alphanumeric() {
                ext_len += 1;
            } else {
                saw_dot = false;
                ext_len = 0;
            }
        }
        cursor += 1;
    }
    saw_dot && (1..=8).contains(&ext_len)
}

fn is_path_terminator(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}' | b'>' | b'|' | b'`'
        )
}

// ---------------------------------------------------------------------------
// Rotating file (R3)
// ---------------------------------------------------------------------------

/// `YYYY-MM-DD` (UTC) for a moment.
pub(crate) fn utc_date(time: SystemTime) -> String {
    let (year, month, day, _) = utc_parts(time);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `YYYYMMDDTHHMMSSZ` (UTC) for a moment.
fn utc_stamp(time: SystemTime) -> String {
    let (year, month, day, seconds) = utc_parts(time);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

/// Civil date and second of day from Unix time (Howard Hinnant's algorithm).
fn utc_parts(time: SystemTime) -> (i64, u32, u32, u64) {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, secs % 86_400)
}

/// Days since the Unix epoch for a `YYYY-MM-DD` string.
fn days_of(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// A log file this module owns: `seeky.<date>[.<n>].log` or `crash-*.log`.
#[derive(Debug)]
struct OwnedFile {
    path: PathBuf,
    /// `(date, index)` for a day file; crash files sort by their stamp.
    order: (String, u32),
    days: Option<i64>,
    bytes: u64,
}

fn owned_files(dir: &Path) -> Vec<OwnedFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if let Some(stem) = name
            .strip_prefix("seeky.")
            .and_then(|rest| rest.strip_suffix(".log"))
        {
            let (date, index) = match stem.split_once('.') {
                Some((date, index)) => (date, index.parse().unwrap_or(0)),
                None => (stem, 0),
            };
            if let Some(days) = days_of(date) {
                files.push(OwnedFile {
                    path: entry.path(),
                    order: (date.to_string(), index),
                    days: Some(days),
                    bytes: metadata.len(),
                });
            }
        } else if let Some(stamp) = name
            .strip_prefix("crash-")
            .and_then(|rest| rest.strip_suffix(".log"))
        {
            // `YYYYMMDDTHHMMSSZ-<pid>`: the date is the first eight digits.
            let date = stamp
                .get(..8)
                .map(|digits| format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]));
            files.push(OwnedFile {
                path: entry.path(),
                order: (date.clone().unwrap_or_default(), 0),
                days: date.as_deref().and_then(days_of),
                bytes: metadata.len(),
            });
        }
    }
    files.sort_by(|a, b| a.order.cmp(&b.order));
    files
}

/// Delete files older than the age limit, then the oldest until the
/// directory fits the total cap; `keep` is never deleted.
fn prune(dir: &Path, limits: LogLimits, today: &str, keep: Option<&Path>) {
    let Some(today_days) = days_of(today) else {
        return;
    };
    let mut files = owned_files(dir);
    files.retain(|file| {
        let expired = file.days.is_some_and(|days| {
            today_days - days >= i64::try_from(limits.max_age_days).unwrap_or(i64::MAX)
        });
        if expired && Some(file.path.as_path()) != keep {
            let _ = fs::remove_file(&file.path);
            return false;
        }
        true
    });
    let mut total: u64 = files.iter().map(|file| file.bytes).sum();
    for file in &files {
        if total <= limits.max_total_bytes {
            break;
        }
        if Some(file.path.as_path()) == keep {
            continue;
        }
        if fs::remove_file(&file.path).is_ok() {
            total = total.saturating_sub(file.bytes);
        }
    }
}

/// The day file being written, rolled by day and by size (R3).
pub(crate) struct RotatingFile {
    dir: PathBuf,
    limits: LogLimits,
    current: Option<(File, PathBuf, String, u32, u64)>,
}

impl RotatingFile {
    pub(crate) fn new(dir: PathBuf, limits: LogLimits) -> Self {
        Self {
            dir,
            limits,
            current: None,
        }
    }

    fn path_for(&self, date: &str, index: u32) -> PathBuf {
        if index == 0 {
            self.dir.join(format!("seeky.{date}.log"))
        } else {
            self.dir.join(format!("seeky.{date}.{index}.log"))
        }
    }

    fn open(&mut self, date: &str, index: u32) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = self.path_for(date, index);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        prune(&self.dir, self.limits, date, Some(&path));
        self.current = Some((file, path, date.to_string(), index, size));
        Ok(())
    }

    /// Append one line written on `date` (`YYYY-MM-DD`).
    pub(crate) fn write_line(&mut self, line: &[u8], date: &str) -> io::Result<()> {
        let needs_open = match &self.current {
            None => true,
            Some((_, _, current_date, _, _)) => current_date != date,
        };
        if needs_open {
            // Resume the day's newest file, so a restart appends.
            let index = owned_files(&self.dir)
                .iter()
                .filter(|file| file.order.0 == date && file.path.starts_with(&self.dir))
                .filter(|file| {
                    file.path
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with("seeky."))
                })
                .map(|file| file.order.1)
                .max()
                .unwrap_or(0);
            self.open(date, index)?;
        }
        let roll = self.current.as_ref().is_some_and(|(_, _, _, _, size)| {
            *size > 0 && size + line.len() as u64 > self.limits.max_file_bytes
        });
        if roll {
            let next = self
                .current
                .as_ref()
                .map(|(_, _, _, index, _)| index + 1)
                .unwrap_or(1);
            self.open(date, next)?;
        }
        if let Some((file, _, _, _, size)) = self.current.as_mut() {
            file.write_all(line)?;
            *size += line.len() as u64;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Non-blocking sink (R1, R2)
// ---------------------------------------------------------------------------

enum Message {
    Line(Vec<u8>),
    Flush(SyncSender<()>),
}

/// The emitting side: redacts a formatted event and queues it, never waiting.
pub(crate) struct LogSink {
    sender: SyncSender<Message>,
    dropped: Arc<AtomicU64>,
    redactor: Arc<Redactor>,
}

impl LogSink {
    /// A sink and the receiving end the writer thread drains.
    fn channel(
        capacity: usize,
        redactor: Arc<Redactor>,
    ) -> (Arc<Self>, Receiver<Message>, Arc<AtomicU64>) {
        let (sender, receiver) = sync_channel(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        (
            Arc::new(Self {
                sender,
                dropped: dropped.clone(),
                redactor,
            }),
            receiver,
            dropped,
        )
    }

    fn submit(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let mut line = self.redactor.redact(&text);
        if !line.ends_with('\n') {
            line.push('\n');
        }
        match self.sender.try_send(Message::Line(line.into_bytes())) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Wait until every queued line is on disk, at most `timeout`.
    pub(crate) fn flush(&self, timeout: Duration) {
        let (done, wait) = sync_channel(1);
        // Blocking send: flush runs at quit and in tests, never on a hot path,
        // and the writer thread always makes room; a gone writer returns at once.
        if self.sender.send(Message::Flush(done)).is_ok() {
            let _ = wait.recv_timeout(timeout);
        }
    }
}

/// Drain the channel into `file` until every sender is gone.
fn spawn_writer(
    receiver: Receiver<Message>,
    mut file: RotatingFile,
    dropped: Arc<AtomicU64>,
) -> io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("seeky-log-writer".into())
        .spawn(move || {
            for message in receiver {
                let now = SystemTime::now();
                let date = utc_date(now);
                let lost = dropped.swap(0, Ordering::Relaxed);
                if lost > 0 {
                    let notice = format!(
                        "{} WARN seeky::logging: dropped {lost} log events while the writer was busy\n",
                        utc_stamp(now)
                    );
                    let _ = file.write_line(notice.as_bytes(), &date);
                }
                match message {
                    Message::Line(line) => {
                        let _ = file.write_line(&line, &date);
                    }
                    Message::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
}

/// One event's bytes, handed to the sink when the formatter drops it.
pub(crate) struct EventWriter {
    buffer: Vec<u8>,
    sink: Arc<LogSink>,
}

impl Write for EventWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for EventWriter {
    fn drop(&mut self) {
        if !self.buffer.is_empty() {
            self.sink.submit(&self.buffer);
        }
    }
}

/// `MakeWriter` for the file layer: one buffer per event.
#[derive(Clone)]
pub(crate) struct SinkWriter(Arc<LogSink>);

impl<'a> MakeWriter<'a> for SinkWriter {
    type Writer = EventWriter;

    fn make_writer(&'a self) -> Self::Writer {
        EventWriter {
            buffer: Vec::with_capacity(256),
            sink: self.0.clone(),
        }
    }
}

/// One stderr event buffer redacted through [`Redactor`] before writing.
struct RedactingStderrEvent {
    buffer: Vec<u8>,
    redactor: Arc<Redactor>,
}

impl Write for RedactingStderrEvent {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for RedactingStderrEvent {
    fn drop(&mut self) {
        if !self.buffer.is_empty() {
            let text = String::from_utf8_lossy(&self.buffer);
            let redacted = self.redactor.redact(&text);
            let mut stderr = io::stderr().lock();
            let _ = stderr.write_all(redacted.as_bytes());
        }
    }
}

#[derive(Clone)]
struct RedactingStderrWriter(Arc<Redactor>);

impl<'a> MakeWriter<'a> for RedactingStderrWriter {
    type Writer = RedactingStderrEvent;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingStderrEvent {
            buffer: Vec::with_capacity(256),
            redactor: self.0.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Subscriber (R1, R6)
// ---------------------------------------------------------------------------

/// The filter: `SEEKY_LOG` when it parses, else the default (R6).
pub(crate) fn filter_from(value: Option<&str>) -> Targets {
    value
        .and_then(|directives| directives.parse::<Targets>().ok())
        .unwrap_or_else(|| {
            DEFAULT_FILTER
                .parse()
                .unwrap_or_else(|_| Targets::new().with_default(tracing::Level::INFO))
        })
}

/// The filter "Detailed logging" applies for the current run (R6): Seeky
/// crates at `debug`, dependencies at `warn`. It replaces `SEEKY_LOG` while
/// on; turning it off restores the filter the run started with.
pub(crate) fn detailed_filter() -> Targets {
    Targets::new()
        .with_default(tracing::Level::WARN)
        .with_target("seeky", tracing::Level::DEBUG)
}

/// Swaps the file layer's filter at run time (R6).
type FilterReload = Box<dyn Fn(Targets) -> bool + Send + Sync>;

/// What the running app keeps of its logging: the directory, the sink, and
/// the file filter's run-time switch.
pub(crate) struct LogHandle {
    pub dir: PathBuf,
    sink: Arc<LogSink>,
    pub redactor: Arc<Redactor>,
    base_filter: Targets,
    reload: FilterReload,
    detailed: AtomicBool,
}

impl LogHandle {
    /// Whether "Detailed logging" is on for this run (R6).
    pub(crate) fn detailed(&self) -> bool {
        self.detailed.load(Ordering::SeqCst)
    }

    /// Turn "Detailed logging" on or off for this run; returns the state now
    /// in force. Never persisted (R6).
    pub(crate) fn set_detailed(&self, enabled: bool) -> bool {
        let filter = if enabled {
            detailed_filter()
        } else {
            self.base_filter.clone()
        };
        if (self.reload)(filter) {
            self.detailed.store(enabled, Ordering::SeqCst);
        }
        self.detailed()
    }
}

/// The installed log's handle, when file logging is on.
pub(crate) fn handle() -> Option<&'static LogHandle> {
    HANDLE.get()
}

#[cfg(test)]
impl LogHandle {
    /// Wait until every queued line is on disk, at most `timeout`.
    pub(crate) fn flush(&self, timeout: Duration) {
        self.sink.flush(timeout);
    }
}

static HANDLE: OnceLock<LogHandle> = OnceLock::new();

/// Flush the installed log within `timeout` (used at quit).
pub(crate) fn flush(timeout: Duration) {
    if let Some(handle) = HANDLE.get() {
        handle.sink.flush(timeout);
    }
}

/// Build the file subscriber over `log_dir` without installing it, so tests
/// can scope it with `tracing::subscriber::with_default`.
pub(crate) fn build(
    log_dir: &Path,
    limits: LogLimits,
    redactor: Arc<Redactor>,
    filter: Targets,
    stderr: bool,
) -> io::Result<(impl tracing::Subscriber + Send + Sync + 'static, LogHandle)> {
    fs::create_dir_all(log_dir)?;
    let (sink, receiver, dropped) = LogSink::channel(CHANNEL_CAPACITY, redactor.clone());
    spawn_writer(
        receiver,
        RotatingFile::new(log_dir.to_path_buf(), limits),
        dropped,
    )?;
    let (file_filter, reload) = tracing_subscriber::reload::Layer::new(filter.clone());
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_thread_names(true)
        .with_writer(SinkWriter(sink.clone()))
        .with_filter(file_filter);
    let stderr_layer = stderr.then(|| {
        tracing_subscriber::fmt::layer()
            .with_target(true)
            .with_writer(RedactingStderrWriter(redactor.clone()))
            .with_filter(filter.clone())
    });
    let subscriber = Registry::default().with(file_layer).with(stderr_layer);
    Ok((
        subscriber,
        LogHandle {
            dir: log_dir.to_path_buf(),
            sink,
            redactor,
            base_filter: filter,
            reload: Box::new(move |targets| reload.reload(targets).is_ok()),
            detailed: AtomicBool::new(false),
        },
    ))
}

/// Install logging for the app (R1): the file subscriber, the panic hook, and
/// stderr output in debug builds or with `SEEKY_STARTUP_LOG=1`. A failure
/// leaves the app running with stderr logging only and one stderr line.
pub(crate) fn init() {
    let stderr = cfg!(debug_assertions)
        || std::env::var_os("SEEKY_STARTUP_LOG").is_some_and(|value| value == "1");
    let filter = filter_from(std::env::var(LOG_ENV).ok().as_deref());
    let installed = default_dirs().and_then(|(log_dir, data_dir)| {
        let redactor = Arc::new(Redactor::load_or_create(&data_dir).ok()?);
        let (subscriber, handle) = build(
            &log_dir,
            LogLimits::default(),
            redactor,
            filter.clone(),
            stderr,
        )
        .ok()?;
        tracing::subscriber::set_global_default(subscriber).ok()?;
        install_panic_hook(handle.dir.clone(), handle.redactor.clone());
        let _ = HANDLE.set(handle);
        Some(())
    });
    if installed.is_none() {
        let _ = writeln!(
            io::stderr(),
            "seeky: file logging is unavailable; continuing without a log file"
        );
        if stderr {
            let _ = tracing::subscriber::set_global_default(
                Registry::default().with(
                    tracing_subscriber::fmt::layer()
                        .with_writer(io::stderr)
                        .with_filter(filter),
                ),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Panic capture (R9)
// ---------------------------------------------------------------------------

/// Write a crash file synchronously on every panic, then log it and run the
/// previous hook (R9). The message is redacted like any log line.
pub(crate) fn install_panic_hook(log_dir: PathBuf, redactor: Arc<Redactor>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_string());
        let message = redactor.redact(&message);
        let location = info
            .location()
            .map(|location| {
                redactor.redact(&format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                ))
            })
            .unwrap_or_else(|| "unknown".to_string());
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let now = SystemTime::now();
        let body = format!(
            "time: {}\napp_version: {}\nthread: {thread}\nlocation: {location}\nmessage: {message}\n",
            utc_stamp(now),
            env!("CARGO_PKG_VERSION"),
        );
        let path = log_dir.join(format!(
            "crash-{}-{}.log",
            utc_stamp(now),
            std::process::id()
        ));
        let _ = fs::create_dir_all(&log_dir).and_then(|()| fs::write(&path, body));
        tracing::error!(target: "seeky::panic", thread = %thread, location = %location, "panic: {message}");
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];

    /// A per-test directory under the process temp directory.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("seeky-logging-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("scratch dir");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read_all(dir: &Path) -> String {
        let mut text = String::new();
        for file in owned_files(dir) {
            text.push_str(&fs::read_to_string(&file.path).unwrap_or_default());
        }
        text
    }

    /// The bundle identifier the directories use is the configured one.
    #[test]
    fn identifier_matches_the_tauri_config() {
        let config = include_str!("../tauri.conf.json");
        assert!(config.contains(&format!("\"identifier\": \"{IDENTIFIER}\"")));
    }

    // SPEC-0017-R1, R6: Seeky events reach the file through the subscriber; a
    // dependency's `info` does not, and its `warn` does.
    #[test]
    fn subscriber_writes_engine_events_to_the_log_file() {
        let scratch = Scratch::new("subscriber");
        let (subscriber, handle) = build(
            &scratch.0,
            LogLimits::default(),
            Arc::new(Redactor::new(KEY)),
            filter_from(None),
            false,
        )
        .expect("subscriber");
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "seeky_engine::indexing", lane = "semantic", "lane drained");
            tracing::info!(target: "hyper::client", "dependency chatter");
            tracing::warn!(target: "hyper::client", "dependency warning");
        });
        handle.sink.flush(Duration::from_secs(5));
        let text = read_all(&scratch.0);
        assert!(text.contains("seeky_engine::indexing"), "{text}");
        assert!(
            text.contains("lane drained") && text.contains("lane=\"semantic\""),
            "{text}"
        );
        assert!(!text.contains("dependency chatter"), "{text}");
        assert!(text.contains("dependency warning"), "{text}");
        assert!(text.contains(" INFO ") && text.contains(" WARN "), "{text}");
    }

    // SPEC-0017-R6: "Detailed logging" raises Seeky crates to `debug` for the
    // run and turning it off restores the starting filter.
    #[test]
    fn detailed_logging_switch_raises_seeky_to_debug_for_the_run() {
        let scratch = Scratch::new("detailed");
        let (subscriber, handle) = build(
            &scratch.0,
            LogLimits::default(),
            Arc::new(Redactor::new(KEY)),
            filter_from(None),
            false,
        )
        .expect("subscriber");
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(target: "seeky_engine::indexing", "debug before the switch");
            assert!(handle.set_detailed(true));
            assert!(handle.detailed());
            tracing::debug!(target: "seeky_engine::indexing", "debug while detailed");
            tracing::debug!(target: "hyper::client", "dependency debug while detailed");
            assert!(!handle.set_detailed(false));
            tracing::debug!(target: "seeky_engine::indexing", "debug after the switch");
            tracing::info!(target: "seeky_engine::indexing", "info after the switch");
        });
        handle.sink.flush(Duration::from_secs(5));
        let text = read_all(&scratch.0);
        assert!(text.contains("debug while detailed"), "{text}");
        assert!(!text.contains("debug before the switch"), "{text}");
        assert!(!text.contains("debug after the switch"), "{text}");
        assert!(!text.contains("dependency debug"), "{text}");
        assert!(text.contains("info after the switch"), "{text}");
    }

    // SPEC-0017-R6: `SEEKY_LOG` overrides the default; an unparsable value
    // keeps the default.
    #[test]
    fn default_and_env_filter_levels() {
        use tracing::Level;
        let default = filter_from(None);
        assert!(default.would_enable("seeky_engine::indexing", &Level::INFO));
        assert!(default.would_enable("seeky::startup", &Level::INFO));
        assert!(!default.would_enable("seeky_engine::indexing", &Level::DEBUG));
        assert!(!default.would_enable("notify::windows", &Level::INFO));
        assert!(default.would_enable("notify::windows", &Level::WARN));
        let custom = filter_from(Some("warn,seeky_engine=debug"));
        assert!(custom.would_enable("seeky_engine::indexing", &Level::DEBUG));
        assert!(!custom.would_enable("seeky_store::db", &Level::INFO));
        let broken = filter_from(Some("seeky_engine=loud"));
        assert!(broken.would_enable("seeky_engine::indexing", &Level::INFO));
        assert!(!broken.would_enable("seeky_engine::indexing", &Level::DEBUG));
    }

    // SPEC-0017-R2: a full channel drops events instead of blocking, and the
    // writer reports the count once it drains again.
    #[test]
    fn full_channel_drops_and_reports_the_count() {
        let scratch = Scratch::new("dropped");
        let (sink, receiver, dropped) = LogSink::channel(1, Arc::new(Redactor::new(KEY)));
        sink.submit(b"first line");
        sink.submit(b"second line");
        sink.submit(b"third line");
        assert_eq!(
            dropped.load(Ordering::Relaxed),
            2,
            "two events found the channel full"
        );
        spawn_writer(
            receiver,
            RotatingFile::new(scratch.0.clone(), LogLimits::default()),
            dropped,
        )
        .expect("writer");
        sink.flush(Duration::from_secs(5));
        let text = read_all(&scratch.0);
        assert!(text.contains("first line"), "{text}");
        assert!(
            !text.contains("second line") && !text.contains("third line"),
            "{text}"
        );
        assert!(text.contains("dropped 2 log events"), "{text}");
    }

    // SPEC-0017-R3: a file rolls over at the size limit and a new day starts
    // a new file; a restart appends to the day's newest file.
    #[test]
    fn rotation_by_size_and_day() {
        let scratch = Scratch::new("rotation");
        let limits = LogLimits {
            max_file_bytes: 64,
            max_age_days: 7,
            max_total_bytes: u64::MAX,
        };
        let line = [b'x'; 40];
        let mut file = RotatingFile::new(scratch.0.clone(), limits);
        file.write_line(&line, "2026-12-01").expect("write");
        file.write_line(&line, "2026-12-01").expect("write");
        file.write_line(&line, "2026-12-02").expect("write");
        drop(file);
        let mut file = RotatingFile::new(scratch.0.clone(), limits);
        file.write_line(b"after restart\n", "2026-12-02")
            .expect("write");
        let names: Vec<String> = owned_files(&scratch.0)
            .iter()
            .map(|file| file.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "seeky.2026-12-01.log",
                "seeky.2026-12-01.1.log",
                "seeky.2026-12-02.log"
            ]
        );
        let latest = fs::read_to_string(scratch.0.join("seeky.2026-12-02.log")).unwrap();
        assert!(latest.ends_with("after restart\n"), "{latest}");
    }

    // SPEC-0017-R3: files past the age limit go, then the oldest until the
    // directory fits the total cap; the file being written is kept.
    #[test]
    fn total_cap_deletes_oldest_first() {
        let scratch = Scratch::new("prune");
        for name in [
            "seeky.2026-11-20.log",
            "seeky.2026-11-30.log",
            "seeky.2026-12-01.log",
            "crash-20261129T101010Z-42.log",
            "seeky.2026-12-02.log",
            "unrelated.txt",
        ] {
            fs::write(scratch.0.join(name), [b'x'; 100]).unwrap();
        }
        let limits = LogLimits {
            max_file_bytes: 1_000,
            max_age_days: 7,
            max_total_bytes: 250,
        };
        prune(
            &scratch.0,
            limits,
            "2026-12-02",
            Some(&scratch.0.join("seeky.2026-12-02.log")),
        );
        let mut left: Vec<String> = fs::read_dir(&scratch.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        // 11-20 is past seven days; of the rest (400 B) the two oldest (the
        // 11-29 crash file and 11-30) go to reach 250 B; the current file and
        // foreign files stay.
        assert_eq!(
            left,
            [
                "seeky.2026-12-01.log",
                "seeky.2026-12-02.log",
                "unrelated.txt"
            ],
            "oldest first"
        );
    }

    // SPEC-0017-R5: paths become stable keyed tokens that keep the extension.
    #[test]
    fn paths_are_replaced_by_stable_keyed_tokens() {
        let redactor = Redactor::new(KEY);
        let line = r"WARN failed to read C:\Users\someone\Docs\report.pdf: access denied";
        let redacted = redactor.redact(line);
        assert!(
            !redacted.contains("someone") && !redacted.contains("report"),
            "{redacted}"
        );
        assert!(redacted.contains(".pdf>"), "{redacted}");
        assert!(redacted.ends_with(": access denied"), "{redacted}");
        // Display and Debug forms of one path share a token.
        let debug = redactor.redact(r#"path="C:\\Users\\someone\\Docs\\report.pdf""#);
        let token = |text: &str| {
            let start = text.find("<path:").unwrap();
            text[start..start + 15].to_string()
        };
        assert_eq!(token(&redacted), token(&debug));
        // Another key gives another token.
        let other = Redactor::new([9; 32]).redact(line);
        assert_ne!(token(&redacted), token(&other));
        // Text without a path is untouched.
        let plain = "INFO lane=semantic rate=0.7/s 3/4 files, ratio 1:2";
        assert_eq!(redactor.redact(plain), plain);
    }

    // SPEC-0017-R5: drive, forward-slash, UNC, verbatim, POSIX, and a quoted
    // path with spaces are all caught whole.
    #[test]
    fn windows_unc_and_posix_paths_are_all_caught() {
        let redactor = Redactor::new(KEY);
        for (line, secret) in [
            (r"open D:/Projects/secret-plan.docx failed", "secret-plan"),
            (r"root \\fileserver\share\private\notes.txt gone", "private"),
            (r"canonical \\?\C:\Users\someone\a.txt", "someone"),
            ("watching /home/someone/Documents: ok", "someone"),
            ("mac /Users/someone/Library/x.key", "someone"),
            (
                r#"error path="C:\\My Files\\Tax Return 2026.pdf" kind=io"#,
                "Tax Return",
            ),
        ] {
            let redacted = redactor.redact(line);
            assert!(!redacted.contains(secret), "{line} -> {redacted}");
            assert!(redacted.contains("<path:"), "{line} -> {redacted}");
        }
        let quoted = redactor.redact(r#"error path="C:\\My Files\\Tax Return 2026.pdf" kind=io"#);
        assert!(quoted.ends_with(".pdf>\" kind=io"), "{quoted}");

        // Unquoted path with spaces must redact the entire path including
        // username, folder names, and filename.
        let unquoted =
            redactor.redact(r"failed opening C:\Users\Alice Smith\My Docs\tax 2026.pdf, retrying");
        assert!(!unquoted.contains("Alice"), "{unquoted}");
        assert!(!unquoted.contains("Smith"), "{unquoted}");
        assert!(!unquoted.contains("My Docs"), "{unquoted}");
        assert!(!unquoted.contains("tax 2026"), "{unquoted}");
        assert!(unquoted.ends_with(".pdf>, retrying"), "{unquoted}");

        // Debug-escaped trailing backslash (`\\"` is an even number of
        // backslashes before the closing quote) must not swallow the rest of
        // the line.
        let trailing = redactor.redact(r#"root="C:\\Users\\Alice\\" status=ok"#);
        assert!(!trailing.contains("Alice"), "{trailing}");
        assert!(trailing.ends_with("\" status=ok"), "{trailing}");
    }

    /// The child half of `panic_writes_a_crash_file_before_unwinding`.
    const CRASH_CHILD_ENV: &str = "SEEKY_LOGGING_CRASH_DIR";

    // SPEC-0017-R9: a panic writes a crash file with the redacted message,
    // location, and thread, before the process unwinds.
    #[test]
    fn panic_writes_a_crash_file_before_unwinding() {
        if let Ok(dir) = std::env::var(CRASH_CHILD_ENV) {
            install_panic_hook(PathBuf::from(dir), Arc::new(Redactor::new(KEY)));
            std::thread::Builder::new()
                .name("crash-probe".into())
                .spawn(|| panic!(r"cannot open C:\Users\someone\secret.pdf"))
                .expect("thread")
                .join()
                .expect_err("the probe panics");
            std::process::exit(0);
        }
        let scratch = Scratch::new("crash");
        let output = std::process::Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--exact",
                "logging::tests::panic_writes_a_crash_file_before_unwinding",
            ])
            .env(CRASH_CHILD_ENV, &scratch.0)
            .output()
            .expect("child");
        assert!(output.status.success(), "{output:?}");
        let crash = fs::read_dir(&scratch.0)
            .expect("dir")
            .flatten()
            .find(|entry| entry.file_name().to_string_lossy().starts_with("crash-"))
            .expect("a crash file");
        let text = fs::read_to_string(crash.path()).expect("read");
        assert!(text.contains("thread: crash-probe"), "{text}");
        assert!(text.contains("logging.rs:"), "{text}");
        assert!(
            text.contains("message: cannot open <path:") && text.contains(".pdf>"),
            "{text}"
        );
        assert!(!text.contains("someone"), "{text}");
    }

    #[test]
    fn utc_dates_round_trip() {
        let time = UNIX_EPOCH + Duration::from_secs(1_796_256_000 + 3_723);
        assert_eq!(utc_date(time), "2026-12-03");
        assert_eq!(utc_stamp(time), "20261203T010203Z");
        assert_eq!(days_of("2026-12-03"), Some(1_796_256_000 / 86_400));
        assert_eq!(days_of("1970-01-01"), Some(0));
        assert_eq!(
            days_of("2024-02-29").map(|days| days + 1),
            days_of("2024-03-01")
        );
        assert_eq!(days_of("not-a-date"), None);
    }
}
