"""Run in an isolated interpreter whose exit is bounded by the parent test."""

import asyncio
import gc
import sys
import threading
import weakref
from pathlib import Path

from grafton_visca import AsyncCamera, DriveError, ZoomDirection

sys.path.insert(0, str(Path(__file__).resolve().parent))
from error_transport import check_worker  # noqa: E402
from peer import BUDGET, G2, REJECT, ZOOM, ZOOM_STOP, Peer, standard, wire  # noqa: E402


async def once():
    with Peer() as peer:
        async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
            assert (await camera.zoom.position()).code == 4096
        assert peer.disconnected.wait(BUDGET)
        assert peer.writes == [ZOOM]
    assert asyncio.all_tasks() == {asyncio.current_task()}
    return weakref.ref(asyncio.get_running_loop())


async def cancelled_at_exit(peer, failures):
    async def run_drive():
        try:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                await camera.zoom.drive_for(ZoomDirection.IN, duration=10)
        except asyncio.CancelledError as exc:
            failures.append((exc, camera.close_error, camera.take_drive_reports()))
            raise

    task = asyncio.create_task(run_drive())
    await asyncio.to_thread(peer.wait, 1)
    assert not task.done()
    # asyncio.run cancels remaining tasks on return. The context must still
    # close the session and retain the failed STOP with cancellation primary.


def socket_count():
    return sum(fd.is_socket() for fd in Path("/proc/self/fd").iterdir())


if __name__ == "__main__":
    loops = [asyncio.run(once())]
    linux = sys.platform == "linux"
    if linux:
        sockets = socket_count()
    for _ in range(5):
        loops.append(asyncio.run(once()))
    failures = []
    with Peer(
        lambda frame: (REJECT,) if frame == ZOOM_STOP else standard(frame)
    ) as peer:
        asyncio.run(cancelled_at_exit(peer, failures))
        assert peer.writes == [wire("Zoom::TeleStd"), ZOOM_STOP]
        assert peer.disconnected.wait(BUDGET)
    ((cancelled, failure, reports),) = failures
    assert isinstance(failure, DriveError)
    assert "STOP applied=False" in cancelled.__notes__[0]
    assert reports == (failure.report,)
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
    check_worker()
