"""Python task boundaries, admission and transport ownership over the wheel."""

import asyncio
import os
import runpy
import socket
import subprocess
import sys
import unittest
from pathlib import Path

from error_transport import assert_round_trips
from peer import (
    ACK,
    BUDGET,
    CANCEL,
    CANCELLED,
    COMPLETE,
    FR7,
    G2,
    HOME,
    POWER,
    SET_FOCUS,
    SET_ZOOM,
    ZOOM,
    ZOOM_DATA,
    ZOOM_STOP,
    Peer,
    Recorder,
    addressed,
    assert_address_binding,
    standard,
)

from grafton_visca import (
    AsyncCamera,
    AsyncSerialBus,
    Axes,
    Camera,
    CancellationNotSupported,
    CancellationOutcome,
    Certainty,
    ConcurrentWaitError,
    ErrorKind,
    FailureStage,
    LoopMismatch,
    ObservationTimeout,
    OperationCancelled,
    PowerStatus,
    Profile,
    ProfileCompletion,
    Recovery,
    SessionClosed,
    Superseded,
    Target,
    ViscaError,
    ZoomPosition,
)

HERE = Path(__file__).resolve().parent


class AsyncTests(unittest.IsolatedAsyncioTestCase):
    async def test_example_and_independent_progress(self):
        example = runpy.run_path(str(HERE.parent / "examples/multi_camera.py"))
        with Recorder() as left, Recorder() as right:
            positions = await example["zoom_positions"](left.address, right.address)
            self.assertEqual(len(positions), 2)
            self.assertTrue(all(isinstance(p, ZoomPosition) for p in positions))
            self.assertEqual(left.writes, [ZOOM])
            self.assertEqual(right.writes, [ZOOM])

        with Peer(lambda _: ()) as left, Peer() as right:
            async with (
                AsyncCamera.tcp(left.address, profile=G2) as a,
                AsyncCamera.tcp(right.address, profile=G2) as b,
            ):
                pending = asyncio.create_task(a.zoom.position())
                await asyncio.to_thread(left.wait, 1)
                heartbeat = asyncio.Event()
                asyncio.get_running_loop().call_soon(heartbeat.set)
                self.assertEqual(await b.zoom.position(), ZoomPosition(4096))
                self.assertTrue(heartbeat.is_set())
                self.assertFalse(pending.done())
                left.reply(ZOOM_DATA)
                self.assertEqual(await pending, ZoomPosition(4096))
            self.assertEqual(left.writes, [ZOOM])
            self.assertEqual(right.writes, [ZOOM])

    async def test_wait_timeout_cancel_then_late_completion(self):
        with Peer(lambda _: (ACK,)) as peer:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                move = await camera.pan_tilt.home()
                identity = move.id
                await asyncio.to_thread(peer.wait, 1)
                with self.assertRaises(ObservationTimeout) as timeout:
                    await move.applied(0.025)
                error = timeout.exception
                self.assertEqual(error.operation_id, identity)
                self.assertEqual(error.recovery, Recovery.WAIT_AGAIN)
                self.assertEqual(error.stage, FailureStage.OBSERVATION)
                self.assertEqual(error.certainty, Certainty.STILL_LIVE)
                pending = asyncio.create_task(move.settled(2))
                await asyncio.sleep(0)
                with self.assertRaises(ConcurrentWaitError) as concurrent:
                    await move.applied(1)
                pending.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await pending
                with self.assertRaises(CancellationNotSupported):
                    await move.cancel(1)
                peer.reply(COMPLETE)
                self.assertEqual(
                    await move.settled(1), ProfileCompletion(Axes.PAN_TILT)
                )
                await move.applied(1)
                self.assertEqual(move.id, identity)
                assert_round_trips(self, concurrent.exception)
                assert_round_trips(self, error)
            self.assertEqual(peer.writes, [HOME])

    async def test_task_cancellation_and_protocol_cancel(self):
        def respond(frame):
            return {SET_FOCUS: (ACK,), CANCEL: (CANCELLED,)}[frame]

        with Peer(respond) as peer:
            async with AsyncCamera.tcp(
                peer.address, profile=Profile.get("generic_visca")
            ) as camera:
                before = asyncio.create_task(camera.pan_tilt.home())
                before.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await before
                move = await camera.focus.set_position(0x1234)
                pending = asyncio.create_task(move.applied())
                await asyncio.to_thread(peer.wait, 1)
                pending.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await pending
                self.assertEqual(await move.cancel(1), CancellationOutcome.CANCELLED)
                self.assertEqual(await move.cancel(1), CancellationOutcome.CANCELLED)
                with self.assertRaises(OperationCancelled):
                    await move.applied(1)
            self.assertEqual(peer.writes, [SET_FOCUS, CANCEL])

    async def test_pending_settlement_does_not_block_inquiry_or_stop(self):
        def hold_position(frame):
            return () if frame == ZOOM else standard(frame)

        with Peer(hold_position, transport="udp") as peer:
            async with AsyncCamera.udp(peer.address, profile=FR7) as camera:
                move = await camera.zoom.set_position(4096)
                await move.applied(1)
                pending = asyncio.create_task(move.settled(3))
                await asyncio.to_thread(peer.wait, 2)
                sequence = int.from_bytes(peer.headers[1][4:])
                self.assertEqual(await camera.power.status(), PowerStatus.ON)
                stop = await camera.zoom.stop()
                await stop.applied(timeout=1)
                peer.reply(ZOOM_DATA, sequence=sequence)
                with self.assertRaises(Superseded):
                    await pending
            self.assertEqual(peer.writes, [SET_ZOOM, ZOOM, POWER, ZOOM_STOP])

    async def test_exit_wakes_wait_and_releases_transport(self):
        with Peer(lambda _: (ACK,)) as peer:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                view = camera.pan_tilt
                move = await view.home()
                pending = asyncio.create_task(move.applied())
                await asyncio.to_thread(peer.wait, 1)
            with self.assertRaises(SessionClosed):
                await pending
            with self.assertRaises(SessionClosed):
                await view.home()
            with self.assertRaises(SessionClosed):
                await move.settled()
            await camera.aclose()
            self.assertTrue(camera.closed)
            self.assertTrue(await asyncio.to_thread(peer.disconnected.wait, BUDGET))
            self.assertEqual(peer.writes, [HOME])

    async def test_concurrent_close_and_loop_affinity(self):
        with Peer(lambda _: ()) as peer:
            plan = AsyncCamera.tcp(peer.address, profile=G2)
            camera = await plan
            with self.assertRaises(RuntimeError):
                await plan
            for method in (camera.zoom.position, camera.aclose):
                with self.assertRaises(LoopMismatch):
                    await asyncio.to_thread(asyncio.run, method())
            pending = asyncio.create_task(camera.power.status())
            await asyncio.to_thread(peer.wait, 1)
            await asyncio.gather(camera.aclose(), camera.aclose())
            with self.assertRaises(SessionClosed) as interrupted:
                await pending
            self.assertEqual(
                interrupted.exception.failure.cause.recovery, Recovery.ABANDON
            )
            assert_round_trips(self, interrupted.exception)
            self.assertTrue(await asyncio.to_thread(peer.disconnected.wait, BUDGET))
            self.assertEqual(peer.writes, [POWER])

    async def test_failed_connection_and_secondary_close_error(self):
        with socket.socket() as reserved:
            reserved.bind(("127.0.0.1", 0))
            with self.assertRaises(ViscaError) as refused:
                await AsyncCamera.tcp(
                    f"127.0.0.1:{reserved.getsockname()[1]}", profile=G2
                )
            self.assertEqual(refused.exception.kind, ErrorKind.IO_REFUSED)
        with Peer() as peer:
            with self.assertRaises(ViscaError):
                await AsyncCamera.tcp(peer.address, profile=FR7)
            self.assertIsNone(peer.conn)
            with self.assertRaisesRegex(ValueError, "primary") as body:
                async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                    await camera.power.status()
                    peer.disconnect()
                    with self.assertRaises(ViscaError):
                        await camera.zoom.position()
                    raise ValueError("primary")
            self.assertIsInstance(camera.close_error, ViscaError)
            self.assertIn("teardown also failed", body.exception.__notes__[0])
            await camera.aclose()

    async def test_matching_inquiry_and_failure_evidence(self):
        def blocking_snapshot():
            with (
                Peer() as blocking_peer,
                Camera.tcp(blocking_peer.address, profile=G2) as sync,
            ):
                values = (
                    sync.power.status(),
                    sync.pan_tilt.position(),
                    sync.zoom.position(),
                    sync.focus.position(),
                )
                with self.assertRaises(ViscaError) as sync_error:
                    sync.zoom.set_position(16385)
                halt = sync.motion.stop_all()
            return values, sync_error.exception.failure, halt, blocking_peer.writes

        values, failure, halt, writes = await asyncio.to_thread(blocking_snapshot)
        with Peer() as peer:
            async with AsyncCamera.tcp(peer.address, profile=G2) as camera:
                self.assertEqual(
                    (
                        await camera.power.status(),
                        await camera.pan_tilt.position(),
                        await camera.zoom.position(),
                        await camera.focus.position(),
                    ),
                    values,
                )
                with self.assertRaises(ViscaError) as async_error:
                    await camera.zoom.set_position(16385)
                self.assertEqual(async_error.exception.failure, failure)
                self.assertEqual(await camera.motion.stop_all(), halt)
        self.assertEqual(peer.writes, writes)

    @unittest.skipUnless(os.name == "posix", "PTY fixture requires Unix")
    async def test_one_addressed_serial_owner(self):
        with Peer(addressed, transport="serial") as peer:
            targets = [Target(1, G2), Target(2, G2)]
            async with AsyncSerialBus.open(peer.address, targets=targets) as bus:
                one, two = bus.camera(1), bus.camera(2)
                assert_address_binding(self, one, two)
                self.assertEqual(await two.zoom.position(), ZoomPosition(8192))
                self.assertEqual(await one.zoom.position(), ZoomPosition(4096))
                with self.assertRaises(KeyError):
                    bus.camera(3)
                await one.aclose()
                self.assertTrue(bus.closed)
                with self.assertRaises(SessionClosed):
                    await two.power.status()
            self.assertEqual(peer.writes, [b"\x82" + ZOOM[1:], ZOOM])


class ShutdownTests(unittest.TestCase):
    def test_repeated_loops_and_interpreter_exit(self):
        result = subprocess.run(
            [
                sys.executable,
                "-I",
                "-Werror::ResourceWarning",
                str(HERE / "shutdown.py"),
            ],
            timeout=15,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")
