//! Typed inputs and evidence shared by the Python camera facades.

use grafton_visca::{
    operation::{HaltOutcome, HaltReport},
    types::{PanSpeed, PanTiltSpeed, TiltSpeed},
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
    })
}
