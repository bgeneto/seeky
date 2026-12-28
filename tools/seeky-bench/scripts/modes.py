#!/usr/bin/env python3
"""Run `seeky-bench modes` case by case and measure the energy of each run.

The command prints `modes: begin` when its work starts and `modes: end {json}`
when it ends.  Between the two lines this script reads the meters: the
processor package (PDH), the NVIDIA card (NVML), and the busy time of every
logical processor.  It reads them again at rest before and after each run, and
rejects a run when the machine was not quiet, because then it would measure
another program too.  A card keeps a high clock, and up to 150 W more, for many
seconds after its work, so the reading after a run waits until it has fallen.

Stdlib only, Windows meters, no path in the files that it writes.  Offline
evidence tooling for `tools/seeky-bench`; it never ships (ADR-0008).
"""

from __future__ import annotations

import argparse
import ctypes
import dataclasses
import datetime
import json
import os
import random
import re
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

SEED = 20261227
REST_SECONDS = 1.0
SETTLE_SECONDS = 0.5
CARD_SECONDS = 60.0
NOTE_SECONDS = 15.0
MAX_FAILURES = 3
COLUMNS = (
    ("units_per_second", "units/s"),
    ("package_above_watts", "package W above rest"),
    ("card_above_watts", "card W above rest"),
    ("package_joules", "package J per 1,000 units"),
    ("card_joules", "card J per 1,000 units"),
    ("busy_cores", "busy cores"),
    ("busy_performance", "busy P above rest"),
    ("busy_efficient", "busy E above rest"),
)


@dataclasses.dataclass
class Reading:
    """Means over one window of time. `None` means that nothing measured it."""

    seconds: float
    package_watts: float | None = None
    card_watts: float | None = None
    busy_performance: float | None = None
    busy_efficient: float | None = None


def parse_mark(line: str) -> tuple[str, dict | None] | None:
    """The mark in one output line, or `None` for any other line."""
    text = line.strip()
    if text == "modes: begin":
        return "begin", None
    if not text.startswith("modes: end"):
        return None
    result = json.loads(text[len("modes: end"):])
    if not isinstance(result, dict) or not all(
        isinstance(result.get(key), (int, float)) for key in ("units", "units_per_second")
    ):
        raise ValueError("the end line has no units or units_per_second")
    return "end", result


def judge(before: float | None, after: float | None, quiet: float, drift: float) -> str | None:
    """Why a run does not count, from the package power at rest around it."""
    if before is None and after is None:
        return None  # No package meter: the rule cannot hold.
    if before is None or after is None:
        return "the package meter did not answer"
    if before > quiet:
        return f"loud before the run: {before:.1f} W"
    if abs(after - before) > drift:
        return f"the power at rest moved from {before:.1f} W to {after:.1f} W"
    return None


def judge_card(before: float | None, after: float | None, drift: float) -> str | None:
    """Why a run does not count, from the power of the card at rest around it."""
    if None in (before, after) or abs(after - before) <= drift:
        return None
    return f"the card at rest moved from {before:.1f} W to {after:.1f} W"


def work_of(args: list[str]) -> str | None:
    """The value of `--work` in the arguments of a case."""
    words = " ".join(args).replace("=", " ").split()
    return next((value for flag, value in zip(words, words[1:]) if flag == "--work"), None)


def judge_result(work: str | None, result: dict) -> str | None:
    """Why a run does not count, from what the command says about it."""
    if result.get("mode_kept") is False:
        return "the mode changed during the run"
    backend, provider = result.get("backend"), result.get("provider")
    # Not for the engine: its default mode may leave the card alone on purpose.
    if work in ("text", "ocr") and None not in (backend, provider) and provider != backend:
        return f"{provider} served instead of {backend}"
    return None


def above_rest(run: float | None, before: float | None, after: float | None) -> float | None:
    if run is None or before is None or after is None:
        return None
    return run - (before + after) / 2


