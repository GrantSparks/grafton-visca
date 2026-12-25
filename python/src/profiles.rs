//! One read-only projection of the Rust registry. No camera is opened here.

use grafton_visca::{
    capabilities::TypedSupportSurface,
    config::{MountPosition, TargetRegistration},
    profiles::ProfileId,
    types::HighResolutionZoomSpeed,
    Result,
};
use pyo3::prelude::*;
use serde_json::{json, Value};

fn row(id: ProfileId) -> Result<Value> {
    let spec = id.spec()?;
    let caps = spec.capabilities();
    let target = TargetRegistration::new(caps.default_camera_id, spec.clone());
    let geometry = caps
        .pan_tilt
        .as_ref()
        .and_then(|pan_tilt| pan_tilt.geometry);
    let mut installations = vec![target.clone()];
    if target.mount().is_some() {
        installations.push(target.with_mount(MountPosition::Ceiling)?);
    }
    let tilt: Vec<_> = installations
        .iter()
        .map(|target| {
            json!({
                "mount": target.mount(),
                "codes": target.tilt_range(),
                "degrees": target.tilt_range_degrees(),
            })
        })
        .collect();
    Ok(json!({
        "id": id.as_str(),
        "vendor": id.vendor(),
        "description": id.description(),
        "spec": spec,
        "optical_codes": caps.zoom.as_ref().map(|zoom| zoom.optical_range()),
        "digital_codes": caps.zoom.as_ref().and_then(|zoom| zoom.digital_range()),
        "high_resolution_speed": caps.supports(TypedSupportSurface::HighResolutionZoom).then(|| json!({
            "min": HighResolutionZoomSpeed::MIN.value(),
            "max": HighResolutionZoomSpeed::MAX.value(),
        })),
        "pan_degrees": geometry.map(|g| g.pan_range_degrees()),
        "tilt": tilt,
        "settlement_axes": spec.settlement_axes(),
    }))
}

#[pyfunction]
pub fn registry() -> PyResult<String> {
    let profiles = ProfileId::all()
        .iter()
        .copied()
        .map(row)
        .collect::<Result<Vec<_>>>()
        .map_err(crate::error::native)?;
    Ok(json!({"profiles": profiles, "controls": &TypedSupportSurface::ALL[..]}).to_string())
}
