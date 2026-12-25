"""Bounded movement and evidence for its separately observed STOP."""

import json
from dataclasses import dataclass
from enum import StrEnum
from threading import Lock
from typing import Self

from . import _native
from ._errors import Failure, _failure
from ._inputs import _code, _number
from ._motion import HaltReport, HaltStatus, _halt
from ._values import Axes


class ZoomDirection(StrEnum):
    """Optical direction of a zoom drive."""

    IN = "in"
    OUT = "out"


class FocusDirection(StrEnum):
    """Focus toward nearer or more distant subjects."""

    NEAR = "near"
    FAR = "far"


class PanTiltDirection(StrEnum):
    """Direction of a continuous pan/tilt drive."""

    UP = "up"
    DOWN = "down"
    LEFT = "left"
    RIGHT = "right"
    UP_LEFT = "up_left"
    UP_RIGHT = "up_right"
    DOWN_LEFT = "down_left"
    DOWN_RIGHT = "down_right"


class DriveCleanup(StrEnum):
    """Planned cleanup. Only the halt outcome shows whether it applied."""

    PAN_TILT_STOP = "pan_tilt_stop"
    ZOOM_STOP = "zoom_stop"
    ZOOM_HIGH_RESOLUTION_STOP = "zoom_high_resolution_stop"
    FOCUS_STOP = "focus_stop"
    PUSH_AUTO_FOCUS_RELEASE = "push_auto_focus_release"


class DriveApplication(StrEnum):
    """Application of the drive itself, independent of STOP."""

    APPLIED = "applied"
    UNCONFIRMED = "unconfirmed"
    FAILED = "failed"
    UNKNOWN = "unknown"


class DriveStopReason(StrEnum):
    """Why the owner began cleanup or retired its obligation."""

    EXPIRED = "expired"
    DRIVE_FAILED = "drive_failed"
    ABANDONED = "abandoned"
    SHUTDOWN = "shutdown"
    SUPERSEDED = "superseded"
    NOT_STARTED = "not_started"


@dataclass(frozen=True, slots=True)
class DriveReport:
    """Evidence for one drive. An applied STOP cannot prove physical rest."""

    id: int
    target: int
    axes: Axes
    duration_seconds: float
    cleanup: DriveCleanup
    application: DriveApplication
    failure: Failure | None
    stop_reason: DriveStopReason
    replacement_unconfirmed: bool
    halt: HaltReport | None

    @property
    def stop_applied(self) -> bool:
        """Whether the camera confirmed the matching STOP or button release."""
        if self.halt is None:
            return False
        outcome = {
            DriveCleanup.PAN_TILT_STOP: self.halt.pan_tilt,
            DriveCleanup.ZOOM_STOP: self.halt.zoom,
            DriveCleanup.ZOOM_HIGH_RESOLUTION_STOP: self.halt.zoom,
            DriveCleanup.FOCUS_STOP: self.halt.focus_stop,
            DriveCleanup.PUSH_AUTO_FOCUS_RELEASE: self.halt.push_auto_focus_release,
        }[self.cleanup]
        return outcome.status is HaltStatus.APPLIED

    def raise_for_failure(self) -> None:
        """Require confirmed drive and STOP with no unresolved replacement."""
        if (
            self.application is not DriveApplication.APPLIED
            or self.replacement_unconfirmed
            or not self.stop_applied
        ):
            raise DriveError(self)


class DriveError(Exception):
    """Incomplete drive or cleanup evidence. Inspect the complete report."""

    def __init__(self, report: DriveReport) -> None:
        self.report = report
        super().__init__(
            f"Drive {report.id} on camera {report.target} ({report.axes.name}) "
            f"ended with {report.stop_reason}, application={report.application}, "
            f"cleanup={report.cleanup}, STOP applied={report.stop_applied}, "
            f"replacement unconfirmed={report.replacement_unconfirmed}"
        )

    def __reduce__(self) -> tuple[type[Self], tuple[DriveReport], dict[str, object]]:
        return type(self), (self.report,), self.__dict__


def _report(raw: str) -> DriveReport:
    data = json.loads(raw)
    return DriveReport(
        id=data["id"],
        target=data["target"],
        axes=Axes(data["axes"]),
        duration_seconds=data["duration_seconds"],
        cleanup=DriveCleanup(data["cleanup"]),
        application=DriveApplication(data["application"]),
        failure=_failure(data["failure"]) if data["failure"] else None,
        stop_reason=DriveStopReason(data["stop_reason"]),
        replacement_unconfirmed=data["replacement_unconfirmed"],
        halt=_halt(data["halt"]) if data["halt"] else None,
    )


def _receive(transfer: _native.DriveTransfer) -> tuple[DriveReport, ...]:
    # A future or traceback can keep the native object alive after a failed
    # handoff. Explicitly return every unacknowledged slot before close.
    try:
        reports = tuple(map(_report, transfer.reports()))
        transfer.accept()
        return reports
    except BaseException:
        transfer.abandon()
        raise


def _receive_one(transfer: _native.DriveTransfer) -> DriveReport:
    (report,) = _receive(transfer)
    return report


class _Reports:
    """The native queue is the only live store. Cache one final snapshot on close."""

    def __init__(self, native: _native.Session | _native.AsyncSession) -> None:
        self._native = native
        self._lock = Lock()
        self._closed: tuple[DriveReport, ...] | None = None

    def take(self) -> tuple[DriveReport, ...]:
        with self._lock:
            if self._closed is None:
                return _receive(self._native.claim_drive_reports())
            reports, self._closed = self._closed, ()
            return reports

    def check_close(self, failure: BaseException | None) -> None:
        # Keep reports readable even after an exceptional close. A confirmed
        # replacement or an unsent drive has no outstanding STOP to confirm.
        errors = [failure] if failure is not None else []
        with self._lock:
            self._closed = _receive(self._native.claim_drive_reports())
            for report in self._closed:
                if report.replacement_unconfirmed or (
                    report.stop_reason
                    not in (DriveStopReason.SUPERSEDED, DriveStopReason.NOT_STARTED)
                    and not report.stop_applied
                ):
                    errors.append(DriveError(report))
        if len(errors) == 1:
            raise errors[0]
        if errors:
            raise BaseExceptionGroup("VISCA session cleanup failed", errors)


def _pan_tilt_args(
    direction: PanTiltDirection, pan_speed: int, tilt_speed: int, duration: float
) -> tuple[str, int, int, float]:
    if not isinstance(direction, PanTiltDirection):
        raise TypeError("direction must be a PanTiltDirection")
    return (
        direction.value,
        _code(pan_speed, "pan_speed"),
        _code(tilt_speed, "tilt_speed"),
        _number(duration, "duration"),
    )


def _zoom_args(
    direction: ZoomDirection, speed: int | None, high_resolution: bool, duration: float
) -> tuple[bool, int | None, bool, float]:
    if not isinstance(direction, ZoomDirection):
        raise TypeError("direction must be a ZoomDirection")
    return (
        direction is ZoomDirection.IN,
        _code(speed, "speed") if speed is not None else None,
        high_resolution,
        _number(duration, "duration"),
    )


def _focus_args(
    direction: FocusDirection, speed: int | None, duration: float
) -> tuple[bool, int | None, float]:
    if not isinstance(direction, FocusDirection):
        raise TypeError("direction must be a FocusDirection")
    return (
        direction is FocusDirection.NEAR,
        _code(speed, "speed") if speed is not None else None,
        _number(duration, "duration"),
    )
