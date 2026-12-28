#!/usr/bin/env python3
"""Tests of modes.py: no hardware, no seeky-bench."""

from __future__ import annotations

import itertools
import json
import random
import sys
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import modes  # noqa: E402

FAKE = """\
import json, os, sys
args = sys.argv[1:]
assert args[0] == "modes"
assert os.path.isdir(args[args.index("--output") + 1])
if "engine" in args:
    assert os.listdir(args[args.index("--data-dir") + 1]) == []
else:
    assert "--data-dir" not in args
if "broken" in args:
    sys.exit(3)
print("loading", flush=True)
print("modes: begin", flush=True)
print("modes: end " + json.dumps({"units": 500, "units_per_second": 50.0, "busy_cores": 4.0,
      "backend": "webgpu" if "fallback" in args else "cpu", "provider": "cpu",
      "model": os.environ.get("CASE_MODEL"),
      "note": args[args.index("--output") + 1]}), flush=True)
"""


class FakeMeters:
    """At rest (after a `sleep`) 20 W for 1 s, else 70 W for 10 s; no card."""

    def __init__(self, package: bool = True) -> None:
        self.package = package
        self.resting = False

    def start(self) -> None:
        pass

    def sleep(self, seconds: float) -> None:
        self.resting = True

    def stop(self) -> modes.Reading:
        seconds, watts = (1.0, 20.0) if self.resting else (10.0, 70.0)
        self.resting = False
        return modes.Reading(seconds, watts if self.package else None)


class CardMeters(FakeMeters):
    """The same with a card: 200 W in a run, and `rests` one by one at rest."""

    def __init__(self, rests: list[float]) -> None:
        super().__init__()
        self.rests = iter(rests)

    def stop(self) -> modes.Reading:
        at_rest = self.resting
        reading = super().stop()
        reading.card_watts = next(self.rests) if at_rest else 200.0
        return reading


def record(name: str, accepted: bool = True, checked: bool = True, provider=None, **values) -> dict:
    figures = {key: values.get(key) for key, _ in modes.COLUMNS}
    result = {"provider": provider}
    return {"case": name, "accepted": accepted, "checked": checked, "figures": figures, "result": result}


SETTINGS = {"rounds": 2, "max_minutes": 1, "quiet_watts": 60, "drift_watts": 8, "seed": 1}