def joules_per_thousand(watts: float | None, seconds: float, units: float) -> float | None:
    if watts is None or units <= 0:
        return None
    return watts * seconds / units * 1000


def figures(run: Reading, before: Reading, after: Reading, result: dict) -> dict:
    """The values of one row of the table, for one run."""
    values = {
        "units_per_second": result.get("units_per_second"),
        "busy_cores": result.get("busy_cores"),
    }
    for name, field in (("package", "package_watts"), ("card", "card_watts")):
        watts = above_rest(getattr(run, field), getattr(before, field), getattr(after, field))
        values[f"{name}_above_watts"] = watts
        values[f"{name}_joules"] = joules_per_thousand(watts, run.seconds, result["units"])
    for field in ("busy_performance", "busy_efficient"):
        values[field] = above_rest(getattr(run, field), getattr(before, field), getattr(after, field))
    return values


def spread(values: list[float | None]) -> str:
    """`median (min to max)`, or a dash without a single number."""
    known = [value for value in values if value is not None]
    if not known:
        return "-"
    show = lambda value: f"{value:.1f}" if abs(value) >= 10 else f"{value:.2f}"
    return f"{show(statistics.median(known))} ({show(min(known))} to {show(max(known))})"


def without_paths(value: object) -> object:
    """The same data, with only the last part of every text that holds a path."""
    if isinstance(value, dict):
        return {without_paths(key): without_paths(item) for key, item in value.items()}
    if isinstance(value, list):
        return [without_paths(item) for item in value]
    if isinstance(value, str) and re.search(r"[\\/]", value):
        return re.split(r"[\\/]", value.rstrip("\\/"))[-1]
    return value


def round_order(cases: list[dict], rng: random.Random) -> list[dict]:
    order = list(cases)
    rng.shuffle(order)
    return order


def accepted_runs(runs: list[dict], name: str) -> list[dict]:
    return [run for run in runs if run["case"] == name and run["accepted"]]


def short_cases(cases: list[dict], runs: list[dict], rounds: int) -> list[str]:
    return [case["name"] for case in cases if len(accepted_runs(runs, case["name"])) < rounds]


def summary(cases: list[dict], runs: list[dict], settings: dict, date: str) -> str:
    """The text of summary.md."""
    header = ["case", "accepted runs", "served by"] + [title for _, title in COLUMNS]
    lines = ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    for case in cases:
        accepted = accepted_runs(runs, case["name"])
        cells = [spread([run["figures"][key] for run in accepted]) for key, _ in COLUMNS]
        served = sorted({run["result"]["provider"] for run in accepted if run.get("result", {}).get("provider")})
        start = [case["name"], str(len(accepted)), ", ".join(served) or "-"]
        lines.append("| " + " | ".join(start + cells) + " |")
    rejected = sum(not run["accepted"] for run in runs)
    unchecked = sum(run["accepted"] and not run["checked"] for run in runs)
    lines += ["", "Values are the median and the range of the accepted runs.", "", f"- Date: {date}"]
    lines.append(f"- Rejected runs: {rejected}")
    if unchecked:
        lines.append(f"- {unchecked} accepted runs are unchecked: no package meter saw the machine at rest.")
    short = short_cases(cases, runs, settings["rounds"])
    if short:
        lines.append(f"- Cases short of runs: {', '.join(short)}")
    lines.append("- Settings: " + ", ".join(f"{key} {value}" for key, value in settings.items()))
    lines += [f"- Case {case['name']}: `{' '.join(without_paths(case['args']))}`" for case in cases]
    return "\n".join(lines) + "\n"


