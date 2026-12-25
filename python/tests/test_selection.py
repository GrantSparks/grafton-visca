"""Exercise the wheel selection on real stacked histories, deletes and renames."""

import os
import runpy
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import patch

gate = runpy.run_path(
    str(Path(__file__).resolve().parents[1] / "scripts/check_wheel.py")
)
changed_paths = gate["changed_paths"]
relevant = gate["relevant"]
selection = gate["selection"]


class WheelSelection(unittest.TestCase):
    def test_platform_inputs(self):
        shared = (
            "src/transport/tokio/serial.rs",
            "python/src/lib.rs",
            "python/grafton_visca/_async.py",
            "python/pyproject.toml",
            "python/tests/smoke.py",
            "python/tests/new_helper.py",
            "python/tests/support/new.rs",
            "python/examples/new.py",
            "python/scripts/check_wheel.py",
            ".cargo/config.toml",
            ".github/workflows/ci.yml",
            "src/lib.rs",
            "Cargo.toml",
            "python/Cargo.lock",
        )
        linux_only = (
            "python/examples/drive.py",
            "python/examples/inquiries.py",
            "python/examples/movement.py",
            "python/examples/multi_camera.py",
            "python/tests/contracts.py",
            "python/tests/error_transport.py",
            "python/tests/interrupt.py",
            "python/tests/peer.py",
            "python/tests/shutdown.py",
            "python/tests/support/recorder.rs",
            "python/tests/test_async.py",
            "python/tests/test_blocking.py",
            "python/tests/test_drives.py",
            "python/tests/test_drives_fr7.py",
            "python/tests/test_motion.py",
            "python/tests/test_selection.py",
            "src/camera/profile_registry.rs",
            "tests/fixtures/gallery.json",
            "testdata/wire.txt",
            "docs/visca_reference.md",
            "examples/demo.rs",
        )
        for linux in (False, True):
            for names, expected in (
                (shared, True),
                (linux_only, linux),
                (("README.md", "docs/usage_2_0.md"), False),
            ):
                for name in names:
                    with self.subTest(name=name, linux=linux):
                        self.assertEqual(relevant([Path(name)], linux=linux), expected)
            for name in shared:
                paths = [Path("python/tests/test_motion.py"), Path(name)]
                self.assertTrue(relevant(paths, linux=linux))
        # A newly shared fixture must win even if left in the exemption list.
        with patch.dict(relevant.__globals__, SHARED_TESTS={"python/tests/peer.py"}):
            self.assertTrue(relevant([Path("python/tests/peer.py")], linux=False))

    def test_uncertain_history_runs_on_all_platforms(self):
        for event, data in (
            ("workflow_dispatch", {}),
            ("pull_request", {}),
            ("push", {"forced": True}),
            ("push", {"before": "0" * 40, "after": "a" * 40}),
        ):
            paths = changed_paths(event, data)
            self.assertIsNone(paths)
            for linux in (False, True):
                self.assertTrue(relevant(paths, linux=linux))

    def test_selection_summary_and_unconditional_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            summary = Path(tmp) / "summary"
            event = Path(tmp) / "event.json"
            env = {
                "GITHUB_STEP_SUMMARY": str(summary),
                "GITHUB_EVENT_NAME": "push",
                "GITHUB_EVENT_PATH": str(event),
            }
            with patch.dict(os.environ, env):
                selected, reason = selection(ci=True, release=None, linux=False)
                self.assertTrue(selected)
                self.assertIn("history", reason)
                event.write_text("{}")
                with patch.dict(
                    selection.__globals__,
                    LINUX=False,
                    changed_paths=lambda *_: [Path("python/tests/contracts.py")],
                ):
                    with (
                        patch("sys.argv", ["check_wheel.py", "--ci"]),
                        redirect_stdout(StringIO()) as output,
                    ):
                        gate["main"]()
                    message = summary.read_text()
                    self.assertEqual(output.getvalue(), message)
                    self.assertIn("skipped (only Linux checks affected)", message)
                    self.assertIn("runner seconds", message)
                    for linux in (False, True):
                        self.assertTrue(
                            selection(ci=True, release=Path(tmp), linux=linux)[0]
                        )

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

            fixture = root / "python/tests/peer.py"
            shipped = root / "python/grafton_visca/peer.py"
            smoke = root / "python/tests/smoke_helper.py"
            fixture.parent.mkdir(parents=True)
            shipped.parent.mkdir()
            fixture.write_text("fixture")
            smoke.write_text("shared")
            first = commit()
            fixture.rename(shipped)
            second = commit()
            shipped.rename(fixture)
            third = commit()
            smoke.unlink()
            fourth = commit()
            for before, after in ((first, second), (second, third), (third, fourth)):
                paths = changed_paths("push", {"before": before, "after": after}, root)
                self.assertIsNotNone(paths)
                for linux in (False, True):
                    self.assertTrue(relevant(paths, linux=linux))
            missing = {"before": "a" * 40, "after": fourth}
            self.assertIsNone(changed_paths("push", missing, root))