class RuleTests(unittest.TestCase):
    def test_a_loud_start_is_rejected(self):
        self.assertIn("loud", modes.judge(60.1, 60.1, 60, 8))
        self.assertIsNone(modes.judge(60.0, 60.0, 60, 8))

    def test_a_drift_is_rejected(self):
        self.assertIn("moved", modes.judge(30, 38.1, 60, 8))
        self.assertIn("moved", modes.judge(38.1, 30, 60, 8))
        self.assertIsNone(modes.judge(30, 38, 60, 8))

    def test_without_a_meter_every_run_counts_as_unchecked(self):
        self.assertIsNone(modes.judge(None, None, 60, 8))
        self.assertIsNotNone(modes.judge(30, None, 60, 8))
        text = modes.summary([{"name": "a", "args": []}], [record("a", checked=False)], SETTINGS, "d")
        self.assertIn("unchecked", text)

    def test_a_mode_change_is_rejected(self):
        self.assertIn("mode changed", modes.judge_result("engine", {"mode_kept": False}))
        self.assertIsNone(modes.judge_result("engine", {"mode_kept": True}))

    def test_another_provider_is_rejected_but_not_for_the_engine(self):
        result = {"backend": "webgpu", "provider": "cpu"}
        for work in ("text", "ocr"):
            self.assertEqual(modes.judge_result(work, result), "cpu served instead of webgpu")
            self.assertIsNone(modes.judge_result(work, {"backend": "cpu", "provider": "cpu"}))
        self.assertIsNone(modes.judge_result("engine", result))
        self.assertEqual(modes.work_of(["--work=ocr"]), "ocr")

    def test_the_table_says_who_served_the_accepted_runs(self):
        runs = [record("a", provider="webgpu"), record("a", provider="cpu+webgpu"),
                record("a", provider="webgpu"), record("a", accepted=False, provider="npu")]
        cases = [{"name": "a", "args": []}, {"name": "b", "args": []}]
        text = modes.summary(cases, runs, SETTINGS, "2026-12-27")
        self.assertIn("| case | accepted runs | served by |", text)
        self.assertIn("| a | 3 | cpu+webgpu, webgpu |", text)
        self.assertIn("| b | 0 | - |", text)

    def test_energy_per_thousand_units(self):
        self.assertEqual(modes.joules_per_thousand(50.0, 10.0, 500), 1000.0)
        self.assertIsNone(modes.joules_per_thousand(50.0, 10.0, 0))
        figures = modes.figures(
            modes.Reading(10, 70, 200, 1.0, 6.0),
            modes.Reading(1, 18, 30, 0.5, 1.0),
            modes.Reading(1, 22, 30, 0.5, 1.0),
            {"units": 500, "units_per_second": 50},
        )
        self.assertEqual(figures["package_joules"], 1000.0)
        self.assertEqual(figures["card_joules"], 3400.0)
        self.assertEqual((figures["busy_performance"], figures["busy_efficient"]), (0.5, 5.0))

    def test_a_missing_meter_is_a_dash_and_no_number(self):
        figures = modes.figures(
            modes.Reading(10, 70), modes.Reading(1, 20), modes.Reading(1, 20),
            {"units": 5, "units_per_second": 1},
        )
        self.assertIsNone(figures["card_above_watts"])
        self.assertIsNone(figures["card_joules"])
        self.assertIsNone(figures["busy_efficient"])
        self.assertEqual(modes.spread([None, None]), "-")
        self.assertEqual(modes.spread([30.0, 10.0, 20.0]), "20.0 (10.0 to 30.0)")
        text = modes.summary([{"name": "a", "args": []}], [record("a", units_per_second=12)], SETTINGS, "d")
        self.assertIn("| a | 1 | - | 12.0 (12.0 to 12.0) | - | - | - | - |", text)

    def test_the_end_line_is_parsed_and_a_broken_one_is_an_error(self):
        line = 'modes: end {"units": 2, "units_per_second": 1.5}\n'
        self.assertEqual(modes.parse_mark(line), ("end", {"units": 2, "units_per_second": 1.5}))
        self.assertEqual(modes.parse_mark("modes: begin\n"), ("begin", None))
        self.assertIsNone(modes.parse_mark("loading the model\n"))
        for broken in ("modes: end", "modes: end {", "modes: end [1]", 'modes: end {"units": 1}'):
            with self.subTest(broken), self.assertRaises(ValueError):
                modes.parse_mark(broken)

    def test_the_order_changes_between_rounds_and_repeats_with_the_seed(self):
        cases = [{"name": str(number)} for number in range(8)]

        def rounds() -> list:
            rng = random.Random(modes.SEED)
            return [modes.round_order(cases, rng) for _ in range(3)]

        first = rounds()
        self.assertEqual(first, rounds())
        self.assertNotEqual(first[0], first[1])
        self.assertEqual(sorted(first[1], key=lambda case: case["name"]), cases)

    def test_the_summary_names_no_path(self):
        args = ["--corpus", r"C:\Users\someone\docs\sdc", "--model=/home/someone/model"]
        text = modes.summary([{"name": "a", "args": args}], [], SETTINGS, "2026-12-27")
        self.assertNotIn("someone", text)
        self.assertIn("--corpus sdc model", text)
        data = modes.without_paths({"result": {"note": r"cannot open D:\Users\John Smith\a.bin"}})
        self.assertEqual(data, {"result": {"note": "a.bin"}})

    def test_cases_short_of_runs_are_named(self):
        cases = [{"name": "full", "args": []}, {"name": "short", "args": []}]
        runs = [record("full"), record("full"), record("short"), record("short", accepted=False)]
        self.assertEqual(modes.short_cases(cases, runs, 2), ["short"])
        text = modes.summary(cases, runs, SETTINGS, "2026-12-27")
        self.assertIn("Cases short of runs: short", text)
        self.assertIn("Rejected runs: 1", text)


class LoopTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.fake = self.folder / "fake.py"
        self.fake.write_text(FAKE, encoding="utf-8")

    def measure(self, cases: list[dict], package: bool = True, clock=time.monotonic) -> list[dict]:
        meters = FakeMeters(package)
        bench = [sys.executable, str(self.fake)]
        return modes.measure(bench, cases, SETTINGS, meters, clock=clock, sleep=meters.sleep)

    def test_the_loop_runs_every_case_and_stops_a_failing_one(self):
        cases = [
            {"name": "text", "args": ["--work", "text"]},
            {"name": "engine", "args": ["--work", "engine"]},
            {"name": "bad", "args": ["broken"]},
            {"name": "gpu", "args": ["--work", "text", "fallback"]},
        ]
        # The fallback case never gets its runs: a clock of one second a look ends the loop.
        runs = self.measure(cases, clock=itertools.count().__next__)
        self.assertEqual(modes.short_cases(cases, runs, 2), ["bad", "gpu"])
        gpu = [run for run in runs if run["case"] == "gpu"]
        self.assertEqual(gpu[0]["reason"], "cpu served instead of webgpu")
        self.assertEqual(len(modes.accepted_runs(runs, "engine")), 2)
        failed = [run for run in runs if run["case"] == "bad"]
        self.assertEqual(len(failed), modes.MAX_FAILURES)
        self.assertEqual(failed[0]["reason"], "the command ended with code 3")
        good = modes.accepted_runs(runs, "text")[0]
        self.assertTrue(good["checked"])
        self.assertEqual(good["figures"]["package_joules"], 1000.0)
        saved = json.dumps(modes.without_paths(runs))
        self.assertNotIn(json.dumps(str(self.folder))[1:-1], saved)
        self.assertNotIn("seeky-modes-", saved)

    def test_a_card_that_falls_slowly_is_at_rest_before_it_counts(self):
        meters = CardMeters([30.0, 90.0, 60.0, 30.0] * 2)
        cases = [{"name": "card", "args": ["--work", "text"]}]
        runs = modes.measure([sys.executable, str(self.fake)], cases, SETTINGS, meters, sleep=meters.sleep)
        self.assertEqual([run["accepted"] for run in runs], [True, True])
        self.assertEqual([run["figures"]["card_above_watts"] for run in runs], [170.0, 170.0])

    def test_a_card_that_does_not_come_to_rest_is_rejected(self):
        meters = CardMeters(itertools.chain([30.0], itertools.repeat(90.0)))
        cases = [{"name": "card", "args": ["--work", "text"]}]
        runs = modes.measure([sys.executable, str(self.fake)], cases, {**SETTINGS, "rounds": 1, "max_minutes": 1.5},
                             meters, clock=itertools.count().__next__, sleep=meters.sleep)
        self.assertEqual(runs[0]["reason"], "the card at rest moved from 30.0 W to 90.0 W")

    def test_without_a_meter_the_loop_accepts_every_run(self):
        runs = self.measure([{"name": "text", "args": ["--work", "text"]}], package=False)
        self.assertEqual([(run["accepted"], run["checked"]) for run in runs], [(True, False)] * 2)

    def test_a_case_sets_variables_for_its_own_runs_only(self):
        cases = [
            {"name": "one", "args": ["--work", "ocr"], "env": {"CASE_MODEL": "packs/one"}},
            {"name": "none", "args": ["--work", "ocr"]},
        ]
        runs = self.measure(cases)
        models = {(run["case"], run["result"]["model"]) for run in runs}
        self.assertEqual(models, {("one", "packs/one"), ("none", None)})

    def test_a_case_can_run_another_build(self):
        other = self.folder / "other.py"
        other.write_text(FAKE.replace('"provider": "cpu"', '"provider": "other build"'), encoding="utf-8")
        cases = [
            {"name": "before", "args": ["--work", "ocr"], "bench": [sys.executable, str(other)]},
            {"name": "now", "args": ["--work", "ocr"]},
        ]
        runs = self.measure(cases)
        served = {(run["case"], run["result"]["provider"]) for run in runs}
        self.assertEqual(served, {("before", "other build"), ("now", "cpu")})

    def test_wrong_input_ends_with_2(self):
        cases = self.folder / "cases.json"
        for content in ("{", "[]", '[{"name": "a/b", "args": []}]',
                        '[{"name": "a", "args": ["--output", "x"]}]',
                        '[{"name": "a", "args": [], "env": {"X": 1}}]',
                        '[{"name": "a", "args": [], "bench": "old.exe"}]'):
            cases.write_text(content, encoding="utf-8")
            argv = ["--bench", str(self.fake), "--cases", str(cases), "--output", str(self.folder / "out")]
            with self.subTest(content):
                self.assertEqual(modes.main(argv, meters=FakeMeters()), 2)


if __name__ == "__main__":
    unittest.main()
