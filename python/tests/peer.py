"""Wire fixtures for the installed package. No Python API is monkeypatched."""

import os
import select
import socket
import struct
import subprocess
import threading
from pathlib import Path

from grafton_visca import Profile

G2 = Profile.get("ptzoptics_g2")
FR7 = Profile.get("sony_fr7")
BUDGET = 5.0
GOLDEN = dict(
    line.split("\t", 1)
    for line in (
        Path(__file__).resolve().parents[2] / "testdata/issue_715_wire_golden.txt"
    )
    .read_text()
    .splitlines()
    if "\t" in line
)


def wire(name: str) -> bytes:
    return bytes.fromhex(GOLDEN[name])


POWER = wire("PowerInquiry")
PAN = wire("PanTiltPositionInquiry")
ZOOM = wire("ZoomPositionInquiry")
FOCUS = wire("FocusPositionInquiry")
HOME = wire("PanTilt::Home")
SET_FOCUS = wire("Focus::Position[1234]")
SET_ZOOM = bytes.fromhex("81 01 04 47 01 00 00 00 ff")
ZOOM_STOP = wire("Zoom::Stop")
FOCUS_STOP = wire("Focus::Stop")
PAN_STOP = bytes.fromhex("81 01 06 01 0c 0a 03 03 ff")
CANCEL = bytes.fromhex("81 21 ff")
CANCELLED = bytes.fromhex("90 61 04 ff")
ACK = bytes.fromhex("90 41 ff")
COMPLETE = bytes.fromhex("90 51 ff")
REJECT = bytes.fromhex("90 60 02 ff")
ZOOM_DATA = bytes.fromhex("90 50 01 00 00 00 ff")


def standard(frame: bytes) -> tuple[bytes, ...]:
    """Reply to camera 1 inquiries and acknowledge ordinary commands."""
    if frame[1] == 9:
        data = {
            POWER: bytes.fromhex("90 50 02 ff"),
            PAN: bytes.fromhex("90 50 00 00 00 00 00 00 00 00 ff"),
            ZOOM: ZOOM_DATA,
            FOCUS: bytes.fromhex("90 50 01 02 03 04 ff"),
        }
        return (data[frame],)
    return ACK, COMPLETE


def addressed(frame):
    address = frame[0] & 7
    if frame[1:] != ZOOM[1:]:
        raise AssertionError(f"Unexpected serial frame {frame}")
    return (bytes([0x80 + 16 * address, 0x50, address, 0, 0, 0, 0xFF]),)


def assert_address_binding(test, one, two):
    for name in ("target", "power", "pan_tilt", "zoom", "focus", "presets", "motion"):
        with test.subTest(view=name):
            original = getattr(one, name)
            with test.assertRaises(AttributeError):
                setattr(one, name, getattr(two, name))
            test.assertIs(getattr(one, name), original)
    test.assertEqual((one.target.camera_id, two.target.camera_id), (1, 2))


class Transcript:
    def __init__(self):
        self.writes = []
        self.error = None
        self._progress = threading.Condition()
        self.disconnected = threading.Event()

    def wait(self, count):
        with self._progress:
            if not self._progress.wait_for(
                lambda: len(self.writes) >= count or self.error, BUDGET
            ):
                raise AssertionError(f"Expected {count} writes, saw {self.writes}")
            if self.error:
                raise self.error

    def _record(self, data):
        with self._progress:
            self.writes.append(data)
            self._progress.notify_all()

    def _run(self):
        try:
            self._serve()
        except Exception as exc:
            with self._progress:
                self.error = exc
                self._progress.notify_all()
        finally:
            self.disconnected.set()

    def __enter__(self):
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()
        return self

    def _check_thread(self):
        self.thread.join(timeout=BUDGET)
        if self.thread.is_alive():
            raise AssertionError("Camera fixture did not shut down")
        if self.error:
            raise self.error


class Peer(Transcript):
    """Script one TCP client, encapsulated UDP endpoint or addressed serial PTY."""

    def __init__(self, respond=standard, *, transport="tcp"):
        super().__init__()
        self.respond = respond
        self.transport = transport
        self.stopping = threading.Event()
        self.conn = None
        self.headers = []
        if transport == "serial":
            import pty
            import tty

            self.master, self.slave = pty.openpty()
            tty.setraw(self.slave)
            self.address = os.ttyname(self.slave)
        else:
            kind = socket.SOCK_STREAM if transport == "tcp" else socket.SOCK_DGRAM
            self.sock = socket.socket(socket.AF_INET, kind)
            self.sock.bind(("127.0.0.1", 0))
            if transport == "tcp":
                self.sock.listen(1)
            host, port = self.sock.getsockname()
            self.address = f"{host}:{port}"

    def __exit__(self, *_):
        self.stopping.set()
        try:
            self._check_thread()
        finally:
            if self.transport == "serial":
                os.close(self.master)
                os.close(self.slave)
            else:
                if self.conn:
                    self.conn.close()
                self.sock.close()

    def _ready(self, fd):
        while not self.stopping.is_set():
            if select.select([fd], [], [], 0.025)[0]:
                return True
        return False

    def _serve(self):
        if self.transport == "udp":
            while self._ready(self.sock):
                data, self.remote = self.sock.recvfrom(65535)
                kind, size, self.sequence = struct.unpack(">HHI", data[:8])
                frame = data[8:]
                expected = 0x0110 if frame[1] == 9 else 0x0100
                if kind != expected or len(frame) != size:
                    raise AssertionError(f"Malformed Sony envelope {data.hex()}")
                self.headers.append(data[:8])
                self._handle(frame)
            return
        if self.transport == "tcp":
            if not self._ready(self.sock):
                return
            self.conn, _ = self.sock.accept()
            self.conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            source = self.conn
        else:
            source = self.master
        pending = b""
        while self._ready(source):
            data = self.conn.recv(1024) if self.conn else os.read(self.master, 1024)
            if not data:
                return
            pending += data
            while b"\xff" in pending:
                command, _, pending = pending.partition(b"\xff")
                self._handle(command + b"\xff")

    def _handle(self, frame):
        self._record(frame)
        for response in self.respond(frame):
            self.reply(response)

    def reply(self, data, *, sequence=None):
        if self.transport == "udp":
            header = struct.pack(
                ">HHI",
                0x0111,
                len(data),
                self.sequence if sequence is None else sequence,
            )
            self.sock.sendto(header + data, self.remote)
        elif self.conn:
            self.conn.sendall(data)
        else:
            os.write(self.master, data)

    def disconnect(self):
        self.conn.shutdown(socket.SHUT_RDWR)


class Recorder(Transcript):
    """Drive the simulator in a separate Rust process.

    Replies and stdout use separate streams. Use wait() for a live milestone
    and check the full transcript after context exit joins the reader.
    """

    def __init__(self):
        super().__init__()
        self.times = []
        self.process = subprocess.Popen(
            [os.environ["VISCA_RECORDER"]], stdout=subprocess.PIPE, text=True
        )
        self.address = self.process.stdout.readline().strip()
        if not self.address.startswith("127.0.0.1:"):
            self.process.kill()
            self.process.wait()
            raise AssertionError("Failed to start the Rust recorder")

    def _serve(self):
        for line in self.process.stdout:
            micros, frame = line.split(maxsplit=1)
            self.times.append(int(micros) / 1_000_000)
            self._record(bytes.fromhex(frame))

    def __exit__(self, *_):
        try:
            if self.process.wait(timeout=BUDGET):
                raise AssertionError("Rust recorder exited with a failure")
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait()
            self._check_thread()
            self.process.stdout.close()
