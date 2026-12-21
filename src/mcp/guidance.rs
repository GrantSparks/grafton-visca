//! Generate operator guidance from the same available controls and properties
//! used for dispatch. A suggested follow-up is always a read or observation.

use super::{catalog::Row, discovery::axes, intent::ToolId, schema, Access, Object, Target};
use serde_json::{json, Value};

pub(super) fn call(tool: ToolId, args: Value) -> Value {
    json!({"name":tool.name(),"arguments":args})
}

impl Row {
    /// Reading a position after an incremental move is useful evidence even
    /// though it cannot by itself establish arrival at a requested target.
    fn observation(&self) -> Option<&'static str> {
        use ToolId::*;
        match self.intent.tool {
            SetZoomNormalized => Some("normalized"),
            DriveZoom
            | DriveZoomHighResolution
            | DriveFocus
            | DrivePanTilt
            | HoldAutoFocus
            | OffsetPanTilt => Some("position"),
            Power => Some("status"),
            PanTilt if matches!(self.method, "home" | "reset") => Some("position"),
            PanTilt if self.method == "clear_limit" => Some("limit"),
            Focus if self.method == "toggle_mode" => Some("mode"),
            Focus if matches!(self.method, "one_push" | "snap" | "infinity") => Some("position"),
            Menu if self.method == "toggle_visible" => Some("visible"),
            _ => self.setting().or_else(|| {
                ["_up", "_down", "_up_by", "_down_by", "_reset"]
                    .iter()
                    .find_map(|suffix| self.method.strip_suffix(suffix))
            }),
        }
    }
}

impl Target {
    pub fn inspect(&self, group: Option<&str>) -> Value {
        let mut args = json!({"camera":self.name});
        if let Some(group) = group {
            args["group"] = json!(group);
        }
        call(ToolId::Capabilities, args)
    }

    /// Point to the exact advertised action when it is unambiguous.
    /// If an action is hidden, never infer its group from a tool name.
    pub fn correction(
        &self,
        access: Access,
        tool: ToolId,
        args: &Object,
        group: Option<&str>,
    ) -> Value {
        let mut choices = self
            .forms()
            .iter()
            .filter(|f| f.visible(access) && f.tool == tool);
        let Some(first) = choices.next() else {
            return self.inspect(group);
        };
        let form = if first.matches(args) {
            Some(first)
        } else {
            choices.clone().find(|f| f.matches(args))
        };
        let mut lookup = self.inspect(first.action.group().or(group));
        if let Some(form) = form {
            if let Some(property) = form.property() {
                let (group, key) = property.names();
                lookup["arguments"]["group"] = json!(group);
                lookup["arguments"]["property"] = json!(key);
            } else if let Some(action) = form.action.name() {
                lookup["arguments"]["action"] = json!(action);
            }
        } else if tool == ToolId::Read {
            return self.inspect(group);
        } else if let Some(action) = first.action.name() {
            if choices.all(|f| f.action.name() == Some(action)) {
                lookup["arguments"]["action"] = json!(action);
            }
        }
        lookup
    }

    fn check_motion(&self, selected: crate::AffectedAxes) -> Option<Value> {
        let supported = self.observable_axes();
        let requested = axes(Some(selected));
        let observed: Vec<_> = supported
            .into_iter()
            .filter(|axis| requested.contains(axis))
            .collect();
        if observed.is_empty() {
            return None;
        }
        Some(call(
            ToolId::Motion,
            json!({"camera":self.name, "action":"is_moving", "axes":observed}),
        ))
    }

    pub fn halt_verification(&self) -> Value {
        match self.stop_axes().and_then(|axes| self.check_motion(axes)) {
            Some(check) => json!({"source":"position_samples","call":check,
                "description":"Check for movement on the listed axes. Stable readings cannot establish physical rest."}),
            None => json!({"source":"unavailable",
                "description":"No stopped axis has a position inquiry. Verify rest independently."}),
        }
    }

    pub fn verification(&self, row: &Row, args: &Object) -> Value {
        let property = row.observation().and_then(|key| {
            self.forms().iter().find_map(|form| {
                let source = form.property()?;
                let (group, name) = source.names();
                if (group, name) != (row.group.name(), key) {
                    return None;
                }
                let mut fields = json!({"camera":self.name, "group":group, "property":key});
                // Carry only the arguments needed by that inquiry, e.g.
                // the same preset slot or the same normalized zoom domain.
                for field in &form.required {
                    if fields.get(field).is_none() {
                        fields[field] = args.get(field)?.clone();
                    }
                }
                Some((source, fields))
            })
        });
        if let Some((source, fields)) = property {
            return read_verification(source, fields, row.drive().is_some());
        }
        if let Some(affected) = row.axes(self.registration.profile()) {
            if let Some(check) = self.check_motion(affected) {
                return json!({"source":"position_samples","call":check,
                    "description":"Check for movement. Stable samples cannot verify the intended shot."});
            }
        }
        json!({"source":"unavailable","description":"This effect cannot be verified by inquiry."})
    }
}

pub(super) fn read_verification(
    source: &super::read::Property,
    fields: Value,
    drive: bool,
) -> Value {
    let (group, key) = source.names();
    let label = source.label();
    let meaning = if label == "state_cache" {
        "The session remembers the last applied value. There is no independent inquiry."
    } else if drive {
        "Read the current position. A single sample cannot establish rest."
    } else {
        "Read a fresh value from the camera."
    };
    json!({"source":label,"unit":schema::unit(group,key),"description":meaning,
                "call":call(ToolId::Read,fields)})
}

/// Preserve the requested camera values across waits and cancellation. Camera,
/// routing selectors and observation controls have separate result fields.
pub(super) fn requested(args: &Object) -> Object {
    args.iter()
        .filter(|(k, _)| !matches!(k.as_str(), "camera" | "action" | "wait" | "timeout_ms"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

pub(super) fn continue_observing(target: &Target, result: &mut Value, settle: bool) {
    if result["expires_in_ms"].as_u64().is_none_or(|ms| ms == 0) {
        result["next_action"] = json!("This operation reference expired. Check the camera before deciding. Do not repeat the write.");
        return;
    }
    let wait = if settle { "settled" } else { "applied" };
    result["next_call"] = call(
        ToolId::Wait,
        json!({"camera":target.name,"operation":result["operation"],"wait":wait}),
    );
    result["next_action"] =
        json!("Continue observing this operation before it expires. Do not repeat the write.");
}
