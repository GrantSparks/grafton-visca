"""Read two independent G2 cameras on the application's asyncio loop."""

import argparse
import asyncio

from grafton_visca import AsyncCamera, Profile, ZoomPosition


async def zoom_positions(left: str, right: str) -> tuple[ZoomPosition, ZoomPosition]:
    profile = Profile.get("ptzoptics_g2")
    async with (
        AsyncCamera.tcp(left, profile=profile) as a,
        AsyncCamera.tcp(right, profile=profile) as b,
    ):
        first, second = await asyncio.gather(a.zoom.position(), b.zoom.position())
        return first, second


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("left")
    parser.add_argument("right")
    args = parser.parse_args()
    print(asyncio.run(zoom_positions(args.left, args.right)))
