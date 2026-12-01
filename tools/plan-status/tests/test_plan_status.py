"""plan_status derives the current stage and ready work from the plan (ADR-0029)."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import plan_status  # noqa: E402

PLAN = """# Plan
## 7. Phases and work packages
### Phase 0
| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 0.1 | Workspace | S1 | — | x |
| 0.2 | Engine | S1 | 0.1 | x |
### Phase 1
| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 1.1 | Harness | S3 | 0.1–0.2 | x |
| 1.2 | **[human: T1 access]** B0 | — | 1.1 | x |
| 1.3 | Judgments **[human: judgments]** | S4 | 1.1 | x |
| 1.4 | Bake-off | — | Phase 0, 1.2 (1.9 if triggered) | x |
| 1.5 | Odd | — | sometime later | x |
## 8. Next
## 15. Status
### 15.2 Milestones and phases
| Phase | Status | Notes |
|---|---|---|
| Phase 0 | Done | |
| Phase 1 | In progress | |
### 15.3 Work packages
| WP | Status | Evidence | Notes |
|---|---|---|---|
| 0.1 | Done | | |
| 0.2 | Done | | |
| 1.1 | In progress | | |
| 1.2 | Not started | | |
| 1.3 | Not started | | |
| 1.4 | Not started | | |
| 1.5 | Not started | | |
## 16. Immediate next actions
### Maintainer queue (ADR-0029)
| Item | Options | Recommendation | Unlocks |
|---|---|---|---|
| Allow merges | allow; keep | allow | merges |

1. Something
"""


class PlanStatus(unittest.TestCase):
    def setUp(self):
        self.result = plan_status.report(*plan_status.parse(PLAN))

    def test_ready_work_has_every_dependency_done(self):
        self.assertEqual([e["wp"] for e in self.result["ready"]], ["1.1"])

    def test_ranges_phases_and_parentheses_expand(self):
        packages, _, _ = plan_status.parse(PLAN)
        self.assertEqual(packages["1.1"].depends, ["0.1", "0.2"])
        self.assertEqual(packages["1.4"].depends, ["0.1", "0.2", "1.2"])

    def test_human_work_is_listed_apart_but_judgments_are_agent_work(self):
        people = {e["wp"]: e["needs"] for e in self.result["needs_a_person"]}
        self.assertEqual(people, {"1.2": "T1 access"})
        waiting = [e["wp"] for e in self.result["waiting"]]
        self.assertIn("1.3", waiting)

    def test_unreadable_dependency_counts_as_unmet_and_is_reported(self):
        entry = next(e for e in self.result["waiting"] if e["wp"] == "1.5")
        self.assertEqual(entry["unparsed"], ["sometime later"])

    def test_current_phase_and_queue(self):
        self.assertEqual(self.result["current_phases"], ["Phase 1"])
        self.assertEqual(self.result["maintainer_queue"], ["Allow merges"])

    def test_missing_section_is_a_typed_error(self):
        with self.assertRaises(plan_status.PlanError):
            plan_status.parse("# Plan without sections\n")
        self.assertEqual(plan_status.main(["--plan", "does-not-exist.md"]), 2)

    def test_cancelled_and_deferred_work_is_settled_not_ready_not_blocked(self):
        settled_plan = PLAN.replace(
            "| 1.2 | Not started | | |",
            "| 1.2 | Cancelled | | superseded |",
        ).replace(
            "| 1.3 | Not started | | |",
            "| 1.3 | Deferred (post-1.0) | | after 1.0 |",
        ).replace(
            "| 1.5 | Not started | | |",
            "| 1.5 | Not triggered | | condition did not fire |",
        ).replace(
            "| 1.4 | Not started | | |",
            "| 1.4 | Dropped | | out of scope |",
        )
        result = plan_status.report(*plan_status.parse(settled_plan))
        settled = {entry["wp"]: entry["status"] for entry in result["settled"]}
        self.assertEqual(
            settled,
            {
                "1.2": "Cancelled",
                "1.3": "Deferred (post-1.0)",
                "1.4": "Dropped",
                "1.5": "Not triggered",
            },
        )
        listed = [e["wp"] for key in ("ready", "waiting", "needs_a_person") for e in result[key]]
        for wp in settled:
            self.assertNotIn(wp, listed, f"WP-{wp} is settled; it is not work to start")
        self.assertEqual(result["in_progress"], ["1.1"])

    def test_committed_plan_parses_with_no_unreadable_dependency(self):
        result = plan_status.report(*plan_status.parse(plan_status.DEFAULT_PLAN.read_text(encoding="utf-8")))
        self.assertEqual([e for e in result["waiting"] if e["unparsed"]], [])


if __name__ == "__main__":
    unittest.main()
