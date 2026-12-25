"""Boundary tests for owner-managed motion through one installed wheel."""

import asyncio
import math
import runpy
import subprocess
import sys
import threading
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

from error_transport import assert_round_trips
from peer import (
    ACK,
    BUDGET,
    FOCUS_STOP,
    FR7,
    G2,
    PAN_STOP,
    REJECT,
    SET_ZOOM,
    ZOOM_STOP,
    Peer,
    Recorder,
    standard,
    wire,
)

from grafton_visca import (
    AsyncCamera,
    AsyncSerialBus,
    Axes,
    Camera,
    Certainty,
    DriveApplication,
    DriveCleanup,
    DriveError,
    DriveStopReason,
    FocusDirection,
    HaltStatus,
    LoopMismatch,
    PanTiltDirection,
    QueueFull,
    Target,
    ViscaError,
    ZoomDirection,
    _async,
    _drive,
)

EXAMPLE = runpy.run_path(str(Path(__file__).resolve().parents[1] / "examples/drive.py"))
TELE = wire("Zoom::TeleStd")
WIDE = wire("Zoom::WideStd")
VARIABLE = wire("Zoom::TeleVariable[3]")
ACK2 = bytes.fromhex("90 42 ff")
COMPLETE2 = bytes.fromhex("90 52 ff")


class RecorderTests(unittest.TestCase):
    def check_timing(self, peer, result):
        self.assertEqual(peer.writes, [VARIABLE, ZOOM_STOP])
        # Both timestamps come from the Rust peer. The Python observer is
        # unavailable for longer than this upper bound after the first write.
        elapsed = peer.times[1] - peer.times[0]
        self.assertGreater(elapsed, 0.10)
        self.assertLess(elapsed, 0.55)
        self.assertEqual(result.duration_seconds, 0.25)
        self.assertEqual(result.target, 1)
        self.assertEqual(result.axes, Axes.ZOOM)
        self.assertEqual(result.application, DriveApplication.APPLIED)
        self.assertEqual(result.stop_reason, DriveStopReason.EXPIRED)
        self.assertEqual(result.halt.zoom.status, HaltStatus.APPLIED)
        self.assertEqual(result.halt.focus.status, HaltStatus.NOT_REQUESTED)
        self.assertFalse(result.replacement_unconfirmed)

    def test_owner_deadline_while_python_is_busy(self):
        with (
            Recorder() as peer,
            Camera.tcp(peer.address, profile=G2) as camera,
            ThreadPoolExecutor(1) as worker,
        ):
            pending = worker.submit(EXAMPLE["zoom_in"], camera)
            peer.wait(1)
            self.assertFalse(pending.done())
            previous = sys.getswitchinterval()
            try:
                sys.setswitchinterval(1.0)
                until = time.monotonic() + 0.7
                while time.monotonic() < until:
                    pass
            finally:
                sys.setswitchinterval(previous)
            result = pending.result(timeout=BUDGET)
            self.assertEqual(camera.take_drive_reports(), ())
        self.check_timing(peer, result)

    def test_owner_deadline_with_stalled_loop(self):
        async def stall():
            with Recorder() as peer:
                async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                    pending = asyncio.create_task(EXAMPLE["async_zoom_in"](camera))
                    await asyncio.to_thread(peer.wait, 1)
                    self.assertFalse(pending.done())
                    time.sleep(0.7)
                    result = await pending
                    self.assertEqual(camera.take_drive_reports(), ())
            self.check_timing(peer, result)

        asyncio.run(stall())


class DriveTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "linux", "disposable SIGINT probe")
    def test_interrupt_preserves_stop_and_refuses_reentrant_close(self):
        # The watchdog expires before the drive's original deadline.
        probe = Path(__file__).with_name("interrupt.py")
        for flags in [(), ("--close-in-handler",), ("--close-in-handler", "--confirm")]:
            with self.subTest(flags=flags):
                result = subprocess.run(
                    [sys.executable, "-I", "-B", str(probe), *flags],
                    timeout=8,
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_close_waits_for_failed_conversion_after_stop(self):
        for reject in (False, True):
            decoding = threading.Event()
            decode = _drive._report

            def convert(raw):
                if not decoding.is_set():
                    decoding.set()
                    self.assertTrue(peer.disconnected.wait(BUDGET))
                    raise ValueError("conversion")
                return decode(raw)

            def respond(frame):
                return (REJECT,) if reject and frame == ZOOM_STOP else standard(frame)

            with (
                Peer(respond) as peer,
                Camera.tcp(peer.address, profile=G2) as camera,
                ThreadPoolExecutor(1) as worker,
                patch.object(_drive, "_report", convert),
            ):
                task = worker.submit(
                    camera.zoom.drive_for, ZoomDirection.IN, duration=0.15
                )
                self.assertTrue(decoding.wait(BUDGET))
                if reject:
                    with self.assertRaises(DriveError):
                        camera.close()
                else:
                    camera.close()
                    self.assertIsNone(camera.close_error)
                with self.assertRaisesRegex(ValueError, "conversion"):
                    task.result(timeout=BUDGET)
                (report,) = camera.take_drive_reports()
                self.assertEqual(report.stop_applied, not reject)
                if reject:
                    self.assertIs(camera.close_error.report, report)
                self.assertEqual(camera.take_drive_reports(), ())
                self.assertEqual(peer.writes, [TELE, ZOOM_STOP])

    def test_limits_before_rounding_and_no_unbounded_methods(self):
        with Peer() as peer, Camera.tcp(peer.address, profile=G2) as camera:
            for invalid in (
                math.nan,
                math.inf,
                -math.inf,
                -1.0,
                0.0,
                0.00099,
                10.00001,
            ):
                with self.subTest(seconds=invalid), self.assertRaises(ViscaError):
                    camera.zoom.drive_for(ZoomDirection.IN, duration=invalid)
            for request in (
                lambda: camera.zoom.drive_for("in", duration=0.25),
                lambda: camera.zoom.drive_for(ZoomDirection.OUT, duration=True),
                lambda: camera.focus.drive_for(
                    FocusDirection.FAR, duration=1, speed=False
                ),
                lambda: camera.pan_tilt.drive_for(
                    ZoomDirection.IN, duration=1, pan_speed=2, tilt_speed=3
                ),
            ):
                with self.assertRaises(TypeError):
                    request()
            for request in (
                lambda: camera.zoom.drive_for(ZoomDirection.OUT, duration=1, speed=8),
                lambda: camera.zoom.drive_for(
                    ZoomDirection.IN, duration=1, high_resolution=True
                ),
                lambda: camera.zoom.drive_for(
                    ZoomDirection.IN, duration=1, speed=2, high_resolution=True
                ),
                lambda: camera.focus.drive_for(
                    FocusDirection.FAR, duration=1, speed=-1
                ),
                lambda: camera.focus.push_auto_focus_for(duration=1),
                camera.focus.push_auto_focus_release,
                lambda: camera.pan_tilt.drive_for(
                    PanTiltDirection.UP, duration=1, pan_speed=255, tilt_speed=255
                ),
            ):
                with self.assertRaises(ViscaError):
                    request()
            for view, method in [
                (camera.zoom, "tele"),
                (camera.focus, "near"),
                (camera.focus, "push_auto_focus_press"),
                (camera.pan_tilt, "drive"),
            ]:
                self.assertFalse(hasattr(view, method))
            self.assertEqual(peer.writes, [])
            report = camera.zoom.drive_for(ZoomDirection.OUT, duration=0.1505)
            self.assertEqual(report.duration_seconds, 0.151)
            self.assertEqual(report.cleanup, DriveCleanup.ZOOM_STOP)
            self.assertEqual(peer.writes, [WIDE, ZOOM_STOP])

    def test_axis_specific_stops_and_button_release(self):
        with Peer() as peer, Camera.tcp(peer.address, profile=G2) as camera:
            pan = camera.pan_tilt.drive_for(
                PanTiltDirection.UP_LEFT, duration=0.18, pan_speed=4, tilt_speed=2
            )
            focus = camera.focus.drive_for(FocusDirection.NEAR, duration=0.18, speed=3)
            pan.raise_for_failure()
            focus.raise_for_failure()
            self.assertEqual((pan.axes, focus.axes), (Axes.PAN_TILT, Axes.FOCUS))
            self.assertEqual(pan.cleanup, DriveCleanup.PAN_TILT_STOP)
            self.assertEqual(focus.cleanup, DriveCleanup.FOCUS_STOP)
            self.assertEqual(
                peer.writes,
                [
                    bytes.fromhex("81 01 06 01 04 02 01 01 ff"),
                    PAN_STOP,
                    wire("Focus::NearWithSpeed[3]"),
                    FOCUS_STOP,
                ],
            )
        with (
            Peer(transport="udp") as peer,
            Camera.udp(peer.address, profile=FR7) as camera,
        ):
            zoom = camera.zoom.drive_for(
                ZoomDirection.IN, duration=0.18, speed=0x7FFE, high_resolution=True
            )
            hold = camera.focus.push_auto_focus_for(duration=0.18)
            zoom.raise_for_failure()
            hold.raise_for_failure()
            self.assertEqual(zoom.cleanup, DriveCleanup.ZOOM_HIGH_RESOLUTION_STOP)
            self.assertEqual(hold.cleanup, DriveCleanup.PUSH_AUTO_FOCUS_RELEASE)
            self.assertEqual(
                peer.writes,
                [
                    bytes.fromhex("81 01 7e 04 17 02 07 0f 0f 0e ff"),
                    bytes.fromhex("81 01 7e 04 17 00 00 00 00 00 ff"),
                    bytes.fromhex("81 01 7e 04 58 01 ff"),
                    bytes.fromhex("81 01 7e 04 58 00 ff"),
                ],
            )

    def test_lost_drive_or_stop_and_rejected_drive(self):
        def lost_drive(frame):
            return standard(frame) if frame == ZOOM_STOP else ()

        with (
            Peer(lost_drive, transport="udp") as peer,
            Camera.udp(peer.address, profile=FR7) as camera,
        ):
            report = camera.zoom.drive_for(ZoomDirection.IN, duration=0.15)
            self.assertEqual(report.application, DriveApplication.UNCONFIRMED)
            self.assertTrue(report.stop_applied)
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP])
            with self.assertRaises(DriveError) as failure:
                report.raise_for_failure()
            self.assertIs(failure.exception.report, report)

        def lost_stop(frame):
            return () if frame == ZOOM_STOP else standard(frame)

        with Peer(lost_stop) as peer, Camera.tcp(peer.address, profile=G2) as camera:
            report = camera.zoom.drive_for(ZoomDirection.IN, duration=0.18)
            self.assertEqual(report.application, DriveApplication.APPLIED)
            self.assertFalse(report.stop_applied)
            self.assertEqual(report.halt.zoom.status, HaltStatus.FAILED)
            self.assertEqual(report.halt.zoom.failure.certainty, Certainty.UNCONFIRMED)
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP])
            with self.assertRaises(DriveError):
                report.raise_for_failure()

        with (
            Peer(lambda _: (REJECT,)) as peer,
            Camera.tcp(peer.address, profile=G2) as camera,
        ):
            report = camera.zoom.drive_for(ZoomDirection.IN, duration=1)
            self.assertEqual(report.stop_reason, DriveStopReason.NOT_STARTED)
            self.assertEqual(report.cleanup, DriveCleanup.ZOOM_STOP)
            self.assertFalse(report.stop_applied)
            self.assertEqual(report.application, DriveApplication.FAILED)
            self.assertIsNotNone(report.failure)
            self.assertIsNone(report.halt)
            self.assertEqual(peer.writes, [TELE])


