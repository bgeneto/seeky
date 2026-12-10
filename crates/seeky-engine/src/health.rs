//! Typed health issues (ADR-0092, SPEC-0014-R36): the pure list operations
//! behind `IndexHealth::issues`.
//!
//! An issue is identified by `(domain, root_id, kind)`; raising it again
//! counts an occurrence instead of adding a row, and the list is bounded. A
//! root has at most one watcher issue: a new watcher kind replaces the old one.

use seeky_core::{HealthIssue, HealthIssueDomain, HealthIssueKind, IndexHealth};

/// The most issues the health payload carries; the oldest drop first.
pub(crate) const MAX_ISSUES: usize = 32;

/// Whether raising an issue was a transition or a repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Raised {
    /// A new issue, or a different kind for the same root and domain.
    New,
    /// The same issue again: one more occurrence.
    Repeated,
}

/// What one raise carries.
#[derive(Clone, Copy, Debug)]
pub(crate) struct IssueInput<'a> {
    pub(crate) domain: HealthIssueDomain,
    pub(crate) kind: HealthIssueKind,
    pub(crate) root_id: Option<&'a str>,
    pub(crate) root_path: Option<&'a str>,
    pub(crate) now_unix_s: i64,
    pub(crate) retry_at_unix_s: Option<i64>,
}

/// Raise an issue, deduplicated by `(domain, root_id, kind)`.
pub(crate) fn raise(issues: &mut Vec<HealthIssue>, input: IssueInput<'_>) -> Raised {
    if let Some(issue) = issues.iter_mut().find(|issue| {
        issue.domain == input.domain
            && issue.kind == input.kind
            && issue.root_id.as_deref() == input.root_id
    }) {
        issue.occurrences = issue.occurrences.saturating_add(1);
        issue.last_at_unix_s = input.now_unix_s;
        issue.retry_at_unix_s = input.retry_at_unix_s;
        if let Some(path) = input.root_path {
            issue.root_path = Some(path.to_string());
        }
        return Raised::Repeated;
    }
    issues.push(HealthIssue {
        domain: input.domain,
        kind: input.kind,
        root_id: input.root_id.map(str::to_string),
        root_path: input.root_path.map(str::to_string),
        occurrences: 1,
        first_at_unix_s: input.now_unix_s,
        last_at_unix_s: input.now_unix_s,
        retry_at_unix_s: input.retry_at_unix_s,
    });
    bound(issues);
    Raised::New
}

/// Keep the newest [`MAX_ISSUES`] issues.
fn bound(issues: &mut Vec<HealthIssue>) {
    while issues.len() > MAX_ISSUES {
        let Some(oldest) = issues
            .iter()
            .enumerate()
            .min_by_key(|(_, issue)| issue.last_at_unix_s)
            .map(|(index, _)| index)
        else {
            return;
        };
        issues.remove(oldest);
    }
}

/// Raise the watcher issue of one root (or of the watch worker, with no
/// root), replacing a watcher issue of another kind for the same root.
pub(crate) fn set_watcher_issue(
    issues: &mut Vec<HealthIssue>,
    kind: HealthIssueKind,
    root_id: Option<&str>,
    root_path: Option<&str>,
    now_unix_s: i64,
    retry_at_unix_s: Option<i64>,
) -> Raised {
    let before = issues.len();
    issues.retain(|issue| {
        !(issue.domain == HealthIssueDomain::Watcher
            && issue.root_id.as_deref() == root_id
            && issue.kind != kind)
    });
    let replaced = issues.len() != before;
    let raised = raise(
        issues,
        IssueInput {
            domain: HealthIssueDomain::Watcher,
            kind,
            root_id,
            root_path,
            now_unix_s,
            retry_at_unix_s,
        },
    );
    if replaced { Raised::New } else { raised }
}

/// The occurrence count of a root's watcher issue.
pub(crate) fn watcher_occurrences(issues: &[HealthIssue], root_id: Option<&str>) -> u32 {
    issues
        .iter()
        .find(|issue| {
            issue.domain == HealthIssueDomain::Watcher && issue.root_id.as_deref() == root_id
        })
        .map_or(0, |issue| issue.occurrences)
}

