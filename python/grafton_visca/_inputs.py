"""Keep Python motion inputs lossless until the native profile checks them."""


def _code(value: int, name: str) -> int:
    if type(value) is not int:
        raise TypeError(f"{name} must be an int")
    if not -(1 << 63) <= value < (1 << 63):
        raise OverflowError(f"{name} must fit a signed 64-bit integer")
    return value


def _number(value: float, name: str) -> float:
    if type(value) not in (int, float):
        raise TypeError(f"{name} must be an int or float")
    try:
        return float(value)
    except OverflowError:
        raise OverflowError(f"{name} is too large for a float") from None


def _move_args(
    pan: float, tilt: float, pan_speed: int, tilt_speed: int
) -> tuple[float, float, int, int]:
    return (
        _number(pan, "pan_degrees"),
        _number(tilt, "tilt_degrees"),
        _code(pan_speed, "pan_speed"),
        _code(tilt_speed, "tilt_speed"),
    )
