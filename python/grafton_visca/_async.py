"""Loop-affine views over native asynchronous VISCA sessions."""

import asyncio
import json
from collections.abc import Callable, Generator, Iterable
from types import TracebackType
from typing import Any, Generic, ParamSpec, Self, TypeVar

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
from ._errors import _call, _translate
from ._inputs import _code, _move_args, _number
from ._motion import CancellationOutcome, HaltReport, Settlement, _halt, _settlement
from ._profiles import Mount, Profile
from ._values import FocusPosition, PanTiltPosition, PowerStatus, ZoomPosition

_P = ParamSpec("_P")
_T = TypeVar("_T")


async def _acall(
    fn: Callable[_P, asyncio.Future[_T]], /, *args: _P.args, **kwargs: _P.kwargs
) -> _T:
    try:
        return await fn(*args, **kwargs)
    except _native.NativeError as exc:
        raise _translate(exc) from None


class LoopMismatch(RuntimeError):
    """A live connection belongs to the event loop that opened it."""


class _Handoff:
    """Preserve cancellation while finishing a drive handoff or shutdown."""

    def __init__(self) -> None:
        self.cancelled: asyncio.CancelledError | None = None

    async def wait(
        self, pending: asyncio.Future[_T], abandon: Callable[[], None] | None = None
    ) -> _T:
        while True:
            try:
                return await asyncio.shield(pending)
            except asyncio.CancelledError as exc:
                if pending.cancelled():
                    raise
                if self.cancelled is None:
                    self.cancelled = exc
                    if abandon is not None:
                        abandon()
            except _native.NativeError as exc:
                raise _translate(exc) from None


class _Owner:
    def __init__(self, plan: _Connection, native: _native.AsyncSession) -> None:
        self.plan = plan
        self.native = native
        self._loop = asyncio.get_running_loop()
        self._close_lock = asyncio.Lock()
        self._drives: set[asyncio.Future[None]] = set()
        self.reports: _Reports = _Reports(self.native)
        self.closed: bool = False
        self._finished = False
        self.close_error: BaseException | None = None

    def _check_loop(self) -> None:
        try:
            loop = asyncio.get_running_loop()
        except RuntimeError:
            loop = None
        if loop is not self._loop:
            raise LoopMismatch("Use this session on the asyncio loop that opened it")

    def check(self) -> None:
        self._check_loop()
        if self.closed:
            raise _closed()

    def take_drive_reports(self) -> tuple[DriveReport, ...]:
        if not self._finished:
            self._check_loop()
        return self.reports.take()

    async def drive(
        self,
        submission: tuple[
            _native.Withdrawal, asyncio.Future[_native.DriveTransfer | None]
        ],
    ) -> DriveReport:
        withdrawal, pending = submission
        handoff = _Handoff()
        delivered = self._loop.create_future()
        self._drives.add(delivered)
        try:
            try:
                transfer = await handoff.wait(pending, withdrawal.abandon)
            except BaseException as failure:
                if handoff.cancelled is None:
                    raise
                handoff.cancelled.add_note(f"Drive submission also failed ({failure})")
                raise handoff.cancelled from failure
            if handoff.cancelled is not None:
                if transfer is not None:
                    transfer.abandon()
                raise handoff.cancelled
            if transfer is None:
                raise RuntimeError("Drive withdrawn without a cancellation request")
            return _receive_one(transfer)
        finally:
            delivered.set_result(None)
            self._drives.remove(delivered)

    async def close(self) -> None:
        self._check_loop()
        async with self._close_lock:
            if self.closed:
                return
            self.closed = True
            handoff = _Handoff()
            failure = None
            try:
                await handoff.wait(_call(self.native.close))
            except BaseException as exc:
                failure = exc
            # Rust has released the transport. Let concurrent Python waiters
            # finish transferring any unclaimed results before checking them.
            if self._drives:
                await handoff.wait(asyncio.gather(*self._drives))
            try:
                self.reports.check_close(failure)
            except BaseException as close:
                self.close_error = close
                if handoff.cancelled is None:
                    raise
                _note_close_error(handoff.cancelled, close)
            finally:
                self._finished = True
            if handoff.cancelled is not None:
                raise handoff.cancelled


