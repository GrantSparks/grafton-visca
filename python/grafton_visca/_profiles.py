"""Offline discovery backed by the compiled Rust profile registry."""

import json
from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import StrEnum
from types import MappingProxyType
from typing import Any, Generic, TypeAlias, TypeVar

from . import _native
from ._errors import _call
from ._values import Axes

_N = TypeVar("_N", int, float)
Fact: TypeAlias = (
    str | int | float | bool | None | tuple["Fact", ...] | Mapping[str, "Fact"]
)


@dataclass(frozen=True, slots=True)
class RustBuild:
    """Library version, repository commit and compiler used to build the wheel."""

    version: str
    revision: str
    compiler: str


RUST_BUILD = RustBuild(
    _native.RUST_VERSION, _native.RUST_REVISION, _native.RUST_COMPILER
)


class Mount(StrEnum):
    """The installation setting already selected on the camera."""

    DESKTOP = "desktop"
    CEILING = "ceiling"


class Framing(StrEnum):
    """Wire envelope selected automatically by the Rust profile."""

    RAW_VISCA = "raw_visca"
    SONY_ENCAPSULATED = "sony_encapsulated"


class FocusNearEnd(StrEnum):
    """Which endpoint of the code range indicates near focus, if known."""

    UNKNOWN = "unknown"
    MINIMUM = "minimum"
    MAXIMUM = "maximum"


@dataclass(frozen=True, slots=True)
class Range(Generic[_N]):
    """Inclusive bounds in the unit named by the containing field."""

    min: _N
    max: _N


@dataclass(frozen=True, slots=True)
class Transports:
    """Default network ports. None means that transport is unavailable."""

    tcp_port: int | None
    udp_port: int | None
    serial: bool


@dataclass(frozen=True, slots=True)
class TiltLimits:
    """One registration's vertical range. Fixed installations have no mount."""

    mount: Mount | None
    codes: Range[int]
    degrees: Range[float]


@dataclass(frozen=True, slots=True)
class PanTiltLimits:
    """Register and nominal physical bounds. Geometry may be unavailable."""

    pan_speed: Range[int]
    tilt_speed: Range[int]
    pan_codes: Range[int] | None
    pan_degrees: Range[float] | None
    tilt: tuple[TiltLimits, ...]

    def tilt_for(self, mount: Mount | None = None) -> TiltLimits | None:
        """Return the default installation or an explicitly selected mount."""
        if mount is None:
            return self.tilt[0] if self.tilt else None
        for limits in self.tilt:
            if limits.mount is mount:
                return limits
        raise ValueError(f"No tilt limits for mount {mount!r}")


@dataclass(frozen=True, slots=True)
class ZoomLimits:
    """Optical and optional digital register codes and exact drive speed codes."""

    optical_codes: Range[int]
    digital_codes: Range[int] | None
    speed: Range[int]
    high_resolution_speed: Range[int] | None
    direct: bool
    variable: bool
    optical_ratio: float | None


@dataclass(frozen=True, slots=True)
class FocusLimits:
    """Lens-specific register and drive speed codes, with physical orientation."""

    position_codes: Range[int]
    speed: Range[int]
    near_end: FocusNearEnd
    auto_focus: bool


@dataclass(frozen=True, slots=True)
class PresetLimits:
    """Highest recall number, axes affected and optional recall speed codes."""

    highest: int
    recall_axes: Axes
    recall_speed: Range[int] | None


@dataclass(frozen=True, slots=True)
class Profile:
    """Immutable registry entry. None represents an absent or unknown fact.

    The complete Rust specification is available in facts. It includes exact
    encoding choices, domain gaps and optional capabilities outside the Python
    controls. The connection always resolves id against the same Rust registry.
    """

    id: str
    model_name: str
    vendor: str
    description: str
    default_camera_id: int
    transports: Transports
    framing: Framing
    typed_controls: frozenset[str]
    inquiries: bool
    position_inquiries: Axes | None
    settlement_axes: Axes | None
    supports_command_cancel: bool
    pan_tilt: PanTiltLimits | None
    zoom: ZoomLimits | None
    focus: FocusLimits | None
    presets: PresetLimits | None
    facts: Mapping[str, Fact] = field(repr=False, compare=False)

    @staticmethod
    def all() -> tuple["Profile", ...]:
        """Return every built-in profile in Rust registry order, without I/O."""
        return _PROFILES

    @staticmethod
    def get(profile_id: str) -> "Profile":
        """Look up an exact Rust ProfileId. Unknown identifiers raise ValueError."""
        try:
            return _BY_ID[profile_id]
        except KeyError:
            raise ValueError(f"Unknown VISCA profile {profile_id!r}") from None

    @staticmethod
    def control_names() -> frozenset[str]:
        """Return the complete vocabulary of optional Rust typed controls."""
        return _CONTROLS

    def supports(self, control: str) -> bool:
        """Check a typed capability. Unknown control names raise ValueError."""
        if control not in _CONTROLS:
            raise ValueError(f"Unknown VISCA control {control!r}")
        return control in self.typed_controls


