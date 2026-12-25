"""Run in an isolated interpreter whose exit is bounded by the parent test."""

import asyncio
import gc
import sys
import threading
import weakref
from pathlib import Path

from grafton_visca import AsyncCamera

sys.path.insert(0, str(Path(__file__).resolve().parent))
from peer import BUDGET, G2, ZOOM, Peer  # noqa: E402


async def once():
    with Peer() as peer:
        async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
            assert (await camera.zoom.position()).code == 4096
        assert peer.disconnected.wait(BUDGET)
        assert peer.writes == [ZOOM]
    assert asyncio.all_tasks() == {asyncio.current_task()}
    return weakref.ref(asyncio.get_running_loop())


def socket_count():
    return sum(fd.is_socket() for fd in Path("/proc/self/fd").iterdir())


if __name__ == "__main__":
    loops = [asyncio.run(once())]
    linux = sys.platform == "linux"
    if linux:
        sockets = socket_count()
    for _ in range(5):
        loops.append(asyncio.run(once()))
    gc.collect()
    assert all(loop() is None for loop in loops)
    assert threading.enumerate() == [threading.main_thread()]
    if linux:
        assert socket_count() == sockets
        threads = [
            p.read_text().strip() for p in Path("/proc/self/task").glob("*/comm")
        ]
        # Two Tokio workers plus at most four blocking bridge/DNS threads.
        assert 2 <= threads.count("visca-async") <= 6, threads
