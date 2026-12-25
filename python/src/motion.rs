//! Typed inputs and evidence shared by the Python camera facades.

use grafton_visca::{
    config::TargetRegistration,
    operation::{HaltOutcome, HaltReport},
    types::{PanSpeed, PanTiltPosition, PanTiltSpeed, TiltSpeed},
    Error, Result,
};
use serde_json::{json, Value};
use std::time::Duration;

pub fn timeout(seconds: Option<f64>) -> Result<Option<Duration>> {
    seconds
        .map(|s| {
            Duration::try_from_secs_f64(s).map_err(|_| {
                Error::invalid_parameter(
                    "timeout",
                    s.to_string(),
                    "expected finite nonnegative seconds",
                )
            })
        })
        .transpose()
}

pub fn code<T: TryFrom<i64>>(value: i64, field: &'static str) -> Result<T> {
    T::try_from(value).map_err(|_| {
        Error::invalid_parameter(
            field,
            value.to_string(),
            "value does not fit the protocol field",
        )
    })
}

pub fn speed(pan: i64, tilt: i64) -> Result<PanTiltSpeed> {
    Ok(PanTiltSpeed::new(
        PanSpeed::new(code(pan, "pan_speed")?)?,
        TiltSpeed::new(code(tilt, "tilt_speed")?)?,
    ))
}

pub fn position(
    target: &TargetRegistration,
    relative: bool,
    pan: f64,
    tilt: f64,
) -> Result<PanTiltPosition> {
    // Compare the original Python floats before an out-of-range value can
    // round onto a valid endpoint. Rust still validates the encoded request.
    let ranges = if relative {
        target.pan_tilt_offset_ranges_degrees()?
    } else {
        target.pan_tilt_position_ranges_degrees()?
    };
    for ((name, degrees), bounds) in [("pan_degrees", pan), ("tilt_degrees", tilt)]
        .into_iter()
        .zip(ranges)
    {
        let range = f64::from(*bounds.start())..=f64::from(*bounds.end());
        if !range.contains(&degrees) {
            return Err(Error::invalid_parameter(
                name,
                degrees.to_string(),
                format!("expected a finite angle within {range:?} degrees"),
            ));
        }
    }
    PanTiltPosition::from_degrees(pan as f32, tilt as f32)
}

fn axis(outcome: &HaltOutcome) -> Value {
    match outcome {
        HaltOutcome::NotRequested => json!({"status":"not_requested"}),
        HaltOutcome::Unsupported => json!({"status":"unsupported"}),
        HaltOutcome::Applied => json!({"status":"applied"}),
        HaltOutcome::Failed(error) => {
            json!({"status":"failed", "failure":crate::error::evidence(error)})
        }
        _ => json!({"status":"unknown"}),
    }
}

pub fn halt(report: &HaltReport) -> Value {
    json!({
        "pan_tilt":axis(&report.pan_tilt),
        "zoom":axis(&report.zoom),
        "focus":axis(&report.focus),
        "focus_stop":axis(report.focus_stop()),
        "push_auto_focus_release":axis(report.push_auto_focus_release()),
    })
}
