"""The text of a release (SPEC-0015 R6, R14, R24, R27)."""

from __future__ import annotations

import json
import tempfile
import tomllib
import unittest
from pathlib import Path

import support  # before the two scripts, which it makes importable
import record
import tag_release
import workflow

VERSION = "1.2.3"
UNSIGNED = {"state": "unsigned", "reason": "no certificate"}


def artifacts(signature: object = UNSIGNED) -> list[dict]:
    return [
        {
            "build": build,
            "format": kind,
            "file": f"Seeky-{VERSION}.{kind}",
            "signature": signature,
            "builder": {"runner_label": build, "image_version": "20270101.1"},
        }
        for build, kind in tag_release.INSTALLERS
    ]


def notes(signature: object = UNSIGNED) -> str:
    return tag_release.notes(VERSION, support.COMMIT, artifacts(signature), "- A change.")


def languages(text: str) -> tuple[str, str]:
    """The English and the Portuguese part, without the changes."""

    english, portuguese = text.split("## Changes")[0].split("## Instalação")
    return english, portuguese


class NotesTest(unittest.TestCase):
    def test_release_notes_state_system_requirements(self) -> None:
        """R6: each file has its system, with the minimum version and what must be there already."""

        text = notes()
        words = {
            "10.0.17763": "1809",
            "ubuntu-24.04": "Ubuntu 24.04",
            "webview2-evergreen": "WebView2",
            "libwebkit2gtk-4.1-0": "WebKitGTK 4.1",
            "webkit2gtk4.1": "WebKitGTK 4.1",
            "libgtk-3-0": "GTK 3",
            "gtk3": "GTK 3",
        }
        # What the matrix of the spec asks for, and what the packages ask the system for.
        needed = set(record.MINIMUM_OS.values()).union(*record.NEEDS.values())
        config = support.REPO_ROOT / "apps" / "desktop" / "src-tauri" / "tauri.linux.conf.json"
        linux = json.loads(config.read_text(encoding="utf-8"))["bundle"]["linux"]
        needed.update(linux["deb"]["depends"], linux["rpm"]["depends"])
        declared = ("declared, not tested", "declaradas, não testadas")
        # The AppImage asks the system for neither WebKitGTK nor GTK.
        brought = ("the AppImage brings them along", "o AppImage já os traz")
        for part, declared, brought in zip(languages(text), declared, brought):
            for need in needed:
                self.assertIn(words[need], part)
            self.assertIn("glibc 2.39", part)
            self.assertIn(declared, part)
            self.assertIn(brought, part)
            for artifact in artifacts():
                row = next(line for line in part.splitlines() if f"`{artifact['file']}`" in line)
                system = "Windows" if artifact["build"].startswith("windows") else "Linux|Ubuntu|Fedora"
                self.assertRegex(row, system)
        # A program built on a newer Ubuntu asks for a newer glibc than the notes say.
        with tempfile.TemporaryDirectory(prefix="seeky-notes-") as folder:
            github = workflow.GitHub(Path(folder) / "github")
            plan = workflow.read("release.yml")["jobs"]["plan"]
            failure, outputs = github.run_job(plan, Path(folder), {})
        self.assertIsNone(failure)
        builders = {
            build["runner"]
            for build in json.loads(outputs["matrix"])["include"]
            if build["id"] == "linux-x86_64"
        }
        self.assertEqual(builders, {"ubuntu-24.04"})

    def test_release_notes_state_signature_status(self) -> None:
        """R14, R27: every file has its state, and a state that is not known stops the release."""

        text = notes()
        for part, state in zip(languages(text), ("not signed", "sem assinatura")):
            rows = [line for line in part.splitlines() if line.startswith("| `")]
            self.assertEqual(len(rows), len(tag_release.INSTALLERS))
            for row in rows:
                self.assertTrue(row.endswith(f"| {state} |"), row)
        for signature in (
            None,
            {},
            {"state": "unsigned"},
            {"state": "unsigned", "reason": ""},
            {"state": "unknown", "reason": "no certificate"},
            {"state": "signed", "reason": "no certificate"},
        ):
            with self.subTest(signature=signature), self.assertRaises(SystemExit) as refused:
                notes(signature)
            self.assertIn("signature", str(refused.exception))

    def test_release_notes_claims_match_reports(self) -> None:
        """R24, R27: whoever calls something faster or better links a report of this tree."""

        report = "docs/benchmarks/results/2027-01-01-speed/report.md"
        with tempfile.TemporaryDirectory(prefix="seeky-notes-") as folder:
            root = Path(folder)
            (root / report).parent.mkdir(parents=True)
            (root / report).write_text("# Report\n", encoding="utf-8")
            for good in (
                "- A search waits for nothing.",
                f"- Search is faster ([report]({report})).",
                f"- Search is\n  faster ([report](https://github.com/x/y/blob/main/{report})).",
                "- Nothing is fasterish or bettering.",
            ):
                tag_release.refuse_claims_without_report(good, root)
            for bad in (
                "- Search is faster.",
                "- Search is\n  **Better** than before.",
                "Lifts nDCG@10 by 7 points.",
                "- A search takes less time.",
                "- Search is faster ([report](docs/benchmarks/results/2027-01-02-other/report.md)).",
                "- Search is faster ([reports](docs/benchmarks/results/2027-01-01-speed)).",
                f"- Another thing ([report]({report})).\n- Search is faster.",
                f"- Search is faster.\n  - Another thing ([report]({report})).",
            ):
                with self.subTest(bad), self.assertRaises(SystemExit) as refused:
                    tag_release.refuse_claims_without_report(bad, root)
                self.assertIn("without a committed report", str(refused.exception))
        # An entry is looked at when it is written, not first when its version is released.
        changelog = (support.REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        # The commit of a release leaves Unreleased empty: its version has the entries.
        manifest = (support.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
        version = tomllib.loads(manifest)["workspace"]["package"]["version"]
        written = tag_release.changes(changelog, "Unreleased", version)
        tag_release.refuse_claims_without_report(written, support.REPO_ROOT)

    def test_the_changes_link_to_files_of_the_commit(self) -> None:
        """R27: `docs/x.md` of the changelog leads nowhere on the page of a release."""

        written = tag_release.notes(
            VERSION,
            "c" * 40,
            [],
            "- One ([ADR](docs/adr/1.md), [two](AGENTS.md)), [three](https://x.invalid/3) (four).",
        )
        base = f"https://github.com/bgeneto/seeky/blob/{'c' * 40}/"
        self.assertIn(
            f"- One ([ADR]({base}docs/adr/1.md), [two]({base}AGENTS.md)), "
            "[three](https://x.invalid/3) (four).\n",
            written,
        )

    def test_both_languages_name_the_version_and_promise_privacy(self) -> None:
        """R27: the version, and that nothing about the user leaves the computer."""

        text = notes()
        self.assertTrue(text.startswith(f"Seeky {VERSION} "))
        english, portuguese = languages(text)
        self.assertIn("No account, key, telemetry, or upload", english)
        self.assertIn("Sem conta, chave, telemetria ou envio de dados", portuguese)
        self.assertIn("## Changes\n\n- A change.\n", text)
        self.assertTrue(text.endswith(" Built twice and compared; release.json has the result.\n"))


if __name__ == "__main__":
    unittest.main()
