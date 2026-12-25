"""Interrupt only this disposable process, after the peer sees movement."""

import os
import signal
import sys
import threading
from pathlib import Path

from grafton_visca import Camera, DriveError, DriveStopReason, HaltStatus, ZoomDirection

sys.path.insert(0, str(Path(__file__).resolve().parent))
from peer import BUDGET, G2, REJECT, ZOOM_STOP, Peer, standard, wire  # noqa: E402


def interrupt(peer):
    peer.wait(1)
    os.kill(os.getpid(), signal.SIGINT)


if __name__ == "__main__":
    with Peer(
        lambda frame: (REJECT,) if frame == ZOOM_STOP else standard(frame)
    ) as peer:
        sender = threading.Thread(target=interrupt, args=(peer,))
        try:
            with Camera.tcp(peer.address, profile=G2) as camera:
                sender.start()
                camera.zoom.drive_for(ZoomDirection.IN, duration=10)
        except KeyboardInterrupt as primary:
            assert "STOP applied=False" in primary.__notes__[0]
        else:
            raise AssertionError("Ctrl-C did not reach the caller")
        sender.join(BUDGET)
        assert not sender.is_alive()
        assert camera.closed and isinstance(camera.close_error, DriveError)
        (report,) = camera.take_drive_reports()
        assert report is camera.close_error.report
        assert report.stop_reason is DriveStopReason.ABANDONED
        assert report.halt.zoom.status is HaltStatus.FAILED
        assert camera.take_drive_reports() == ()
        assert peer.writes == [wire("Zoom::TeleStd"), ZOOM_STOP]
