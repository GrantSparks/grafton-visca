//! Select a typed drive, then give it to the normal camera facade. The Rust
//! owner alone chooses the matching STOP, checks the profile and owns expiry.

use crate::{
    error::{evidence, native},
    motion::{code, halt, speed},
};
use grafton_visca::{
    command::{focus, pan_tilt, zoom},
    operation::{DriveApplication, DriveDelivery, DriveReport},
    profiles::AnyProfile,
    request::DriveCommand,
    types::{FocusSpeed, HighResolutionZoomSpeed, PanTiltDirection, ZoomSpeed},
    Error, Result,
};
use pyo3::prelude::*;
use serde_json::json;
use std::time::Duration;

/// The same transfer covers a single observer and a session drain. Python
/// converts the whole batch before releasing any of its native reservations.
#[pyclass(module = "grafton_visca._native")]
pub struct DriveTransfer(pub Vec<DriveDelivery>);

#[pymethods]
impl DriveTransfer {
    fn reports(&self) -> PyResult<Vec<String>> {
        self.0
            .iter()
            .map(|delivery| {
                delivery
                    .report()
                    .map(report)
                    .ok_or_else(|| native(Error::OwnerTerminated))
            })
            .collect()
    }

    fn accept(&mut self, py: Python<'_>) -> PyResult<()> {
        py.check_signals()?;
        for mut delivery in self.0.drain(..) {
            let _ = delivery.take();
        }
        Ok(())
    }

    fn abandon(&mut self) {
        self.0.clear();
    }
}

fn report(value: &DriveReport) -> String {
    let (application, failure) = match &value.application {
        DriveApplication::Applied => ("applied", None),
        DriveApplication::Unconfirmed => ("unconfirmed", None),
        DriveApplication::Failed(e) => ("failed", Some(evidence(e))),
        _ => ("unknown", None),
    };
    json!({
        "id": value.id,
        "target": value.target.value(),
        "axes": value.axes,
        "duration_seconds": value.duration.as_secs_f64(),
        "cleanup": value.cleanup,
        "application": application,
        "failure": failure,
        "stop_reason": value.stop_reason,
        "replacement_unconfirmed": value.replacement_unconfirmed,
        "halt": value.halt.as_ref().map(halt),
    })
    .to_string()
}

fn duration(seconds: f64) -> PyResult<Duration> {
    // Check the supplied seconds before rounding. Values just outside the
    // bounds cannot round into an admissible duration.
    let range = DriveReport::MIN_DURATION.as_secs_f64()..=DriveReport::MAX_DURATION.as_secs_f64();
    if !range.contains(&seconds) {
        return Err(native(Error::invalid_parameter(
            "duration",
            seconds.to_string(),
            "expected finite seconds from 0.001 through 10",
        )));
    }
    Ok(Duration::from_millis((seconds * 1000.0).round() as u64))
}

pub trait Driver {
    fn drive<'py, D: DriveCommand<AnyProfile> + Send + Sync + 'static>(
        &self,
        py: Python<'py>,
        command: D,
        duration: Duration,
    ) -> PyResult<Bound<'py, PyAny>>;
}

pub fn pan_tilt<'py>(
    camera: &impl Driver,
    py: Python<'py>,
    direction: &str,
    pan: i64,
    tilt: i64,
    seconds: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let direction = match direction {
        "up" => PanTiltDirection::Up,
        "down" => PanTiltDirection::Down,
        "left" => PanTiltDirection::Left,
        "right" => PanTiltDirection::Right,
        "up_left" => PanTiltDirection::UpLeft,
        "up_right" => PanTiltDirection::UpRight,
        "down_left" => PanTiltDirection::DownLeft,
        "down_right" => PanTiltDirection::DownRight,
        _ => {
            return Err(native(Error::invalid_parameter(
                "direction",
                direction.to_owned(),
                "expected a pan/tilt direction",
            )))
        }
    };
    let command = pan_tilt::Drive::new(direction, speed(pan, tilt).map_err(native)?);
    camera.drive(py, command, duration(seconds)?)
}

pub fn zoom<'py>(
    camera: &impl Driver,
    py: Python<'py>,
    tele: bool,
    speed: Option<i64>,
    high_resolution: bool,
    seconds: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let duration = duration(seconds)?;
    if high_resolution {
        let speed = speed.ok_or_else(|| {
            native(Error::invalid_parameter(
                "speed",
                "None",
                "high-resolution zoom requires an exact speed",
            ))
        })?;
        let speed = code(speed, "speed")
            .and_then(HighResolutionZoomSpeed::new)
            .map_err(native)?;
        if tele {
            camera.drive(py, zoom::TeleHighResolution::new(speed), duration)
        } else {
            camera.drive(py, zoom::WideHighResolution::new(speed), duration)
        }
    } else {
        match (tele, lens_speed(speed, ZoomSpeed::new).map_err(native)?) {
            (true, None) => camera.drive(py, zoom::Tele, duration),
            (false, None) => camera.drive(py, zoom::Wide, duration),
            (true, Some(s)) => camera.drive(py, zoom::TeleVariable::new(s), duration),
            (false, Some(s)) => camera.drive(py, zoom::WideVariable::new(s), duration),
        }
    }
}

fn lens_speed<T>(speed: Option<i64>, validate: fn(u8) -> Result<T>) -> Result<Option<T>> {
    speed
        .map(|s| code(s, "speed").and_then(validate))
        .transpose()
}

pub fn focus<'py>(
    camera: &impl Driver,
    py: Python<'py>,
    near: bool,
    speed: Option<i64>,
    seconds: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let duration = duration(seconds)?;
    match (near, lens_speed(speed, FocusSpeed::new).map_err(native)?) {
        (true, None) => camera.drive(py, focus::Near, duration),
        (false, None) => camera.drive(py, focus::Far, duration),
        (true, Some(s)) => camera.drive(py, focus::NearVariable::new(s), duration),
        (false, Some(s)) => camera.drive(py, focus::FarVariable::new(s), duration),
    }
}

pub fn push_auto_focus<'py>(
    camera: &impl Driver,
    py: Python<'py>,
    seconds: f64,
) -> PyResult<Bound<'py, PyAny>> {
    camera.drive(py, focus::PushAutoFocusPress, duration(seconds)?)
}
