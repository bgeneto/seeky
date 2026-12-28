//! Provisioning events and their sink (SPEC-0013 §4.5, R18).
//!
//! Events carry asset IDs, byte counts, capability states, and failure kinds
//! only. Never a filesystem path, document content, a file name of a user
//! document, or an installation identifier. `seeky-engine` delivers them to a
//! provisioner-owned sink that the shell implements; nothing here knows about
//! the UI, the engine, or the transport.

use seeky_core::{AssetId, CapabilityKind, CapabilityState};

use crate::{ProvisionErrorKind, SkipReason};

/// One provisioning event (SPEC-0013 §4.5).
#[derive(Clone, Debug, PartialEq)]
pub enum ProvisionEvent {
    /// The total missing bytes for this download operation.
    DownloadPlanned {
        /// Bytes to fetch, including any resumable partial files.
        bytes: u64,
    },
    /// A manifest was loaded, from the cache or from the source.
    ManifestFetched {
        /// The manifest's identifier.
        manifest_id: String,
        /// SHA-256 over the exact verified bytes.
        digest: [u8; 32],
        /// Whether the cached copy was used.
        from_cache: bool,
    },
    /// An asset's download is starting.
    AssetDownloadStarted {
        /// The asset being fetched.
        id: AssetId,
        /// Total bytes to fetch for the asset.
        bytes: u64,
    },
    /// Cumulative progress across the missing files of one asset.
    AssetDownloadProgress {
        /// The asset being fetched.
        id: AssetId,
        /// Bytes written so far.
        received: u64,
        /// Total declared bytes.
        total: u64,
    },
    /// A file or asset passed its hash check.
    AssetVerified {
        /// The verified asset.
        id: AssetId,
        /// SHA-256 of the asset's pinned manifest bytes.
        sha256: [u8; 32],
    },
    /// An asset is installed in the versioned cache.
    AssetInstalled {
        /// The installed asset.
        id: AssetId,
        /// The installed version.
        version: String,
    },
    /// An asset was not installed because it does not match this machine.
    AssetSkipped {
        /// The skipped asset.
        id: AssetId,
        /// Why it was skipped.
        reason: SkipReason,
    },
    /// A capability changed state. Exactly one event per transition (R18).
    CapabilityChanged {
        /// The capability that changed.
        kind: CapabilityKind,
        /// Its new state.
        state: CapabilityState,
    },
    /// An operation that no command of the app started has begun.
    OperationStarted,
    /// It has ended, whether it succeeded or not.
    OperationEnded,
    /// A provisioning step failed.
    ProvisionFailed {
        /// The asset involved, when one was.
        id: Option<AssetId>,
        /// The payload-free failure kind.
        error: ProvisionErrorKind,
    },
}

impl ProvisionEvent {
    /// A short stable label, for tests and diagnostics.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DownloadPlanned { .. } => "download_planned",
            Self::ManifestFetched { .. } => "manifest_fetched",
            Self::AssetDownloadStarted { .. } => "asset_download_started",
            Self::AssetDownloadProgress { .. } => "asset_download_progress",
            Self::AssetVerified { .. } => "asset_verified",
            Self::AssetInstalled { .. } => "asset_installed",
            Self::AssetSkipped { .. } => "asset_skipped",
            Self::CapabilityChanged { .. } => "capability_changed",
            Self::OperationStarted => "operation_started",
            Self::OperationEnded => "operation_ended",
            Self::ProvisionFailed { .. } => "provision_failed",
        }
    }
}

/// The user action, or the update, that owns a stream of provisioning progress.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProvisionOperation {
    /// The default set shown in onboarding and Folders.
    FirstRun,
    /// The optional WebGPU pack.
    Webgpu,
    /// The optional reranker pack.
    Rerank,
    /// A repair of the installed assets.
    Repair,
    /// The update of a replaced OCR pack (SPEC-0013-R50).
    OcrUpdate,
}

impl ProvisionOperation {
    /// Stable application event token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstRun => "first_run",
            Self::Webgpu => "webgpu",
            Self::Rerank => "rerank",
            Self::Repair => "repair",
            Self::OcrUpdate => "ocr_update",
        }
    }
}

/// The provisioner-owned event sink the engine forwards and the shell shows
/// (SPEC-0013 §4.5, R18).
pub trait ProvisionEventSink: Send + Sync {
    /// Deliver one event. Implementations must not block on user-file I/O and
    /// must not retain the event past the call.
    fn send(&self, event: ProvisionEvent);

    /// Deliver an event together with the action that produced it.
    fn send_for(&self, _operation: ProvisionOperation, event: ProvisionEvent) {
        self.send(event);
    }
}

/// A sink that drops every event, for callers that only want the result.
impl ProvisionEventSink for () {
    fn send(&self, _event: ProvisionEvent) {}
}

/// A sink that keeps the events, for tests and for a diagnostics buffer.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct RecordingSink {
    events: std::sync::Mutex<Vec<ProvisionEvent>>,
}

#[cfg(test)]
impl RecordingSink {
    /// The events recorded so far, in order.
    pub(crate) fn events(&self) -> Vec<ProvisionEvent> {
        self.events.lock().expect("sink lock").clone()
    }

    /// The events with the given label.
    pub(crate) fn named(&self, name: &str) -> Vec<ProvisionEvent> {
        self.events()
            .into_iter()
            .filter(|event| event.as_str() == name)
            .collect()
    }

    /// Clear the recorded events.
    pub(crate) fn clear(&self) {
        self.events.lock().expect("sink lock").clear();
    }
}

#[cfg(test)]
impl ProvisionEventSink for RecordingSink {
    fn send(&self, event: ProvisionEvent) {
        self.events.lock().expect("sink lock").push(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0013-R18: a capability event names the capability and its state.
    #[test]
    fn capability_event_carries_kind_and_state() {
        let sink = RecordingSink::default();
        sink.send(ProvisionEvent::CapabilityChanged {
            kind: CapabilityKind::Semantic,
            state: CapabilityState::Ready,
        });
        let events = sink.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].as_str(), "capability_changed");
        match &events[0] {
            ProvisionEvent::CapabilityChanged { kind, state } => {
                assert_eq!(*kind, CapabilityKind::Semantic);
                assert!(state.is_ready());
            }
            other => panic!("unexpected event {other:?}"),
        }
    }

    #[test]
    fn unit_sink_accepts_every_event() {
        let sink = ();
        sink.send(ProvisionEvent::ProvisionFailed {
            id: None,
            error: ProvisionErrorKind::Offline,
        });
    }
}
