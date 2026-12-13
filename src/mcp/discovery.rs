//! Each form is a single unambiguous tools/call variant. Discovery groups
//! these by tool name and execution selects exactly one on the chosen camera.

use super::{
    catalog::{invalid, Kind, Row},
    read::{Observation, Property, DEFAULT_TIMEOUT},
    result,
    schema::{self, integer},
    Access, Confirmation, Context, Object, Target, ViscaServer,
};
use crate::types::AffectedAxes;
use rmcp::model::{Tool, ToolAnnotations};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

pub(super) const MAX_DRIVE_MS: u64 = 10_000;
pub(super) const MAX_WAIT_MS: u64 = 60_000;
pub(super) const AXES: [(&str, AffectedAxes); 5] = [
    ("pan_tilt", AffectedAxes::PAN_TILT),
    ("zoom", AffectedAxes::ZOOM),
    ("focus", AffectedAxes::FOCUS),
    ("iris", AffectedAxes::IRIS),
    ("nd_filter", AffectedAxes::ND_FILTER),
];

pub(super) fn axes(axes: Option<AffectedAxes>) -> Vec<&'static str> {
    AXES.into_iter()
        .filter(|(_, a)| axes.is_some_and(|set| set.contains(*a)))
        .map(|(name, _)| name)
        .collect()
}

pub(super) fn known_tool(name: &str) -> bool {
    matches!(
        name,
        "visca_cameras"
            | "visca_capabilities"
            | "visca_read"
            | "visca_stop_all"
            | "visca_motion"
            | "visca_wait"
            | "visca_cancel"
    ) || name.strip_prefix("visca_").is_some_and(|noun| {
        super::catalog::ROWS
            .iter()
            .any(|row| row.kind != Kind::Read && row.noun == noun)
    })
}

pub(super) enum Action {
    Capabilities(Access),
    Read(Property),
    Write(&'static Row),
    Stop,
    Motion(Observation),
    Wait { targeted: bool },
    Cancel,
}

impl Action {
    fn tool(&self) -> &'static str {
        match self {
            Self::Capabilities(_) => "capabilities",
            Self::Read(_) => "read",
            Self::Write(row) => row.noun,
            Self::Motion(_) => "motion",
            Self::Stop => "stop_all",
            Self::Wait { .. } => "wait",
            Self::Cancel => "cancel",
        }
    }

    /// The discriminators used for dispatch are the ones clients see.
    fn selectors(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let fields = match self {
            Self::Read(property) => {
                let (noun, name) = property.names();
                [Some(("noun", noun)), Some(("property", name))]
            }
            Self::Write(row) => [Some(("action", row.method)), None],
            Self::Motion(observation) => [Some(("action", observation.name())), None],
            _ => [None, None],
        };
        fields.into_iter().flatten()
    }

    pub fn noun(&self) -> Option<&str> {
        match self {
            Self::Read(source) => Some(source.names().0),
            Self::Write(row) => Some(row.noun),
            Self::Motion(_) | Self::Stop => Some("motion"),
            _ => None,
        }
    }

    fn control(&self) -> bool {
        matches!(
            self,
            Self::Write(_) | Self::Stop | Self::Wait { .. } | Self::Cancel
        )
    }

    pub fn supports_settlement(&self) -> bool {
        match self {
            Self::Write(row) => row.kind == Kind::Targeted,
            Self::Wait { targeted } => *targeted,
            _ => false,
        }
    }

    pub fn confirm(&self, confirmation: Confirmation) -> bool {
        let Self::Write(row) = self else {
            return false;
        };
        if row.stop() {
            return false;
        }
        match confirmation {
            Confirmation::All => true,
            Confirmation::Persistent => matches!(row.method, "store" | "clear" | "save_settings"),
            Confirmation::None => false,
        }
    }
}

pub(super) struct Form {
    pub tool: String,
    pub action: Action,
    pub fields: Object,
    required: Vec<String>,
    validator: std::sync::OnceLock<crate::Result<jsonschema::Validator>>,
}

