"""Blocking camera views backed by one native owner per connection."""

import json
from collections import Counter
from collections.abc import Callable, Iterable
from threading import Condition, RLock, get_ident
from types import TracebackType
from typing import Generic, ParamSpec, Self, TypeVar

from . import _native
from ._connection import Target, _closed, _Connection, _note_close_error, _target
from ._drive import (
    DriveReport,
    FocusDirection,
    PanTiltDirection,
    ZoomDirection,
    _focus_args,
    _pan_tilt_args,
    _receive_one,
    _Reports,
    _zoom_args,
)
from ._errors import _call
from ._inputs import _code, _move_args, _number
from ._motion import CancellationOutcome, HaltReport, Settlement, _halt, _settlement
from ._profiles import Mount, Profile
from ._values import FocusPosition, PanTiltPosition, PowerStatus, ZoomPosition

_P = ParamSpec("_P")


class _Owner:
    def __init__(self, plan: _Connection) -> None:
        self.plan = plan
        self.native: _native.Session = _call(
            _native.Session,
            plan.transport,
            plan.endpoint,
            plan.baud_rate,
            plan.registrations(),
            plan.capacity,
        )
        self._close_lock = RLock()
        self._drives = Condition()
        self._observing: Counter[int] = Counter()
        self.reports: _Reports = _Reports(self.native)
        self.closed: bool = False
        self.close_error: BaseException | None = None

    def check(self) -> None:
        if self.closed:
            raise _closed()

    def drive(
        self,
        submit: Callable[_P, _native.DriveTransfer],
        /,
        *args: _P.args,
        **kwargs: _P.kwargs,
    ) -> DriveReport:
        thread = get_ident()
        with self._drives:
            self.check()
            self._observing[thread] += 1
        try:
            return _receive_one(_call(submit, *args, **kwargs))
        finally:
            with self._drives:
                self._observing[thread] -= 1
                if not self._observing[thread]:
                    del self._observing[thread]
                if not self._observing:
                    self._drives.notify_all()

    def close(self) -> None:
        # A signal handler cannot wait for the drive it interrupted. Check
        # before joining another closer, which may already be waiting for us.
        with self._drives:
            if get_ident() in self._observing:
                raise RuntimeError(
                    "Cannot close this session from its active drive. "
                    "Unwind the drive first, then close from the outer context."
                )
        # Only closers wait for each other. A read can be blocked in Rust while
        # another thread requests shutdown, which wakes pending work.
        with self._close_lock:
            with self._drives:
                if self.closed:
                    return
                self.closed = True
            failure = None
            try:
                _call(self.native.close)
            except BaseException as exc:
                failure = exc
            # Shutdown expedites cleanup. Wait for Python conversion or
            # abandonment before taking the final snapshot.
            with self._drives:
                self._drives.wait_for(lambda: not self._observing)
            try:
                self.reports.check_close(failure)
            except BaseException as exc:
                self.close_error = exc
                raise


class _Session:
    def __init__(self, owner: _Owner) -> None:
        self._owner = owner

    def take_drive_reports(self) -> tuple[DriveReport, ...]:
        """Drain completed abandoned reports for the whole session, even after close."""
        return self._owner.reports.take()

    @property
    def closed(self) -> bool:
        """True once this connection has begun shutting down."""
        return self._owner.closed

    @property
    def close_error(self) -> BaseException | None:
        """Teardown failure, including one secondary to an application error."""
        return self._owner.close_error

    def close(self) -> None:
        """Wait for transport release. Unwind this thread's drives before closing."""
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


_Receipt = TypeVar("_Receipt", _native.Applied, _native.TargetedReceipt)


class _Operation(Generic[_Receipt]):
    """One reusable Rust receipt. Dropping it detaches the observer."""

    def __init__(self, owner: _Owner, receipt: _Receipt) -> None:
        self._owner = owner
        self._receipt: _Receipt = receipt

    @property
    def id(self) -> int:
        """Stable admission identifier within this session."""
        return int(self._receipt.id)

    def applied(self, timeout: float | None = None) -> None:
        """Wait for application, in seconds. A timeout leaves the receipt live."""
        self._owner.check()
        _call(self._receipt.applied, timeout)

    def cancel(self, timeout: float | None = None) -> CancellationOutcome:
        """Request protocol cancellation once. This does not issue STOP."""
        self._owner.check()
        return CancellationOutcome(json.loads(_call(self._receipt.cancel, timeout)))


class AppliedOperation(_Operation[_native.Applied]):
    """An operation with application evidence only."""


