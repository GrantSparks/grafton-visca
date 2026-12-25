import dataclasses
import json
import os
import unittest
from concurrent.futures import ThreadPoolExecutor

from error_transport import assert_round_trips
from peer import (
    BUDGET,
    FOCUS,
    FR7,
    G2,
    PAN,
    POWER,
    ZOOM,
    Peer,
    addressed,
    assert_address_binding,
    standard,
)

from grafton_visca import (
    RUST_BUILD,
    Axes,
    Camera,
    Certainty,
    ErrorKind,
    FailureStage,
    FocusNearEnd,
    Framing,
    Mount,
    PanTiltPosition,
    PowerStatus,
    Profile,
    Recovery,
    SerialBus,
    SessionClosed,
    Target,
    ViscaError,
    ZoomPosition,
    _native,
)


class RegistryTests(unittest.TestCase):
    def test_every_rust_profile_and_typed_control(self):
        registry = json.loads(_native.registry())
        controls = registry["controls"]
        self.assertEqual(Profile.control_names(), frozenset(controls))
        self.assertEqual(
            [p.id for p in Profile.all()], [p["id"] for p in registry["profiles"]]
        )
        for row in registry["profiles"]:
            with self.subTest(profile=row["id"]):
                p = Profile.get(row["id"])
                spec = row["spec"]
                caps = spec["capabilities"]
                self.assertEqual(p.model_name, caps["model_name"])
                self.assertEqual(p.default_camera_id, caps["default_camera_id"])
                self.assertEqual(dataclasses.asdict(p.transports), spec["transports"])
                self.assertEqual(p.framing, spec["envelope"])
                self.assertEqual(p.position_inquiries, spec["position_inquiries"])
                self.assertEqual(p.settlement_axes, row["settlement_axes"])
                for control in controls:
                    self.assertEqual(
                        p.supports(control), control in caps["typed_support"]
                    )
                self.assertEqual(p.zoom.optical_codes.max, caps["zoom"]["optical_max"])
                self.assertEqual(p.focus.near_end, caps["focus"]["near_end"])
                self.assertEqual(
                    p.focus.position_codes.min, caps["focus"]["range"]["min"]
                )
                self.assertEqual(p.presets.highest, caps["presets"]["highest"])
                self.assertEqual(p.presets.recall_axes, caps["presets"]["recall_axes"])
                self.assertEqual(
                    p.pan_tilt.pan_speed.max, caps["pan_tilt"]["pan_speed"]["max"]
                )
                for expected in row["tilt"]:
                    mount = Mount(expected["mount"]) if expected["mount"] else None
                    tilt = p.pan_tilt.tilt_for(mount)
                    if expected["codes"] is None:
                        self.assertIsNone(tilt)
                    else:
                        self.assertEqual(
                            dataclasses.asdict(tilt.codes), expected["codes"]
                        )
                        self.assertEqual(tilt.degrees.max, expected["degrees"]["end"])

    def test_offline_values_unknowns_and_mounts(self):
        self.assertRegex(RUST_BUILD.revision, r"^[0-9a-f]{40}$")
        self.assertTrue(RUST_BUILD.compiler.startswith("rustc "))
        self.assertIs(G2, Profile.get(G2.id))
        self.assertEqual(G2.transports.tcp_port, 5678)
        self.assertEqual(G2.focus.near_end, FocusNearEnd.UNKNOWN)
        self.assertIsNone(G2.zoom.digital_codes)
        self.assertIsNone(G2.zoom.high_resolution_speed)
        self.assertEqual(FR7.zoom.high_resolution_speed.min, 0)
        self.assertEqual(FR7.zoom.high_resolution_speed.max, 0x7FFE)
        self.assertTrue(G2.position_inquiries & Axes.FOCUS)
        self.assertEqual(FR7.framing, Framing.SONY_ENCAPSULATED)
        self.assertEqual(FR7.pan_tilt.tilt_for().degrees.max, 195)
        self.assertEqual(FR7.pan_tilt.tilt_for(Mount.CEILING).degrees.min, -210)
        self.assertIsNone(Profile.get("generic_visca").pan_tilt.pan_degrees)
        with self.assertRaises(ValueError):
            Profile.get("ptzoptics_g22")
        with self.assertRaises(ValueError):
            G2.supports("made_up_control")
        with self.assertRaises(dataclasses.FrozenInstanceError):
            G2.zoom.direct = False
        with self.assertRaises(TypeError):
            G2.facts["capabilities"]["exposure"]["gain_range"]["max"] = 10
        target = Target(1, dataclasses.replace(G2, facts={}))
        self.assertIs(target.profile, G2)
        with self.assertRaises(ValueError):
            Target(1, dataclasses.replace(G2, model_name="different"))
        with self.assertRaises(TypeError):
            Target(True, G2)