impl Form {
    fn new(action: Action) -> Self {
        let fields = action
            .selectors()
            .map(|(k, v)| (k.to_owned(), json!({"type":"string","const":v})))
            .collect();
        Self {
            tool: format!("visca_{}", action.tool()),
            action,
            fields: Object::new(),
            required: Vec::new(),
            validator: Default::default(),
        }
        .parameters(fields)
    }

    fn field(mut self, key: &str, shape: Value, required: bool) -> Self {
        self.fields.insert(key.to_owned(), shape);
        if required {
            self.required.push(key.to_owned());
        }
        self
    }

    fn parameters(mut self, fields: Object) -> Self {
        for (k, v) in fields {
            self = self.field(&k, v, true);
        }
        self
    }

    fn read(property: Property) -> Self {
        Self::new(Action::Read(property))
    }

    fn timing(self, key: &str, default: Duration) -> Self {
        let mut field = integer(1, MAX_WAIT_MS);
        field["default"] = json!(default.as_millis());
        field["description"] = json!("milliseconds");
        self.field(key, field, false)
    }

    fn wait(self) -> Self {
        let mut choices = vec!["applied"];
        if self.action.supports_settlement() {
            choices.push("settled");
        }
        if matches!(self.action, Action::Write(_)) {
            choices.push("admitted");
        }
        self.field(
            "wait",
            json!({"type":"string","enum":choices,"default":"applied"}),
            false,
        )
    }

    pub fn visible(&self, access: Access) -> bool {
        if let Action::Capabilities(level) = self.action {
            return access == level;
        }
        access == Access::Control
            || (access == Access::ReadOnly
                && !self.action.control()
                && !matches!(self.action, Action::Read(Property::Raw(_))))
    }

    pub fn property(&self) -> Option<&Property> {
        if let Action::Read(source) = &self.action {
            Some(source)
        } else {
            None
        }
    }

    fn arguments(&self) -> Value {
        let mut fields = self.fields.clone();
        for (name, _) in self.action.selectors() {
            fields.remove(name);
        }
        let required = self
            .required
            .iter()
            .filter(|k| fields.contains_key(*k))
            .collect::<Vec<_>>();
        json!({"arguments":fields,"required":required})
    }

    pub(super) fn example(&self) -> Object {
        self.required
            .iter()
            .map(|name| {
                let shape = &self.fields[name];
                let value = match name.as_str() {
                    "operation" => json!(uuid::Uuid::nil().to_string()),
                    "duration_ms" => json!(250),
                    "position"
                        if self.tool == "visca_zoom"
                            && shape["maximum"].as_u64().is_some_and(|max| max >= 4096) =>
                    {
                        json!(4096)
                    }
                    _ => schema::sample(shape),
                };
                (name.clone(), value)
            })
            .collect()
    }

    fn variant(&self, cameras: &[&str], multi: bool, shared_camera: bool) -> Value {
        let mut fields = self.fields.clone();
        let mut required = self.required.clone();
        let camera = if shared_camera {
            // The root enum already restricts this branch to these cameras.
            json!({})
        } else {
            json!({"type":"string","enum":cameras})
        };
        fields.insert("camera".into(), camera);
        if multi && !shared_camera {
            required.push("camera".to_owned());
        }
        self.constraints(schema::object(&fields, &required))
    }

    fn constraints(&self, mut shape: Value) -> Value {
        if matches!(self.action, Action::Write(_)) && self.fields.contains_key("wait") {
            shape["not"] = json!({"required":["wait","timeout_ms"],"properties":{"wait":{"const":"admitted"}}});
        }
        shape
    }

    fn matches(&self, args: &Object) -> bool {
        self.action
            .selectors()
            .all(|(k, v)| args.get(k).and_then(Value::as_str) == Some(v))
    }

