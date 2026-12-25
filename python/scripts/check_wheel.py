"""Build one locked wheel per host. Run all contracts once on Linux."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
ROOT = PACKAGE.parent
TESTS = PACKAGE / "tests"
LINUX = sys.platform == "linux"
UV_VERSION = "0.14.0"
BOUNDS = ("3.11", "3.15")
# Exact paths only. A new module, including a new smoke dependency, must
# select every host until its consumers have been checked.
SHARED_TESTS = {"python/tests/smoke.py"}
LINUX_ONLY = {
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
}


def changed_paths(event, data, root=ROOT):
    """Return both sides of renames. Unknown history must run the checks."""
    try:
        if not isinstance(data, dict):
            return None
        if event == "pull_request":
            pr = data["pull_request"]
            base, head = pr["base"]["sha"], pr["head"]["sha"]
        elif event == "push" and not data.get("forced"):
            base, head = data["before"], data["after"]
        else:
            return None
        if not all(
            re.fullmatch(r"[0-9a-f]{40}", sha) and sha != "0" * 40
            for sha in (base, head)
        ):
            return None
        if event == "pull_request":
            bases = subprocess.check_output(
                ["git", "merge-base", "--all", base, head],
                cwd=root,
                stderr=subprocess.PIPE,
            ).splitlines()
            if len(bases) != 1:
                return None
            base = bases[0].decode()
        diff = subprocess.check_output(
            ["git", "diff", "--name-only", "--no-renames", "-z", base, head, "--"],
            cwd=root,
            stderr=subprocess.PIPE,
        )
        return [Path(os.fsdecode(name)) for name in diff.split(b"\0") if name]
    except (OSError, KeyError, TypeError, subprocess.CalledProcessError):
        return None


def relevant(paths, *, linux):
    if paths is None:
        return True
    for path in paths:
        name = path.as_posix()
        if name in SHARED_TESTS:
            return True
        if name in LINUX_ONLY and not linux:
            continue
        if (
            name.startswith((".cargo/", ".github/", "python/", "src/transport/"))
            or name in ("src/lib.rs", "LICENSE-MIT", "LICENSE-APACHE")
            or path.name in ("build.rs", "Cargo.toml", ".pre-commit-config.yaml")
            or path.suffix == ".lock"
        ):
            return True
        if linux and (
            name.startswith(
                (
                    "src/",
                    "testdata/",
                    "tests/",
                    "grafton-visca-macros/",
                    "test-support/",
                )
            )
            or path.suffix in (".rs", ".toml")
            or name
            in {
                "docs/architecture_inventory.md",
                "docs/camera_profile_support.md",
                "docs/visca_reference.md",
                "docs/request_semantics.md",
            }
        ):
            return True
    return False


def selection(*, ci, release, linux):
    if release:
        return True, "full release validation"
    if not ci:
        return True, "explicit local validation"
    try:
        data = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_bytes())
        paths = changed_paths(os.environ["GITHUB_EVENT_NAME"], data)
    except (KeyError, ValueError, OSError):
        paths = None
    if paths is None:
        return True, "change history unavailable or ambiguous"
    if relevant(paths, linux=linux):
        return True, "wheel inputs changed on this platform"
    if not linux and relevant(paths, linux=True):
        return False, "only Linux checks affected"
    return False, "no wheel inputs changed"


def run(*cmd, cwd, timeout=600):
    print("+", *cmd, flush=True)
    subprocess.run(cmd, cwd=cwd, check=True, timeout=timeout)


def uv_binary(tmp):
    uv = shutil.which("uv")
    if (
        uv
        and subprocess.check_output([uv, "--version"], text=True).split()[1]
        == UV_VERSION
    ):
        return Path(uv)
    # Use the runner Python only for bootstrapping. Keep it unchanged.
    target = tmp / "bootstrap"
    run(
        sys.executable,
        "-m",
        "pip",
        "install",
        "--disable-pip-version-check",
        "--only-binary=:all:",
        "--no-deps",
        "--target",
        target,
        f"uv=={UV_VERSION}",
        cwd=tmp,
    )
    return next(target.rglob("uv.exe")) if os.name == "nt" else target / "bin/uv"


def environment(uv, tmp, name, version):
    venv = tmp / name
    run(uv, "venv", "--python", version, venv, cwd=tmp)
    return venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")


def graph():
    tree = subprocess.check_output(
        [
            "cargo",
            "tree",
            "--locked",
            "--edges",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p} {f}",
        ],
        cwd=PACKAGE,
        text=True,
    )
    library = next(
        line for line in tree.splitlines() if line.startswith("grafton-visca v")
    )
    print("Production dependency:", library, flush=True)
    features = set(library.rsplit(" ", 1)[-1].split(","))
    if (
        not {"blocking", "runtime-tokio", "transport-serial", "transport-serial-tokio"}
        <= features
    ):
        raise RuntimeError("Missing production camera features")
    if features & {"mcp", "test-utils"} or re.search(
        r"^(rmcp|grafton-visca-test-support) ", tree, re.M
    ):
        raise RuntimeError("Development or MCP code entered the production wheel")
    return library.split()[1].removeprefix("v")


def linux_contracts(tools, python, tmp):
    # The simulator is built separately, after the production wheel. Never
    # unify its development features into the extension being tested.
    run("cargo", "build", "--locked", "--example", "visca-recorder", cwd=PACKAGE)
    target = Path(os.environ["CARGO_TARGET_DIR"])
    os.environ["VISCA_RECORDER"] = str(target / "debug/examples/visca-recorder")
    source = subprocess.check_output(
        [python, "-I", "-c", "import grafton_visca; print(grafton_visca.__file__)"],
        text=True,
        cwd=tmp,
    ).strip()
    # Expose just this installed package to mypy, without treating other
    # tools' site-packages as consumer source.
    (tmp / "grafton_visca").symlink_to(Path(source).parent, target_is_directory=True)
    run(
        tools,
        "-I",
        "-m",
        "mypy",
        "--config-file",
        PACKAGE / "pyproject.toml",
        "grafton_visca",
        TESTS / "contracts.py",
        PACKAGE / "examples",
        cwd=tmp,
    )
    run(tools, "-I", "-m", "ruff", "check", PACKAGE, cwd=tmp)
    run(tools, "-I", "-m", "ruff", "format", "--check", PACKAGE, cwd=tmp)
    return [
        python,
        "-I",
        "-B",
        "-Werror::ResourceWarning",
        "-m",
        "unittest",
        "discover",
        "-s",
        TESTS,
        "-v",
    ]


def validate(tmp, release):
    uv = uv_binary(tmp)
    tools = environment(uv, tmp, "tools", BOUNDS[0])
    portable = LINUX and release is not None
    maturin = "maturin[zig]" if portable else "maturin"
    packages = [f"{maturin}==1.17.0", "abi3audit==0.0.26"]
    options = []
    if LINUX:
        packages.extend(["auditwheel==6.8.2", "mypy==2.5.0", "ruff==0.17.8"])
    if portable:
        packages.append("ziglang==0.17.1")
        options = ["--zig", "--compatibility", "manylinux_2_17"]
        os.environ["CARGO_ZIGBUILD_PYTHON_PATH"] = str(tools)
    if release and sys.platform == "darwin":
        os.environ["MACOSX_DEPLOYMENT_TARGET"] = "11.0"
    run(
        uv,
        "pip",
        "install",
        "--only-binary=:all:",
        "--python",
        tools,
        *packages,
        cwd=tmp,
    )
    os.environ["CARGO_TARGET_DIR"] = str(
        Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    )
    os.environ["PYO3_PYTHON"] = str(tools)
    os.environ["VISCA_REVISION"] = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], text=True, cwd=ROOT
    ).strip()
    os.environ["VISCA_COMPILER"] = subprocess.check_output(
        ["rustc", "--version"], text=True, cwd=PACKAGE
    ).strip()
    os.environ["VISCA_RUST_VERSION"] = graph()
    out = tmp / "wheel"
    profile = "release" if release else "dev"
    run(
        tools,
        "-I",
        "-m",
        "maturin",
        "build",
        "--locked",
        "--profile",
        profile,
        "--interpreter",
        tools,
        *options,
        "--out",
        out,
        cwd=PACKAGE,
        timeout=1200,
    )
    (wheel,) = out.glob("*.whl")
    if "-cp311-abi3-" not in wheel.name:
        raise RuntimeError(f"Incorrect stable ABI tag on {wheel.name}")
    run(tools, "-I", "-m", "abi3audit", "--strict", "--summary", wheel, cwd=tmp)
    if release:
        run(tools, "-I", PACKAGE / "scripts/release_wheels.py", wheel, cwd=tmp)
    run(
        tools,
        "-I",
        PACKAGE / "scripts/native_deps.py",
        wheel,
        *(["--release"] if release else []),
        cwd=tmp,
    )
    installed = []
    for version in BOUNDS:
        python = environment(uv, tmp, "cpython-" + version, version)
        run(
            uv,
            "pip",
            "install",
            "--python",
            python,
            "--no-deps",
            "--offline",
            "--only-binary=:all:",
            wheel,
            cwd=tmp,
        )
        run(python, "-I", "-B", TESTS / "smoke.py", version, cwd=tmp, timeout=30)
        installed.append(python)
    if LINUX:
        suite = linux_contracts(tools, installed[0], tmp)
        run(*suite, cwd=tmp, timeout=90)
        if release:
            for _ in range(5):
                run(*suite, "-p", "test_drives*.py", cwd=tmp, timeout=45)
    if release:
        release.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(wheel, release / wheel.name)
        digest = hashlib.sha256(wheel.read_bytes()).hexdigest()
        (release / (wheel.name + ".sha256")).write_bytes(
            f"{digest}  {wheel.name}\n".encode("ascii")
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ci", action="store_true", help="skip unrelated CI diffs")
    parser.add_argument(
        "--release", type=Path, help="save the tested optimized wheel and checksum"
    )
    args = parser.parse_args()
    start = time.monotonic()
    selected, reason = selection(ci=args.ci, release=args.release, linux=LINUX)
    try:
        if selected:
            with tempfile.TemporaryDirectory(prefix="visca-wheel-") as tmp:
                validate(Path(tmp), args.release)
    finally:
        elapsed = time.monotonic() - start
        decision = "selected" if selected else "skipped"
        message = (
            f"Wheel checks on {sys.platform} {decision} ({reason}). "
            f"Wheel step took {elapsed:.1f} runner seconds."
        )
        print(message)
        if "GITHUB_STEP_SUMMARY" in os.environ:
            with open(
                os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8"
            ) as summary:
                print(message, file=summary)


if __name__ == "__main__":
    main()
