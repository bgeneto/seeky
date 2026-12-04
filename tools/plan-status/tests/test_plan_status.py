"""plan_status reads per-plan folders and maps steps to commits (ADR-0059)."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import plan_status  # noqa: E402

FIXTURES = HERE / "fixtures"
PLANS = FIXTURES / "plans"
BROKEN = FIXTURES / "broken"
REPO_ROOT = HERE.parents[2]
DAY = 24 * 60 * 60


def load(folder: Path) -> plan_status.Plan:
    return plan_status.parse_plan((folder / "plan.md").read_text(encoding="utf-8"), folder.name)


class ParsePlan(unittest.TestCase):
    def setUp(self):
        self.plan = load(PLANS / "2026-01-02-good")

    def test_header_fields_are_parsed(self):
        p = self.plan
        self.assertEqual(p.title, "Good plan")
        self.assertEqual(p.status, "in progress")
        self.assertEqual(p.owner, "agent-a")
        self.assertEqual(p.approved, "maintainer, 2026-01-02")
        self.assertEqual(p.updated, "2026-01-03")
        self.assertEqual(p.branch, "plan/2026-01-02-good")
        self.assertEqual(load(PLANS / "2026-01-01-finished").branch, "main")
        self.assertEqual(p.current["next"], "S1.3 — wire the thing.")
        self.assertEqual(p.last_log, "2026-01-03 — agent-a — S1.2 done. Next: S1.3.")

    def test_template_comment_is_stripped_from_status(self):
        self.assertEqual(load(PLANS / "2026-01-03-idea").status, "draft")

    def test_step_states_are_parsed(self):
        states = {s.id: s.state for s in self.plan.steps}
        self.assertEqual(
            states,
            {"S1.1": "done", "S1.2": "done", "S1.3": "in_progress", "S1.4": "dropped", "S2.1": "pending"},
        )
        self.assertEqual([w.name for w in self.plan.waves], ["Wave 1 — First", "Wave 2 — Second"])
        self.assertEqual(self.plan.steps[1].text, "Implement it over two lines")

    def test_wave_progress_counts_ticked_items(self):
        # Dropped steps count as settled, not as open work.
        self.assertEqual(self.plan.progress(), (3, 5))
        self.assertEqual(load(PLANS / "2026-01-01-finished").progress(), (2, 2))


class Check(unittest.TestCase):
    def problems(self, name: str) -> list[str]:
        folder = BROKEN / name
        return plan_status.check_plan(load(folder), folder.name, require_dated_folder=False)

    def test_valid_fixture_plans_pass(self):
        for folder in sorted(p for p in PLANS.iterdir() if p.is_dir()):
            with self.subTest(folder.name):
                self.assertEqual(plan_status.check_plan(load(folder), folder.name), [])

    def test_check_rejects_unknown_status(self):
        self.assertTrue(any("unknown status" in p for p in self.problems("unknown-status")))

    def test_check_rejects_in_progress_without_owner(self):
        self.assertTrue(any("Owner" in p for p in self.problems("in-progress-no-owner")))

    def test_check_rejects_done_with_open_items(self):
        problems = self.problems("done-open-step")
        self.assertTrue(any("S1.3" in p and "S2.1" in p for p in problems), problems)

    def test_check_rejects_approved_plan_without_approver(self):
        self.assertTrue(any("Approved" in p for p in self.problems("approved-unsigned")))

    def test_check_rejects_missing_current_state(self):
        self.assertTrue(any("Current state" in p for p in self.problems("missing-current-state")))

    def test_check_rejects_duplicate_step_ids(self):
        self.assertTrue(any("duplicate" in p and "S1.2" in p for p in self.problems("duplicate-step")))

    def test_check_rejects_undated_folder(self):
        problems = plan_status.check_plan(load(BROKEN / "unknown-status"), "no-date-here")
        self.assertTrue(any("folder" in p for p in problems))

    def test_committed_repository_plans_pass_check(self):
        plans = plan_status.load_plans(REPO_ROOT / "docs" / "plans")
        self.assertTrue(plans, "the repository has at least one plan")
        for plan in plans:
            with self.subTest(plan.slug):
                self.assertEqual(plan_status.check_plan(plan, plan.slug), [])


class Listing(unittest.TestCase):
    def test_open_filter_hides_finished_plans(self):
        plans = plan_status.load_plans(PLANS)
        self.assertEqual(
            [p.slug for p in plan_status.ordered(plans)],
            ["2026-01-02-good", "2026-01-03-idea", "2026-01-01-finished"],
        )
        self.assertEqual(
            [p.slug for p in plan_status.ordered(plans, open_only=True)],
            ["2026-01-02-good", "2026-01-03-idea"],
        )

    def test_maintainer_queue_items_are_listed(self):
        text = (PLANS / "maintainer-queue.md").read_text(encoding="utf-8")
        self.assertEqual(
            plan_status.parse_queue(text), ["Signing certificates (Windows)", "Repository settings"]
        )


def commit(sha, when, plan=None, steps=(), subject="feat(x): y"):
    return plan_status.Commit(sha=sha, time=when, subject=subject, plan=plan, steps=tuple(steps))


class Resume(unittest.TestCase):
    def setUp(self):
        self.plan = load(PLANS / "2026-01-02-good")

    def test_resume_view_maps_step_trailers_to_commits(self):
        commits = [
            commit("a" * 40, 100, self.plan.slug, ["S1.1"]),
            commit("b" * 40, 200, self.plan.slug, ["S1.2"]),
            commit("c" * 40, 300, "other-plan", ["S1.3"]),
        ]
        view = plan_status.resume(self.plan, commits, plan_file_time=200)
        by_id = {s["id"]: s["commits"] for s in view["steps"]}
        self.assertEqual(by_id["S1.1"], ["a" * 40])
        self.assertEqual(by_id["S1.2"], ["b" * 40])
        self.assertEqual(by_id["S1.3"], [], "another plan's Step trailer never counts")
        self.assertEqual(view["mismatches"], [])
        self.assertEqual(view["newer"], [])

    def test_resume_view_flags_ticked_step_without_commit(self):
        commits = [
            commit("a" * 40, 100, self.plan.slug, ["S1.1"]),
            commit("d" * 40, 400, self.plan.slug, ["S2.1"]),
        ]
        view = plan_status.resume(self.plan, commits, plan_file_time=300)
        joined = " ".join(view["mismatches"])
        self.assertIn("S1.2", joined)  # ticked, no commit
        self.assertIn("S2.1", joined)  # committed, not ticked
        self.assertEqual([c["sha"] for c in view["newer"]], ["d" * 40])

    def test_resume_view_lists_wip_commits_on_plan_branch(self):
        commits = [
            commit("a" * 40, 100, self.plan.slug, ["S1.1"]),
            commit("b" * 40, 200, self.plan.slug, ["S1.2"]),
            commit("e" * 40, 300, self.plan.slug, ["S1.3"], subject="wip(x): S1.3 half done"),
        ]
        view = plan_status.resume(self.plan, commits, plan_file_time=300)
        self.assertEqual([c["sha"] for c in view["wip"]], ["e" * 40])
        self.assertEqual(view["mismatches"], [], "a wip commit never completes its step")

    def test_stale_plan_is_flagged_after_24_hours(self):
        now = 10 * DAY
        self.assertFalse(plan_status.is_stale(self.plan, now - DAY + 60, now))
        self.assertTrue(plan_status.is_stale(self.plan, now - DAY - 60, now))
        self.assertFalse(plan_status.is_stale(self.plan, None, now), "no history, no claim")
        unowned = load(PLANS / "2026-01-03-idea")
        self.assertFalse(plan_status.is_stale(unowned, 0, now), "only owned in-progress plans go stale")


def git(repo: Path, *args: str, when: int | None = None) -> str:
    env = dict(os.environ)
    env.update(
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_NOSYSTEM="1",
        GIT_AUTHOR_NAME="t",
        GIT_AUTHOR_EMAIL="t@example.invalid",
        GIT_COMMITTER_NAME="t",
        GIT_COMMITTER_EMAIL="t@example.invalid",
    )
    if when is not None:
        env["GIT_AUTHOR_DATE"] = env["GIT_COMMITTER_DATE"] = f"@{when} +0000"
    return subprocess.run(
        ["git", *args], cwd=repo, env=env, check=True, capture_output=True, text=True
    ).stdout


class GitHistory(unittest.TestCase):
    """read_commits and last_activity against a throwaway repository."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name)
        git(self.repo, "init", "-q", "-b", "main")
        self.slug = "2026-01-02-good"
        self.path = Path("docs/plans") / self.slug / "plan.md"
        (self.repo / self.path).parent.mkdir(parents=True)
        (self.repo / self.path).write_text("v1\n", encoding="utf-8")
        git(self.repo, "add", ".")
        # Prose that starts with "Plan:" or "Step:" must not be read as a trailer.
        start = (
            "docs: start\n\nPlan:/Step: lines are read from the whole message.\n"
            "Step: by step, as S9.9 says.\n\n"
            f"Plan: {self.slug}\nStep: S1.1, S1.2"
        )
        git(self.repo, "commit", "-q", "-m", start, when=1000)
        git(self.repo, "switch", "-q", "-c", f"plan/{self.slug}")
        (self.repo / "x.txt").write_text("x\n", encoding="utf-8")
        git(self.repo, "add", ".")
        # A blank line before Co-Authored-By takes Plan:/Step: out of git's
        # trailer block; they must still be found.
        message = f"wip(x): S1.3 partial\n\nPlan: {self.slug}\nStep: S1.3\n\nCo-Authored-By: t <t@example.invalid>"
        git(self.repo, "commit", "-q", "-m", message, when=2000)
        git(self.repo, "switch", "-q", "main")

    def tearDown(self):
        self.tmp.cleanup()

    def test_read_commits_parses_trailers_across_plan_branch(self):
        refs = plan_status.refs_for(self.repo, self.slug)
        self.assertIn(f"plan/{self.slug}", refs)
        commits = plan_status.read_commits(self.repo, refs)
        self.assertEqual(len(commits), 2)
        by_subject = {c.subject: c for c in commits}
        self.assertEqual(by_subject["docs: start"].steps, ("S1.1", "S1.2"))
        self.assertEqual(by_subject["docs: start"].plan, self.slug)
        self.assertTrue(by_subject["wip(x): S1.3 partial"].is_wip)
        self.assertEqual(by_subject["wip(x): S1.3 partial"].steps, ("S1.3",))

    def test_last_activity_covers_plan_file_and_branch(self):
        refs = plan_status.refs_for(self.repo, self.slug)
        self.assertEqual(plan_status.plan_file_time(self.repo, self.path, refs), 1000)
        self.assertEqual(plan_status.last_activity(self.repo, self.slug, self.path, refs), 2000)

    def test_missing_git_history_degrades_to_none(self):
        with tempfile.TemporaryDirectory() as other:
            empty = Path(other)  # outside self.repo, so git finds no repository
            self.assertEqual(plan_status.read_commits(empty, ["HEAD"]), [])
            self.assertIsNone(plan_status.plan_file_time(empty, self.path, ["HEAD"]))
            self.assertEqual(plan_status.refs_for(empty, self.slug), [])


if __name__ == "__main__":
    unittest.main()
