//! Whether the search by meaning covered what a person expects (SPEC-0002-R78).

use seeky_core::{CapabilityState, MissingMeaning, RootCoverage};

/// What a pass learned when it came to make the vector of its query.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum QueryVector {
    /// It was not asked for, or nothing kept the pass from using it.
    #[default]
    Usable,
    /// The model could not make it.
    Failed,
    /// The vectors of the index are not of the loaded model.
    OtherModel,
}

/// What is known at the end of a pass that was meant to ask by meaning.
pub(crate) struct Meaning<'a> {
    /// `None` without a provisioner: the loaded model decides alone.
    pub(crate) capability: Option<&'a CapabilityState>,
    pub(crate) query: QueryVector,
    /// The vector index did not answer (SPEC-0002-R74).
    pub(crate) vectors_unanswered: bool,
    /// A model is loaded or installed.
    pub(crate) has_model: bool,
}

impl Meaning<'_> {
    /// The first value of R78 that holds. `coverage` is read only when
    /// nothing before it does.
    pub(crate) fn missing(
        &self,
        coverage: impl FnOnce() -> Vec<RootCoverage>,
    ) -> Option<MissingMeaning> {
        if matches!(self.capability, Some(CapabilityState::Failed(_)))
            || self.query == QueryVector::Failed
            || self.vectors_unanswered
        {
            return Some(MissingMeaning::Failed);
        }
        if matches!(
            self.capability,
            Some(CapabilityState::Unavailable | CapabilityState::Provisioning)
        ) || self.query == QueryVector::OtherModel
            || !self.has_model
        {
            return Some(MissingMeaning::NotReady);
        }
        let roots = coverage();
        let (embedded, total) = roots.iter().fold((0, 0), |(embedded, total), root| {
            (
                embedded + root.passages_embedded,
                total + root.passages_total,
            )
        });
        (embedded < total && !roots.iter().any(|root| root.counting))
            .then_some(MissingMeaning::Partial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Meaning<'static> {
        Meaning {
            capability: Some(&CapabilityState::Ready),
            query: QueryVector::Usable,
            vectors_unanswered: false,
            has_model: true,
        }
    }

    fn root(embedded: u64, total: u64) -> RootCoverage {
        RootCoverage::new("root", Some(1), total, embedded)
    }

    // SPEC-0002-R78
    #[test]
    fn the_first_cause_that_holds_is_named() {
        let partial = || vec![root(1, 2)];
        assert_eq!(ready().missing(partial), Some(MissingMeaning::Partial));
        for capability in [CapabilityState::Unavailable, CapabilityState::Provisioning] {
            let pass = Meaning {
                capability: Some(&capability),
                ..ready()
            };
            assert_eq!(pass.missing(partial), Some(MissingMeaning::NotReady));
            let unanswered = Meaning {
                vectors_unanswered: true,
                ..pass
            };
            assert_eq!(unanswered.missing(partial), Some(MissingMeaning::Failed));
        }
    }

    // SPEC-0002-R78
    #[test]
    fn coverage_is_summed_over_the_roots_and_waits_for_the_count() {
        assert_eq!(ready().missing(|| vec![root(2, 2), root(0, 0)]), None);
        assert_eq!(ready().missing(Vec::new), None);
        assert_eq!(
            ready().missing(|| vec![root(2, 2), root(0, 1)]),
            Some(MissingMeaning::Partial)
        );
        let counting = || vec![root(0, 1), RootCoverage::counting("other", 1)];
        assert_eq!(ready().missing(counting), None);
    }
}
