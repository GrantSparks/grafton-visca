"""Small binary-only interpreter check. Run with python -I outside the checkout."""

import os
import socket
import sys
import sysconfig
import threading
from importlib.metadata import distribution
from pathlib import Path

import grafton_visca
from grafton_visca import RUST_BUILD, Camera, Profile, ZoomPosition


def smoke() -> None:
    if len(sys.argv) > 1:
        assert f"{sys.version_info.major}.{sys.version_info.minor}" == sys.argv[1]
    assert sys.implementation.name == "cpython"
    assert not sysconfig.get_config_var("Py_GIL_DISABLED")
    if "VISCA_REVISION" in os.environ:
        assert RUST_BUILD.revision == os.environ["VISCA_REVISION"], RUST_BUILD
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
            stream, _ = server.accept()
            with stream:
                stream.settimeout(5)
                with stream.makefile("rb") as reader:
                    observed.append(reader.read(5))
                    stream.sendall(bytes.fromhex("90 50 01 00 00 00 ff"))
                    observed.append(reader.read(1))

        thread = threading.Thread(target=camera_reply, daemon=True)
        thread.start()
        with Camera.tcp(
            f"127.0.0.1:{server.getsockname()[1]}", profile=profile
        ) as camera:
            assert camera.zoom.position() == ZoomPosition(4096)
        thread.join(5)
        assert not thread.is_alive()
        assert observed == [bytes.fromhex("81 09 04 47 ff"), b""]


if __name__ == "__main__":
    smoke()
