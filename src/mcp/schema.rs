//! Wire shapes and profile-dependent value domains.

use super::catalog::{Kind, Row};
use crate::{
    capabilities::{CapabilityDomain, CapabilityRange, PanTiltWireCodec, TypedSupportSurface},
    TargetRegistration,
};
use schemars::{generate::SchemaSettings, JsonSchema};
use serde::Serialize;
use serde_json::{json, Value};

pub(super) fn shape<T: JsonSchema>() -> Value {
    let generator = SchemaSettings::draft2020_12()
        .with(|s| s.inline_subschemas = true)
        .into_generator();
    let mut shape = json!(generator.into_root_schema_for::<T>());
    if let Some(object) = shape.as_object_mut() {
        for key in ["$schema", "title", "description"] {
            object.remove(key);
        }
    }
    shape
}

pub(super) fn integer(min: impl Serialize, max: impl Serialize) -> Value {
    json!({"type":"integer", "minimum":min, "maximum":max})
}

fn range<T: Copy + Serialize>(bounds: CapabilityRange<T>) -> Value {
    integer(bounds.min(), bounds.max())
}

fn domain<T: Copy + PartialOrd + Serialize>(bounds: &CapabilityDomain<T>) -> Value {
    let mut shape = integer(bounds.min(), bounds.max());
    if !bounds.gaps().is_empty() {
        shape["not"] = json!({"enum":bounds.gaps()});
    }
    shape
}

fn choices(values: impl Serialize) -> Value {
    // Checked extension variants can serialize as tagged objects alongside
    // ordinary snake_case names. The enum itself constrains mixed values.
    let mut shape = json!({"enum":values});
    if shape["enum"]
        .as_array()
        .is_some_and(|v| v.iter().all(Value::is_string))
    {
        shape["type"] = json!("string");
    }
    shape
}

fn degrees(bounds: std::ops::RangeInclusive<f32>, relative: bool) -> Value {
    let (min, max) = bounds.into_inner();
    let (min, max) = if relative {
        (min - max, max - min)
    } else {
        (min, max)
    };
    json!({"type":"number","minimum":min,"maximum":max,"description":"degrees"})
}

fn speed(exact: Value) -> Value {
    json!({"oneOf":[
        {"type":"object","properties":{"level": shape::<crate::types::SpeedLevel>()},
            "required":["level"],"additionalProperties":false},
        {"type":"object","properties":{"exact":exact},"required":["exact"],"additionalProperties":false}
    ]})
}

fn pan_tilt_speed(caps: &crate::capabilities::PanTiltCaps, position: bool) -> Value {
    let mut pair = json!({"type":"object","properties":{
        "pan":range(caps.pan_speed), "tilt":range(caps.tilt_speed)
    },"required":["pan","tilt"],"additionalProperties":false});
    if position
        && caps
            .geometry
            .is_some_and(|g| g.coordinates.wire_codec() == PanTiltWireCodec::SonyBrc300)
    {
        // This position codec has one field, so the two codes must agree.
        let min = caps.pan_speed.min().max(caps.tilt_speed.min());
        let max = caps.pan_speed.max().min(caps.tilt_speed.max());
        pair["enum"] = (min..=max).map(|v| json!({"pan":v, "tilt":v})).collect();
    }
    speed(pair)
}