    pub(super) fn validate(&self, args: &Object) -> Result<(), InputError> {
        // Selection has already checked the camera's name and access.
        // All remaining constraints come from this camera's exact variant.
        let validator = self
            .validator
            .get_or_init(|| {
                let mut fields = self.fields.clone();
                fields.insert("camera".into(), json!({"type":"string"}));
                let schema = self.constraints(schema::object(&fields, &self.required));
                jsonschema::validator_for(&schema)
                    .map_err(|_| invalid("Invalid camera input schema"))
            })
            .as_ref()
            .map_err(|e| InputError::from(e.clone()))?;
        let input = Value::Object(args.clone());
        let Err(error) = validator.validate(&input) else {
            return Ok(());
        };
        let field = error.instance_path().as_str().split('/').nth(1);
        let unexpected = args
            .keys()
            .find(|k| *k != "camera" && !self.fields.contains_key(*k));
        let missing = self.required.iter().find(|k| !args.contains_key(*k));
        let key = unexpected.or(missing).map(String::as_str).or(field);
        let shape = key.and_then(|k| self.fields.get(k));
        let message = if let Some(extra) = unexpected {
            format!("Unexpected field {extra} for this action")
        } else if let Some(missing) = missing {
            format!("Missing required field {missing}")
        } else if let Some(key) = key {
            if args.get(key).is_some_and(schema::null) {
                format!("Omit optional fields instead of sending null for {key}")
            } else if let Some((min, max)) =
                shape.and_then(|s| s.get("minimum").zip(s.get("maximum")))
            {
                let unit = schema::unit(self.action.noun().unwrap_or_default(), key);
                format!("Choose {key} from {min} through {max} ({unit})")
            } else {
                format!("Invalid {key}. Check the allowed values in visca_capabilities.")
            }
        } else if args.get("wait").is_some_and(|v| v == "admitted")
            && args.contains_key("timeout_ms")
        {
            "Omit timeout_ms when wait is admitted. It only bounds observation.".to_owned()
        } else {
            "Invalid combination of arguments. Check visca_capabilities.".to_owned()
        };
        let details = key.map(|field| {
            let mut details = json!({"field":field});
            if let Some(shape) = shape {
                details["unit"] =
                    json!(schema::unit(self.action.noun().unwrap_or_default(), field));
                details["expected"] = shape.clone();
            }
            details
        });
        Err(InputError {
            error: invalid(message),
            details,
        })
    }
}

/// Structured correction data stays local to the MCP boundary. A profile
/// or access mismatch must never disclose a hidden action's fields.
pub(super) struct InputError {
    pub error: crate::Error,
    details: Option<Value>,
}

impl From<crate::Error> for InputError {
    fn from(error: crate::Error) -> Self {
        Self {
            error,
            details: None,
        }
    }
}

impl InputError {
    pub fn explain(self, value: &mut Value) {
        if let (Some(Value::Object(details)), Some(error)) =
            (self.details, value["error"].as_object_mut())
        {
            error.extend(details);
        }
    }
}

impl Target {
    pub fn setter(&self, group: &str, property: &str) -> Option<&Form> {
        self.forms().iter().find(|form| {
            matches!(form.action, Action::Write(row) if row.noun == group && row.setting() == Some(property))
        })
    }

    pub fn properties(&self) -> impl Iterator<Item = &Property> {
        self.forms().iter().filter_map(Form::property)
    }

