"""Blocking camera views backed by one native owner per connection."""

from collections.abc import Iterable
from threading import Lock
from types import TracebackType
from typing import Self

from . import _native
from ._connection import Target, _closed, _Connection, _note_close_error, _target
from ._errors import _call
from ._profiles import Mount, Profile
from ._values import FocusPosition, PanTiltPosition, PowerStatus, ZoomPosition


class _Owner:
    def __init__(self, plan: _Connection) -> None:
        self.plan = plan
        self.native = _call(
            _native.Session,
            plan.transport,
            plan.endpoint,
            plan.baud_rate,
            plan.registrations(),
            plan.capacity,
        )
        self._close_lock = Lock()
        self.closed = False
        self.close_error: BaseException | None = None

    def check(self) -> None:
        if self.closed:
            raise _closed()

    def close(self) -> None:
        # Only closers wait for each other. A read can be blocked in Rust while
        # another thread requests shutdown, which wakes pending work.
        with self._close_lock:
            if self.closed:
                return
            self.closed = True
            try:
                _call(self.native.close)
            except BaseException as exc:
                self.close_error = exc
                raise


class _Session:
    def __init__(self, owner: _Owner) -> None:
        self._owner = owner

    @property
    def closed(self) -> bool:
        """True once this connection has begun shutting down."""
        return self._owner.closed

    @property
    def close_error(self) -> BaseException | None:
        """Teardown failure, including one secondary to an application error."""
        return self._owner.close_error

    def close(self) -> None:
        """Close the entire connection and wait for transport release."""
        self._owner.close()

    def __enter__(self) -> Self:
        self._owner.check()
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        try:
            self.close()
        except BaseException as close:
            if exc is None:
                raise
            _note_close_error(exc, close)


class _View:
    def __init__(self, owner: _Owner, camera: _native.Camera) -> None:
        self._owner = owner
        self._camera = camera

    @property
    def _live(self) -> _native.Camera:
        self._owner.check()
        return self._camera


class Power(_View):
    """Live power inquiries."""

    def status(self) -> PowerStatus:
        """Query the camera's current power state."""
        return PowerStatus(_call(self._live.power_status))


class PanTilt(_View):
    """Pan and tilt in physical degrees."""

    def position(self) -> PanTiltPosition:
        """Query a fresh position using the registered coordinate conversion."""
        return PanTiltPosition(*_call(self._live.pan_tilt_position))


class Zoom(_View):
    """Zoom lens controls using exact VISCA codes."""

    def position(self) -> ZoomPosition:
        """Read the current zoom register from the camera."""
        return ZoomPosition(_call(self._live.zoom_position))


class Focus(_View):
    """Focus controls using exact VISCA codes."""

    def position(self) -> FocusPosition:
        """Read the current focus register from the camera."""
        return FocusPosition(_call(self._live.focus_position))


class Camera(_Session):
    """Blocking view. Each inquiry goes to the selected camera over the wire."""

    def __init__(self, owner: _Owner, target: Target) -> None:
        super().__init__(owner)
        self.target = target
        camera = _call(owner.native.camera, target.camera_id)
        self.power = Power(owner, camera)
        self.pan_tilt = PanTilt(owner, camera)
        self.zoom = Zoom(owner, camera)
        self.focus = Focus(owner, camera)

    @classmethod
    def tcp(
        cls,
        address: str,
        *,
        profile: Profile,
        camera_id: int | None = None,
        mount: Mount | None = None,
        admission_capacity: int | None = None,
    ) -> Self:
        """Connect to a TCP host, optionally including an explicit port."""
        target = _target(profile, camera_id, mount)
        return cls(
            _Owner(_Connection("tcp", address, (target,), admission_capacity)), target
        )

    @classmethod
    def udp(
        cls,
        address: str,
        *,
        profile: Profile,
        camera_id: int | None = None,
        mount: Mount | None = None,
        admission_capacity: int | None = None,
    ) -> Self:
        """Connect with the profile's UDP framing and default or explicit port."""
        target = _target(profile, camera_id, mount)
        return cls(
            _Owner(_Connection("udp", address, (target,), admission_capacity)), target
        )

    @classmethod
    def serial(
        cls,
        port: str,
        *,
        profile: Profile,
        camera_id: int | None = None,
        baud_rate: int = 9600,
        mount: Mount | None = None,
        admission_capacity: int | None = None,
    ) -> Self:
        """Open one addressed serial camera without issuing a bus reset."""
        target = _target(profile, camera_id, mount)
        return cls(
            _Owner(_Connection.serial(port, (target,), baud_rate, admission_capacity)),
            target,
        )


class SerialBus(_Session):
    """One owner for an already-addressed bus. Closing any view closes the bus."""

    @classmethod
    def open(
        cls,
        port: str,
        *,
        targets: Iterable[Target],
        baud_rate: int = 9600,
        admission_capacity: int | None = None,
    ) -> Self:
        """Validate all target addresses and profiles before opening the port."""
        return cls(
            _Owner(_Connection.serial(port, targets, baud_rate, admission_capacity))
        )

    def camera(self, camera_id: int) -> Camera:
        """Borrow a registered endpoint. Unknown addresses raise KeyError."""
        self._owner.check()
        return Camera(self._owner, self._owner.plan.target(camera_id))
