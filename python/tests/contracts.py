"""Consumer contracts. Strict mypy rejects an unused negative assertion."""

from typing import assert_type

from grafton_visca import (
    AppliedOperation,
    AsyncAppliedOperation,
    AsyncCamera,
    AsyncTargetedOperation,
    Camera,
    CancellationOutcome,
    HaltReport,
    PanTiltPosition,
    PowerStatus,
    Profile,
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


async def async_api(host: str, profile: Profile) -> None:
    async with AsyncCamera.tcp(host, profile=profile) as camera:
        assert_type(camera, AsyncCamera)
        assert_type(await camera.power.status(), PowerStatus)
        assert_type(await camera.pan_tilt.position(), PanTiltPosition)
        assert_type(await camera.zoom.position(), ZoomPosition)
        move = assert_type(await camera.pan_tilt.home(), AsyncTargetedOperation)
        await move.applied(timeout=2.0)
        assert_type(await move.settled(timeout=1.0), Settlement)
        assert_type(await move.cancel(), CancellationOutcome)
        stop = assert_type(await camera.zoom.stop(), AsyncAppliedOperation)
        await stop.applied()
        await stop.settled()  # type: ignore[attr-defined]
        assert_type(await camera.motion.stop_all(), HaltReport)
        await camera.zoom.set_position("4096")  # type: ignore[arg-type]
        await camera.zoom.tele()  # type: ignore[attr-defined]
    direct = assert_type(await AsyncCamera.tcp(host, profile=profile), AsyncCamera)
    await direct.aclose()