    fn observable_axes(&self) -> Vec<&'static str> {
        let profile = self.registration.profile();
        if profile.capabilities().inquiries {
            axes(profile.position_inquiries())
        } else {
            Vec::new()
        }
    }

    pub fn build_forms(&self) -> Vec<Form> {
        let mut forms = Vec::new();
        let reg = &self.registration;
        for row in &self.rows {
            let fields = row.parameters(reg);
            if row.kind == Kind::Read {
                forms.push(Form::read(Property::Inquiry(row)).parameters(fields));
                continue;
            }
            let mut form = Form::new(Action::Write(row)).parameters(fields);
            if row.drive().is_some() {
                form = form.field("duration_ms", integer(1, MAX_DRIVE_MS), true);
            } else if row.tracked() {
                form = form.wait().timing("timeout_ms", DEFAULT_TIMEOUT);
            }
            forms.push(form);
        }
        if let (Some(row), Some(_)) = (
            self.row("image", "flip_mode"),
            self.row("image", "set_mirror"),
        ) {
            forms.push(Form::read(Property::Mirror(row)));
        }
        for key in &self.cache {
            forms.push(Form::read(Property::Cache(*key)));
        }
        for key in self.raw.keys() {
            forms.push(Form::read(Property::Raw(key.clone())));
        }
        if reg.profile().typed_stop_paths() != 0 {
            forms.push(Form::new(Action::Stop));
        }
        let available = self.observable_axes();
        if !available.is_empty() {
            let axis_list = json!({
                "type":"array",
                "items":{"type":"string","enum":available},
                "uniqueItems":true,
                "minItems":1
            });
            let window = crate::types::MotionQuery::DEFAULT_WINDOW;
            forms.push(
                Form::new(Action::Motion(Observation::IsMoving))
                    .field("axes", axis_list.clone(), false)
                    .timing("window_ms", window),
            );
            forms.push(
                Form::new(Action::Motion(Observation::WaitUntilIdle))
                    .field("axes", axis_list, false)
                    .timing("interval_ms", window)
                    .timing("timeout_ms", DEFAULT_TIMEOUT),
            );
        }
        if self.rows.iter().any(|row| row.tracked()) {
            let targeted = forms.iter().any(|form| form.action.supports_settlement());
            let operation = |action| {
                Form::new(action)
                    .field("operation", json!({"type":"string","format":"uuid"}), true)
                    .timing("timeout_ms", DEFAULT_TIMEOUT)
            };
            forms.push(operation(Action::Wait { targeted }).wait());
            forms.push(operation(Action::Cancel));
        }
        // The optional discovery filter can name only groups the peer
        // can inspect, including any fixed host extensions.
        for level in [Access::ReadOnly, Access::Control] {
            let groups = Self::groups(&forms, level);
            let mut form = Form::new(Action::Capabilities(level));
            if !groups.is_empty() {
                form = form.field("noun", json!({
                    "type":"string",
                    "enum":groups,
                    "description":"Limit the report to this group. Omit for the complete inventory."
                }), false);
            }
            forms.push(form);
        }
        forms
    }

    pub fn groups(forms: &[Form], access: Access) -> BTreeSet<&str> {
        forms
            .iter()
            .filter(|form| form.visible(access))
            .filter_map(|form| form.action.noun())
            .collect()
    }

    pub fn form(&self, access: Access, name: &str, args: &Object) -> Result<&Form, InputError> {
        let form = self.forms().iter()
            .find(|f| f.tool == name && f.visible(access) && f.matches(args))
            .ok_or_else(|| invalid("Unknown, unauthorized or unsupported action or property. Check visca_capabilities"))?;
        form.validate(args)?;
        Ok(form)
    }

    pub fn summary(&self, access: Access) -> Value {
        let profile = self.registration.profile();
        json!({"camera":self.name,"profile":profile.capabilities().profile_id.map_or("custom", |id|id.as_str()),
            "model":profile.name(),"target":self.registration.target(),"status":self.status(),
            "access":access,"uri":self.uri("capabilities")})
    }

    pub fn capabilities(
        &self,
        access: Access,
        confirmation: Confirmation,
        group: Option<&str>,
    ) -> Value {
        let mut value = self.summary(access);
        let reg = &self.registration;
        let profile = reg.profile();
        let mut nouns = json!({});
        let stop_axes = profile
            .stop_paths()
            .rows()
            .into_iter()
            .flatten()
            .filter(|_| access == Access::Control)
            .map(|path| path.primary.axes())
            .reduce(AffectedAxes::union);
        let mut motion = json!({
            "actions":{},
            "observable_axes":self.observable_axes(),
            "settlement_axes":axes(profile.settlement_axes()),
            "stop_all":stop_axes.is_some(),
            "stop_axes":axes(stop_axes),
            "command_cancel":access == Access::Control && profile.supports_command_cancel(),
        });
        for form in self.forms().iter().filter(|f| f.visible(access)) {
            if group.is_some()
                && form.action.noun() != group
                && !matches!(form.action, Action::Motion(_))
            {
                continue;
            }
            match &form.action {
                Action::Read(source) => {
                    let (noun, key) = source.names();
                    let mut property = form.arguments();
                    property["source"] = json!(source.label());
                    property["unit"] = json!(schema::unit(noun, key));
                    property["schema"] = source.shape(self);
                    property["automatic"] = json!(source.automatic());
                    nouns[noun]["properties"][key] = property;
                }
                Action::Write(row) => {
                    let mut action = form.arguments();
                    action["completion"] = json!(match row.kind {
                        Kind::Targeted => "targeted",
                        Kind::Applied => "applied_only",
                        _ => "plain",
                    });
                    action["axes"] = json!(axes(row.axes(profile)));
                    action["confirmation"] = json!(form.action.confirm(confirmation));
                    action["description"] = json!(row.summary());
                    nouns[row.noun]["actions"][row.method] = action;
                }
                Action::Motion(observation) => {
                    motion["actions"][observation.name()] = form.arguments();
                }
                _ => {}
            }
        }
        if let Some(groups) = nouns.as_object_mut() {
            for (noun, group) in groups {
                group["uri"] = json!(self.uri(noun));
                for map in ["actions", "properties"] {
                    if group.get(map).is_none() {
                        group[map] = json!({});
                    }
                }
            }
        }
        value["nouns"] = nouns;
        value["facts"] = json!(profile.capabilities());
        value["envelope"] = json!(profile.envelope());
        value["mount"] = json!(reg.mount());
        value["motion"] = motion;
        value
    }
}