class AsyncDriveTests(unittest.IsolatedAsyncioTestCase):
    async def cancel_at_delivery(self, camera):
        # Register ahead of shield's wakeup. The real native future has
        # completed, but the Python waiter cannot yet have observed it.
        wait = _async._Handoff.wait

        def intercept(handoff, pending, abandon=None):
            consumer = asyncio.current_task()
            pending.add_done_callback(lambda _: consumer.cancel())
            return wait(handoff, pending, abandon)

        with patch.object(_async._Handoff, "wait", intercept):
            with self.assertRaises(asyncio.CancelledError):
                await asyncio.create_task(
                    camera.zoom.drive_for(ZoomDirection.IN, duration=0.15)
                )

    @staticmethod
    async def foreign_drain(session):
        async def take():
            return session.take_drive_reports()

        return await asyncio.to_thread(asyncio.run, take())

    async def test_mixed_cancellations_share_slots_until_drain(self):
        with Peer() as peer:
            async with AsyncCamera.tcp(
                peer.address, profile=G2, admission_capacity=1
            ) as camera:
                for i in range(2):
                    early = asyncio.create_task(
                        camera.zoom.drive_for(ZoomDirection.IN, duration=10)
                    )
                    await asyncio.to_thread(peer.wait, 4 * i + 1)
                    early.cancel()
                    with self.assertRaises(asyncio.CancelledError):
                        await early
                    await asyncio.to_thread(peer.wait, 4 * i + 2)
                    await self.cancel_at_delivery(camera)
                with self.assertRaises(QueueFull) as full:
                    await camera.zoom.drive_for(ZoomDirection.IN, duration=0.15)
                self.assertEqual(full.exception.failure.capacity, 4)
                assert_round_trips(self, full.exception)
                self.assertEqual(peer.writes, [TELE, ZOOM_STOP] * 4)
                await (await camera.zoom.stop()).applied()
                with patch.object(_drive, "_report", side_effect=ValueError("decode")):
                    with self.assertRaisesRegex(ValueError, "decode"):
                        camera.take_drive_reports()
                with self.assertRaises(QueueFull):
                    await camera.zoom.drive_for(ZoomDirection.IN, duration=0.15)
                reports = camera.take_drive_reports()
                self.assertEqual(len({r.id for r in reports}), 4)
                self.assertTrue(all(r.stop_applied for r in reports))
                self.assertCountEqual(
                    [r.stop_reason for r in reports],
                    [DriveStopReason.ABANDONED, DriveStopReason.EXPIRED] * 2,
                )
                observed = await camera.zoom.drive_for(ZoomDirection.OUT, duration=0.15)
                observed.raise_for_failure()
                self.assertEqual(camera.take_drive_reports(), ())
            self.assertEqual(peer.writes[8:], [ZOOM_STOP, WIDE, ZOOM_STOP])

    @unittest.skipUnless(sys.platform == "linux", "addressed PTY")
    async def test_shared_bus_preserves_distinct_failures_and_primary(self):
        def respond(frame):
            source = bytes([0x80 + (frame[0] & 7) * 16])
            replies = (REJECT,) if frame[1:] == ZOOM_STOP[1:] else standard(frame)
            return tuple(source + reply[1:] for reply in replies)

        with Peer(respond, transport="serial") as peer:
            with self.assertRaisesRegex(ValueError, "primary") as primary:
                async with AsyncSerialBus.open(
                    peer.address, targets=[Target(1, G2), Target(2, G2)]
                ) as bus:
                    one, two = bus.camera(1), bus.camera(2)
                    for camera in (one, two):
                        await self.cancel_at_delivery(camera)
                    for view in (bus, one):
                        with self.assertRaises(LoopMismatch):
                            await self.foreign_drain(view)
                    raise ValueError("primary")
            self.assertIn("ExceptionGroup", primary.exception.__notes__[0])
            self.assertIsInstance(bus.close_error, ExceptionGroup)
            errors = bus.close_error.exceptions
            self.assertTrue(all(isinstance(exc, DriveError) for exc in errors))
            assert_round_trips(self, errors[0])
            assert_round_trips(self, bus.close_error)
            reports = await self.foreign_drain(two)
            self.assertEqual(tuple(exc.report for exc in errors), reports)
            self.assertEqual({r.target for r in reports}, {1, 2})
            self.assertEqual(len({r.id for r in reports}), 2)
            self.assertEqual(bus.take_drive_reports(), ())
            self.assertEqual(
                peer.writes,
                [TELE, ZOOM_STOP, b"\x82" + TELE[1:], b"\x82" + ZOOM_STOP[1:]],
            )

    async def test_focus_position_cannot_release_push_auto_focus(self):
        with Peer(transport="udp") as peer:
            async with AsyncCamera.udp(peer.address, profile=FR7) as camera:
                hold = asyncio.create_task(
                    camera.focus.push_auto_focus_for(duration=0.5)
                )
                await asyncio.to_thread(peer.wait, 1)
                move = await camera.focus.set_position(4096)
                await move.applied(timeout=1)
                report = await hold
            self.assertEqual(
                peer.writes,
                [
                    bytes.fromhex("81 01 7e 04 58 01 ff"),
                    bytes.fromhex("81 01 04 48 01 00 00 00 ff"),
                    bytes.fromhex("81 01 7e 04 58 00 ff"),
                ],
            )
            report.raise_for_failure()
            self.assertEqual(report.stop_reason, DriveStopReason.EXPIRED)
            self.assertEqual(report.halt.focus.status, HaltStatus.APPLIED)

    async def test_cancel_before_submission_then_after_wire_write(self):
        with Peer() as peer:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                before = asyncio.create_task(
                    camera.zoom.drive_for(ZoomDirection.OUT, duration=1)
                )
                before.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await before
                self.assertEqual(camera.take_drive_reports(), ())
                with self.assertRaises(ViscaError):
                    await camera.zoom.drive_for(ZoomDirection.OUT, duration=0.0009)
                after = asyncio.create_task(
                    camera.zoom.drive_for(ZoomDirection.IN, duration=10)
                )
                await asyncio.to_thread(peer.wait, 1)
                after.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await after
                # Synchronize before close so shutdown cannot mask a missing
                # expedited STOP. The watchdog is shorter than the drive.
                await asyncio.to_thread(peer.wait, 2)
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP])
            (report,) = camera.take_drive_reports()
            self.assertEqual(report.stop_reason, DriveStopReason.ABANDONED)
            self.assertTrue(report.stop_applied)
            self.assertEqual(camera.take_drive_reports(), ())

    async def test_saturated_abandonment_and_secondary_stop_failure(self):
        def respond(frame):
            return (ACK,) if frame == TELE else (REJECT,)

        with Peer(respond) as peer:
            with self.assertRaisesRegex(ValueError, "primary") as primary:
                async with AsyncCamera.tcp(
                    peer.address, profile=G2, admission_capacity=1
                ) as camera:
                    task = asyncio.create_task(
                        camera.zoom.drive_for(ZoomDirection.IN, duration=10)
                    )
                    await asyncio.to_thread(peer.wait, 1)
                    with self.assertRaises(QueueFull) as full:
                        await camera.zoom.set_position(4096)
                    self.assertEqual(full.exception.failure.capacity, 1)
                    task.cancel()
                    with self.assertRaises(asyncio.CancelledError):
                        await task
                    raise ValueError("primary")
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP])
            self.assertIsInstance(camera.close_error, DriveError)
            self.assertIn("STOP applied=False", primary.exception.__notes__[0])
            (report,) = camera.take_drive_reports()
            self.assertIs(report, camera.close_error.report)
            self.assertEqual(report.application, DriveApplication.UNCONFIRMED)
            self.assertEqual(report.stop_reason, DriveStopReason.ABANDONED)
            self.assertEqual(report.halt.zoom.status, HaltStatus.FAILED)
            self.assertIsNotNone(report.halt.zoom.failure)
            self.assertEqual(camera.take_drive_reports(), ())
            await camera.aclose()

    async def test_orderly_shutdown_while_observed(self):
        with Peer() as peer:
            camera = await AsyncCamera.tcp(peer.address, profile=G2)
            pending = asyncio.create_task(
                camera.zoom.drive_for(ZoomDirection.IN, duration=10)
            )
            await asyncio.to_thread(peer.wait, 1)
            await camera.aclose()
            result = await pending
            self.assertEqual(result.stop_reason, DriveStopReason.SHUTDOWN)
            self.assertTrue(result.stop_applied)
            self.assertEqual(camera.take_drive_reports(), ())
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP])
            self.assertTrue(await asyncio.to_thread(peer.disconnected.wait, BUDGET))

    async def test_cancel_close_during_stop_still_waits_for_release(self):
        def respond(frame):
            return () if frame == ZOOM_STOP else standard(frame)

        with Peer(respond) as peer:
            camera = await AsyncCamera.tcp(peer.address, profile=G2)
            drive = asyncio.create_task(
                camera.zoom.drive_for(ZoomDirection.IN, duration=10)
            )
            await asyncio.to_thread(peer.wait, 1)
            closing = asyncio.create_task(camera.aclose())
            await asyncio.to_thread(peer.wait, 2)
            closing.cancel()
            await asyncio.sleep(0)
            self.assertFalse(closing.done())
            with self.assertRaises(LoopMismatch):
                await self.foreign_drain(camera)
            peer.reply(ACK2)
            peer.reply(COMPLETE2)
            with self.assertRaises(asyncio.CancelledError):
                await closing
            self.assertTrue((await drive).stop_applied)
            self.assertTrue(await asyncio.to_thread(peer.disconnected.wait, BUDGET))
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP])

    async def test_cancellation_between_native_delivery_and_loop_resumption(self):
        def respond(frame):
            return (REJECT,) if frame == ZOOM_STOP else standard(frame)

        with Peer(respond) as peer:
            with self.assertRaises(ExceptionGroup) as close:
                async with AsyncCamera.tcp(
                    peer.address, profile=G2, admission_capacity=1
                ) as camera:
                    for _ in range(4):
                        await self.cancel_at_delivery(camera)
                    with self.assertRaises(QueueFull):
                        await camera.zoom.drive_for(ZoomDirection.IN, duration=0.15)
                    with self.assertRaises(LoopMismatch):
                        await self.foreign_drain(camera)
            reports = camera.take_drive_reports()
            self.assertEqual(len({r.id for r in reports}), 4)
            for error, report in zip(close.exception.exceptions, reports, strict=True):
                self.assertIs(error.report, report)
                self.assertEqual(report.stop_reason, DriveStopReason.EXPIRED)
                self.assertEqual(report.halt.zoom.status, HaltStatus.FAILED)
            self.assertEqual(camera.take_drive_reports(), ())
            self.assertEqual(peer.writes, [TELE, ZOOM_STOP] * 4)

    async def test_uncertain_rejected_and_applied_replacements(self):
        for mode in ("ack", "rejected", "applied"):

            def respond(frame):
                if frame == SET_ZOOM:
                    if mode == "ack":
                        return (ACK,)
                    if mode == "rejected":
                        return (REJECT,)
                if frame == ZOOM_STOP and mode == "ack":
                    return (ACK2, COMPLETE2)
                return standard(frame)

            with self.subTest(mode=mode), Peer(respond) as peer:
                async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                    first = asyncio.create_task(
                        camera.zoom.drive_for(ZoomDirection.IN, duration=0.38)
                    )
                    await asyncio.to_thread(peer.wait, 1)
                    move = await camera.zoom.set_position(4096)
                    if mode == "applied":
                        await move.applied(1)
                    elif mode == "rejected":
                        with self.assertRaises(ViscaError):
                            await move.applied(1)
                    report = await first
                    if mode == "applied":
                        self.assertEqual(report.stop_reason, DriveStopReason.SUPERSEDED)
                        self.assertIsNone(report.halt)
                    else:
                        self.assertEqual(report.stop_reason, DriveStopReason.EXPIRED)
                        self.assertTrue(report.stop_applied)
                    self.assertEqual(report.replacement_unconfirmed, mode == "ack")
                    if mode == "ack":
                        with self.assertRaises(DriveError):
                            report.raise_for_failure()
                expected = [TELE, SET_ZOOM]
                if mode != "applied":
                    expected.append(ZOOM_STOP)
                self.assertEqual(peer.writes, expected)

    async def test_replacement_owns_later_deadline_and_other_axis_is_independent(self):
        with Peer() as peer:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                first = asyncio.create_task(
                    camera.zoom.drive_for(ZoomDirection.IN, duration=0.38)
                )
                await asyncio.to_thread(peer.wait, 1)
                replacement = asyncio.create_task(
                    camera.zoom.drive_for(ZoomDirection.OUT, duration=0.86)
                )
                await asyncio.to_thread(peer.wait, 2)
                focus = await camera.focus.drive_for(FocusDirection.NEAR, duration=0.52)
                original = await first
                final = await replacement
                self.assertEqual(original.stop_reason, DriveStopReason.SUPERSEDED)
                self.assertIsNone(original.halt)
                self.assertEqual(final.stop_reason, DriveStopReason.EXPIRED)
                self.assertEqual(focus.stop_reason, DriveStopReason.EXPIRED)
                focus.raise_for_failure()
                final.raise_for_failure()
            self.assertEqual(
                peer.writes, [TELE, WIDE, wire("Focus::Near"), FOCUS_STOP, ZOOM_STOP]
            )
