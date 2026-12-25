"""Check one native release wheel or the complete downloaded release set."""

import hashlib
import os
import re
import sys
import tomllib
from email.parser import Parser
from html.parser import HTMLParser
from pathlib import Path
from zipfile import ZipFile

from packaging.specifiers import SpecifierSet
from packaging.tags import parse_tag
from packaging.utils import parse_wheel_filename

PACKAGE = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((PACKAGE / "Cargo.toml").read_text("utf-8"))["package"][
    "version"
]
PYTHON = SpecifierSet(
    tomllib.loads((PACKAGE / "pyproject.toml").read_text("utf-8"))["project"][
        "requires-python"
    ]
)
PLATFORMS = {
    "linux": {"manylinux_2_17_x86_64", "manylinux2014_x86_64"},
    "win32": {"win_amd64"},
    "darwin": {"macosx_11_0_arm64"},
}


def verify_wheel(wheel: Path, revision: str) -> str:
    """Require the filename, embedded tags, project metadata and native build to agree."""
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("Expected a full Git commit ID")
    name, version, build, tags = parse_wheel_filename(wheel.name)
    if name != "grafton-visca" or str(version) != VERSION or build:
        raise ValueError(f"Unexpected release identity: {wheel.name}")
    platforms = {tag.platform for tag in tags}
    host = next(
        (key for key, allowed in PLATFORMS.items() if platforms == allowed), None
    )
    if not host or any((t.interpreter, t.abi) != ("cp311", "abi3") for t in tags):
        raise ValueError(f"Unexpected release tags: {wheel.name}")
    with ZipFile(wheel) as archive:
        info = f"grafton_visca-{VERSION}.dist-info"
        headers = Parser().parsestr(archive.read(f"{info}/WHEEL").decode())
        inner = {tag for line in headers.get_all("Tag", []) for tag in parse_tag(line)}
        if inner != tags or headers["Root-Is-Purelib"] != "false":
            raise ValueError(f"Inconsistent WHEEL tags: {wheel.name}")
        metadata = Parser().parsestr(archive.read(f"{info}/METADATA").decode())
        if (
            metadata.get_all("Name") != ["grafton-visca"]
            or metadata.get_all("Version") != [VERSION]
            or SpecifierSet(metadata["Requires-Python"]) != PYTHON
            or metadata["Description-Content-Type"].split(";")[0] != "text/markdown"
            or metadata.get_payload().replace("\r\n", "\n").rstrip()
            != (PACKAGE / "README.md").read_text("utf-8").rstrip()
        ):
            raise ValueError(f"Inconsistent package metadata: {wheel.name}")
        (native,) = [n for n in archive.namelist() if n.endswith((".so", ".pyd"))]
        if revision.encode("ascii") not in archive.read(native):
            raise ValueError(f"Missing source revision {revision} in {native}")
    print(f"Verified {wheel.name}, Python {PYTHON}, revision {revision}")
    return host


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = set()

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            url = dict(attrs).get("href", "")
            if not url.startswith(("https://", "#")):
                raise ValueError(f"Expected an absolute index link: {url!r}")
            self.links.add(url)


def check_description():
    # Every candidate must carry this exact README. Render it once using
    # the package index renderer. Twine alone accepts relative links.
    from readme_renderer.markdown import render

    html = render((PACKAGE / "README.md").read_text("utf-8"))
    if not html:
        raise ValueError("The package description failed to render")
    parser = Links()
    parser.feed(html)
    parser.close()
    base = f"https://github.com/GrantSparks/grafton-visca/blob/python-v{VERSION}/python/examples"
    expected = {f"{base}/{path.name}" for path in (PACKAGE / "examples").glob("*.py")}
    if not expected or not expected <= parser.links:
        raise ValueError(f"Missing versioned examples: {expected - parser.links}")
    print(f"Rendered description contains {len(expected)} versioned example links")


def verify_set(directory: Path, revision: str) -> list[str]:
    remaining = set(PLATFORMS)
    verified = []
    for wheel in sorted(directory.glob("*.whl")):
        host = verify_wheel(wheel, revision)
        if host not in remaining:
            raise ValueError(f"Duplicate platform: {host}")
        remaining.remove(host)
        digest = hashlib.sha256(wheel.read_bytes()).hexdigest()
        manifest = directory / (wheel.name + ".sha256")
        line = f"{digest}  {wheel.name}"
        if manifest.read_bytes() != f"{line}\n".encode("ascii"):
            raise ValueError(f"Checksum mismatch: {wheel.name}")
        verified.append(line)
    if remaining:
        raise ValueError(f"Missing platforms: {remaining}")
    check_description()
    return verified


if __name__ == "__main__":
    path = Path(sys.argv[1])
    revision = os.environ["VISCA_REVISION"]
    if path.is_dir():
        verified = verify_set(path, revision)
        print(*verified, sep="\n")
        if output := os.environ.get("GITHUB_OUTPUT"):
            with open(output, "a", encoding="utf-8") as stream:
                print("checksums<<END", *verified, "END", sep="\n", file=stream)
        if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(summary, "a", encoding="utf-8") as stream:
                print(
                    "### Verified release wheels",
                    "",
                    "```",
                    *verified,
                    "```",
                    sep="\n",
                    file=stream,
                )
    elif verify_wheel(path, revision) != sys.platform:
        raise ValueError(f"Wheel does not match build host: {sys.platform}")
