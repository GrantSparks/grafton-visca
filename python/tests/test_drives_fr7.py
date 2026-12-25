"""FR7 cleanup obligations observed over the installed wheel's Sony UDP wire."""

import asyncio
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from unittest.mock import patch

from error_transport import assert_round_trips
from peer import (
    BUDGET,
    FOCUS_STOP,
    FR7,
    G2,
    PAN_STOP,
    POWER,
    REJECT,
    ZOOM_STOP,
    Peer,
    standard,
    wire,
)

from grafton_visca import (
    AsyncCamera,
    Camera,
    Certainty,
    DriveApplication,
    DriveCleanup,
    DriveError,
    DriveStopReason,
    ErrorKind,
    FocusDirection,
    HaltStatus,
    PanTiltDirection,
    QueueFull,
    ViscaError,
    ZoomDirection,
    _drive,
)

PAN = DriveCleanup.PAN_TILT_STOP
ZOOM = DriveCleanup.ZOOM_STOP
MANUAL = DriveCleanup.FOCUS_STOP
BUTTON = DriveCleanup.PUSH_AUTO_FOCUS_RELEASE
PRESS = bytes.fromhex("81 01 7e 04 58 01 ff")
RELEASE = bytes.fromhex("81 01 7e 04 58 00 ff")
START = {
    PAN: bytes.fromhex("81 01 06 01 03 03 01 03 ff"),
    ZOOM: wire("Zoom::TeleStd"),
    MANUAL: wire("Focus::Near"),
    BUTTON: PRESS,
}
STOP = {PAN: PAN_STOP, ZOOM: ZOOM_STOP, MANUAL: FOCUS_STOP, BUTTON: RELEASE}


def drive(camera, cleanup, duration):
    if cleanup == BUTTON:
        return camera.focus.push_auto_focus_for(duration=duration)
    if cleanup == MANUAL:
        return camera.focus.drive_for(FocusDirection.NEAR, duration=duration)
    if cleanup == PAN:
        return camera.pan_tilt.drive_for(
            PanTiltDirection.LEFT, pan_speed=3, tilt_speed=3, duration=duration
        )
    if cleanup == ZOOM:
        return camera.zoom.drive_for(ZoomDirection.IN, duration=duration)
    raise AssertionError(cleanup)


def refuse(cleanup, replies=(REJECT,)):
    return lambda frame: replies if frame == STOP[cleanup] else standard(frame)


def check_recovery(test, peer, overlap, hold, manual):
    test.assertEqual(hold.cleanup, BUTTON)
    test.assertEqual(hold.application, DriveApplication.APPLIED)
    test.assertEqual(hold.halt.push_auto_focus_release.status, HaltStatus.FAILED)
    test.assertEqual(hold.halt.focus_stop.status, HaltStatus.NOT_REQUESTED)
    test.assertEqual(hold.halt.focus, hold.halt.push_auto_focus_release)
    test.assertFalse(hold.stop_applied)
    manual.raise_for_failure()
    test.assertEqual(manual.cleanup, MANUAL)
    test.assertEqual(
        manual.halt.push_auto_focus_release.status, HaltStatus.NOT_REQUESTED
    )
    movement = [START[MANUAL], FOCUS_STOP]
    expected = [PRESS, *movement, RELEASE] if overlap else [PRESS, RELEASE, *movement]
    test.assertEqual(peer.writes, expected)


def check_failed_retry(test, peer, error, lost):
    test.assertEqual(peer.writes[4], FOCUS_STOP)
    if lost:
        # Every transport retry must be button-up. Wait for a terminal
        # timeout so the camera's state really is unconfirmed.
        test.assertEqual(set(peer.writes[5:]), {RELEASE})
        test.assertEqual(error.certainty, Certainty.UNCONFIRMED)
    else:
        test.assertEqual(peer.writes[5:], [RELEASE])
        test.assertEqual(error.kind, ErrorKind.INVALID_PARAMETER)


def check_close(test, camera, failed, reason):
    # Both reports have the same axes and duration. Identify the failure
    # without knowing submission order, observer IDs or completion order.
    error = camera.close_error
    test.assertIsInstance(error, DriveError)
    reports = camera.take_drive_reports()
    test.assertEqual(len(reports), 2)
    test.assertEqual({r.cleanup for r in reports}, {MANUAL, BUTTON})
    test.assertEqual({r.stop_reason for r in reports}, {reason})
    (rejected,) = (r for r in reports if not r.stop_applied)
    test.assertIs(error.report, rejected)
    test.assertEqual(rejected.cleanup, failed)
    test.assertIn(failed.value, str(error))
    assert_round_trips(test, error)
    test.assertEqual(camera.take_drive_reports(), ())


