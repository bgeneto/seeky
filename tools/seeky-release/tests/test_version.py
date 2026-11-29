"""Version single-sourcing and release identity tests (SPEC-0015 R8)."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import support

M = support.release


class VersionSourceTest(unittest.TestCase):
    def test_version_sources_agree(self) -> None:
        """R8: the workspace version is the only source in the real tree."""

        sources = M.read_version_sources(support.REPO_ROOT)
        M.validate_version_sources(sources)
        self.assertEqual(sources.workspace, sources.frontend)
        self.assertIsNone(sources.bundle, "the bundle configuration must not duplicate a version")
        self.assertTrue(sources.bundle_uses_workspace)

    def test_a_frontend_version_that_disagrees_fails(self) -> None:
        """R8: the frontend package manifest may not pin another version."""

        with tempfile.TemporaryDirectory(prefix="seeky-version-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            path = fixture.root / "apps" / "desktop" / "package.json"
            data = json.loads(path.read_text(encoding="utf-8"))
            data["version"] = "0.2.0"
            support.replace_json(path, data)
            sources = M.read_version_sources(fixture.root)
            with self.assertRaises(M.ReleaseError) as caught:
                M.validate_version_sources(sources)
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)

    def test_a_bundle_version_literal_fails(self) -> None:
        """R8: a second version literal in the bundle configuration fails."""

        with tempfile.TemporaryDirectory(prefix="seeky-version-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            path = fixture.root / "apps" / "desktop" / "src-tauri" / "tauri.conf.json"
            data = json.loads(path.read_text(encoding="utf-8"))
            data["version"] = "1.0.0"
            support.replace_json(path, data)
            sources = M.read_version_sources(fixture.root)
            self.assertEqual(sources.bundle, "1.0.0")
            # Equal is tolerated by R8; the tree still has one value.
            M.validate_version_sources(sources)

            data["version"] = "0.9.0"
            support.replace_json(path, data)
            with self.assertRaises(M.ReleaseError) as caught:
                M.validate_version_sources(M.read_version_sources(fixture.root))
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)

    def test_a_desktop_manifest_version_literal_fails(self) -> None:
        """R8: the shell crate must inherit version.workspace."""

        with tempfile.TemporaryDirectory(prefix="seeky-version-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            path = fixture.root / "apps" / "desktop" / "src-tauri" / "Cargo.toml"
            path.write_text(
                '[package]\nname = "seeky-desktop"\nversion = "1.0.0"\n',
                encoding="utf-8",
            )
            with self.assertRaises(M.ReleaseError) as caught:
                M.read_version_sources(fixture.root)
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)

    def test_release_requires_clean_tree_and_matching_tag(self) -> None:
        """R8: a dirty tree or a tag off the release commit fails."""

        with tempfile.TemporaryDirectory(prefix="seeky-git-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            state = M.read_git_state(fixture.root, support.VERSION)
            self.assertEqual(M.check_release_identity(support.VERSION, state), state.head)
            self.assertFalse(state.dirty)

            (fixture.root / "uncommitted.txt").write_text("x", encoding="utf-8")
            dirty = M.read_git_state(fixture.root, support.VERSION)
            self.assertTrue(dirty.dirty)
            with self.assertRaises(M.ReleaseError) as caught:
                M.check_release_identity(support.VERSION, dirty)
            self.assertEqual(caught.exception.code, M.DIRTY_TREE)
            (fixture.root / "uncommitted.txt").unlink()

            # A tag that stays on the previous commit while HEAD moves on.
            (fixture.root / "Cargo.toml").write_text(
                '[workspace]\nresolver = "3"\nmembers = []\n\n'
                '[workspace.package]\nversion = "1.0.0"\n# moved\n',
                encoding="utf-8",
            )
            support.commit(fixture.root, "second commit")
            moved = M.read_git_state(fixture.root, support.VERSION)
            self.assertNotEqual(moved.head, moved.tag_commit)
            with self.assertRaises(M.ReleaseError) as caught:
                M.check_release_identity(support.VERSION, moved)
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)

            missing = M.GitState(head=moved.head, tag_commit=None, dirty=False)
            with self.assertRaises(M.ReleaseError) as caught:
                M.check_release_identity(support.VERSION, missing)
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)

    def test_release_rejects_a_version_that_does_not_increase(self) -> None:
        """R8: the candidate version must exceed every published version."""

        M.check_version_increases("1.0.0", ["0.9.0", "0.10.0"])
        M.check_version_increases("1.0.0", [])
        for published in ("1.0.0", "1.5.0"):
            with self.assertRaises(M.ReleaseError) as caught:
                M.check_version_increases("1.0.0", [published])
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)
        # A pre-release sorts before its release.
        with self.assertRaises(M.ReleaseError):
            M.check_version_increases("1.0.0-rc.1", ["1.0.0"])

    def test_published_versions_exclude_the_release_tag(self) -> None:
        """R8: the tag being created is not a previously published version."""

        with tempfile.TemporaryDirectory(prefix="seeky-git-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            head = support.git(fixture.root, "rev-parse", "HEAD")
            self.assertEqual(M.published_versions(fixture.root, exclude_commit=head), [])
            self.assertEqual(M.published_versions(fixture.root), ["1.0.0"])

    def test_record_refuses_a_lower_version_than_a_published_tag(self) -> None:
        """R8: end to end, a release cannot go backwards."""

        with tempfile.TemporaryDirectory(prefix="seeky-git-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            head = support.git(fixture.root, "rev-parse", "HEAD")
            support.git(fixture.root, "tag", "-d", "v1.0.0")
            support.tag(fixture.root, "v1.1.0", head)
            (fixture.root / "Cargo.toml").write_text(
                '[workspace]\nresolver = "3"\nmembers = []\n\n'
                '[workspace.package]\nversion = "1.0.0"\n# release commit\n',
                encoding="utf-8",
            )
            support.commit(fixture.root, "release commit")
            support.tag(fixture.root, "v1.0.0")
            with self.assertRaises(M.ReleaseError) as caught:
                M.emit_record(**_emit_kwargs(fixture))
            self.assertEqual(caught.exception.code, M.VERSION_MISMATCH)


def _emit_kwargs(fixture: support.Fixture) -> dict:
    return {
        "root": fixture.root,
        "artifacts_dir": fixture.artifacts,
        "builds_path": fixture.input("builds.json"),
        "snapshot_path": fixture.input("config.snapshot.json"),
        "notes_dir": fixture.input("notes"),
        "notices_path": fixture.input("notices.md"),
        "checklist_path": fixture.input("checklist.json"),
        "trust_path": fixture.input("trusted-keys.json"),
        "asset_trust_path": fixture.input("asset-trust.json"),
        "signatures_path": fixture.input("signatures.json"),
        "rebuild_path": None,
        "out_dir": fixture.out,
        "config_path": support.TOOL_DIR / "release.config.json",
        "version": support.VERSION,
    }


if __name__ == "__main__":
    unittest.main()
