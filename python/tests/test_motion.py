import unittest
from concurrent.futures import ThreadPoolExecutor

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
    Axes,
    Camera,
    CancellationNotSupported,
    CancellationOutcome,
    Certainty,
    ConcurrentWaitError,
    ErrorKind,
    FailureStage,
    HaltStatus,
    Mount,
    ObservationTimeout,
    ObservedStable,
    OperationCancelled,
    Profile,
    ProfileCompletion,
    Recovery,
    SessionClosed,
    Superseded,
    ViscaError,
)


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

    def test_invalid_requests_send_nothing(self):
        with Peer() as peer, Camera.tcp(peer.address, profile=G2) as camera:
            for submit in [
                lambda: camera.zoom.set_position(16385),
                lambda: camera.focus.set_position(-1),
                lambda: camera.pan_tilt.absolute(0, 90, pan_speed=10, tilt_speed=5),
                lambda: camera.pan_tilt.relative(0, 0, pan_speed=25, tilt_speed=5),
                lambda: camera.presets.recall(128),
                lambda: camera.zoom.stop(high_resolution=True),
            ]:
                with self.assertRaises(ViscaError):
                    submit()
            self.assertEqual(peer.writes, [])
        with (
            Peer(transport="udp") as peer,
            Camera.udp(peer.address, profile=FR7, mount=Mount.CEILING) as camera,
        ):
            with self.assertRaises(ViscaError):
                camera.pan_tilt.absolute(0, 20, pan_speed=10, tilt_speed=5)
            self.assertEqual(peer.writes, [])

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
            with self.assertRaises(ConcurrentWaitError):
                move.applied(timeout=0)
            camera.zoom.stop().applied(timeout=1)
            peer.reply(ZOOM_DATA, sequence=sequence)
            with self.assertRaises(Superseded):
                wait.result(timeout=BUDGET)
            self.assertEqual(peer.writes, [SET_ZOOM, ZOOM, ZOOM_STOP])

    def test_partial_halt_and_live_receipt_at_close(self):
        def respond(frame):
            return (REJECT,) if frame == ZOOM_STOP else standard(frame)

        with Peer(respond) as peer, Camera.tcp(peer.address, profile=G2) as camera:
            report = camera.motion.stop_all()
            self.assertEqual(report.pan_tilt.status, HaltStatus.APPLIED)
            self.assertEqual(report.zoom.status, HaltStatus.FAILED)
            self.assertEqual(report.zoom.failure.kind, ErrorKind.INVALID_PARAMETER)
            self.assertEqual(report.focus.status, HaltStatus.APPLIED)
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
