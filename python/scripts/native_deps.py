"""Check the platform libraries imported by the production extension."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from zipfile import ZipFile


def check_manylinux(report: dict) -> None:
    # auditwheel computes these policies from the binary and its imports,
    # independently of the filename chosen by the builder.
    for key in ("overall_tag", "sym_tag"):
        floor = re.fullmatch(r"manylinux_2_(\d+)_x86_64", report[key])
        if not floor or int(floor[1]) > 17:
            raise RuntimeError(
                f"Linux release requires glibc 2.17 or earlier: {report[key]}"
            )
    if report["external_libs"] or report["unsupported_isa"]:
        raise RuntimeError("Linux release needs extra shared libraries or CPU features")


def check(path: Path, *, release: bool) -> None:
    if sys.platform == "linux":
        dynamic = subprocess.check_output(
            ["readelf", "-d", path], text=True, env={**os.environ, "LC_ALL": "C"}
        )
        names = set(re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic))
        unexpected = names - {
            "libgcc_s.so.1",
            "libm.so.6",
            "libc.so.6",
            "libpthread.so.0",
            "librt.so.1",
            "libutil.so.1",
            "libdl.so.2",
            "ld-linux-x86-64.so.2",
        }
    elif sys.platform == "darwin":
        if release:
            commands = subprocess.check_output(["otool", "-l", path], text=True)
            minimum = re.findall(r"^\s*minos\s+(\S+)", commands, re.M)
            if minimum != ["11.0"]:
                raise RuntimeError(f"Unexpected macOS deployment target: {minimum}")
        # For a Mach-O dylib, -L also lists the image's own install name.
        # Remove only the LC_ID_DYLIB reported by -D, never other @rpaths.
        links = subprocess.check_output(["otool", "-L", path], text=True)
        identity = subprocess.check_output(["otool", "-D", path], text=True)
        names = {
            line.strip().split(" (compatibility version", 1)[0]
            for line in links.splitlines()[1:]
        }
        names.difference_update(line.strip() for line in identity.splitlines()[1:])
        unexpected = {
            name
            for name in names
            if not name.startswith(("/usr/lib/", "/System/Library/"))
        }
    elif sys.platform == "win32":
        import pefile

        with pefile.PE(str(path)) as module:
            if (
                release
                and module.FILE_HEADER.Machine
                != pefile.MACHINE_TYPE["IMAGE_FILE_MACHINE_AMD64"]
            ):
                raise RuntimeError("Expected a Windows x86-64 extension")
            names = {
                entry.dll.decode("ascii").lower()
                for entry in module.DIRECTORY_ENTRY_IMPORT
            }
        system = Path(os.environ["SystemRoot"]) / "System32"
        unexpected = {
            name
            for name in names
            if name not in {"python3.dll", "vcruntime140.dll", "vcruntime140_1.dll"}
            and not name.startswith(("api-ms-win-", "ext-ms-win-"))
            and not (system / name).is_file()
        }
    else:
        raise RuntimeError(f"Unsupported platform {sys.platform}")
    print("Native dependencies:", sorted(names))
    if not names or unexpected:
        raise RuntimeError(
            f"Check native serial and runtime dependencies: {unexpected}"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wheel", type=Path)
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    if sys.platform == "linux":
        output = subprocess.check_output(
            [sys.executable, "-I", "-m", "auditwheel", "show", "--json", args.wheel],
            text=True,
        )
        print(output, flush=True)
        if args.release:
            check_manylinux(json.loads(output))
    with ZipFile(args.wheel) as wheel:
        (extension,) = [
            name for name in wheel.namelist() if name.endswith((".pyd", ".so"))
        ]
        path = Path("audit") / Path(extension).name
        path.parent.mkdir()
        path.write_bytes(wheel.read(extension))
        check(path, release=args.release)