def _open_package():
    """(start, watts) for the processor package, or `None` without the counter."""
    try:
        pdh = ctypes.WinDLL("pdh")
    except (AttributeError, OSError):
        return None

    class Value(ctypes.Structure):
        _fields_ = [("status", ctypes.c_uint32), ("number", ctypes.c_double)]

    query, counter = ctypes.c_void_p(), ctypes.c_void_p()
    path = r"\Energy Meter(RAPL_Package0_PKG)\Power"
    if pdh.PdhOpenQueryW(None, None, ctypes.byref(query)) or pdh.PdhAddEnglishCounterW(
        query, path, None, ctypes.byref(counter)
    ):
        return None

    def watts() -> float | None:
        """The mean since `start`; the counter gives milliwatts."""
        value = Value()
        pdh.PdhCollectQueryData(query)
        failed = pdh.PdhGetFormattedCounterValue(counter, 0x200, None, ctypes.byref(value))
        return None if failed else value.number / 1000

    return (lambda: pdh.PdhCollectQueryData(query)), watts


def _open_card():
    """A reader of the joules of the first NVIDIA card, or `None`."""
    try:
        folder = Path(os.environ.get("SystemRoot", r"C:\Windows"), "System32")
        nvml = ctypes.WinDLL(str(folder / "nvml.dll"))
    except (AttributeError, OSError):
        return None
    device, energy = ctypes.c_void_p(), ctypes.c_ulonglong()

    def joules() -> float | None:
        failed = nvml.nvmlDeviceGetTotalEnergyConsumption(device, ctypes.byref(energy))
        return None if failed else energy.value / 1000

    if nvml.nvmlInit_v2() or nvml.nvmlDeviceGetHandleByIndex_v2(0, ctypes.byref(device)):
        return None
    return joules if joules() is not None else None


def _open_processors():
    """(busy seconds by logical processor, their efficiency classes), or `None`."""
    try:
        kernel32, ntdll = ctypes.WinDLL("kernel32"), ctypes.WinDLL("ntdll")
    except (AttributeError, OSError):
        return None
    kernel32.GetCurrentProcess.restype = ctypes.c_void_p
    process = ctypes.c_void_p(kernel32.GetCurrentProcess())
    data, length = ctypes.create_string_buffer(64 * 1024), ctypes.c_ulong()
    if not kernel32.GetSystemCpuSetInformation(data, len(data), ctypes.byref(length), process, 0):
        return None
    classes, offset = {}, 0
    while offset < length.value:
        entry = data.raw[offset : offset + 32]
        if int.from_bytes(entry[12:14], "little"):
            return None  # The call below sees only one processor group.
        classes[entry[14]] = entry[18]
        offset += int.from_bytes(entry[:4], "little") or length.value

    class Times(ctypes.Structure):
        _fields_ = [(name, ctypes.c_longlong) for name in ("idle", "kernel", "user", "dpc", "interrupt")]
        _fields_ += [("count", ctypes.c_ulong)]

    times = (Times * len(classes))()

    def busy() -> list[float]:
        ntdll.NtQuerySystemInformation(8, times, ctypes.sizeof(times), None)
        return [(cpu.kernel + cpu.user - cpu.idle) / 1e7 for cpu in times]  # kernel holds idle

    return busy, [classes[number] for number in sorted(classes)]


class Meters:
    """The meters of this machine; `start`, then `stop` for the means between."""

    def __init__(self) -> None:
        self.package, self.card, self.processors = _open_package(), _open_card(), _open_processors()

    def start(self) -> None:
        if self.package:
            self.package[0]()
        self.joules = self.card() if self.card else None
        self.busy = self.processors[0]() if self.processors else None
        self.began = time.perf_counter()

    def stop(self) -> Reading:
        reading = Reading(max(time.perf_counter() - self.began, 1e-9))
        if self.package:
            reading.package_watts = self.package[1]()
        joules = self.card() if self.card else None
        if joules is not None and self.joules is not None:
            reading.card_watts = (joules - self.joules) / reading.seconds
        if self.processors:
            read, classes = self.processors
            used = [(now - then) / reading.seconds for then, now in zip(self.busy, read())]
            fast = [value for value, kind in zip(used, classes) if kind == max(classes)]
            reading.busy_performance = sum(fast)
            if len(set(classes)) > 1:  # One class has no efficient cores.
                reading.busy_efficient = sum(used) - sum(fast)
        return reading