class BlockingFocusTests(unittest.TestCase):
    def test_retry_release_after_manual_drive(self):
        for overlap in (False, True):
            with (
                self.subTest(overlap=overlap),
                Peer(refuse(BUTTON), transport="udp") as peer,
                Camera.udp(peer.address, profile=FR7) as camera,
                ThreadPoolExecutor(1) as worker,
            ):
                if overlap:
                    pending = worker.submit(drive, camera, BUTTON, 0.75)
                    peer.wait(1)
                    manual = drive(camera, MANUAL, 0.2)
                    hold = pending.result(timeout=BUDGET)
                else:
                    hold = drive(camera, BUTTON, 0.2)
                    manual = drive(camera, MANUAL, 0.2)
                check_recovery(self, peer, overlap, hold, manual)
                camera.focus.stop().applied()
                if overlap:
                    peer.respond = refuse(BUTTON, ())
                retry = camera.focus.push_auto_focus_release()
                with self.assertRaises(ViscaError) as failure:
                    retry.applied()
                check_failed_retry(self, peer, failure.exception, lost=overlap)
                with self.assertRaisesRegex(ViscaError, "release is unconfirmed"):
                    drive(camera, BUTTON, 0.2)
                peer.respond = standard
                camera.focus.push_auto_focus_release().applied()
                drive(camera, BUTTON, 0.2).raise_for_failure()
                self.assertEqual(peer.writes[-3:], [RELEASE, PRESS, RELEASE])
                self.assertEqual(peer.writes.count(PRESS), 2)
                self.assertEqual(camera.take_drive_reports(), ())

    def test_close_identifies_the_failed_cleanup_after_conversion_errors(self):
        for order in [(BUTTON, MANUAL), (MANUAL, BUTTON)]:
            with (
                self.subTest(order=order),
                Peer(refuse(order[0]), transport="udp") as peer,
            ):
                with (
                    self.assertRaises(DriveError),
                    Camera.udp(peer.address, profile=FR7) as camera,
                    patch.object(
                        _drive, "_report", side_effect=ValueError("conversion")
                    ),
                ):
                    for action in order:
                        with self.assertRaisesRegex(ValueError, "conversion"):
                            drive(camera, action, 0.2)
                check_close(self, camera, order[0], DriveStopReason.EXPIRED)
                self.assertEqual(
                    peer.writes, [f for a in order for f in (START[a], STOP[a])]
                )


