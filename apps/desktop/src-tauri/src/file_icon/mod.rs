//! OS file-type icons for result rows (SPEC-0014 v0.10, R88–R92, §4.18).
//!
//! The shell asks the operating system for the default icon of a file *type*,
//! named by its extension alone. No path, file name, or document id ever
//! reaches this module, and no user file is opened, stat'd, or enumerated
//! (ADR-0015, §4.8.1). The platform lookups live in `windows.rs` and
//! `macos.rs`, the only files of this crate with `unsafe` (R92, SPEC-0001
//! §5.3); everything here is safe and tested with a fake provider.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// The most cache entries the shell keeps (R89).
pub const MAX_CACHED_EXTENSIONS: usize = 256;
/// The largest icon edge the command returns, in pixels (R88).
pub const MAX_ICON_EDGE: u32 = 64;
/// The SPEC-0002 §9.4.3 extension grammar's length bound.
const MAX_EXTENSION_LEN: usize = 24;

/// One OS icon lookup. Implementations return a square PNG of at most
/// [`MAX_ICON_EDGE`] pixels, or `None`; they never panic on a valid extension.
pub trait FileTypeIconProvider: Send + Sync {
    fn icon_png(&self, extension: &str) -> Option<Vec<u8>>;
}

/// The SPEC-0002 §9.4.3 extension grammar after trimming, stripping leading
/// dots, and lowercasing: 1–24 bytes of `[a-z0-9+_-]`. Anything else, which
/// includes every path separator, `.`, `:`, and NUL, is `None` (R88).
pub fn normalise_extension(raw: &str) -> Option<String> {
    let lowered = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    let valid = !lowered.is_empty()
        && lowered.len() <= MAX_EXTENSION_LEN
        && lowered.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'+' | b'_' | b'-')
        });
    valid.then_some(lowered)
}

type Outcome = Option<Arc<[u8]>>;
type Slot = Arc<OnceLock<Outcome>>;

#[derive(Default)]
struct Slots {
    /// Kept for the life of the process, at most `MAX_CACHED_EXTENSIONS`.
    stored: HashMap<String, Slot>,
    /// Past the bound: in flight only, removed once answered (R89, D-0190
    /// note 6), so concurrent callers still share one lookup.
    in_flight: HashMap<String, Slot>,
}

/// A per-extension, single-flight, bounded cache over a provider (R89).
pub struct FileTypeIcons {
    provider: Arc<dyn FileTypeIconProvider>,
    slots: Mutex<Slots>,
}

impl FileTypeIcons {
    pub fn new(provider: Arc<dyn FileTypeIconProvider>) -> Self {
        Self {
            provider,
            slots: Mutex::new(Slots::default()),
        }
    }

    /// The provider for the platform this build targets: Windows and macOS
    /// look the icon up; every other platform has none in v0.10 (R88).
    pub fn system() -> Self {
        Self::new(system_provider())
    }

    /// The icon for a raw extension, or `None`. Blocking: call it off the main
    /// thread. An invalid extension returns before any lookup or cache entry.
    pub fn icon(&self, raw_extension: &str) -> Outcome {
        let extension = normalise_extension(raw_extension)?;
        let (slot, stored) = self.slot(&extension)?;
        let outcome = slot
            .get_or_init(|| self.provider.icon_png(&extension).map(Arc::from))
            .clone();
        if !stored
            && let Ok(mut slots) = self.slots.lock()
            && slots
                .in_flight
                .get(&extension)
                .is_some_and(|current| Arc::ptr_eq(current, &slot))
        {
            slots.in_flight.remove(&extension);
        }
        outcome
    }

