"""Zoom a G2 over TCP for 250 ms. Keep the movement area clear."""

import argparse
import asyncio

from grafton_visca import AsyncCamera, Camera, DriveReport, Profile, ZoomDirection


def zoom_in(camera: Camera) -> DriveReport:
    report = camera.zoom.drive_for(ZoomDirection.IN, duration=0.25, speed=3)
    report.raise_for_failure()
    return report


async def async_zoom_in(camera: AsyncCamera) -> DriveReport:
    report = await camera.zoom.drive_for(ZoomDirection.IN, duration=0.25, speed=3)
    report.raise_for_failure()
    return report


async def run_async(address: str, profile: Profile) -> None:
    async with AsyncCamera.tcp(address, profile=profile) as camera:
        show(await async_zoom_in(camera))


def show(report: DriveReport) -> None:
    print(f"Camera {report.target} drive {report.id} ended with {report.stop_reason}")
    print(f"Planned {report.cleanup}, confirmed={report.stop_applied}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("address")
    parser.add_argument("--asyncio", action="store_true")
    args = parser.parse_args()
    profile = Profile.get("ptzoptics_g2")
    if args.asyncio:
        asyncio.run(run_async(args.address, profile))
    else:
        with Camera.tcp(args.address, profile=profile) as camera:
            show(zoom_in(camera))