/// Constrain a checked union type with the selected target's actual domains.
/// The request constructor and owner remain authoritative at execution.
pub(super) fn narrow(reg: &TargetRegistration, row: &Row, key: &str, mut shape: Value) -> Value {
    let c = reg.profile().capabilities();
    match row.noun {
        "zoom" => {
            if let Some(z) = &c.zoom {
                let digital = z
                    .digital_max
                    .filter(|_| c.supports(TypedSupportSurface::DigitalZoomRange));
                match key {
                    "position" => shape = integer(0, digital.unwrap_or(z.optical_max)),
                    "domain" if digital.is_none() => shape = choices(["optical"]),
                    "speed" if row.method.ends_with("_variable") => shape = speed(range(z.speed)),
                    _ => {}
                }
            }
        }
        "pan_tilt" => {
            if let Some(pt) = &c.pan_tilt {
                match key {
                    "position" | "offset" => {
                        if let (Some(g), Some(tilt)) = (pt.geometry, reg.tilt_range_degrees()) {
                            let pan = g.coordinates.pan_degree_range(&g.pan_range.as_inclusive());
                            shape["properties"]["pan"] = degrees(pan, key == "offset");
                            shape["properties"]["tilt"] = degrees(tilt, key == "offset");
                        }
                    }
                    "speed" => shape = pan_tilt_speed(pt, row.method != "drive"),
                    _ => {}
                }
            }
        }
        "focus" => {
            if let Some(f) = &c.focus {
                match key {
                    "speed" => shape = speed(range(f.speed)),
                    "position" | "near_limit" => shape = range(f.range),
                    "mode" if !f.auto_focus => shape = choices(["manual"]),
                    "zone" => shape = choices(&f.zones),
                    _ => {}
                }
            }
        }
        "presets" => {
            if let Some(p) = &c.presets {
                match key {
                    "preset" => shape = integer(0, p.highest),
                    "recall_speed" | "separate_speed" => {
                        if let Some(r) = p.recall_speed_range {
                            shape = range(r);
                        }
                    }
                    "separate_duration" => {
                        shape = json!({"type":"integer","minimum":1000,"maximum":99000,"multipleOf":100})
                    }
                    _ => {}
                }
            }
        }
        "exposure" => {
            if let Some(e) = &c.exposure {
                shape = match key {
                    "mode" => Some(choices(&e.modes)),
                    "compensation" => e.compensation_range.map(range),
                    "iris" => e.iris_range.as_ref().map(domain),
                    "shutter" => e.shutter_codes.as_ref().map(domain),
                    "brightness" => e.brightness_range.as_ref().map(domain),
                    "gain" => e.gain_range.map(range),
                    _ => None,
                }
                .unwrap_or(shape);
            }
        }
        "white_balance" => {
            if let Some(w) = &c.white_balance {
                shape = match key {
                    "mode" => Some(choices(&w.modes)),
                    "color_temperature" => {
                        Some(json!({"type":"integer","enum":w.color_temperature_steps}))
                    }
                    "red_gain" => w.rgb_gain.as_ref().map(|r| range(r.red)),
                    "blue_gain" => w.rgb_gain.as_ref().map(|r| range(r.blue)),
                    "red_tuning" => w.rgb_tuning.as_ref().map(|r| range(r.red)),
                    "blue_tuning" => w.rgb_tuning.as_ref().map(|r| range(r.blue)),
                    _ => None,
                }
                .unwrap_or(shape);
            }
        }
        "image" => {
            if let Some(i) = &c.image {
                shape = match key {
                    "contrast" => i.contrast_range.map(range),
                    "sharpness" => i.sharpness_range.map(range),
                    "saturation" => i.saturation_range.map(range),
                    "hue" => i.hue_range.map(range),
                    "luminance" => i.luminance_range.map(range),
                    "gamma" => i.gamma_range.map(range),
                    // Inquiry replies preserve unlisted model-specific codes.
                    // Only the setter requires the profile's write inventory.
                    "picture_effect" if row.kind != Kind::Read => Some(choices(&i.picture_effects)),
                    _ => None,
                }
                .unwrap_or(shape);
            }
        }
        "motion_sync" if key == "speed" => {
            if let Some(r) = c.pan_tilt.as_ref().and_then(|p| p.motion_sync_speed_range) {
                shape = range(r);
            }
        }
        _ => {}
    }
    shape["description"] = json!(unit(row.noun, key));
    shape
}

pub(super) fn unit(noun: &str, key: &str) -> &'static str {
    match (noun, key) {
        ("pan_tilt", "position" | "offset") => "degrees",
        ("zoom" | "focus", "position" | "near_limit" | "clear_image_position") => "position_code",
        (_, "normalized") => "unit_interval",
        (_, "duration_ms" | "timeout_ms" | "interval_ms" | "window_ms" | "separate_duration") => {
            "milliseconds"
        }
        (_, "speed" | "separate_speed" | "recall_speed") => "speed_code",
        (_, "color_temperature" | "memory_color_temperature" | "preset_white") => "kelvin",
        (_, "steps") => "steps",
        (_, "preset") => "zero_based_slot",
        ("exposure", "shutter") => "shutter_code",
        _ => "camera_value",
    }
}

/// Representative values for the closed set of checked camera argument
/// shapes. The coverage test also prepares each example on its own profile.
pub(super) fn sample(shape: &Value) -> Value {
    if let Some(value) = shape.get("const").or_else(|| shape["enum"].get(0)) {
        return value.clone();
    }
    if let Some(first) = shape["oneOf"].get(0).or_else(|| shape["anyOf"].get(0)) {
        return sample(first);
    }
    match shape["type"].as_str() {
        Some("object") => Value::Object(
            shape["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), sample(v)))
                .collect(),
        ),
        Some("boolean") => json!(false),
        Some("string") => json!("example"),
        Some("array") => json!([sample(&shape["items"])]),
        _ if shape["minimum"].as_f64().is_some_and(|n| n > 0.) => shape["minimum"].clone(),
        _ if shape["maximum"].as_f64().is_some_and(|n| n < 0.) => shape["maximum"].clone(),
        _ => json!(0),
    }
}

pub(super) fn object(fields: &super::Object, required: &[String]) -> Value {
    json!({"type":"object", "properties":fields, "required":required, "additionalProperties":false})
}

pub(super) fn null(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Object(fields) => fields.values().any(null),
        Value::Array(values) => values.iter().any(null),
        _ => false,
    }
}