class _Session:
    def __init__(self, owner: _Owner) -> None:
        self._owner = owner

    def take_drive_reports(self) -> tuple[DriveReport, ...]:
        """Drain completed abandoned reports for the whole session, even after close."""
        return self._owner.take_drive_reports()

    @property
    def closed(self) -> bool:
        """True once this connection has begun shutting down."""
        return self._owner.closed

    @property
    def close_error(self) -> BaseException | None:
        """Teardown failure, including one secondary to an application error."""
        return self._owner.close_error

    async def aclose(self) -> None:
        """Close the whole connection and wait for transport release."""
        await self._owner.close()

    async def __aenter__(self) -> Self:
        self._owner.check()
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        try:
            await self.aclose()
        except BaseException as close:
            if exc is None:
                raise
            _note_close_error(exc, close)


_S = TypeVar("_S", bound=_Session)


class AsyncConnection(Generic[_S]):
    """One connection plan. Await it once or use it in an async with statement."""

    def __init__(self, plan: _Connection, build: Callable[[_Owner], _S]) -> None:
        self._plan = plan
        self._build = build
        self._used = False
        self._entered: _S | None = None

    async def _connect(self) -> _S:
        if self._used:
            raise RuntimeError("This connection plan has already been used")
        self._used = True
        plan = self._plan
        native = await _acall(
            _native.connect_async,
            plan.transport,
            plan.endpoint,
            plan.baud_rate,
            plan.registrations(),
            plan.capacity,
        )
        owner = _Owner(plan, native)
        try:
            return self._build(owner)
        except BaseException as exc:
            try:
                await owner.close()
            except BaseException as close:
                _note_close_error(exc, close)
            raise

    def __await__(self) -> Generator[Any, None, _S]:
        return self._connect().__await__()

    async def __aenter__(self) -> _S:
        self._entered = await self
        return self._entered

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        session, self._entered = self._entered, None
        if session is not None:
            await session.__aexit__(exc_type, exc, traceback)


_Receipt = TypeVar("_Receipt", _native.AsyncApplied, _native.AsyncTargetedReceipt)


class _Operation(Generic[_Receipt]):
    """Dropping a receipt or cancelling a wait detaches that observation."""

    def __init__(self, owner: _Owner, receipt: _Receipt) -> None:
        self._owner = owner
        self._receipt: _Receipt = receipt
        self._waiting = False

    @property
    def id(self) -> int:
        """Stable admission identifier within this session."""
        return int(self._receipt.id)

    async def _observe(
        self, fn: Callable[[float | None], asyncio.Future[_T]], timeout: float | None
    ) -> _T:
        self._owner.check()
        if self._waiting:
            raise _native.ConcurrentWaitError("This operation already has a waiter")
        self._waiting = True
        try:
            return await _acall(fn, timeout)
        finally:
            self._waiting = False

    async def applied(self, timeout: float | None = None) -> None:
        """Wait for application up to timeout seconds. The receipt stays reusable."""
        await self._observe(self._receipt.applied, timeout)

    async def cancel(self, timeout: float | None = None) -> CancellationOutcome:
        """Request protocol cancellation once and observe the outcome."""
        return CancellationOutcome(
            json.loads(await self._observe(self._receipt.cancel, timeout))
        )


class AsyncAppliedOperation(_Operation[_native.AsyncApplied]):
    """An asynchronous operation with application evidence only."""


class AsyncTargetedOperation(_Operation[_native.AsyncTargetedReceipt]):
    """An asynchronous move with separate application and settlement evidence."""

    async def settled(self, timeout: float | None = None) -> Settlement:
        """Await profile completion or sampled stability for up to timeout seconds."""
        return _settlement(await self._observe(self._receipt.settled, timeout))


class _View:
    def __init__(self, owner: _Owner, camera: _native.AsyncCamera) -> None:
        self._owner = owner
        self._camera = camera

    @property
    def _live(self) -> _native.AsyncCamera:
        self._owner.check()
        return self._camera


class AsyncPower(_View):
    """Live power inquiries."""

    async def status(self) -> PowerStatus:
        """Query the camera's current power state."""
        return PowerStatus(await _acall(self._live.power_status))


