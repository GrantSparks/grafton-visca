"""Connection plans shared by the native blocking and asyncio facades."""

from collections.abc import Iterable
from dataclasses import dataclass

from ._errors import ErrorKind, Failure, Recovery, SessionClosed
from ._profiles import Mount, Profile


@dataclass(frozen=True, slots=True)
class Target:
    """One already-addressed camera on a serial bus, with an optional installation."""

    camera_id: int
    profile: Profile
    mount: Mount | None = None

    def __post_init__(self) -> None:
        if type(self.camera_id) is not int:
            raise TypeError("camera_id must be an integer")
        if self.mount is not None and not isinstance(self.mount, Mount):
            raise TypeError("mount must be a Mount")
        registered = Profile.get(self.profile.id)
        if self.profile != registered:
            raise ValueError("Use the registered camera profile")
        # Equality omits the full facts mapping. Expose only the immutable
        # facts resolved by the same registry the native session uses.
        object.__setattr__(self, "profile", registered)


def _target(profile: Profile, camera_id: int | None, mount: Mount | None) -> Target:
    return Target(
        profile.default_camera_id if camera_id is None else camera_id, profile, mount
    )


@dataclass(frozen=True, slots=True)
class _Connection:
    transport: str
    endpoint: str
    targets: tuple[Target, ...]
    capacity: int | None
    baud_rate: int = 9600

    @classmethod
    def serial(
        cls, port: str, targets: Iterable[Target], baud_rate: int, capacity: int | None
    ) -> "_Connection":
        return cls("serial", port, tuple(targets), capacity, baud_rate)

    def registrations(self) -> list[tuple[int, str, str | None]]:
        # Preserve duplicates. Rust validates the entire bus before opening it.
        return [(t.camera_id, t.profile.id, t.mount) for t in self.targets]

    def target(self, camera_id: int) -> Target:
        if type(camera_id) is not int:
            raise TypeError("camera_id must be an integer")
        for target in self.targets:
            if target.camera_id == camera_id:
                return target
        raise KeyError(f"Camera {camera_id} was not registered on this bus")


def _closed() -> SessionClosed:
    return SessionClosed(
        Failure("Camera session is closed", ErrorKind.IO_CLOSED, Recovery.ABANDON)
    )


def _note_close_error(body: BaseException, close: BaseException) -> None:
    body.add_note(
        f"VISCA session teardown also failed ({type(close).__name__}): {close}"
    )
