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


def close_in_handler(signum, frame):
    try:
        camera.close()
    except RuntimeError as error:
        assert "active drive" in str(error), error
        assert not camera.closed and camera.close_error is None
    else:
        raise AssertionError("reentrant close succeeded")
    # Let the drive return its claim before __exit__ waits for shutdown.
    raise KeyboardInterrupt


if __name__ == "__main__":
    custom = "--close-in-handler" in sys.argv
    reject = "--confirm" not in sys.argv
    with Peer(
        lambda frame: (REJECT,) if reject and frame == ZOOM_STOP else standard(frame)
    ) as peer:
        sender = threading.Thread(target=interrupt, args=(peer,))
        try:
            with Camera.tcp(peer.address, profile=G2) as camera:
                if custom:
                    signal.signal(signal.SIGINT, close_in_handler)
                sender.start()
                camera.zoom.drive_for(ZoomDirection.IN, duration=10)
        except KeyboardInterrupt as primary:
            if reject:
                assert "STOP applied=False" in primary.__notes__[0]
        else:
            raise AssertionError("Ctrl-C did not reach the caller")
        sender.join(BUDGET)
        assert not sender.is_alive()
        assert camera.closed
        (report,) = camera.take_drive_reports()
        assert report.stop_reason is DriveStopReason.ABANDONED
        if reject:
            assert isinstance(camera.close_error, DriveError)
            assert report is camera.close_error.report
            assert report.halt.zoom.status is HaltStatus.FAILED
        else:
            assert camera.close_error is None and report.stop_applied
        camera.close()
        assert camera.take_drive_reports() == ()
        assert peer.writes == [wire("Zoom::TeleStd"), ZOOM_STOP]
