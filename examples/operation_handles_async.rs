//! Move a PTZOptics G2 using Tokio operation handles. Pass the camera
//! address on the command line or set `VISCA_CAMERA_ADDR`.

#[path = "support/drive.rs"]
mod drive;
mod support;

use std::{env, time::Duration};

use grafton_visca::{
    command::pan_tilt, profiles::PtzOpticsG2, r#async::Camera, r#async::CameraSession,
    runtime::TokioRuntime, types::AffectedAxes, types::IdleWait, types::PanSpeed,
    types::PanTiltDirection, types::PanTiltSpeed, types::TiltSpeed, Error,
};

use support::finish_session;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = env::args()
        .nth(1)
        .or_else(|| env::var("VISCA_CAMERA_ADDR").ok())
        .ok_or("camera address required (argument or VISCA_CAMERA_ADDR)")?;

    let runtime = TokioRuntime::from_current()?;
    let session = CameraSession::<PtzOpticsG2>::connect_tcp(&address, runtime).await?;
    let result = movement(session.camera()).await;
    finish_session(result, session.close().await)?;
    Ok(())
}

async fn movement(camera: &Camera<PtzOpticsG2>) -> Result<(), Error> {
    camera.pan_tilt().home().await?.settled().await?;

    // The owner takes the drive and its STOP together. Keep the area clear.
    let up = pan_tilt::Drive::new(
        PanTiltDirection::Up,
        PanTiltSpeed::new(PanSpeed::new(6)?, TiltSpeed::new(6)?),
    );
    let report = camera.drive_for(&up, Duration::from_millis(250)).await?;
    drive::inspect(report)?;

    // STOP application alone cannot establish physical rest.
    camera
        .motion()
        .wait_until_idle(IdleWait::new(
            AffectedAxes::PAN_TILT,
            Duration::from_secs(30),
        ))
        .await?;
    Ok(())
}