class AsyncFocusTests(unittest.IsolatedAsyncioTestCase):
    async def test_retry_release_after_manual_drive(self):
        for overlap in (False, True):
            with (
                self.subTest(overlap=overlap),
                Peer(refuse(BUTTON), transport="udp") as peer,
            ):
                async with AsyncCamera.udp(peer.address, profile=FR7) as camera:
                    if overlap:
                        pending = asyncio.create_task(drive(camera, BUTTON, 0.75))
                        await asyncio.to_thread(peer.wait, 1)
                        manual = await drive(camera, MANUAL, 0.2)
                        hold = await pending
                    else:
                        hold = await drive(camera, BUTTON, 0.2)
                        manual = await drive(camera, MANUAL, 0.2)
                    check_recovery(self, peer, overlap, hold, manual)
                    await (await camera.focus.stop()).applied()
                    if overlap:
                        peer.respond = refuse(BUTTON, ())
                    retry = await camera.focus.push_auto_focus_release()
                    with self.assertRaises(ViscaError) as failure:
                        await retry.applied()
                    check_failed_retry(self, peer, failure.exception, lost=overlap)
                    with self.assertRaisesRegex(ViscaError, "release is unconfirmed"):
                        await drive(camera, BUTTON, 0.2)
                    peer.respond = standard
                    await (await camera.focus.push_auto_focus_release()).applied()
                    (await drive(camera, BUTTON, 0.2)).raise_for_failure()
                    self.assertEqual(peer.writes[-3:], [RELEASE, PRESS, RELEASE])
                    self.assertEqual(peer.writes.count(PRESS), 2)
                    self.assertEqual(camera.take_drive_reports(), ())

    async def test_release_requires_push_af_support(self):
        with Peer() as peer:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                with self.assertRaises(ViscaError) as unsupported:
                    await camera.focus.push_auto_focus_release()
                self.assertEqual(unsupported.exception.kind, ErrorKind.UNSUPPORTED)
                self.assertFalse(hasattr(camera.focus, "push_auto_focus_press"))
                self.assertFalse(peer.writes)

    async def start_focus(self, camera, peer, order):
        tasks = []
        for action in order:
            tasks.append(asyncio.create_task(drive(camera, action, 5)))
            await asyncio.to_thread(peer.wait, len(tasks))
        # The peer sends both completions before answering this inquiry.
        await camera.power.status()
        self.assertEqual(peer.writes, [*(START[a] for a in order), POWER])
        return tasks

    async def test_close_identifies_the_failed_cleanup_after_cancellation(self):
        for order in [(BUTTON, MANUAL), (MANUAL, BUTTON)]:
            with (
                self.subTest(order=order),
                Peer(refuse(order[0]), transport="udp") as peer,
            ):
                async with AsyncCamera.udp(peer.address, profile=FR7) as camera:
                    tasks = await self.start_focus(camera, peer, order)
                    for task in tasks:
                        task.cancel()
                    for task in tasks:
                        with self.assertRaises(asyncio.CancelledError):
                            await task
                    with self.assertRaises(DriveError):
                        await camera.aclose()
                    check_close(self, camera, order[0], DriveStopReason.ABANDONED)
                self.assertCountEqual(peer.writes[3:], [RELEASE, FOCUS_STOP])

    async def test_halt_returns_both_results_before_the_drive_deadlines(self):
        for order in [(BUTTON, MANUAL), (MANUAL, BUTTON)]:
            for failed in (None, *order):
                respond = standard if failed is None else refuse(failed)
                with (
                    self.subTest(order=order, failed=failed),
                    Peer(respond, transport="udp") as peer,
                ):
                    async with AsyncCamera.udp(peer.address, profile=FR7) as camera:
                        tasks = await self.start_focus(camera, peer, order)
                        halt = await camera.motion.stop_all()
                        self.assertEqual(
                            peer.writes[3:], [PAN_STOP, ZOOM_STOP, FOCUS_STOP, RELEASE]
                        )
                        expected = HaltStatus.FAILED if failed else HaltStatus.APPLIED
                        self.assertEqual(halt.focus.status, expected)
                        for action, outcome in [
                            (MANUAL, halt.focus_stop),
                            (BUTTON, halt.push_auto_focus_release),
                        ]:
                            if action == failed:
                                self.assertEqual(outcome, halt.focus)
                                self.assertIsNotNone(outcome.failure)
                            else:
                                self.assertEqual(outcome.status, HaltStatus.APPLIED)
                        if failed:
                            peer.respond = standard
                            retry = await camera.motion.stop_all()
                            self.assertEqual(retry.focus.status, HaltStatus.APPLIED)
                            self.assertEqual(
                                peer.writes[7:], [PAN_STOP, ZOOM_STOP, STOP[failed]]
                            )
                        for action, report in zip(
                            order, await asyncio.gather(*tasks), strict=True
                        ):
                            self.assertEqual(report.cleanup, action)
                            self.assertEqual(
                                report.stop_reason, DriveStopReason.SUPERSEDED
                            )
                            self.assertIsNone(report.halt)
                            self.assertFalse(report.stop_applied)

    async def test_shutdown_with_one_ordinary_slot_held_by_an_inquiry(self):
        async def when_available(submit, *args):
            # The peer records a write just before replying. Wait for the
            # previous completion to free the sole ordinary slot.
            deadline = time.monotonic() + BUDGET
            while True:
                try:
                    return await submit(*args)
                except QueueFull:
                    if time.monotonic() >= deadline:
                        raise
                    await asyncio.sleep(0.01)

        def respond(frame):
            return () if frame == POWER else standard(frame)

        for order in [(ZOOM, PAN, MANUAL, BUTTON), (ZOOM, MANUAL, BUTTON, PAN)]:
            with self.subTest(order=order), Peer(respond, transport="udp") as peer:
                async with AsyncCamera.udp(
                    peer.address, profile=FR7, admission_capacity=1
                ) as camera:
                    tasks = []
                    for action in order:
                        tasks.append(
                            asyncio.create_task(
                                when_available(drive, camera, action, 10)
                            )
                        )
                        await asyncio.to_thread(peer.wait, len(tasks))
                    inquiry = asyncio.create_task(when_available(camera.power.status))
                    await asyncio.to_thread(peer.wait, 5)
                    self.assertEqual(peer.writes, [*(START[a] for a in order), POWER])
                    await camera.aclose()
                    with self.assertRaises(ViscaError):
                        await inquiry
                    reports = await asyncio.gather(*tasks)
                    self.assertEqual(peer.writes[5:], [STOP[a] for a in order])
                    for report, cleanup in zip(reports, order, strict=True):
                        self.assertEqual(report.cleanup, cleanup)
                        self.assertEqual(report.stop_reason, DriveStopReason.SHUTDOWN)
                        report.raise_for_failure()
                    self.assertEqual(camera.take_drive_reports(), ())
