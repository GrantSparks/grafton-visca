//! Move a PTZOptics G2 using blocking operation handles. Pass the camera
//! address on the command line or set `VISCA_CAMERA_ADDR`.

#[path = "support/drive.rs"]
mod drive;
mod support;

use std::{env, time::Duration};

use grafton_visca::{
    blocking::Camera, blocking::CameraSession, command::pan_tilt, profiles::PtzOpticsG2,
    types::AffectedAxes, types::IdleWait, types::PanSpeed, types::PanTiltDirection,
    types::PanTiltSpeed, types::TiltSpeed, Error,
};

use support::finish_session;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = env::args()
        .nth(1)
        .or_else(|| env::var("VISCA_CAMERA_ADDR").ok())
        .ok_or("camera address required (argument or VISCA_CAMERA_ADDR)")?;

    let session = CameraSession::<PtzOpticsG2>::connect_tcp(&address)?;
    let camera = session.camera();
    let result = movement(camera);
    finish_session(result, session.close())?;
    Ok(())
}

fn movement(camera: &Camera<PtzOpticsG2>) -> Result<(), Error> {
    camera.pan_tilt().home()?.settled()?;

    // The owner takes the drive and its STOP together. Keep the area clear.
    let up = pan_tilt::Drive::new(
        PanTiltDirection::Up,
        PanTiltSpeed::new(PanSpeed::new(6)?, TiltSpeed::new(6)?),
    );
    let report = camera.drive_for(&up, Duration::from_millis(250))?;
    drive::inspect(report)?;

    // STOP application alone cannot establish physical rest.
    camera.motion().wait_until_idle(IdleWait::new(
        AffectedAxes::PAN_TILT,
        Duration::from_secs(30),
    ))?;
    Ok(())
}
