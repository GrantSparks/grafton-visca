"""Read four fresh values from a G2 over TCP. Supply a host or host:port."""

import argparse

from grafton_visca import Camera, Profile


def main(address: str) -> None:
    profile = Profile.get("ptzoptics_g2")
    with Camera.tcp(address, profile=profile) as camera:
        print(camera.power.status().name)
        print(camera.pan_tilt.position())
        print(camera.zoom.position())
        print(camera.focus.position())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("address")
    main(parser.parse_args().address)