class TargetedOperation(_Operation[_native.TargetedReceipt]):
    """An operation with separate application and settlement evidence."""

    def settled(self, timeout: float | None = None) -> Settlement:
        """Observe profile completion or sampled stability for up to timeout seconds."""
        self._owner.check()
        return _settlement(_call(self._receipt.settled, timeout))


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

    def home(self) -> TargetedOperation:
        """Submit a move to the camera's home position."""
        return TargetedOperation(self._owner, _call(self._live.home))

    def reset(self) -> TargetedOperation:
        """Submit the profile's pan/tilt reset operation."""
        return TargetedOperation(self._owner, _call(self._live.reset))

    def absolute(
        self,
        pan_degrees: float,
        tilt_degrees: float,
        *,
        pan_speed: int,
        tilt_speed: int,
    ) -> TargetedOperation:
        """Move to angles in degrees at exact pan and tilt speed codes."""
        return TargetedOperation(
            self._owner,
            _call(
                self._live.pan_tilt_move,
                False,
                *_move_args(pan_degrees, tilt_degrees, pan_speed, tilt_speed),
            ),
        )

    def relative(
        self,
        pan_degrees: float,
        tilt_degrees: float,
        *,
        pan_speed: int,
        tilt_speed: int,
    ) -> TargetedOperation:
        """Move by offsets in degrees at exact pan and tilt speed codes."""
        return TargetedOperation(
            self._owner,
            _call(
                self._live.pan_tilt_move,
                True,
                *_move_args(pan_degrees, tilt_degrees, pan_speed, tilt_speed),
            ),
        )

    def drive_for(
        self,
        direction: PanTiltDirection,
        *,
        duration: float,
        pan_speed: int,
        tilt_speed: int,
    ) -> DriveReport:
        """Drive for a bounded time in seconds at exact speed codes."""
        args = _pan_tilt_args(direction, pan_speed, tilt_speed, duration)
        return self._owner.drive(self._live.pan_tilt_drive, *args)

    def stop(self) -> AppliedOperation:
        """Submit a pan/tilt STOP on the urgent path."""
        return AppliedOperation(self._owner, _call(self._live.pan_tilt_stop))


class Zoom(_View):
    """Zoom lens controls using exact VISCA codes."""

    def position(self) -> ZoomPosition:
        """Read the current zoom register from the camera."""
        return ZoomPosition(_call(self._live.zoom_position))

    def set_position(self, zoom_code: int) -> TargetedOperation:
        """Submit an exact lens register code within the profile limits."""
        return TargetedOperation(
            self._owner, _call(self._live.set_zoom, _code(zoom_code, "zoom_code"))
        )

    def drive_for(
        self,
        direction: ZoomDirection,
        *,
        duration: float,
        speed: int | None = None,
        high_resolution: bool = False,
    ) -> DriveReport:
        """Zoom for a bounded time in seconds. Omit speed for standard zoom."""
        args = _zoom_args(direction, speed, high_resolution, duration)
        return self._owner.drive(self._live.zoom_drive, *args)

    def stop(self, *, high_resolution: bool = False) -> AppliedOperation:
        """Submit standard or high-resolution zoom STOP."""
        return AppliedOperation(
            self._owner, _call(self._live.zoom_stop, high_resolution)
        )


class Focus(_View):
    """Focus controls using exact VISCA codes."""

    def position(self) -> FocusPosition:
        """Read the current focus register from the camera."""
        return FocusPosition(_call(self._live.focus_position))

    def set_position(self, focus_code: int) -> TargetedOperation:
        """Submit a direct focus register code."""
        return TargetedOperation(
            self._owner, _call(self._live.set_focus, _code(focus_code, "focus_code"))
        )

    def infinity(self) -> TargetedOperation:
        """Request infinity focus where supported."""
        return TargetedOperation(self._owner, _call(self._live.infinity))

    def drive_for(
        self, direction: FocusDirection, *, duration: float, speed: int | None = None
    ) -> DriveReport:
        """Drive manual focus for a bounded duration in seconds."""
        args = _focus_args(direction, speed, duration)
        return self._owner.drive(self._live.focus_drive, *args)

    def push_auto_focus_for(self, *, duration: float) -> DriveReport:
        """Hold Push Auto Focus for a bounded duration in seconds, then release."""
        return self._owner.drive(
            self._live.push_auto_focus, _number(duration, "duration")
        )

    def stop(self) -> AppliedOperation:
        """Submit a manual focus STOP."""
        return AppliedOperation(self._owner, _call(self._live.focus_stop))

    def push_auto_focus_release(self) -> AppliedOperation:
        """Release Push AF on this camera. Call applied() to confirm button-up."""
        return AppliedOperation(self._owner, _call(self._live.push_auto_focus_release))


class Presets(_View):
    """Stored camera positions."""

    def recall(self, number: int) -> TargetedOperation:
        """Recall a zero-based preset supported by this camera."""
        return TargetedOperation(
            self._owner, _call(self._live.recall, _code(number, "number"))
        )


class Motion(_View):
    """Urgent control of the camera's movement axes."""

    def stop_all(self) -> HaltReport:
        """Fence older motion and report every axis, including partial failures."""
        return _halt(json.loads(_call(self._live.stop_all)))


class Camera(_Session):
    """Blocking view. Each inquiry goes to the selected camera over the wire."""

    def __init__(self, owner: _Owner, target: Target) -> None:
        super().__init__(owner)
        self._target = target
        camera = _call(owner.native.camera, target.camera_id)
        self._power = Power(owner, camera)
        self._pan_tilt = PanTilt(owner, camera)
        self._zoom = Zoom(owner, camera)
        self._focus = Focus(owner, camera)
        self._presets = Presets(owner, camera)
        self._motion = Motion(owner, camera)

    @property
    def target(self) -> Target:
        """Registered address, profile and installation for this camera."""
        return self._target

    @property
    def power(self) -> Power:
        """Read power status for this target."""
        return self._power

    @property
    def pan_tilt(self) -> PanTilt:
        """Control pan and tilt for this target."""
        return self._pan_tilt

    @property
    def zoom(self) -> Zoom:
        """Control zoom for this target."""
        return self._zoom

    @property
    def focus(self) -> Focus:
        """Control focus for this target."""
        return self._focus

    @property
    def presets(self) -> Presets:
        """Recall stored positions for this target."""
        return self._presets

    @property
    def motion(self) -> Motion:
        """Issue an urgent all-axis halt for this target."""
        return self._motion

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