    /// The slot for `extension`, and whether it is kept after it is answered.
    fn slot(&self, extension: &str) -> Option<(Slot, bool)> {
        let mut slots = self.slots.lock().ok()?;
        if let Some(slot) = slots.stored.get(extension) {
            return Some((Arc::clone(slot), true));
        }
        if slots.stored.len() < MAX_CACHED_EXTENSIONS {
            let slot = Slot::default();
            slots.stored.insert(extension.to_owned(), Arc::clone(&slot));
            return Some((slot, true));
        }
        let slot = slots
            .in_flight
            .entry(extension.to_owned())
            .or_default()
            .clone();
        Some((slot, false))
    }

    #[cfg(test)]
    fn stored_len(&self) -> usize {
        self.slots
            .lock()
            .map(|slots| slots.stored.len())
            .unwrap_or(0)
    }
}

#[cfg(windows)]
fn system_provider() -> Arc<dyn FileTypeIconProvider> {
    Arc::new(windows::WindowsIcons)
}

#[cfg(target_os = "macos")]
fn system_provider() -> Arc<dyn FileTypeIconProvider> {
    Arc::new(macos::MacIcons)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_provider() -> Arc<dyn FileTypeIconProvider> {
    Arc::new(NoIcons)
}

/// Linux and every other platform in v0.10 (§7.7 Q1).
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
struct NoIcons;

impl FileTypeIconProvider for NoIcons {
    fn icon_png(&self, _extension: &str) -> Option<Vec<u8>> {
        None
    }
}

/// Encodes straight-alpha RGBA as a square PNG of at most [`MAX_ICON_EDGE`]
/// pixels: a non-square image is centred on a transparent square, and a
/// larger one is downscaled (R88, D-0190 note 3).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn encode_square_png(width: u32, height: u32, rgba: Vec<u8>) -> Option<Vec<u8>> {
    use image::{ImageFormat, RgbaImage, imageops};

    let image = RgbaImage::from_raw(width, height, rgba)?;
    let edge = width.max(height);
    let square = if width == height {
        image
    } else {
        let mut canvas = RgbaImage::new(edge, edge);
        let x = i64::from((edge - width) / 2);
        let y = i64::from((edge - height) / 2);
        imageops::overlay(&mut canvas, &image, x, y);
        canvas
    };
    let fitted = if edge > MAX_ICON_EDGE {
        imageops::resize(
            &square,
            MAX_ICON_EDGE,
            MAX_ICON_EDGE,
            imageops::FilterType::Lanczos3,
        )
    } else {
        square
    };
    let mut png = std::io::Cursor::new(Vec::new());
    fitted.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// `get_file_type_icon(extension)` (SPEC-0014 §4.18): PNG bytes, or zero
/// bytes for "no icon". It never fails and never logs the extension (R88).
#[tauri::command]
pub async fn get_file_type_icon(app: tauri::AppHandle, extension: String) -> tauri::ipc::Response {
    use tauri::Manager;

    let Some(icons) = app
        .try_state::<Arc<FileTypeIcons>>()
        .map(|state| Arc::clone(state.inner()))
    else {
        return tauri::ipc::Response::new(Vec::new());
    };
    // R89: off the main thread; the Windows provider initialises COM on the
    // blocking-pool thread it runs on.
    let bytes = tauri::async_runtime::spawn_blocking(move || icons.icon(&extension))
        .await
        .ok()
        .flatten()
        .map(|png| png.to_vec())
        .unwrap_or_default();
    tauri::ipc::Response::new(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    /// Records every extension it is asked for; answers `None` for `none`.
    #[derive(Default)]
    struct FakeProvider {
        seen: Mutex<Vec<String>>,
        calls: AtomicUsize,
        delay: Option<Duration>,
    }

    impl FileTypeIconProvider for FakeProvider {
        fn icon_png(&self, extension: &str) -> Option<Vec<u8>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(delay) = self.delay {
                thread::sleep(delay);
            }
            if let Ok(mut seen) = self.seen.lock() {
                seen.push(extension.to_owned());
            }
            (extension != "none").then(|| extension.as_bytes().to_vec())
        }
    }

    fn icons(provider: &Arc<FakeProvider>) -> FileTypeIcons {
        FileTypeIcons::new(Arc::clone(provider) as Arc<dyn FileTypeIconProvider>)
    }

    /// SPEC-0014-R88: a path, a file name, or anything outside the extension
    /// grammar returns empty before any lookup.
    #[test]
    fn icon_request_rejects_a_path_or_invalid_extension() {
        let provider = Arc::new(FakeProvider::default());
        let icons = icons(&provider);
        for bad in [
            "",
            "   ",
            "C:\\Users\\x\\a.pdf",
            "/home/x/a.pdf",
            "a.pdf",
            "..\\pdf",
            "pdf:stream",
            "pd\0f",
            "pdf/",
            "pdf x",
            "ééé",
            "abcdefghijklmnopqrstuvwxy",
        ] {
            assert_eq!(icons.icon(bad), None, "{bad:?} is refused");
        }
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(icons.stored_len(), 0, "a refused input adds no entry");
    }

    /// SPEC-0014-R88: the provider sees only the normalised extension.
    #[test]
    fn icon_provider_receives_only_the_extension() {
        let provider = Arc::new(FakeProvider::default());
        let icons = icons(&provider);
        assert!(icons.icon(".PDF").is_some());
        assert!(icons.icon(" Docx ").is_some());
        assert!(icons.icon("c++").is_some());
        let seen = provider
            .seen
            .lock()
            .map(|seen| seen.clone())
            .unwrap_or_default();
        assert_eq!(seen, ["pdf", "docx", "c++"]);
    }

    /// SPEC-0014-R88: a failed lookup is an empty answer, never an error.
    #[test]
    fn failed_lookup_returns_empty_not_an_error() {
        let provider = Arc::new(FakeProvider::default());
        let icons = icons(&provider);
        assert_eq!(icons.icon("none"), None);
    }

    /// SPEC-0014-R88: Linux has no lookup in v0.10.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_has_no_icon_lookup() {
        assert_eq!(FileTypeIcons::system().icon("pdf"), None);
    }

    /// SPEC-0014-R89: one OS call per extension for the life of the process.
    #[test]
    fn icon_lookup_is_cached_per_extension() {
        let provider = Arc::new(FakeProvider::default());
        let icons = icons(&provider);
        let first = icons.icon("pdf");
        let second = icons.icon(".PDF");
        assert_eq!(first, second);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    }

    /// SPEC-0014-R89: "no icon" is cached too, so a type without an
    /// association is not looked up again.
    #[test]
    fn empty_outcome_is_cached_too() {
        let provider = Arc::new(FakeProvider::default());
        let icons = icons(&provider);
        assert_eq!(icons.icon("none"), None);
        assert_eq!(icons.icon("none"), None);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    }

    /// SPEC-0014-R89: at most 256 entries; past the bound an answer is still
    /// returned but not stored.
    #[test]
    fn icon_cache_holds_at_most_256_entries() {
        let provider = Arc::new(FakeProvider::default());
        let icons = icons(&provider);
        for n in 0..MAX_CACHED_EXTENSIONS + 10 {
            assert!(icons.icon(&format!("e{n}")).is_some());
        }
        assert_eq!(icons.stored_len(), MAX_CACHED_EXTENSIONS);
        let calls = provider.calls.load(Ordering::SeqCst);
        assert!(icons.icon("e0").is_some(), "a stored entry is served");
        assert!(
            icons.icon("e300").is_some(),
            "an overflow entry is looked up"
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), calls + 1);
    }

    /// SPEC-0014-R89: concurrent requests for one extension share one lookup,
    /// below and past the bound (D-0190 note 6).
    #[test]
    fn concurrent_requests_share_one_lookup() {
        for prefill in [0, MAX_CACHED_EXTENSIONS] {
            let provider = Arc::new(FakeProvider {
                delay: Some(Duration::from_millis(50)),
                ..FakeProvider::default()
            });
            let icons = Arc::new(icons(&provider));
            for n in 0..prefill {
                icons
                    .slots
                    .lock()
                    .map(|mut slots| {
                        slots.stored.insert(format!("p{n}"), Slot::default());
                    })
                    .ok();
            }
            let barrier = Arc::new(Barrier::new(8));
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let icons = Arc::clone(&icons);
                    let barrier = Arc::clone(&barrier);
                    thread::spawn(move || {
                        barrier.wait();
                        icons.icon("pdf")
                    })
                })
                .collect();
            for handle in handles {
                assert_eq!(handle.join().ok().flatten().as_deref(), Some(&b"pdf"[..]));
            }
            assert_eq!(
                provider.calls.load(Ordering::SeqCst),
                1,
                "prefill {prefill}"
            );
        }
    }

    fn shell_source(relative: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// SPEC-0014-R88 (inspection, run on every platform): the macOS lookup
    /// gives the OS only the content type derived from the extension, never a
    /// URL, a path, or a file.
    #[test]
    fn macos_icon_lookup_uses_the_content_type_only() {
        let source = shell_source("src/file_icon/macos.rs");
        assert!(
            source.contains("UTType::typeWithFilenameExtension(&NSString::from_str(extension))")
        );
        assert!(source.contains(".iconForContentType(&content_type)"));
        for forbidden in [
            "iconForFile",
            "NSURL",
            "fileURLWithPath",
            "contentsOfFile",
            "std::fs",
        ] {
            assert!(!source.contains(forbidden), "macos.rs uses {forbidden}");
        }
    }

    /// SPEC-0014-R92 / SPEC-0001 §5.3 (inspection): `unsafe` in the shell
    /// lives only in the audited platform modules (`file_icon/` and
    /// `system_info.rs`), and every block there has a SAFETY comment.
    #[test]
    fn unsafe_is_confined_to_the_file_icon_module() {
        let allowed = [
            "file_clipboard/windows.rs",
            "file_icon/windows.rs",
            "file_icon/macos.rs",
            "system_info.rs",
        ];
        // Built at run time so this test's own source does not match them.
        let block = ["unsafe", " {"].concat();
        let function = ["unsafe", " fn"].concat();
        let allow = ["allow(", "unsafe_code)"].concat();
        let safety_marker = ["// ", "SAFETY:"].concat();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![root.clone()];
        let mut checked = 0;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let relative = path
                    .strip_prefix(&root)
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let source = std::fs::read_to_string(&path).unwrap_or_default();
                let blocks = source.matches(&block).count() + source.matches(&function).count();
                if allowed.contains(&relative.as_str()) {
                    let allows = source.matches(&allow).count();
                    let safety = source.matches(&safety_marker).count();
                    assert!(
                        safety >= allows,
                        "{relative}: every allowed unsafe item has a SAFETY comment"
                    );
                } else {
                    assert_eq!(blocks, 0, "{relative} has unsafe code");
                    assert!(!source.contains(&allow), "{relative} allows unsafe");
                }
                checked += 1;
            }
        }
        assert!(checked > 5, "the shell sources were scanned");
    }

    /// SPEC-0014-R88: the encoder always yields a square PNG of at most 64 px.
    #[test]
    fn encoder_squares_and_bounds_the_icon() {
        for (width, height) in [(48, 48), (256, 256), (40, 32), (100, 70)] {
            let rgba = vec![200u8; (width * height * 4) as usize];
            let png = encode_square_png(width, height, rgba);
            let decoded = png.and_then(|png| image::load_from_memory(&png).ok());
            let decoded = decoded.map(|image| (image.width(), image.height()));
            let edge = width.max(height).min(MAX_ICON_EDGE);
            assert_eq!(decoded, Some((edge, edge)), "{width}x{height}");
        }
        assert_eq!(encode_square_png(2, 2, vec![0; 3]), None, "short buffer");
    }
}
