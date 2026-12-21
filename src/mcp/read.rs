//! One read path for tools, resources, monitoring and read-only prompts.

use super::{
    catalog::{invalid, Group, Job, Row},
    discovery::{axes, AXES},
    lock, result, schema, Object, Target,
};
use crate::{
    state_cache::{StateEntry, StateKey},
    types::{AffectedAxes, IdleWait, MotionQuery},
    Result,
};
use serde_json::{json, Value};
use std::time::Duration;

pub(super) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
pub(super) enum Observation {
    IsMoving,
    WaitUntilIdle,
}

impl Observation {
    pub fn title(self) -> &'static str {
        match self {
            Self::IsMoving => "Check for movement",
            Self::WaitUntilIdle => "Wait for stable position readings",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::IsMoving => "is_moving",
            Self::WaitUntilIdle => "wait_until_idle",
        }
    }
}

pub(super) enum Property {
    Inquiry(&'static Row),
    Cache(StateKey),
    // The protocol exposes horizontal flip through the combined flip mode.
    Mirror(&'static Row),
    Raw(String),
}

impl Property {
    pub fn title(&self) -> String {
        let (group, name) = self.names();
        let group = Group::title(group).unwrap_or("Custom inquiry");
        format!("{group} {}", name.replace('_', " "))
    }

    pub fn names(&self) -> (&str, &str) {
        match self {
            Self::Inquiry(row) => (row.group.name(), row.method),
            Self::Cache(key) => (key.noun_name(), key.property_name()),
            Self::Mirror(_) => ("image", "mirror"),
            Self::Raw(name) => ("raw", name),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Cache(_) => "state_cache",
            Self::Inquiry(_) | Self::Mirror(_) | Self::Raw(_) => "inquiry",
        }
    }

    pub fn shape(&self, target: &Target) -> Value {
        let reg = &target.registration;
        match self {
            Self::Inquiry(row) => row.response().unwrap_or_else(|| json!({})),
            Self::Mirror(_) => json!({"type":"boolean"}),
            Self::Raw(_) => json!({"type":"array","items":schema::integer(0,255)}),
            Self::Cache(key) => {
                let mut shape = target
                    .rows
                    .iter()
                    .filter(|r| r.cache_key() == Some(*key))
                    .find_map(|r| r.parameters(reg).remove(key.property_name()))
                    .unwrap_or_else(|| json!({}));
                if *key == StateKey::PanTiltLimit {
                    // Retain the mount-specific position ranges. A cached
                    // clear_limit is the only update with a null position.
                    let position = &mut shape["properties"]["position"];
                    *position = json!({"anyOf":[position.take(), {"type":"null"}]});
                }
                shape
            }
        }
    }

    pub fn reading(&self, target: &Target, mut value: Value) -> Value {
        let (noun, property) = self.names();
        value["group"] = json!(noun);
        value["property"] = json!(property);
        value["source"] = json!(self.label());
        value["unit"] = json!(schema::unit(noun, property));
        if let (Self::Inquiry(_), Some(observed), Some(setter)) =
            (self, value.get("value"), target.setter(noun, property))
        {
            let mut args = setter.example();
            args.insert(property.to_owned(), observed.clone());
            if setter.validate(&args).is_err() {
                value["write_warning"] = json!({
                    "message":"This reading is outside the camera's writable values. Do not use it as a target.",
                    "allowed":setter.fields[property]
                });
            }
        }
        result::scoped(target, noun, value)
    }

    pub fn automatic(&self) -> bool {
        match self {
            Self::Inquiry(row) => !row.has_parameters(),
            Self::Cache(_) | Self::Mirror(_) => true,
            Self::Raw(_) => false,
        }
    }
}

pub(super) fn mirror(value: &Value) -> Value {
    json!(matches!(value.as_str(), Some("horizontal" | "both")))
}

pub(super) fn text<'a>(args: &'a Object, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("Expected string field {key}")))
}

pub(super) fn millis(args: &Object, key: &str, default: Duration) -> Duration {
    args.get(key)
        .and_then(Value::as_u64)
        .map_or(default, Duration::from_millis)
}

impl Target {
    fn check_observation(&self, live: &super::session::Live) -> Result<()> {
        if self.is_current(live.generation) {
            Ok(())
        } else {
            Err(invalid(
                "The camera session changed during inquiry. Read again.",
            ))
        }
    }