class BlockingTests(unittest.TestCase):
    def test_four_inquiries_are_fresh_and_views_share_the_owner(self):
        with Peer() as peer:
            with Camera.tcp(peer.address, profile=G2) as camera:
                zoom = camera.zoom
                self.assertEqual(camera.power.status(), PowerStatus.ON)
                self.assertEqual(camera.pan_tilt.position(), PanTiltPosition(0, 0))
                self.assertEqual(zoom.position(), ZoomPosition(4096))
                self.assertEqual(camera.focus.position().code, 0x1234)
                self.assertEqual(zoom.position().code, 4096)
            camera.close()
            self.assertTrue(peer.disconnected.wait(BUDGET))
            self.assertEqual(peer.writes, [POWER, PAN, ZOOM, FOCUS, ZOOM])
            with self.assertRaises(SessionClosed):
                zoom.position()

    def test_borrowed_view_keeps_connection_alive(self):
        with Peer() as peer:
            zoom = Camera.tcp(peer.address, profile=G2).zoom
            self.assertEqual(zoom.position().code, 4096)
            del zoom
            self.assertTrue(peer.disconnected.wait(BUDGET))

    def test_sony_framing_and_sequence(self):
        with Peer(transport="udp") as peer:
            with Camera.udp(peer.address, profile=FR7, mount=Mount.CEILING) as camera:
                self.assertEqual(camera.zoom.position().code, 4096)
                self.assertEqual(camera.power.status(), PowerStatus.ON)
            self.assertEqual(peer.writes, [ZOOM, POWER])
            self.assertEqual(peer.headers[0][:4], bytes.fromhex("01 10 00 05"))
            self.assertEqual(
                int.from_bytes(peer.headers[1][4:]),
                int.from_bytes(peer.headers[0][4:]) + 1,
            )

    @unittest.skipUnless(os.name == "posix", "PTY fixture requires Unix")
    def test_addressed_bus(self):
        with Peer(addressed, transport="serial") as peer:
            targets = [Target(1, G2), Target(2, G2)]
            with SerialBus.open(peer.address, targets=targets) as bus:
                one, two = bus.camera(1), bus.camera(2)
                assert_address_binding(self, one, two)
                self.assertEqual(two.zoom.position().code, 8192)
                self.assertEqual(one.zoom.position().code, 4096)
                with self.assertRaises(KeyError):
                    bus.camera(3)
                one.close()
                self.assertTrue(bus.closed)
            self.assertEqual(peer.writes, [b"\x82" + ZOOM[1:], ZOOM])
            with self.assertRaises(SessionClosed):
                two.power.status()

    def test_incompatible_or_malformed_connection_never_opens(self):
        with Peer() as peer:
            for profile, camera_id, mount in [
                (FR7, 1, None),
                (G2, -1, None),
                (G2, 0, None),
                (G2, 8, None),
                (G2, 1, Mount.CEILING),
            ]:
                with (
                    self.subTest(profile=profile.id, address=camera_id),
                    self.assertRaises(ViscaError),
                ):
                    Camera.tcp(
                        peer.address, profile=profile, camera_id=camera_id, mount=mount
                    )
            self.assertIsNone(peer.conn)
        for targets in [
            [],
            [Target(1, G2), Target(1, G2)],
            [Target(0, G2)],
            [Target(1, FR7)],
        ]:
            with self.assertRaises(ViscaError) as failure:
                SerialBus.open("not-a-device", targets=targets)
            self.assertNotIn(
                failure.exception.kind, {ErrorKind.TRANSPORT, ErrorKind.IO_CLOSED}
            )

    def test_racing_close_wakes_a_read_and_releases_socket(self):
        with Peer(lambda _: ()) as peer, ThreadPoolExecutor(3) as workers:
            camera = Camera.tcp(peer.address, profile=G2)
            read = workers.submit(camera.power.status)
            peer.wait(1)
            closes = [workers.submit(camera.close) for _ in range(2)]
            for close in closes:
                close.result(timeout=BUDGET)
            with self.assertRaises(ViscaError):
                read.result(timeout=BUDGET)
            self.assertTrue(peer.disconnected.wait(BUDGET))
            self.assertEqual(peer.writes, [POWER])
            self.assertTrue(camera.closed)

    def test_failed_teardown_preserves_application_exception(self):
        with Peer(standard) as peer:
            with self.assertRaisesRegex(ValueError, "primary") as application:
                with Camera.tcp(peer.address, profile=G2) as camera:
                    camera.power.status()
                    peer.disconnect()
                    with self.assertRaises(ViscaError):
                        camera.zoom.position()
                    raise ValueError("primary")
            self.assertIsInstance(camera.close_error, ViscaError)
            self.assertIn("teardown also failed", application.exception.__notes__[0])
            camera.close()

    def test_inquiry_timeout_carries_protocol_evidence(self):
        with Peer(lambda _: ()) as peer:
            with Camera.tcp(peer.address, profile=G2) as camera:
                with self.assertRaises(ViscaError) as failure:
                    camera.zoom.position()
            error = failure.exception
            self.assertEqual(error.kind, ErrorKind.TIMEOUT)
            self.assertEqual(error.stage, FailureStage.TERMINAL)
            self.assertEqual(error.certainty, Certainty.FAILED_CONCLUSIVELY)
            self.assertEqual(error.recovery, Recovery.RESUBMIT)
            self.assertGreater(error.retry_after_seconds, 0)
            assert_round_trips(self, error)
            self.assertEqual(peer.writes, [ZOOM])
