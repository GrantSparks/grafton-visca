//! Read power and zoom from a PTZOptics G2 over TCP.
//! Pass `--move` to drive the zoom briefly and then stop it.

#[path = "support/drive.rs"]
mod drive;
mod support;

use std::{env, io, time::Duration};

use grafton_visca::{
    blocking::CameraSession, command::zoom, profiles::PtzOpticsG2, types::AffectedAxes,
    types::IdleWait, Error,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (address, move_camera) = arguments()?;
    let session = CameraSession::<PtzOpticsG2>::connect_tcp(&address)?;

    let result = (|| {
        let camera = session.camera();
        let power = camera.power().status()?;
        let zoom = camera.zoom().position()?;
        println!("Power: {power:?}");
        println!("Zoom position: 0x{:04X}", zoom.value());

        if move_camera {
            let report = camera.drive_for(&zoom::Tele, Duration::from_millis(250))?;
            drive::inspect(report)?;
            camera
                .motion()
                .wait_until_idle(IdleWait::new(AffectedAxes::ZOOM, Duration::from_secs(2)))?;
        }
        Ok::<(), Error>(())
    })();

    support::finish_session(result, session.close())?;
    Ok(())
}

fn arguments() -> Result<(String, bool), io::Error> {
    let mut address = None;
    let mut move_camera = false;
    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--move" => move_camera = true,
            "-h" | "--help" => {
                return Err(io::Error::other(
                    "usage: cargo run --example quickstart -- [address] [--move]",
                ));
            }
            _ if argument.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option `{argument}`"),
                ));
            }
            _ if address.is_none() => address = Some(argument),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "only one address is accepted",
                ));
            }
        }
    }
    Ok((
        address
            .or_else(|| env::var("VISCA_CAMERA_ADDR").ok())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "pass a camera address or set VISCA_CAMERA_ADDR",
                )
            })?,
        move_camera,
    ))
}