class AsyncPanTilt(_View):
    """Pan and tilt in physical degrees."""

    async def position(self) -> PanTiltPosition:
        """Query a fresh position using the registered coordinate conversion."""
        return PanTiltPosition(*await _acall(self._live.pan_tilt_position))

    async def home(self) -> AsyncTargetedOperation:
        """Submit a move to the camera's home position."""
        return AsyncTargetedOperation(self._owner, await _acall(self._live.home))

    async def reset(self) -> AsyncTargetedOperation:
        """Submit the profile's pan/tilt reset operation."""
        return AsyncTargetedOperation(self._owner, await _acall(self._live.reset))

    async def absolute(
        self,
        pan_degrees: float,
        tilt_degrees: float,
        *,
        pan_speed: int,
        tilt_speed: int,
    ) -> AsyncTargetedOperation:
        """Move to angles in degrees at exact pan and tilt speed codes."""
        return AsyncTargetedOperation(
            self._owner,
            await _acall(
                self._live.pan_tilt_move,
                False,
                *_move_args(pan_degrees, tilt_degrees, pan_speed, tilt_speed),
            ),
        )

    async def relative(
        self,
        pan_degrees: float,
        tilt_degrees: float,
        *,
        pan_speed: int,
        tilt_speed: int,
    ) -> AsyncTargetedOperation:
        """Move by offsets in degrees at exact pan and tilt speed codes."""
        return AsyncTargetedOperation(
            self._owner,
            await _acall(
                self._live.pan_tilt_move,
                True,
                *_move_args(pan_degrees, tilt_degrees, pan_speed, tilt_speed),
            ),
        )

    async def drive_for(
        self,
        direction: PanTiltDirection,
        *,
        duration: float,
        pan_speed: int,
        tilt_speed: int,
    ) -> DriveReport:
        """Drive for a bounded time in seconds at exact speed codes."""
        args = _pan_tilt_args(direction, pan_speed, tilt_speed, duration)
        return await self._owner.drive(_call(self._live.pan_tilt_drive, *args))

    async def stop(self) -> AsyncAppliedOperation:
        """Submit a pan/tilt STOP on the urgent path."""
        return AsyncAppliedOperation(
            self._owner, await _acall(self._live.pan_tilt_stop)
        )


class AsyncZoom(_View):
    """Zoom lens controls using exact VISCA codes."""

    async def position(self) -> ZoomPosition:
        """Read the current zoom register from the camera."""
        return ZoomPosition(await _acall(self._live.zoom_position))

    async def set_position(self, zoom_code: int) -> AsyncTargetedOperation:
        """Submit an exact lens register code within the profile limits."""
        return AsyncTargetedOperation(
            self._owner,
            await _acall(self._live.set_zoom, _code(zoom_code, "zoom_code")),
        )

    async def drive_for(
        self,
        direction: ZoomDirection,
        *,
        duration: float,
        speed: int | None = None,
        high_resolution: bool = False,
    ) -> DriveReport:
        """Zoom for a bounded time in seconds. Omit speed for standard zoom."""
        args = _zoom_args(direction, speed, high_resolution, duration)
        return await self._owner.drive(_call(self._live.zoom_drive, *args))

    async def stop(self, *, high_resolution: bool = False) -> AsyncAppliedOperation:
        """Submit standard or high-resolution zoom STOP."""
        return AsyncAppliedOperation(
            self._owner, await _acall(self._live.zoom_stop, high_resolution)
        )


class AsyncFocus(_View):
    """Focus controls using exact VISCA codes."""

    async def position(self) -> FocusPosition:
        """Read the current focus register from the camera."""
        return FocusPosition(await _acall(self._live.focus_position))

    async def set_position(self, focus_code: int) -> AsyncTargetedOperation:
        """Submit a direct focus register code."""
        return AsyncTargetedOperation(
            self._owner,
            await _acall(self._live.set_focus, _code(focus_code, "focus_code")),
        )

    async def infinity(self) -> AsyncTargetedOperation:
        """Request infinity focus where supported."""
        return AsyncTargetedOperation(self._owner, await _acall(self._live.infinity))

    async def drive_for(
        self, direction: FocusDirection, *, duration: float, speed: int | None = None
    ) -> DriveReport:
        """Drive manual focus for a bounded duration in seconds."""
        args = _focus_args(direction, speed, duration)
        return await self._owner.drive(_call(self._live.focus_drive, *args))

    async def push_auto_focus_for(self, *, duration: float) -> DriveReport:
        """Hold Push Auto Focus for a bounded duration in seconds, then release."""
        return await self._owner.drive(
            _call(self._live.push_auto_focus, _number(duration, "duration"))
        )

    async def stop(self) -> AsyncAppliedOperation:
        """Submit a manual focus STOP."""
        return AsyncAppliedOperation(self._owner, await _acall(self._live.focus_stop))

    async def push_auto_focus_release(self) -> AsyncAppliedOperation:
        """Release Push AF on this camera. Await applied() to confirm button-up."""
        return AsyncAppliedOperation(
            self._owner, await _acall(self._live.push_auto_focus_release)
        )


