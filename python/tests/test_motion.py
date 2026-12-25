import asyncio
import math
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import asynccontextmanager
from inspect import iscoroutinefunction

from error_transport import assert_round_trips
from peer import (
    ACK,
    BUDGET,
    CANCEL,
    CANCELLED,
    COMPLETE,
    FOCUS_STOP,
    FR7,
    G2,
    HOME,
    PAN_STOP,
    REJECT,
    SET_FOCUS,
    SET_ZOOM,
    ZOOM,
    ZOOM_DATA,
    ZOOM_STOP,
    Peer,
    Recorder,
    standard,
    wire,
)

from grafton_visca import (
    AsyncCamera,
    Axes,
    Camera,
    CancellationNotSupported,
    CancellationOutcome,
    Certainty,
    ConcurrentWaitError,
    ErrorKind,
    FailureStage,
    FocusDirection,
    HaltStatus,
    Mount,
    ObservationTimeout,
    ObservedStable,
    OperationCancelled,
    PanTiltDirection,
    Profile,
    ProfileCompletion,
    Recovery,
    SessionClosed,
    Superseded,
    ViscaError,
    ZoomDirection,
)


@asynccontextmanager
async def motion_session(facade, profile, mount=None):
    transport = "tcp" if profile is G2 else "udp"
    with Peer(transport=transport) as peer:
        camera = getattr(facade, transport)(peer.address, profile=profile, mount=mount)
        if facade is Camera:
            with camera:
                yield peer, camera
        else:
            async with camera as connected:
                yield peer, connected


async def submit(method, *args, **kwargs):
    if iscoroutinefunction(method):
        return await method(*args, **kwargs)
    return await asyncio.to_thread(method, *args, **kwargs)


async def apply(method, *args, **kwargs):
    receipt = await submit(method, *args, **kwargs)
    await submit(receipt.applied, 2)


MOVE = dict(pan_degrees=0, tilt_degrees=0, pan_speed=1, tilt_speed=1)


class MotionInputs(unittest.IsolatedAsyncioTestCase):
    async def reject(self, peer, method, args, error, name=""):
        with self.subTest(method=method.__qualname__, arguments=args):
            with self.assertRaisesRegex(error, name):
                await submit(method, **args)
            self.assertEqual(peer.writes, [])

    async def check_codes(self, peer, camera):
        for method, name, invalid in (
            (camera.zoom.set_position, "zoom_code", 16385),
            (camera.focus.set_position, "focus_code", -1),
            (camera.presets.recall, "number", 128),
        ):
            for value in (False, True, 1.0):
                await self.reject(peer, method, {name: value}, TypeError, name)
            for value in (1 << 63, -(1 << 63) - 1):
                await self.reject(peer, method, {name: value}, OverflowError, name)
            await self.reject(peer, method, {name: invalid}, ViscaError)
        axes = camera.pan_tilt
        for method in (axes.absolute, axes.relative):
            for name in MOVE:
                for value in (False, True):
                    await self.reject(
                        peer, method, MOVE | {name: value}, TypeError, name
                    )
                huge = MOVE | {name: 1 << 1024}
                await self.reject(peer, method, huge, OverflowError, name)
            await self.reject(peer, method, MOVE | {"pan_speed": 25}, ViscaError)
        for control, direction, speeds in (
            (axes, PanTiltDirection.UP, dict(pan_speed=1, tilt_speed=1)),
            (camera.focus, FocusDirection.NEAR, dict(speed=1)),
            (camera.zoom, ZoomDirection.IN, dict(speed=1)),
        ):
            drive = dict(direction=direction, duration=0.2, **speeds)
            for name in ("duration", *speeds):
                args = drive | {name: True}
                await self.reject(peer, control.drive_for, args, TypeError, name)
        await self.reject(
            peer, camera.zoom.stop, dict(high_resolution=True), ViscaError
        )
        await apply(camera.presets.recall, 0)
        await apply(camera.zoom.set_position, 0)
        await apply(camera.focus.set_position, 0)
        await apply(camera.zoom.stop, high_resolution=False)
        self.assertEqual(
            peer.writes,
            [
                wire("Preset[Recall,0]"),
                bytes.fromhex("81 01 04 47 00 00 00 00 ff"),
                bytes.fromhex("81 01 04 48 00 00 00 00 ff"),
                ZOOM_STOP,
            ],
        )

    async def test_numeric_arguments_and_zero_codes(self):
        for facade in (Camera, AsyncCamera):
            with self.subTest(facade=facade):
                async with motion_session(facade, G2) as (peer, camera):
                    await self.check_codes(peer, camera)

    async def check_bounds(self, peer, camera, relative):
        axes = camera.pan_tilt
        move = axes.relative if relative else axes.absolute
        limits = camera.target.profile.pan_tilt
        bounds = (limits.pan_degrees, limits.tilt_for(camera.target.mount).degrees)
        # FR7 publishes whole degrees, including its relative spans.
        ranges = [
            (axis.min - axis.max, axis.max - axis.min)
            if relative
            else (axis.min, axis.max)
            for axis in bounds
        ]
        for name, (low, high) in zip(
            ("pan_degrees", "tilt_degrees"), ranges, strict=True
        ):
            for value in (
                math.nextafter(low, -math.inf),
                math.nextafter(high, math.inf),
                math.inf,
                -math.inf,
                math.nan,
            ):
                await self.reject(peer, move, MOVE | {name: value}, ViscaError, name)
        for pan, tilt in zip(*ranges, strict=True):
            await apply(move, pan, tilt, pan_speed=1, tilt_speed=1)
        await apply(axes.stop)
        self.assertEqual(len(peer.writes), 3)
        self.assertEqual(peer.writes[-1][1:4], PAN_STOP[1:4])

    async def test_original_precision_and_installation(self):
        for facade in (Camera, AsyncCamera):
            for profile, mount, relative in (
                (G2, None, False),
                (FR7, Mount.CEILING, False),
                (FR7, Mount.CEILING, True),
            ):
                with self.subTest(facade=facade, profile=profile.id, relative=relative):
                    async with motion_session(facade, profile, mount) as (peer, camera):
                        await self.check_bounds(peer, camera, relative)


