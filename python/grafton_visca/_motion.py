"""Motion evidence, separate from admission and camera acknowledgement."""

import json
from dataclasses import dataclass
from enum import StrEnum
from typing import Any, TypeAlias

from ._errors import Failure, _failure
from ._values import Axes


class CancellationOutcome(StrEnum):
    """Result of the original operation's one protocol cancellation intent."""

    CANCELLED = "cancelled"
    COMPLETED = "completed"


@dataclass(frozen=True, slots=True)
class MovementTolerance:
    """Maximum stable deltas in raw VISCA units for the selected axes."""

    pan_tilt: int
    zoom: int
    focus: int
    iris: int
    nd_filter: int


@dataclass(frozen=True, slots=True)
class ProfileCompletion:
    """This profile declares command completion sufficient for settlement."""

    axes: Axes


@dataclass(frozen=True, slots=True)
class ObservedStable:
    """Stable samples over a minimum interval. Arrival remains unverified."""

    axes: Axes
    window_seconds: float
    tolerance: MovementTolerance


Settlement: TypeAlias = ProfileCompletion | ObservedStable


def _settlement(raw: str) -> Settlement:
    result = json.loads(raw)
    if "profile_completion" in result:
        return ProfileCompletion(Axes(result["profile_completion"]["axes"]))
    evidence = result["observed_stable"]
    window = evidence["window"]
    return ObservedStable(
        Axes(evidence["axes"]),
        window["secs"] + window["nanos"] / 1_000_000_000,
        MovementTolerance(**evidence["tolerance"]),
    )


class HaltStatus(StrEnum):
    """Independent status of one STOP or button release."""

    APPLIED = "applied"
    UNSUPPORTED = "unsupported"
    FAILED = "failed"
    NOT_REQUESTED = "not_requested"
    UNKNOWN = "unknown"


@dataclass(frozen=True, slots=True)
class HaltOutcome:
    """One axis's protocol outcome and any available failure evidence."""

    status: HaltStatus
    failure: Failure | None


@dataclass(frozen=True, slots=True)
class HaltReport:
    """All three axis outcomes. Even an applied STOP cannot prove physical rest."""

    pan_tilt: HaltOutcome
    zoom: HaltOutcome
    focus: HaltOutcome


def _halt(data: dict[str, Any]) -> HaltReport:
    def outcome(key: str) -> HaltOutcome:
        axis = data[key]
        failure = axis.get("failure")
        return HaltOutcome(
            HaltStatus(axis["status"]), _failure(failure) if failure else None
        )

    return HaltReport(outcome("pan_tilt"), outcome("zoom"), outcome("focus"))