class AsyncPresets(_View):
    """Stored camera positions."""

    async def recall(self, number: int) -> AsyncTargetedOperation:
        """Recall a zero-based preset supported by this camera."""
        return AsyncTargetedOperation(
            self._owner, await _acall(self._live.recall, _code(number, "number"))
        )


class AsyncMotion(_View):
    """Urgent control of the camera's movement axes."""

    async def stop_all(self) -> HaltReport:
        """Fence older motion and report every axis, including partial failures."""
        return _halt(json.loads(await _acall(self._live.stop_all)))


class AsyncCamera(_Session):
    """Asynchronous view. Each inquiry goes to the selected camera over the wire."""

    def __init__(self, owner: _Owner, target: Target) -> None:
        super().__init__(owner)
        self._target = target
        camera = _call(owner.native.camera, target.camera_id)
        self._power = AsyncPower(owner, camera)
        self._pan_tilt = AsyncPanTilt(owner, camera)
        self._zoom = AsyncZoom(owner, camera)
        self._focus = AsyncFocus(owner, camera)
        self._presets = AsyncPresets(owner, camera)
        self._motion = AsyncMotion(owner, camera)

    @property
    def target(self) -> Target:
        """Registered address, profile and installation for this camera."""
        return self._target

    @property
    def power(self) -> AsyncPower:
        """Read power status for this target."""
        return self._power

    @property
    def pan_tilt(self) -> AsyncPanTilt:
        """Control pan and tilt for this target."""
        return self._pan_tilt

    @property
    def zoom(self) -> AsyncZoom:
        """Control zoom for this target."""
        return self._zoom

    @property
    def focus(self) -> AsyncFocus:
        """Control focus for this target."""
        return self._focus

    @property
    def presets(self) -> AsyncPresets:
        """Recall stored positions for this target."""
        return self._presets

    @property
    def motion(self) -> AsyncMotion:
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
    ) -> AsyncConnection[Self]:
        """Plan a TCP connection to a host, optionally with an explicit port."""
        target = _target(profile, camera_id, mount)
        plan = _Connection("tcp", address, (target,), admission_capacity)
        return AsyncConnection(plan, lambda owner: cls(owner, target))

    @classmethod
    def udp(
        cls,
        address: str,
        *,
        profile: Profile,
        camera_id: int | None = None,
        mount: Mount | None = None,
        admission_capacity: int | None = None,
    ) -> AsyncConnection[Self]:
        """Plan a connection using the profile's UDP framing and default port."""
        target = _target(profile, camera_id, mount)
        plan = _Connection("udp", address, (target,), admission_capacity)
        return AsyncConnection(plan, lambda owner: cls(owner, target))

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
    ) -> AsyncConnection[Self]:
        """Plan a connection to a serial camera without resetting the bus."""
        target = _target(profile, camera_id, mount)
        plan = _Connection.serial(port, (target,), baud_rate, admission_capacity)
        return AsyncConnection(plan, lambda owner: cls(owner, target))


class AsyncSerialBus(_Session):
    """One async session for an already-addressed bus shared by camera views."""

    @classmethod
    def open(
        cls,
        port: str,
        *,
        targets: Iterable[Target],
        baud_rate: int = 9600,
        admission_capacity: int | None = None,
    ) -> AsyncConnection[Self]:
        """Validate all registrations before opening the port."""
        return AsyncConnection(
            _Connection.serial(port, targets, baud_rate, admission_capacity), cls
        )

    def camera(self, camera_id: int) -> AsyncCamera:
        """Borrow a registered address. Closing any view closes the entire bus."""
        self._owner.check()
        return AsyncCamera(self._owner, self._owner.plan.target(camera_id))