class MotionTests(unittest.TestCase):
    def test_direct_lens_codes_and_a_fresh_simulator_read(self):
        with Recorder() as peer, Camera.tcp(peer.address, profile=G2) as camera:
            move = camera.zoom.set_position(4096)
            move.applied(timeout=2)
            self.assertEqual(move.settled(), ProfileCompletion(Axes.ZOOM))
            self.assertEqual(camera.zoom.position().code, 4096)
            focus = camera.focus.set_position(0x1234)
            self.assertNotEqual(focus.id, move.id)
            focus.applied(timeout=2)
            self.assertEqual(camera.focus.position().code, 0x1234)
        self.assertEqual(
            peer.writes, [SET_ZOOM, ZOOM, SET_FOCUS, wire("FocusPositionInquiry")]
        )

    def test_profile_verified_moves_and_stops(self):
        with Peer() as peer, Camera.tcp(peer.address, profile=G2) as camera:
            camera.pan_tilt.absolute(0, 0, pan_speed=10, tilt_speed=5).applied(2)
            camera.pan_tilt.relative(0, 0, pan_speed=10, tilt_speed=5).applied(2)
            recall = camera.presets.recall(1)
            self.assertEqual(
                recall.settled(2).axes, Axes.PAN_TILT | Axes.ZOOM | Axes.FOCUS
            )
            for axis in (camera.pan_tilt, camera.zoom, camera.focus):
                stop = axis.stop()
                self.assertFalse(hasattr(stop, "settled"))
                stop.applied(timeout=2)
            self.assertEqual(
                peer.writes,
                [
                    wire("PanTilt::AbsolutePosition[0,0]"),
                    wire("PanTilt::RelativePosition[0,0]"),
                    wire("Preset[Recall,1]"),
                    PAN_STOP,
                    ZOOM_STOP,
                    FOCUS_STOP,
                ],
            )

    def test_ack_timeout_unsupported_cancel_and_late_completion(self):
        with (
            Peer(lambda _: (ACK,)) as peer,
            Camera.tcp(peer.address, profile=G2) as camera,
        ):
            move = camera.pan_tilt.home()
            identity = move.id
            peer.wait(1)
            with self.assertRaises(ObservationTimeout) as timeout:
                move.applied(timeout=0.025)
            error = timeout.exception
            self.assertEqual(error.operation_id, identity)
            self.assertEqual(error.recovery, Recovery.WAIT_AGAIN)
            self.assertEqual(error.stage, FailureStage.OBSERVATION)
            self.assertEqual(error.certainty, Certainty.STILL_LIVE)
            with self.assertRaises(CancellationNotSupported):
                move.cancel(timeout=1)
            with self.assertRaises(ObservationTimeout):
                move.settled(timeout=0.025)
            peer.reply(COMPLETE)
            self.assertEqual(move.settled(timeout=2), ProfileCompletion(Axes.PAN_TILT))
            move.applied()
            self.assertEqual(move.id, identity)
            self.assertEqual(peer.writes, [HOME])

    def test_cancellation_and_completion_each_win_without_replaying(self):
        for cancelled in (True, False):

            def respond(frame):
                if frame == SET_FOCUS:
                    return (ACK,)
                if frame == CANCEL:
                    return (CANCELLED if cancelled else COMPLETE,)
                raise AssertionError(frame)

            with (
                self.subTest(cancelled=cancelled),
                Peer(respond) as peer,
                Camera.tcp(
                    peer.address, profile=Profile.get("generic_visca")
                ) as camera,
            ):
                move = camera.focus.set_position(0x1234)
                peer.wait(1)
                expected = (
                    CancellationOutcome.CANCELLED
                    if cancelled
                    else CancellationOutcome.COMPLETED
                )
                self.assertEqual(move.cancel(1), expected)
                self.assertEqual(move.cancel(1), expected)
                if cancelled:
                    with self.assertRaises(OperationCancelled):
                        move.applied(1)
                else:
                    move.applied(1)
                self.assertEqual(peer.writes, [SET_FOCUS, CANCEL])

    def test_supersession_and_stable_samples_are_distinct(self):
        with (
            Peer(transport="udp") as peer,
            Camera.udp(peer.address, profile=FR7) as camera,
        ):
            first = camera.zoom.set_position(4096)
            first.applied(1)
            second = camera.zoom.set_position(0x1234)
            second.applied(1)
            with self.assertRaises(Superseded) as superseded:
                first.settled(timeout=1)
            self.assertEqual(superseded.exception.operation_id, first.id)
            self.assertEqual(superseded.exception.axes, Axes.ZOOM)
            assert_round_trips(self, superseded.exception)
            # Samples are stable at 4096, away from the second target.
            evidence = second.settled(timeout=2)
            self.assertIsInstance(evidence, ObservedStable)
            self.assertEqual(evidence.axes, Axes.ZOOM)
            self.assertGreater(evidence.window_seconds, 0)
            self.assertEqual(evidence.tolerance.zoom, 10)
            self.assertEqual(second.settled(), evidence)
            self.assertEqual(
                peer.writes, [SET_ZOOM, wire("Zoom::Position[1234]"), ZOOM, ZOOM]
            )

    def test_one_waiter_does_not_block_urgent_stop(self):
        def hold_position(frame):
            return () if frame == ZOOM else standard(frame)

        with (
            Peer(hold_position, transport="udp") as peer,
            Camera.udp(peer.address, profile=FR7) as camera,
            ThreadPoolExecutor(1) as worker,
        ):
            move = camera.zoom.set_position(4096)
            move.applied(1)
            wait = worker.submit(move.settled, 3)
            peer.wait(2)
            sequence = int.from_bytes(peer.headers[1][4:])
            with self.assertRaises(ConcurrentWaitError) as concurrent:
                move.applied(timeout=0)
            camera.zoom.stop().applied(timeout=1)
            peer.reply(ZOOM_DATA, sequence=sequence)
            with self.assertRaises(Superseded):
                wait.result(timeout=BUDGET)
            self.assertEqual(peer.writes, [SET_ZOOM, ZOOM, ZOOM_STOP])
            assert_round_trips(self, concurrent.exception)

    def test_partial_halt_and_live_receipt_at_close(self):
        def respond(frame):
            return (REJECT,) if frame == ZOOM_STOP else standard(frame)

        with Peer(respond) as peer, Camera.tcp(peer.address, profile=G2) as camera:
            report = camera.motion.stop_all()
            self.assertEqual(report.pan_tilt.status, HaltStatus.APPLIED)
            self.assertEqual(report.zoom.status, HaltStatus.FAILED)
            self.assertEqual(report.zoom.failure.kind, ErrorKind.INVALID_PARAMETER)
            self.assertEqual(report.focus.status, HaltStatus.APPLIED)
            self.assertEqual(report.focus_stop, report.focus)
            self.assertEqual(
                report.push_auto_focus_release.status, HaltStatus.UNSUPPORTED
            )
            self.assertEqual(peer.writes, [PAN_STOP, ZOOM_STOP, FOCUS_STOP])
        with Peer(lambda _: (ACK,)) as peer:
            with Camera.tcp(peer.address, profile=G2) as camera:
                move = camera.pan_tilt.home()
                peer.wait(1)
            with self.assertRaises(SessionClosed):
                move.applied()
            self.assertEqual(peer.writes, [HOME])

    def test_drop_detaches_without_cancellation(self):
        with Peer() as peer, Camera.tcp(peer.address, profile=G2) as camera:
            camera.pan_tilt.home()
            peer.wait(1)
            camera.zoom.position()
            self.assertEqual(peer.writes, [HOME, ZOOM])