    /// Only parameter-free property values are retained. Stale data never
    /// substitutes for the result of a fresh visca_read call.
    pub async fn read(&self, source: &Property, args: &Object, background: bool) -> Result<Value> {
        let (noun, property) = source.names();
        let mut reading = json!({});
        match source {
            Property::Cache(key) => {
                // A cache read cannot make an offline camera connect.
                let entry = self
                    .current()
                    .map(|live| live.camera.state_cache().value(*key));
                match entry {
                    Some(StateEntry::Set(value)) => {
                        reading["status"] = json!("last_applied");
                        reading["value"] = value.property_value();
                    }
                    _ => reading["status"] = json!("unknown"),
                }
            }
            _ => {
                let row = match source {
                    Property::Inquiry(row) | Property::Mirror(row) => {
                        self.prepare(None, row, args, background)?;
                        Some(row)
                    }
                    _ => None,
                };
                let live = self.live().await?;
                let job = match row {
                    Some(row) => self.prepare(Some(&live), row, args, background)?,
                    None => self.raw_job(&live, property)?,
                };
                let Job::Read(inquire) = job else {
                    return Err(invalid("Expected an inquiry"));
                };
                let value = inquire(live.owner().clone())
                    .await
                    .inspect_err(|error| self.failed(live.generation, error))?;
                let value = if matches!(source, Property::Mirror(_)) {
                    mirror(&value)
                } else {
                    value
                };
                self.check_observation(&live)?;
                reading["status"] = json!("fresh");
                if source.automatic() {
                    lock(&self.last).insert(
                        (noun.to_owned(), property.to_owned()),
                        (live.generation, value.clone()),
                    );
                }
                if !source.automatic() {
                    let arguments: Object = args
                        .iter()
                        .filter(|(k, _)| !matches!(k.as_str(), "camera" | "group" | "property"))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    if !arguments.is_empty() {
                        reading["arguments"] = Value::Object(arguments);
                    }
                }
                reading["value"] = value;
            }
        }
        Ok(source.reading(self, reading))
    }

    pub fn unavailable(&self, source: &Property, error: &crate::Error) -> Value {
        let (noun, property) = source.names();
        let mut reading = result::failure(error);
        reading["status"] = json!("unknown");
        if let Some((generation, value)) =
            lock(&self.last).get(&(noun.to_owned(), property.to_owned()))
        {
            if self.generation() == *generation {
                reading["status"] = json!("stale");
                reading["value"] = value.clone();
            }
        }
        source.reading(self, reading)
    }

    fn observation_axes(&self, args: &Object) -> Result<AffectedAxes> {
        let available = self
            .registration
            .profile()
            .position_inquiries()
            .ok_or_else(|| invalid("The profile has no position inquiries"))?;
        let Some(value) = args.get("axes") else {
            return Ok(available
                .intersection(AffectedAxes::MOVEMENT)
                .unwrap_or(available));
        };
        let mut bits = 0;
        for v in value
            .as_array()
            .ok_or_else(|| invalid("axes must be an array"))?
        {
            let Some((_, axis)) = AXES.iter().find(|(name, _)| v == name) else {
                return Err(invalid("Unknown motion axis"));
            };
            if !available.contains(*axis) || bits & axis.bits() != 0 {
                return Err(invalid("Unsupported or repeated motion axis"));
            }
            bits |= axis.bits();
        }
        AffectedAxes::from_bits(bits)
    }

    pub async fn motion(&self, action: Observation, args: &Object) -> Result<Value> {
        let selected = self.observation_axes(args)?;
        let live = self.live().await?;
        let motion = live.camera.motion();
        let mut reply = json!({"status":"observed","action":action.name(),"axes":axes(Some(selected)),"source":"inquiry"});
        if matches!(action, Observation::IsMoving) {
            let window = millis(args, "window_ms", MotionQuery::DEFAULT_WINDOW);
            let query = MotionQuery::new(selected).with_window(window);
            reply["moving"] = json!(motion
                .is_moving(query)
                .await
                .inspect_err(|e| self.failed(live.generation, e))?);
            reply["window_ms"] = json!(window.as_millis());
        } else {
            let interval = millis(args, "interval_ms", MotionQuery::DEFAULT_WINDOW);
            let wait = IdleWait::new(selected, millis(args, "timeout_ms", DEFAULT_TIMEOUT))
                .with_interval(interval);
            motion
                .wait_until_idle(wait)
                .await
                .inspect_err(|e| self.failed(live.generation, e))?;
            reply["moving"] = json!(false);
            reply["interval_ms"] = json!(interval.as_millis());
        }
        self.check_observation(&live)?;
        reply["evidence"] = json!("position_samples");
        Ok(reply)
    }
}