pub(super) fn description(name: &str) -> String {
    match name {
        "visca_cameras" => "List configured cameras, access, profiles and connection status without contacting cameras.".into(),
        "visca_capabilities" => "Inspect a camera's properties, actions, units, limits and motion evidence. Use noun for a focused report.".into(),
        "visca_read" => "Read one property by fresh inquiry or return the owner's last applied write-only value. Check source and status.".into(),
        "visca_stop_all" => "Urgently STOP the selected camera's supported axes. Check every outcome. Application alone does not prove rest.".into(),
        "visca_motion" => "Sample motion or wait for stable positions. Stability over a window cannot prove arrival.".into(),
        "visca_wait" => "Continue observing a prior operation without issuing another write. Only targeted moves support settled.".into(),
        "visca_cancel" => "Request owner cancellation of a prior operation. Use visca_stop_all for continuous motion.".into(),
        _ => format!("Control {} on one camera. Inspect visca_capabilities first. Drives require duration_ms and end with STOP. Verify the result with visca_read.",name.trim_start_matches("visca_")),
    }
}

fn tool(name: String, forms: &[(&Form, &str)], multi: bool) -> Tool {
    let read_only = matches!(
        name.as_str(),
        "visca_cameras" | "visca_capabilities" | "visca_read" | "visca_motion" | "visca_wait"
    );
    let annotations = ToolAnnotations::new()
        .read_only(read_only)
        .destructive(!read_only)
        .idempotent(read_only)
        .open_world(!matches!(
            name.as_str(),
            "visca_cameras" | "visca_capabilities"
        ));
    let input = if forms.is_empty() {
        json!({"type":"object","properties":{},"additionalProperties":false,"examples":[{}]})
    } else {
        input_schema(forms, multi)
    };
    let output = result::output_schema(&name, forms);
    Tool::new(
        name.clone(),
        description(&name),
        input.as_object().cloned().unwrap_or_default(),
    )
    .with_annotations(annotations)
    .with_raw_output_schema(Arc::new(output))
}

