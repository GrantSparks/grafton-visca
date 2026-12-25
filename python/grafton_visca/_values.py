"""Immutable values returned by live camera inquiries."""

from dataclasses import dataclass
from enum import FlagBoundary, IntEnum, IntFlag


class Axes(IntFlag, boundary=FlagBoundary.STRICT):
    """Mechanisms in a Rust AffectedAxes set. Pan and tilt travel together."""

    PAN_TILT = 1
    ZOOM = 2
    FOCUS = 4
    IRIS = 8
    ND_FILTER = 16


class PowerStatus(IntEnum):
    """Power inquiry response, including a camera-reported circuit fault."""

    ON = 0x02
    STANDBY = 0x03
    CIRCUIT_ERROR = 0x04


@dataclass(frozen=True, slots=True)
class PanTiltPosition:
    """Position in degrees. Positive pan is right and positive tilt is up."""

    pan_degrees: float
    tilt_degrees: float


@dataclass(frozen=True, slots=True)
class ZoomPosition:
    """Exact zoom register code. See the profile for optical and digital ranges."""

    code: int


@dataclass(frozen=True, slots=True)
class FocusPosition:
    """Exact focus register code. The physical direction can be unknown."""

    code: int
