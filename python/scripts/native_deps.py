"""Check the platform libraries imported by the production extension."""

from __future__ import annotations

import os
import re
import subprocess
import sys
from pathlib import Path
from zipfile import ZipFile


def check(path: Path) -> None:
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
    with ZipFile(sys.argv[1]) as wheel:
        (extension,) = [
            name for name in wheel.namelist() if name.endswith((".pyd", ".so"))
        ]
        path = Path("audit") / Path(extension).name
        path.parent.mkdir()
        path.write_bytes(wheel.read(extension))
        check(path)
