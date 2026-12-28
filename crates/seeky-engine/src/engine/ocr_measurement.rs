//! A new OCR model is measured once, when the old one was (SPEC-0012-R72,
//! ADR-0131). A file beside the measurements says that the test is due. It goes
//! before the test begins, so that a crash or a failure never repeats it.

use super::{
    Arc, Background, CancelToken, Engine, Inner, Ordering, SpeedTest, has_webgpu,
    measurements_path, named_ocr_dir, provider_registry, release_ocr_engine,
};
use seeky_core::Workload;
use seeky_infer::{SelectionComponent, SelectionKey, inspect_manifest, selection_key};
use std::path::{Path, PathBuf};

/// The content of the file, which names nothing of this computer.
const DUE: &str = r#"{"schema_version":1}"#;

/// The OCR pack that is in use before a change of the assets.
pub(super) struct PackInUse {
    folder: Option<PathBuf>,
    model: Option<SelectionKey>,
}

impl PackInUse {
    /// Read before the change: a replaced pack goes with it.
    pub(super) fn now(state: &Inner) -> Self {
        let folder = named_ocr_dir(state);
        let model = folder.as_deref().and_then(model_of);
        Self { folder, model }
    }

    /// Whether the change put another pack in its place. Then the loaded engine
    /// goes, so that a running pass ends with the old model and the next one
    /// loads the new one (SPEC-0013-R49), and the test of the new model is due
    /// when the old one has a measurement here.
    pub(super) fn replaced(self, state: &Arc<Inner>) -> bool {
        if named_ocr_dir(state) == self.folder {
            return false;
        }
        release_ocr_engine(state);
        if self
            .model
            .is_some_and(|model| measured(state, &model) == Some(true))
        {
            match mark(state) {
                Ok(()) => start(state),
                Err(error) => {
                    tracing::warn!(kind = ?error.kind(), "the new OCR model is not measured");
                }
            }
        }
        true
    }
}

/// Run the test on a thread of its own when it is due, after what changes the
/// assets now. Nothing waits for it.
pub(super) fn start(state: &Arc<Inner>) {
    // An engine for a measurement changes no record.
    if state.background == Background::Off || !due(state) {
        return;
    }
    let installations = Arc::clone(&state.installations);
    let state = Arc::downgrade(state);
    if let Err(error) = std::thread::Builder::new()
        .name("seeky-ocr-measurement".into())
        .spawn(move || {
            // The turn is given back at once: whoever installs does not wait for
            // the test. There is none when the app ends.
            let turn = installations.background(&CancelToken::new());
            if turn.is_none() {
                return;
            }
            drop(turn);
            if let Some(state) = state.upgrade() {
                run(&state);
            }
        })
    {
        tracing::warn!(kind = ?error.kind(), "the new OCR model is not measured now");
    }
}

fn run(state: &Arc<Inner>) {
    // A test of the user ends first: its records decide.
    drop(state.benchmark_lock.lock());
    // The test waits for the next start, or for OCR to be turned on.
    if state.scheduler.is_stopping() || !state.ocr_enabled.load(Ordering::Acquire) {
        return;
    }
    let Some(model) = named_ocr_dir(state).as_deref().and_then(model_of) else {
        return;
    };
    let wanted = has_webgpu(state)
        && match measured(state, &model) {
            Some(done) => !done,
            None => return,
        };
    // Removed before the test begins; of two threads only one removes it.
    if std::fs::remove_file(marker(state)).is_err() || !wanted {
        return;
    }
    let engine = Engine {
        inner: Arc::clone(state),
        lock: Arc::default(),
    };
    match engine.speed_test(SpeedTest::Ocr) {
        Ok(_) => tracing::info!("the new OCR model was measured"),
        Err(error) => {
            let kind = crate::diagnostics::error_kind(&error);
            tracing::warn!(kind, "the new OCR model was not measured");
        }
    }
}

/// The key under which the speed test records the model of the pack in `folder`.
fn model_of(folder: &Path) -> Option<SelectionKey> {
    let manifest = inspect_manifest(folder, false).ok()?;
    Some(selection_key(
        manifest.manifest(),
        SelectionComponent::FirstComponent,
    ))
}

/// Whether this computer has a valid measurement of the model (SPEC-0012-R63).
/// `None` when no runtime can say it.
fn measured(state: &Inner, model: &SelectionKey) -> Option<bool> {
    let registry = provider_registry(state).ok()?;
    let table = registry.provider_measurements();
    let providers = registry.provider_availability();
    Some(table.records.iter().any(|record| {
        let driver = providers
            .iter()
            .find(|entry| entry.id.kind == record.provider.kind)
            .and_then(|entry| entry.driver_version.as_deref());
        table
            .record_for_driver(
                record.provider,
                &model.revision,
                &model.variant_id,
                Workload::Indexing,
                driver,
            )
            .is_some()
    }))
}

fn marker(state: &Inner) -> PathBuf {
    measurements_path(&state.cache_dir).with_file_name("ocr-measurement-due.json")
}

/// A file that cannot be read, or says something else, counts as none.
fn due(state: &Inner) -> bool {
    std::fs::read_to_string(marker(state)).is_ok_and(|content| content == DUE)
}

fn mark(state: &Inner) -> std::io::Result<()> {
    let path = marker(state);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, DUE)?;
    std::fs::rename(&temporary, path)
}
