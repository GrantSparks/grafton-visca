"""Home a G2 over TCP. Clear the entire movement area before running."""

import argparse

from grafton_visca import Camera, ObservationTimeout, Profile, Settlement


def home(camera: Camera) -> Settlement:
    move = camera.pan_tilt.home()
    move.applied(timeout=2.0)
    try:
        return move.settled(timeout=1.0)
    except ObservationTimeout:
        return move.settled(timeout=5.0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("address")
    main_args = parser.parse_args()
    with Camera.tcp(main_args.address, profile=Profile.get("ptzoptics_g2")) as camera:
        print(home(camera))