def measure_rest(meters, sleep) -> Reading:
    meters.start()
    sleep(REST_SECONDS)
    return meters.stop()


def wait_for_quiet(meters, quiet: float, deadline: float, clock, sleep) -> Reading | None:
    """A reading at rest of a quiet machine, or `None` when the time is over."""
    note = clock() + NOTE_SECONDS
    while clock() < deadline:
        reading = measure_rest(meters, sleep)
        if reading.package_watts is None or reading.package_watts <= quiet:
            return reading
        if clock() >= note:
            print(f"waiting for quiet: {reading.package_watts:.1f} W at rest, at most {quiet} W", flush=True)
            note = clock() + NOTE_SECONDS
        sleep(1)
    return None


def rest_after(meters, before: Reading, drift: float, clock, sleep) -> Reading:
    """A reading at rest after a run, once the card is back near its power before it."""
    end = clock() + CARD_SECONDS
    while True:
        reading = measure_rest(meters, sleep)
        if None in (before.card_watts, reading.card_watts):
            return reading
        if reading.card_watts - before.card_watts <= drift or clock() >= end:
            return reading


def run_command(bench: list[str], case: dict, meters, timeout: float) -> tuple[Reading, dict]:
    """One run in empty temporary folders: the reading between the marks, and the JSON."""
    with tempfile.TemporaryDirectory(prefix="seeky-modes-", ignore_cleanup_errors=True) as folder:
        command = [*case.get("bench", bench), "modes", *case["args"]]
        for flag in ["--output"] + (["--data-dir"] if work_of(case["args"]) == "engine" else []):
            path = Path(folder, flag.strip("-"))
            path.mkdir()
            command += [flag, str(path)]
        process = subprocess.Popen(
            command, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
            env={**os.environ, **case.get("env", {})},
        )
        timer = threading.Timer(timeout, process.kill)  # Ends only our own child.
        timer.start()
        began, reading, result = False, None, None
        try:
            for line in process.stdout:
                mark = parse_mark(line)
                if mark and mark[0] == "begin":
                    meters.start()
                    began = True
                elif mark and began:
                    reading, result, began = meters.stop(), mark[1], False
            code = process.wait()
        finally:
            timer.cancel()
            if process.poll() is None:
                process.kill()
            process.wait()
            process.stdout.close()
    if code:
        raise ValueError(f"the command ended with code {code}")
    if reading is None:
        raise ValueError("the command printed no begin and end")
    return reading, result


def measure(bench, cases, settings, meters, clock=time.monotonic, sleep=time.sleep, save=None):
    """Rounds over the cases until each has its runs or the time is over."""
    rng, runs, number = random.Random(settings["seed"]), [], 0
    deadline = clock() + settings["max_minutes"] * 60

    def wanted(name: str) -> bool:
        failures = sum(run["case"] == name and "result" not in run for run in runs)
        return len(accepted_runs(runs, name)) < settings["rounds"] and failures < MAX_FAILURES

    while clock() < deadline and any(wanted(case["name"]) for case in cases):
        number += 1
        for case in round_order(cases, rng):
            if not wanted(case["name"]):
                continue
            before = wait_for_quiet(meters, settings["quiet_watts"], deadline, clock, sleep)
            if before is None:
                break
            record = {"case": case["name"], "round": number, "accepted": False, "checked": False}
            record["rest_before"] = dataclasses.asdict(before)
            try:
                run, result = run_command(bench, case, meters, settings["max_minutes"] * 60)
            except OSError as error:
                record["reason"] = f"the command did not run: {type(error).__name__}"
            except ValueError as error:
                record["reason"] = str(error)
            else:
                sleep(SETTLE_SECONDS)
                after = rest_after(meters, before, settings["drift_watts"], clock, sleep)
                record["reason"] = judge_result(work_of(case["args"]), result) or judge(
                    before.package_watts, after.package_watts,
                    settings["quiet_watts"], settings["drift_watts"],
                ) or judge_card(before.card_watts, after.card_watts, settings["drift_watts"])
                record["accepted"] = record["reason"] is None
                record["checked"] = None not in (before.package_watts, after.package_watts)
                record.update(rest_after=dataclasses.asdict(after), run=dataclasses.asdict(run))
                record.update(result=result, figures=figures(run, before, after, result))
            runs.append(record)
            state = "accepted" if record["accepted"] else f"rejected, {record['reason']}"
            print(f"round {number}, {case['name']}: {state}", flush=True)
            if save:
                save(runs)
    return runs