def _freeze(value: Any) -> Fact:
    if isinstance(value, dict):
        return _facts(value)
    if isinstance(value, list):
        return tuple(_freeze(item) for item in value)
    if isinstance(value, (str, int, float)) or value is None:
        return value
    raise TypeError(f"Unexpected registry value {value!r}")


def _facts(data: dict[str, Any]) -> Mapping[str, Fact]:
    return MappingProxyType({key: _freeze(value) for key, value in data.items()})


def _degrees(bounds: dict[str, float]) -> Range[float]:
    return Range(bounds["start"], bounds["end"])


def _codes(bounds: dict[str, int]) -> Range[int]:
    return Range(bounds["min"], bounds["max"])


def _profile(row: dict[str, Any]) -> Profile:
    spec = row["spec"]
    caps = spec["capabilities"]
    pt = caps["pan_tilt"]
    zoom = caps["zoom"]
    focus = caps["focus"]
    presets = caps["presets"]
    pan_tilt = None
    if pt is not None:
        geometry = pt["geometry"]
        pan_tilt = PanTiltLimits(
            _codes(pt["pan_speed"]),
            _codes(pt["tilt_speed"]),
            _codes(geometry["pan_range"]) if geometry else None,
            _degrees(row["pan_degrees"]) if geometry else None,
            tuple(
                TiltLimits(
                    Mount(item["mount"]) if item["mount"] else None,
                    _codes(item["codes"]),
                    _degrees(item["degrees"]),
                )
                for item in row["tilt"]
                if item["codes"] is not None
            ),
        )
    return Profile(
        id=row["id"],
        model_name=caps["model_name"],
        vendor=row["vendor"],
        description=row["description"],
        default_camera_id=caps["default_camera_id"],
        transports=Transports(**spec["transports"]),
        framing=Framing(spec["envelope"]),
        typed_controls=frozenset(caps["typed_support"]),
        inquiries=caps["inquiries"],
        position_inquiries=Axes(spec["position_inquiries"])
        if spec["position_inquiries"]
        else None,
        settlement_axes=Axes(row["settlement_axes"])
        if row["settlement_axes"]
        else None,
        supports_command_cancel=spec["supports_command_cancel"],
        pan_tilt=pan_tilt,
        zoom=ZoomLimits(
            _codes(row["optical_codes"]),
            _codes(row["digital_codes"]) if row["digital_codes"] else None,
            _codes(zoom["speed"]),
            _codes(row["high_resolution_speed"])
            if row["high_resolution_speed"]
            else None,
            zoom["direct"],
            zoom["variable"],
            zoom["optical_ratio"],
        )
        if zoom
        else None,
        focus=FocusLimits(
            _codes(focus["range"]),
            _codes(focus["speed"]),
            FocusNearEnd(focus["near_end"]),
            focus["auto_focus"],
        )
        if focus
        else None,
        presets=PresetLimits(
            presets["highest"],
            Axes(presets["recall_axes"]),
            _codes(presets["recall_speed_range"])
            if presets["recall_speed_range"]
            else None,
        )
        if presets
        else None,
        facts=_facts(spec),
    )


def _registry() -> tuple[tuple[Profile, ...], frozenset[str]]:
    registry = json.loads(_call(_native.registry))
    return tuple(_profile(row) for row in registry["profiles"]), frozenset(
        registry["controls"]
    )


_PROFILES, _CONTROLS = _registry()
_BY_ID = {profile.id: profile for profile in _PROFILES}
