//! Wire shapes and profile-dependent value domains.

use super::{
    catalog::{Group, Row},
    intent::ToolId,
};
use crate::{
    capabilities::{CapabilityDomain, CapabilityRange, PanTiltWireCodec, TypedSupportSurface},
    profiles::CoordinateKind,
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
    // Schemars represents documented enum variants as oneOf with a
    // single const per branch. Present a native choice list to form UIs
    // when the branches contain no other constraints.
    if let Some(variants) = shape["oneOf"].as_array() {
        if !variants.is_empty()
            && variants.iter().all(|v| {
                v["const"].is_string()
                    && v.as_object().is_some_and(|o| {
                        o.keys().all(|key| {
                            matches!(key.as_str(), "const" | "type" | "description" | "title")
                        })
                    })
            })
        {
            shape = choices(variants.iter().map(|v| &v["const"]).collect::<Vec<_>>());
        }
    }
    shape
}

pub(super) fn integer(min: impl Serialize, max: impl Serialize) -> Value {
    json!({"type":"integer", "minimum":min, "maximum":max})
}

pub(super) fn drive_duration() -> Value {
    use crate::operation::DriveReport;
    integer(
        DriveReport::MIN_DURATION.as_millis(),
        DriveReport::MAX_DURATION.as_millis(),
    )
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

fn degrees(bounds: std::ops::RangeInclusive<f32>) -> Value {
    let (min, max) = bounds.into_inner();
    json!({"type":"number","minimum":min,"maximum":max,"x-unit":"degrees"})
}

fn speed(exact: Value) -> Value {
    json!({"type":"object","properties":{
        "level":shape::<crate::types::SpeedLevel>(), "exact":exact
    },"minProperties":1,"maxProperties":1,"additionalProperties":false})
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

pub(super) fn preset_duration() -> Value {
    json!({"type":"integer","minimum":1000,"maximum":99000,"multipleOf":100})
}

/// Constrain a checked union type with the selected target's actual domains.
/// The request constructor and owner remain authoritative at execution.
pub(super) fn narrow(reg: &TargetRegistration, row: &Row, key: &str, mut shape: Value) -> Value {
    let c = reg.profile().capabilities();
    match row.group {
        Group::Zoom => {
            if let Some(z) = &c.zoom {
                let digital = z
                    .digital_max
                    .filter(|_| c.supports(TypedSupportSurface::DigitalZoomRange));
                match key {
                    "position" => shape = integer(0, digital.unwrap_or(z.optical_max)),
                    "domain" if digital.is_none() => shape = choices(["optical"]),
                    "speed" if row.variable_drive() => shape = speed(range(z.speed)),
                    _ => {}
                }
            }
        }
        Group::PanTilt => {
            if let Some(pt) = &c.pan_tilt {
                match key {
                    "position" | "offset" => {
                        let kind = if key == "offset" {
                            CoordinateKind::Offset
                        } else {
                            CoordinateKind::Position
                        };
                        if let Ok([pan, tilt]) = reg
                            .pan_tilt_coordinates()
                            .and_then(|coords| coords.degree_ranges(kind))
                        {
                            shape["properties"]["pan"] = degrees(pan);
                            shape["properties"]["tilt"] = degrees(tilt);
                        }
                    }
                    "speed" => shape = pan_tilt_speed(pt, row.intent.tool != ToolId::DrivePanTilt),
                    _ => {}
                }
            }
        }
        Group::Focus => {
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
        Group::Presets => {
            if let Some(p) = &c.presets {
                match key {
                    "preset" => shape = integer(0, p.highest),
                    "recall_speed" | "separate_speed" => {
                        if let Some(r) = p.recall_speed_range {
                            shape = range(r);
                        }
                    }
                    "separate_duration" => shape = preset_duration(),
                    _ => {}
                }
            }
        }
        Group::Exposure => {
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
        Group::WhiteBalance => {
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
        Group::Image => {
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
                    "picture_effect" => Some(choices(&i.picture_effects)),
                    _ => None,
                }
                .unwrap_or(shape);
            }
        }
        Group::MotionSync if key == "speed" => {
            if let Some(r) = c.pan_tilt.as_ref().and_then(|p| p.motion_sync_speed_range) {
                shape = range(r);
            }
        }
        _ => {}
    }
    describe(row.group.name(), key, shape)
}

/// Keep the unit machine-readable and use descriptions for how to
/// interpret the control. Unitless settings use their named enum or type.
pub(super) fn describe(group: &str, key: &str, mut shape: Value) -> Value {
    let unit = unit(group, key);
    if unit != "camera_value" {
        shape["x-unit"] = json!(unit);
    }
    let hint = match (group, key) {
        ("zoom", "position") => "Zoom position code, starting at 0 for wide angle.",
        ("zoom", "domain") => "Use the same zoom domain for setting and reading.",
        ("zoom", "normalized") => "Fraction of the selected zoom range, from 0 to 1.",
        ("focus", "position" | "near_limit") => "Lens focus position code.",
        ("pan_tilt", "position" | "offset") => {
            "Degrees. Positive pan moves right and positive tilt moves up."
        }
        ("pan_tilt", "limit") => "Set the chosen corner at this pan and tilt in degrees.",
        (_, "speed") if shape["properties"]["level"].is_object() => {
            "Choose either a speed level or the exact camera speed code."
        }
        (_, "duration_ms") => "Drive time in milliseconds before automatic STOP.",
        (_, "timeout_ms") => {
            "Observation budget in milliseconds. A timeout does not stop movement."
        }
        (_, "window_ms") => "Milliseconds between position samples.",
        (_, "interval_ms") => "Milliseconds between movement checks.",
        (_, "separate_duration") => "Preset travel time in milliseconds.",
        (_, "preset") => "Preset slot number starting at zero.",
        _ if unit == "percent" => "Percentage.",
        _ if unit == "tenths" => "Tenths of a displayed unit. Zero is neutral.",
        _ if unit == "kelvin" => "Color temperature in kelvin.",
        _ if unit == "shutter_code" => "Camera shutter code.",
        _ if unit == "speed_code" => "Camera speed code.",
        _ => return shape,
    };
    shape["description"] = json!(hint);
    shape
}

pub(super) fn unit(noun: &str, key: &str) -> &'static str {
    match (noun, key) {
        ("pan_tilt", "position" | "offset" | "limit") => "degrees",
        ("zoom" | "focus", "position" | "near_limit" | "clear_image_position") => "position_code",
        (_, "normalized") => "unit_interval",
        (_, "duration_ms" | "timeout_ms" | "interval_ms" | "window_ms" | "separate_duration") => {
            "milliseconds"
        }
        (_, "speed" | "separate_speed" | "recall_speed") => "speed_code",
        (_, "color_temperature" | "memory_color_temperature" | "preset_white") => "kelvin",
        (_, "steps") => "steps",
        ("image", "knee_point") => "percent",
        ("white_balance", "memory_red_gain" | "memory_blue_gain")
        | ("image", "master_black" | "red_black" | "blue_black") => "tenths",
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
        Some("object")
            if shape["maxProperties"] == 1 && shape["properties"]["level"].is_object() =>
        {
            json!({"level":sample(&shape["properties"]["level"])})
        }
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

// JSON Schema accepts 1.0 and 1e0 for integer fields. Serde integer
// decoders and Value::as_u64 require an integer representation. Convert
// exactly representable integral numbers, including nested speed codes.
pub(super) fn normalize_integer(value: &mut Value) {
    match value {
        Value::Number(n) if n.is_f64() => {
            if let Some(v) = n
                .as_f64()
                .filter(|v| v.fract() == 0. && v.abs() < 9_007_199_254_740_992.)
            {
                *value = json!(v as i64);
            }
        }
        Value::Object(fields) => fields.values_mut().for_each(normalize_integer),
        Value::Array(items) => items.iter_mut().for_each(normalize_integer),
        _ => {}
    }
}