def load_cases(path: Path) -> list[dict]:
    """The cases of the file; `ValueError` for anything else."""
    cases = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(cases, list) or not cases:
        raise ValueError("the cases are not a list with an entry")
    for case in cases:
        name = case.get("name") if isinstance(case, dict) else None
        args = case.get("args") if isinstance(case, dict) else None
        if not isinstance(name, str) or not name or re.search(r"[\\/|\n]", name):
            raise ValueError("a case needs a name without slashes, bars, or line breaks")
        if not isinstance(args, list) or not all(isinstance(arg, str) for arg in args):
            raise ValueError(f"case {name}: args is not a list of texts")
        if any(arg.split("=")[0] in ("--output", "--data-dir") for arg in args):
            raise ValueError(f"case {name}: the script sets --output and --data-dir itself")
        env = case.get("env", {})
        if not isinstance(env, dict) or not all(isinstance(value, str) for value in env.values()):
            raise ValueError(f"case {name}: env is not an object of texts")
        bench = case.get("bench", ["-"])
        if not isinstance(bench, list) or not bench or not all(isinstance(word, str) for word in bench):
            raise ValueError(f"case {name}: bench is not a list of texts")
    if len({case["name"] for case in cases}) != len(cases):
        raise ValueError("two cases have the same name")
    return cases


def main(argv: list[str] | None = None, meters=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bench", required=True, type=Path, help="seeky-bench.exe")
    parser.add_argument("--cases", required=True, type=Path, help="JSON list of name, args, variables of the environment (env, optional), and the command"
                        " of another build to compare with (bench, a list, optional)")
    parser.add_argument("--output", required=True, type=Path, help="folder for runs.json and summary.md")
    parser.add_argument("--rounds", type=int, default=3, help="accepted runs of each case")
    parser.add_argument("--max-minutes", type=float, default=10)
    parser.add_argument("--quiet-watts", type=float, default=60, help="most package power at rest")
    parser.add_argument("--drift-watts", type=float, default=8, help="most change of the power at rest")
    args = parser.parse_args(argv)
    try:
        if args.rounds < 1 or args.max_minutes <= 0:
            raise ValueError("--rounds and --max-minutes must be positive")
        if not args.bench.is_file():
            raise ValueError("--bench is not a file")
        cases = load_cases(args.cases)
        args.output.mkdir(parents=True, exist_ok=True)
    except (OSError, ValueError) as error:
        print(f"wrong input: {error}", file=sys.stderr)
        return 2
    settings = {
        key: getattr(args, key) for key in ("rounds", "max_minutes", "quiet_watts", "drift_watts")
    }
    settings["seed"] = SEED
    meters = meters or Meters()

    def save(runs: list[dict]) -> None:
        data = without_paths({"settings": settings, "cases": cases, "runs": runs})
        (args.output / "runs.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
        text = summary(cases, runs, settings, datetime.date.today().isoformat())
        (args.output / "summary.md").write_text(text, encoding="utf-8")

    print(f"seed {SEED}, {len(cases)} cases, {args.rounds} accepted runs each", flush=True)
    runs = measure([str(args.bench.resolve())], cases, settings, meters, save=save)
    save(runs)
    if any(run["accepted"] and not run["checked"] for run in runs):
        print("the runs are unchecked: no package meter saw the machine at rest")
    short = short_cases(cases, runs, args.rounds)
    if short:
        print(f"cases short of runs: {', '.join(short)}")
    return 1 if short else 0


if __name__ == "__main__":
    raise SystemExit(main())
