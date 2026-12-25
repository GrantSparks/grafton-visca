"""Consumer contracts. Strict mypy rejects an unused negative assertion."""

from typing import assert_type

from grafton_visca import (
    AppliedOperation,
    Camera,
    CancellationOutcome,
    HaltReport,
    PanTiltPosition,
    PowerStatus,
    Settlement,
    TargetedOperation,
    ZoomPosition,
)


def camera_api(camera: Camera) -> None:
    assert_type(camera.power.status(), PowerStatus)
    assert_type(camera.pan_tilt.position(), PanTiltPosition)
    assert_type(camera.zoom.position(), ZoomPosition)
    move = assert_type(camera.pan_tilt.home(), TargetedOperation)
    move.applied(timeout=2.0)
    assert_type(move.settled(timeout=1.0), Settlement)
    assert_type(move.cancel(), CancellationOutcome)
    stop = assert_type(camera.zoom.stop(), AppliedOperation)
    stop.applied()
    stop.settled()  # type: ignore[attr-defined]
    assert_type(camera.motion.stop_all(), HaltReport)
    camera.zoom.set_position("4096")  # type: ignore[arg-type]
    camera.zoom.tele()  # type: ignore[attr-defined]