/// Clear the watcher issue of one root (or the worker's, with no root).
/// Returns whether one was open.
pub(crate) fn clear_watcher_issue(issues: &mut Vec<HealthIssue>, root_id: Option<&str>) -> bool {
    let before = issues.len();
    issues.retain(|issue| {
        !(issue.domain == HealthIssueDomain::Watcher && issue.root_id.as_deref() == root_id)
    });
    issues.len() != before
}

/// Clear every issue of a removed root, in both domains.
pub(crate) fn clear_root(issues: &mut Vec<HealthIssue>, root_id: &str) {
    issues.retain(|issue| issue.root_id.as_deref() != Some(root_id));
}

/// Clear one indexing kind everywhere (a store failure clears on the next
/// successful batch).
pub(crate) fn clear_indexing_kind(issues: &mut Vec<HealthIssue>, kind: HealthIssueKind) {
    issues.retain(|issue| !(issue.domain == HealthIssueDomain::Indexing && issue.kind == kind));
}

/// The outcome of one index run (S3.3).
#[derive(Clone, Copy, Debug)]
pub(crate) enum IndexRunOutcome {
    /// The run finished; `errors` files failed.
    Completed { errors: usize, skipped: usize },
    /// The run itself failed.
    Failed,
}

/// An index run starts: its root's previous run issues clear, and `errors`
/// counts only this run from now on. Watcher issues are untouched.
pub(crate) fn begin_index_run(health: &mut IndexHealth, root_id: Option<&str>) {
    health.issues.retain(|issue| {
        !(issue.domain == HealthIssueDomain::Indexing
            && matches!(
                issue.kind,
                HealthIssueKind::IndexFailed | HealthIssueKind::IndexCompletedWithErrors
            )
            && (root_id.is_none() || issue.root_id.as_deref() == root_id))
    });
    health.errors = 0;
}

