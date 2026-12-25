"""Protocol failures keep their Rust classification and recovery advice."""

import json
from collections.abc import Callable
from dataclasses import dataclass
from enum import StrEnum
from typing import Any, ParamSpec, Self, TypeVar

from . import _native
from ._values import Axes


class ErrorKind(StrEnum):
    """Classification of the underlying camera, transport or session error."""

    TIMEOUT = "timeout"
    CANCELLED = "cancelled"
    UNCONFIRMED = "unconfirmed"
    BUFFER_FULL = "buffer_full"
    TRANSPORT = "transport"
    NOT_EXECUTABLE = "not_executable"
    IO_CLOSED = "io_closed"
    IO_REFUSED = "io_refused"
    PROTOCOL = "protocol"
    UNSUPPORTED = "unsupported"
    INVALID_PARAMETER = "invalid_parameter"
    BUSY = "busy"
    OTHER = "other"


class FailureStage(StrEnum):
    """Stage of the request that produced the failure, when known."""

    PRE_ADMISSION = "pre_admission"
    OBSERVATION = "observation"
    TERMINAL = "terminal"
    CANCELLATION_ATTEMPT = "cancellation_attempt"
    SESSION = "session"


class Certainty(StrEnum):
    """Evidence about whether an operation can have had an effect."""

    NOT_ACCEPTED = "not_accepted"
    STILL_LIVE = "still_live"
    FAILED_CONCLUSIVELY = "failed_conclusively"
    UNCONFIRMED = "unconfirmed"


class Recovery(StrEnum):
    """Rust recovery advice. Only RESUBMIT permits repeating a request."""

    RESUBMIT = "resubmit"
    WAIT_AGAIN = "wait_again"
    RECONCILE = "reconcile"
    REOPEN_SESSION = "reopen_session"
    ABANDON = "abandon"


@dataclass(frozen=True, slots=True)
class Failure:
    """Evidence for one failure. Any recommended backoff is in seconds."""

    message: str
    kind: ErrorKind
    recovery: Recovery
    stage: FailureStage | None = None
    certainty: Certainty | None = None
    retry_after_seconds: float | None = None
    capacity: int | None = None
    operation_id: int | None = None
    axes: Axes | None = None
    cause: "Failure | None" = None


class ViscaError(Exception):
    """Camera or transport error with the evidence available to the Rust owner."""

    def __init__(self, failure: Failure) -> None:
        super().__init__(failure.message)
        self.failure: Failure = failure
        self.kind: ErrorKind = failure.kind
        self.stage: FailureStage | None = failure.stage
        self.certainty: Certainty | None = failure.certainty
        self.recovery: Recovery = failure.recovery
        self.retry_after_seconds: float | None = failure.retry_after_seconds
        self.operation_id: int | None = failure.operation_id
        self.axes: Axes | None = failure.axes

    def __reduce__(self) -> tuple[type[Self], tuple[Failure], dict[str, object]]:
        # Exception.args holds the readable message. Reconstruct from the
        # typed payload and retain instance state, including user notes.
        return type(self), (self.failure,), self.__dict__


class SessionClosed(ViscaError):
    """The session has begun closing. All views share this boundary."""


class QueueFull(ViscaError):
    """A bounded owner queue is full. Check failure.capacity."""


class ObservationTimeout(ViscaError):
    """The caller's observation expired. Wait again on the same receipt."""


class Superseded(ViscaError):
    """An overlapping move or STOP prevented attribution to this operation."""


class CancellationNotSupported(ViscaError):
    """The camera cannot cancel this transmission. The operation remains live."""


class OperationCancelled(ViscaError):
    """The camera or owner confirmed cancellation of this command."""


class SettlementObservationFailed(ViscaError):
    """Application succeeded but an inquiry for settlement evidence failed."""


def _failure(data: dict[str, Any]) -> Failure:
    context = data["context"]
    recovery = data["recovery"]
    delay = None
    if isinstance(recovery, dict):
        after = recovery["resubmit"]["after"]
        delay = after["secs"] + after["nanos"] / 1_000_000_000
        recovery = "resubmit"
    return Failure(
        message=data["message"],
        kind=ErrorKind(data["kind"]),
        recovery=Recovery(recovery),
        stage=FailureStage(context["stage"]) if context else None,
        certainty=Certainty(context["certainty"]) if context else None,
        retry_after_seconds=delay,
        capacity=data.get("capacity"),
        operation_id=data.get("operation_id"),
        axes=Axes(data["axes"]) if data.get("axes") else None,
        cause=_failure(data["cause"]) if data.get("cause") else None,
    )


def _translate(exc: _native.NativeError) -> ViscaError:
    data = json.loads(str(exc))
    error_type = {
        "closed": SessionClosed,
        "queue_full": QueueFull,
        "observation_timeout": ObservationTimeout,
        "cancel_unsupported": CancellationNotSupported,
        "cancelled": OperationCancelled,
        "superseded": Superseded,
        "settlement_failed": SettlementObservationFailed,
    }.get(data.get("reason"), ViscaError)
    return error_type(_failure(data))


_P = ParamSpec("_P")
_T = TypeVar("_T")


def _call(fn: Callable[_P, _T], /, *args: _P.args, **kwargs: _P.kwargs) -> _T:
    try:
        return fn(*args, **kwargs)
    except _native.NativeError as exc:
        raise _translate(exc) from None
