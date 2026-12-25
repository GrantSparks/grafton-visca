"""Exercise the wheel selection on real stacked histories, deletes and renames."""

import runpy
import subprocess
import tempfile
import unittest
from pathlib import Path

gate = runpy.run_path(
    str(Path(__file__).resolve().parents[1] / "scripts/check_wheel.py")
)
changed_paths = gate["changed_paths"]
relevant = gate["relevant"]


class WheelSelection(unittest.TestCase):
    def test_platform_sources_and_fallback(self):
        for name in (
            "src/transport/tokio/serial.rs",
            "python/src/lib.rs",
            ".github/workflows/ci.yml",
            "src/lib.rs",
            "Cargo.toml",
            "python/Cargo.lock",
        ):
            self.assertTrue(relevant([Path(name)], linux=False), name)
        for name in (
            "src/camera/profile_registry.rs",
            "tests/fixtures/gallery.json",
            "testdata/wire.txt",
            "docs/visca_reference.md",
            "examples/demo.rs",
        ):
            self.assertTrue(relevant([Path(name)], linux=True), name)
        for event, data in (
            ("workflow_dispatch", {}),
            ("pull_request", {}),
            ("push", {"forced": True}),
            ("push", {"before": "0" * 40, "after": "a" * 40}),
        ):
            self.assertTrue(relevant(changed_paths(event, data), linux=True))

    def test_stacked_base_uses_merge_base_and_both_sides_of_moves(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            def git(*args):
                return subprocess.check_output(
                    [
                        "git",
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.invalid",
                        *args,
                    ],
                    cwd=root,
                    text=True,
                ).strip()

            def commit():
                git("add", "-A")
                git("commit", "-qm", "fixture")
                return git("rev-parse", "HEAD")

            git("init", "-q", "-b", "stack")
            (root / "old.rs").write_text("source")
            (root / "Cargo.lock").write_text("lock")
            old = commit()
            git("branch", "topic")
            (root / "unrelated.rs").touch()
            base = commit()
            git("switch", "-q", "topic")
            (root / "README.md").touch()
            head = commit()
            pr = {"pull_request": {"base": {"sha": base}, "head": {"sha": head}}}
            self.assertFalse(
                relevant(changed_paths("pull_request", pr, root), linux=True)
            )
            (root / "old.rs").rename(root / "notes with spaces.md")
            (root / "Cargo.lock").unlink()
            after = commit()
            paths = changed_paths("push", {"before": old, "after": after}, root)
            self.assertIn(Path("old.rs"), paths)
            self.assertIn(Path("notes with spaces.md"), paths)
            self.assertIn(Path("Cargo.lock"), paths)
            self.assertTrue(relevant(paths, linux=True))
            pr["pull_request"]["head"]["sha"] = after
            self.assertTrue(
                relevant(changed_paths("pull_request", pr, root), linux=True)
            )