/// An index run ends: record its counts and, when it did not succeed
/// cleanly, its typed issue.
pub(crate) fn finish_index_run(
    health: &mut IndexHealth,
    root_id: Option<&str>,
    root_path: Option<&str>,
    outcome: IndexRunOutcome,
    now_unix_s: i64,
) {
    let kind = match outcome {
        IndexRunOutcome::Completed { errors, skipped } => {
            health.errors = errors;
            health.skipped = skipped;
            (errors > 0).then_some(HealthIssueKind::IndexCompletedWithErrors)
        }
        IndexRunOutcome::Failed => Some(HealthIssueKind::IndexFailed),
    };
    if let Some(kind) = kind {
        raise(
            &mut health.issues,
            IssueInput {
                domain: HealthIssueDomain::Indexing,
                kind,
                root_id,
                root_path,
                now_unix_s,
                retry_at_unix_s: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watcher(kind: HealthIssueKind, root: &str, now: i64) -> IssueInput<'_> {
        IssueInput {
            domain: HealthIssueDomain::Watcher,
            kind,
            root_id: Some(root),
            root_path: Some("<root>"),
            now_unix_s: now,
            retry_at_unix_s: None,
        }
    }

    // SPEC-0007-R63, ADR-0092 §5
    #[test]
    fn watcher_issue_counts_and_timestamps_dedupe() {
        let mut issues = Vec::new();
        assert_eq!(
            raise(
                &mut issues,
                watcher(HealthIssueKind::Unavailable, "r1", 100)
            ),
            Raised::New
        );
        assert_eq!(
            raise(
                &mut issues,
                watcher(HealthIssueKind::Unavailable, "r1", 160)
            ),
            Raised::Repeated
        );
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].occurrences, 2);
        assert_eq!(issues[0].first_at_unix_s, 100);
        assert_eq!(issues[0].last_at_unix_s, 160);
        // Another root is another issue.
        raise(
            &mut issues,
            watcher(HealthIssueKind::Unavailable, "r2", 170),
        );
        assert_eq!(issues.len(), 2);
        // A new kind for the same root replaces the old one and is a transition.
        assert_eq!(
            set_watcher_issue(
                &mut issues,
                HealthIssueKind::ResourceLimit,
                Some("r1"),
                Some("<root>"),
                180,
                Some(210)
            ),
            Raised::New
        );
        let r1: Vec<_> = issues
            .iter()
            .filter(|issue| issue.root_id.as_deref() == Some("r1"))
            .collect();
        assert_eq!(r1.len(), 1);
        assert_eq!(r1[0].kind, HealthIssueKind::ResourceLimit);
        assert_eq!(r1[0].retry_at_unix_s, Some(210));
        assert!(clear_watcher_issue(&mut issues, Some("r1")));
        assert!(!clear_watcher_issue(&mut issues, Some("r1")));
        assert_eq!(watcher_occurrences(&issues, Some("r2")), 1);
    }

    // SPEC-0007-R63, ADR-0092 §5
    #[test]
    fn health_issues_are_bounded() {
        let mut issues = Vec::new();
        let roots: Vec<String> = (0..(MAX_ISSUES + 10)).map(|i| format!("r{i}")).collect();
        for (i, root) in roots.iter().enumerate() {
            raise(
                &mut issues,
                watcher(HealthIssueKind::Unavailable, root, i as i64),
            );
        }
        assert_eq!(issues.len(), MAX_ISSUES);
        // The newest survive.
        assert!(
            issues.iter().any(
                |issue| issue.root_id.as_deref() == Some(roots.last().expect("roots").as_str())
            )
        );
        assert!(
            !issues
                .iter()
                .any(|issue| issue.root_id.as_deref() == Some("r0"))
        );
        // Repeats never grow the list.
        for _ in 0..100 {
            raise(
                &mut issues,
                watcher(HealthIssueKind::Unavailable, "r40", 1_000),
            );
        }
        assert_eq!(issues.len(), MAX_ISSUES);
    }

    // SPEC-0007-R63
    #[test]
    fn failed_reindex_sets_index_issue() {
        let mut health = IndexHealth::default();
        begin_index_run(&mut health, Some("r1"));
        finish_index_run(
            &mut health,
            Some("r1"),
            Some("<root>"),
            IndexRunOutcome::Failed,
            10,
        );
        assert_eq!(health.issues.len(), 1);
        assert_eq!(health.issues[0].domain, HealthIssueDomain::Indexing);
        assert_eq!(health.issues[0].kind, HealthIssueKind::IndexFailed);
    }

    // SPEC-0007-R63
    #[test]
    fn successful_reindex_clears_index_issue() {
        let mut health = IndexHealth::default();
        finish_index_run(&mut health, Some("r1"), None, IndexRunOutcome::Failed, 10);
        set_watcher_issue(
            &mut health.issues,
            HealthIssueKind::Unavailable,
            Some("r1"),
            None,
            10,
            None,
        );
        begin_index_run(&mut health, Some("r1"));
        finish_index_run(
            &mut health,
            Some("r1"),
            None,
            IndexRunOutcome::Completed {
                errors: 0,
                skipped: 2,
            },
            20,
        );
        // Only the index issue cleared; the watcher issue stays.
        assert_eq!(health.issues.len(), 1);
        assert_eq!(health.issues[0].domain, HealthIssueDomain::Watcher);
        assert_eq!(health.skipped, 2);
    }

    // SPEC-0007-R63
    #[test]
    fn index_errors_are_last_run_only() {
        let mut health = IndexHealth::default();
        begin_index_run(&mut health, Some("r1"));
        finish_index_run(
            &mut health,
            Some("r1"),
            None,
            IndexRunOutcome::Completed {
                errors: 3,
                skipped: 0,
            },
            10,
        );
        assert_eq!(health.errors, 3);
        assert_eq!(
            health.issues[0].kind,
            HealthIssueKind::IndexCompletedWithErrors
        );
        // A watcher issue never adds to the count.
        set_watcher_issue(
            &mut health.issues,
            HealthIssueKind::Partial,
            Some("r1"),
            None,
            11,
            None,
        );
        assert_eq!(health.errors, 3);
        begin_index_run(&mut health, Some("r1"));
        assert_eq!(health.errors, 0);
        finish_index_run(
            &mut health,
            Some("r1"),
            None,
            IndexRunOutcome::Completed {
                errors: 1,
                skipped: 0,
            },
            12,
        );
        assert_eq!(health.errors, 1);
        let index_issues: Vec<_> = health
            .issues
            .iter()
            .filter(|issue| issue.domain == HealthIssueDomain::Indexing)
            .collect();
        assert_eq!(index_issues.len(), 1);
        assert_eq!(index_issues[0].occurrences, 1);
    }
}
