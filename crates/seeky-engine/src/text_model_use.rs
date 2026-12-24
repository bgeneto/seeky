//! When the text model leaves memory (ADR-0100, SPEC-0007-R68).
//!
//! Indexing makes the runtime grow: the CPU arena belongs to the indexing
//! session, but the buffers of an accelerator belong to its device, which stays
//! while any session of the process uses it. So an accelerator gives its memory
//! back only when the whole model goes.

use seeky_core::{FallbackReason, InferEvent, InferEventSink};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

/// How long after the last indexing job its memory is kept, as for the OCR
/// session and the reranker.
pub(crate) const TEXT_MODEL_IDLE_MS: i64 = 120_000;

/// What the loaded text model was used for, and whether its accelerator is gone.
#[derive(Debug, Default)]
pub(crate) struct TextModelUse {
    /// An indexing job took the model since the last idle tick.
    indexed: AtomicBool,
    /// The first idle tick after the last indexing job; 0 when the model holds
    /// no indexing memory.
    idle_since_ms: AtomicI64,
    accelerator_lost: AtomicBool,
}

impl TextModelUse {
    /// A model was loaded, or its indexing memory went: there is none now.
    pub(crate) fn fresh(&self) {
        self.indexed.store(false, Ordering::SeqCst);
        self.idle_since_ms.store(0, Ordering::SeqCst);
    }

    /// An indexing job has the model.
    pub(crate) fn indexed(&self) {
        self.indexed.store(true, Ordering::SeqCst);
    }

    /// Whether an idle tick at `now_ms` releases what indexing left. The time
    /// counts from the first idle tick after a job, so a long job does not use
    /// it up. A model that only serves searches is never due.
    pub(crate) fn release_due(&self, now_ms: i64) -> bool {
        if self.indexed.swap(false, Ordering::SeqCst) {
            self.idle_since_ms.store(now_ms.max(1), Ordering::SeqCst);
            return false;
        }
        let since_ms = self.idle_since_ms.load(Ordering::SeqCst);
        since_ms != 0 && now_ms.saturating_sub(since_ms) >= TEXT_MODEL_IDLE_MS
    }

    /// Milliseconds until [`Self::release_due`]; `None` when nothing is owed, and
    /// zero or less when it is due. A loss that could not be handled yet is tried
    /// again every second.
    pub(crate) fn release_in_ms(&self, now_ms: i64) -> Option<i64> {
        if self.accelerator_lost.load(Ordering::SeqCst) {
            return Some(1_000);
        }
        let since_ms = self.idle_since_ms.load(Ordering::SeqCst);
        (since_ms != 0).then(|| {
            since_ms
                .saturating_add(TEXT_MODEL_IDLE_MS)
                .saturating_sub(now_ms)
        })
    }

    /// An accelerator failed or was too slow; its sessions have to go.
    pub(crate) fn lost(&self) {
        self.accelerator_lost.store(true, Ordering::SeqCst);
    }

    /// Whether an accelerator failed since the last call. A caller that cannot
    /// release its sessions now reports it as [`Self::lost`] again.
    pub(crate) fn take_loss(&self) -> bool {
        self.accelerator_lost.swap(false, Ordering::SeqCst)
    }
}

impl InferEventSink for TextModelUse {
    fn emit(&self, event: InferEvent) {
        if let InferEvent::ProviderFallback {
            reason: FallbackReason::RuntimeFailed | FallbackReason::SlowerThanCpu,
            ..
        } = event
        {
            self.lost();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::ProviderKind;

    // SPEC-0007-R68
    #[test]
    fn indexing_memory_goes_after_the_idle_time() {
        let model = TextModelUse::default();
        model.indexed();
        // A job that ran for longer than the idle time ends here.
        assert!(!model.release_due(500_000), "the time starts now");
        assert!(!model.release_due(619_999));
        model.indexed();
        assert!(!model.release_due(620_000), "another job: it starts again");
        assert!(!model.release_due(739_999));
        assert!(model.release_due(740_000));
        assert!(model.release_due(740_050), "due until it is done");
        model.fresh();
        assert!(!model.release_due(900_000));
    }

    // SPEC-0007-R68
    #[test]
    fn a_model_that_only_searches_stays() {
        let model = TextModelUse::default();
        assert!(!model.release_due(i64::MAX));
        // Something else dropped the model after indexing; a search loads it.
        model.indexed();
        assert!(!model.release_due(1_000));
        model.fresh();
        assert!(!model.release_due(i64::MAX));
    }

    fn fallback(reason: FallbackReason) -> InferEvent {
        InferEvent::ProviderFallback {
            model_id: "model".into(),
            revision: "1".into(),
            component: "text".into(),
            from: ProviderKind::WebGpu,
            to: ProviderKind::Cpu,
            reason,
        }
    }

    // SPEC-0012-R67: the sessions on the card would only keep its memory.
    #[test]
    fn slower_than_the_cpu_is_a_loss() {
        let model = TextModelUse::default();
        model.emit(fallback(FallbackReason::SlowerThanCpu));
        assert!(model.take_loss());
    }

    // SPEC-0012-R7
    #[test]
    fn only_a_failure_while_serving_is_a_loss() {
        let model = TextModelUse::default();
        model.emit(fallback(FallbackReason::LoadFailed));
        assert!(!model.take_loss());
        model.emit(fallback(FallbackReason::RuntimeFailed));
        assert!(model.take_loss());
        assert!(!model.take_loss(), "handled once");
    }
}
