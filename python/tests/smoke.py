"""Small binary-only interpreter check. Run with python -I outside the checkout."""

import asyncio
import os
import socket
import sys
import sysconfig
import threading
from importlib.metadata import distribution
from pathlib import Path

import grafton_visca
from grafton_visca import RUST_BUILD, AsyncCamera, Camera, Profile, ZoomPosition


async def async_inquiry(address: str, profile: Profile) -> None:
    async with AsyncCamera.tcp(address, profile=profile) as camera:
        assert await camera.zoom.position() == ZoomPosition(4096)
    assert camera.closed


def smoke() -> None:
    if len(sys.argv) > 1:
        assert f"{sys.version_info.major}.{sys.version_info.minor}" == sys.argv[1]
    assert sys.implementation.name == "cpython"
    assert not sysconfig.get_config_var("Py_GIL_DISABLED")
    if "VISCA_REVISION" in os.environ:
        assert RUST_BUILD.revision == os.environ["VISCA_REVISION"], RUST_BUILD
    if "VISCA_RUST_VERSION" in os.environ:
        assert RUST_BUILD.version == os.environ["VISCA_RUST_VERSION"], RUST_BUILD
    if "VISCA_COMPILER" in os.environ:
        assert RUST_BUILD.compiler == os.environ["VISCA_COMPILER"], RUST_BUILD
    package = Path(grafton_visca.__file__).resolve()
    assert package.is_relative_to(Path(sys.prefix).resolve()), package
    assert package.with_name("py.typed").is_file()
    assert package.with_name("_native.pyi").is_file()
    for name in ["LICENSE-APACHE", "LICENSE-MIT"]:
        assert (package.parent / "licenses" / name).is_file()
    files = distribution("grafton-visca").files
    assert files
    assert len([file for file in files if file.suffix in {".so", ".pyd"}]) == 1
    assert not any(file.suffix in {".rs", ".exe"} for file in files)
    print(f"{sys.version} {sysconfig.get_platform()} {RUST_BUILD}", flush=True)
    profile = Profile.get("ptzoptics_g2")
    assert profile in Profile.all()
    assert profile.zoom and profile.zoom.optical_codes.max == 16384
    assert profile.transports.serial
    assert Profile.get("sony_fr7").transports.udp_port == 52381
    observed = []
    with socket.create_server(("127.0.0.1", 0)) as server:
        server.settimeout(5)

        def camera_reply() -> None:
            for _ in range(2):
                stream, _address = server.accept()
                with stream, stream.makefile("rb") as reader:
                    stream.settimeout(5)
                    observed.append(reader.read(5))
                    stream.sendall(bytes.fromhex("90 50 01 00 00 00 ff"))
                    observed.append(reader.read(1))

        thread = threading.Thread(target=camera_reply, daemon=True)
        thread.start()
        address = f"127.0.0.1:{server.getsockname()[1]}"
        with Camera.tcp(address, profile=profile) as camera:
            assert camera.zoom.position() == ZoomPosition(4096)
        assert camera.closed
        asyncio.run(async_inquiry(address, profile))
        thread.join(5)
        assert not thread.is_alive()
        assert observed == [bytes.fromhex("81 09 04 47 ff"), b""] * 2
        print("Blocking and asyncio TCP zoom inquiries and disconnects passed.")


if __name__ == "__main__":
    smoke()
