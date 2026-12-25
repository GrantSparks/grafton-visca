"""Consumer contracts. Strict mypy rejects an unused negative assertion."""

from typing import assert_type

from grafton_visca import (
    AppliedOperation,
    AsyncAppliedOperation,
    AsyncCamera,
    AsyncTargetedOperation,
    Camera,
    CancellationOutcome,
    DriveReport,
    FocusDirection,
    HaltReport,
    PanTiltPosition,
    PowerStatus,
    Profile,
    Settlement,
    Target,
    TargetedOperation,
    ZoomDirection,
    ZoomPosition,
)


def camera_api(camera: Camera) -> None:
    assert_type(camera.target, Target)
    camera.target = camera.target  # type: ignore[misc]
    camera.zoom = camera.zoom  # type: ignore[misc]
    camera.motion = camera.motion  # type: ignore[misc]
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
    assert_type(
        camera.zoom.drive_for(ZoomDirection.IN, duration=0.25, speed=3), DriveReport
    )
    camera.zoom.drive_for(FocusDirection.FAR, duration=1)  # type: ignore[arg-type]
    camera.zoom.drive_for(ZoomDirection.IN)  # type: ignore[call-arg]
    assert_type(camera.take_drive_reports(), tuple[DriveReport, ...])


async def async_api(host: str, profile: Profile) -> None:
    async with AsyncCamera.tcp(host, profile=profile) as camera:
        assert_type(camera, AsyncCamera)
        assert_type(camera.target, Target)
        camera.target = camera.target  # type: ignore[misc]
        camera.zoom = camera.zoom  # type: ignore[misc]
        camera.motion = camera.motion  # type: ignore[misc]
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
        assert_type(
            await camera.zoom.drive_for(ZoomDirection.IN, duration=0.25, speed=3),
            DriveReport,
        )
        await camera.focus.drive_for(ZoomDirection.IN, duration=1)  # type: ignore[arg-type]
        assert_type(camera.take_drive_reports(), tuple[DriveReport, ...])
    direct = assert_type(await AsyncCamera.tcp(host, profile=profile), AsyncCamera)
    await direct.aclose()