/// Actions differing only by name (for example, tele and wide) can share
/// one schema branch. Group properties within a noun in the same way. Both
/// the participating cameras and every other input constraint must agree.
fn branches(forms: &[(&Form, Vec<&str>)], multi: bool, camera_count: usize) -> Vec<Value> {
    let mut groups = Vec::new();
    let mut seen = HashMap::new();
    for (form, cameras) in forms {
        let selector = form.action.selectors().last();
        let fields = form
            .fields
            .iter()
            .filter(|(key, _)| selector.is_none_or(|(name, _)| *key != name))
            .collect::<Vec<_>>();
        let index = *seen
            .entry((cameras, &form.required, fields))
            .or_insert(groups.len());
        if index == groups.len() {
            groups.push((form, cameras, Vec::new()));
        }
        if let Some((_, value)) = selector {
            groups[index].2.push(value);
        }
    }
    groups
        .into_iter()
        .map(|(form, names, choices)| {
            let shared = forms.len() > 1 && names.len() == camera_count;
            let mut variant = form.variant(names, multi, shared);
            if choices.len() > 1 {
                if let Some((key, _)) = form.action.selectors().last() {
                    variant["properties"][key] = json!({"type":"string","enum":choices});
                }
            }
            variant
        })
        .collect()
}

/// Collapse identical forms across a fleet. Preserve order for stable
/// discovery and show the shared selectors to clients that render the
/// top-level object before choosing a oneOf branch.
fn input_schema(forms: &[(&Form, &str)], multi: bool) -> Value {
    let mut unique = Vec::<(&Form, Vec<&str>)>::new();
    let mut seen = HashMap::new();
    let mut cameras = BTreeSet::new();
    let mut selectors = BTreeMap::<&str, BTreeSet<&str>>::new();
    for &(form, camera) in forms {
        cameras.insert(camera);
        let i = *seen
            .entry((&form.fields, &form.required))
            .or_insert(unique.len());
        if i == unique.len() {
            for (k, v) in form.action.selectors() {
                selectors.entry(k).or_default().insert(v);
            }
            unique.push((form, vec![camera]));
        } else {
            unique[i].1.push(camera);
        }
    }
    let mut examples = Vec::new();
    for (form, names) in &unique {
        let preferred = match &form.action {
            Action::Read(p) => p.names() == ("zoom", "position"),
            Action::Write(row) => (row.noun, row.method) == ("zoom", "set_position"),
            _ => false,
        };
        if examples.is_empty() || preferred {
            let mut example = form.example();
            example.insert("camera".into(), json!(names[0]));
            if preferred {
                examples.clear();
            }
            examples.push(example);
        }
    }
    let mut schema = if let [(form, names)] = unique.as_slice() {
        form.variant(names, multi, false)
    } else {
        let variants = branches(&unique, multi, cameras.len());
        let mut properties = json!({"camera":{"type":"string","enum":cameras}});
        let mut required = Vec::new();
        if multi {
            required.push("camera");
        }
        for (key, choices) in selectors {
            properties[key] = json!({"type":"string","enum":choices});
            required.push(key);
        }
        json!({"type":"object","properties":properties,"required":required,"oneOf":variants})
    };
    schema["examples"] = json!(examples);
    schema
}

impl ViscaServer {
    pub(super) fn tools(&self, ctx: Option<&Context>) -> Vec<Tool> {
        // Tool schemas are Arc-backed. Reuse them across peers only when
        // the access policy cannot change with the request.
        if self.fleet.policy.authorize.is_none() {
            return self
                .fleet
                .static_tools
                .get_or_init(|| self.discover_tools(None))
                .clone();
        }
        self.discover_tools(ctx)
    }

    fn discover_tools(&self, ctx: Option<&Context>) -> Vec<Tool> {
        let multi = self.fleet.targets.len() > 1;
        let mut tools = vec![tool("visca_cameras".into(), &[], multi)];
        let mut groups = BTreeMap::<&str, Vec<(&Form, &str)>>::new();
        for target in self.fleet.targets.values() {
            let access = self.route_access(ctx, target);
            for form in target.forms().iter().filter(|f| f.visible(access)) {
                groups
                    .entry(&form.tool)
                    .or_default()
                    .push((form, &target.name));
            }
        }
        for (name, forms) in groups {
            tools.push(tool(name.to_owned(), &forms, multi));
        }
        tools
    }

    pub(super) fn route_access(&self, ctx: Option<&Context>, target: &Target) -> Access {
        let policy = &self.fleet.policy;
        match ctx {
            Some(ctx) => policy.access(ctx, &target.name),
            None if policy.authorize.is_some() => Access::Hidden,
            None => policy.access,
        }
    }
}
