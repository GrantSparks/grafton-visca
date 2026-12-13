//! Each form is a single unambiguous tools/call variant. Discovery groups
//! these by tool name and execution selects exactly one on the chosen camera.

use super::{
    catalog::{invalid, Kind, Row},
    intent::{Selector, ToolId},
    read::{Observation, Property, DEFAULT_TIMEOUT},
    schema::{self, integer},
    Access, Confirmation, Object, Target,
};
use crate::types::AffectedAxes;
use serde_json::{json, Value};
use std::{collections::BTreeSet, time::Duration};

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
    pub fn tool(&self) -> ToolId {
        match self {
            Self::Capabilities(_) => ToolId::Capabilities,
            Self::Read(_) => ToolId::Read,
            Self::Write(row) => row.intent.tool,
            Self::Motion(_) => ToolId::Motion,
            Self::Stop => ToolId::StopAll,
            Self::Wait { .. } => ToolId::Wait,
            Self::Cancel => ToolId::Cancel,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Write(row) => Some(row.intent.name),
            Self::Motion(motion) => Some(motion.name()),
            Self::Stop => Some("stop_all"),
            Self::Wait { .. } => Some("wait"),
            Self::Cancel => Some("cancel"),
            _ => None,
        }
    }

    /// The discriminators used for dispatch are the ones clients see.
    pub fn selectors(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let fields = match self {
            Self::Read(property) => {
                let (noun, name) = property.names();
                [Some(("group", noun)), Some(("property", name))]
            }
            Self::Write(row) => [
                match row.intent.selector {
                    Selector::Direct => None,
                    Selector::Action => Some(("action", row.intent.name)),
                    Selector::Direction(direction) => Some(("direction", direction)),
                },
                None,
            ],
            Self::Motion(observation) => [Some(("action", observation.name())), None],
            _ => [None, None],
        };
        fields.into_iter().flatten()
    }

    pub fn group(&self) -> Option<&str> {
        match self {
            Self::Read(source) => Some(source.names().0),
            Self::Write(row) => Some(row.group.name()),
            Self::Motion(_) | Self::Stop | Self::Wait { .. } | Self::Cancel => Some("motion"),
            _ => None,
        }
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
            Confirmation::Persistent => row.intent.tool.persistent(),
            Confirmation::None => false,
        }
    }
}

pub(super) struct Form {
    pub tool: ToolId,
    variable_speed: Option<&'static Row>,
    pub action: Action,
    pub fields: Object,
    pub required: Vec<String>,
    pub rules: Object,
    validator: std::sync::OnceLock<crate::Result<jsonschema::Validator>>,
}

impl Form {
    pub fn new(action: Action) -> Self {
        let fields = action
            .selectors()
            .map(|(k, v)| (k.to_owned(), json!({"type":"string","const":v})))
            .collect();
        Self {
            tool: action.tool(),
            variable_speed: None,
            action,
            fields: Object::new(),
            required: Vec::new(),
            rules: Object::new(),
            validator: Default::default(),
        }
        .parameters(fields)
    }

    // A client chooses direction and optionally speed. A variable-speed
    // command has a distinct native request and wire encoding.
    pub fn bind(&self, row: &'static Row, args: &Object) -> &'static Row {
        self.variable_speed
            .filter(|_| args.contains_key("speed"))
            .unwrap_or(row)
    }

    pub fn field(mut self, key: &str, shape: Value, required: bool) -> Self {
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
        self.field(key, schema::describe("motion", key, field), false)
    }

    fn wait(mut self) -> Self {
        let mut choices = vec!["applied"];
        if self.action.supports_settlement() {
            choices.push("settled");
        }
        let mut hint = "Evidence to wait for on the original operation.";
        if matches!(self.action, Action::Write(_)) {
            hint = "Choose admitted to return immediately with an operation reference. Omit timeout_ms in that case.";
            choices.push("admitted");
            self.rules.insert("not".into(), json!({"required":["wait","timeout_ms"],"properties":{"wait":{"const":"admitted"}}}));
        }
        self.field(
            "wait",
            json!({"type":"string","enum":choices,"default":"applied","description":hint}),
            false,
        )
    }

    pub fn visible(&self, access: Access) -> bool {
        if let Action::Capabilities(level) = self.action {
            return access == level;
        }
        access == Access::Control
            || (access == Access::ReadOnly
                && self.tool.read_only()
                && !matches!(self.action, Action::Read(Property::Raw(_))))
    }

    pub fn property(&self) -> Option<&Property> {
        if let Action::Read(source) = &self.action {
            Some(source)
        } else {
            None
        }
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
                        if self.tool == ToolId::SetZoom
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

    pub fn schema(&self, camera: Value, require_camera: bool) -> Value {
        let mut fields = self.fields.clone();
        fields.insert("camera".into(), camera);
        let mut required = self.required.clone();
        if require_camera {
            required.push("camera".to_owned());
        }
        let mut shape = schema::object(&fields, &required);
        if let Some(object) = shape.as_object_mut() {
            object.extend(self.rules.clone());
        }
        shape
    }

    pub fn matches(&self, args: &Object) -> bool {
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
                let schema = self.schema(json!({"type":"string"}), false);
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
                let unit = schema::unit(self.action.group().unwrap_or_default(), key);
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
                    json!(schema::unit(self.action.group().unwrap_or_default(), field));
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
    /// Narrow choices in dispatch order. For a property lookup, only
    /// offer properties of the selected group and visible camera.
    fn selection(mut visible: Vec<&Form>, args: &Object) -> Self {
        if let Some(&first) = visible.first() {
            for (field, _) in first.action.selectors() {
                let chosen = args.get(field).and_then(Value::as_str);
                let choices: BTreeSet<_> = visible
                    .iter()
                    .filter_map(|form| form.fields.get(field)?["const"].as_str())
                    .collect();
                if !chosen.is_some_and(|name| choices.contains(name)) {
                    let message = if args.contains_key(field) {
                        format!("Choose a supported {field} for this camera")
                    } else {
                        format!("Missing required field {field}")
                    };
                    return Self {
                        error: invalid(message),
                        details: Some(
                            json!({"field":field,"expected":{"type":"string","enum":choices}}),
                        ),
                    };
                }
                visible.retain(|form| form.fields[field]["const"].as_str() == chosen);
            }
        }
        invalid("This tool is unavailable. Check camera access and visca_capabilities").into()
    }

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
            matches!(form.action, Action::Write(row) if row.group.name() == group && row.setting() == Some(property))
        })
    }

    pub fn properties(&self) -> impl Iterator<Item = &Property> {
        self.forms().iter().filter_map(Form::property)
    }

    pub fn observable_axes(&self) -> Vec<&'static str> {
        let profile = self.registration.profile();
        if profile.capabilities().inquiries {
            axes(profile.position_inquiries())
        } else {
            Vec::new()
        }
    }

    pub fn stop_axes(&self) -> Option<AffectedAxes> {
        self.registration
            .profile()
            .stop_paths()
            .rows()
            .into_iter()
            .flatten()
            .map(|path| path.primary.axes())
            .reduce(AffectedAxes::union)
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
            if matches!(row.intent.tool, ToolId::DriveZoom | ToolId::DriveFocus) {
                let partner = self.rows.iter().copied().find(|other| {
                    row.intent.tool == other.intent.tool
                        && row.intent.selector == other.intent.selector
                        && row.variable_drive() != other.variable_drive()
                });
                if let Some(partner) = partner {
                    if row.variable_drive() {
                        continue;
                    }
                    if let Some(speed) = partner.parameters(reg).remove("speed") {
                        form.variable_speed = Some(partner);
                        form = form.field("speed", speed, false);
                    }
                }
            }
            if row.drive().is_some() {
                form = form.field(
                    "duration_ms",
                    schema::describe("motion", "duration_ms", integer(1, MAX_DRIVE_MS)),
                    true,
                );
            } else if row.selectable_wait() {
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
        if self.stop_axes().is_some() {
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
                    .field("operation", json!({"type":"string","format":"uuid","description":"Operation reference returned by this camera."}), true)
                    .timing("timeout_ms", DEFAULT_TIMEOUT)
            };
            forms.push(operation(Action::Wait { targeted }).wait());
            forms.push(operation(Action::Cancel));
        }
        // The optional discovery filter can name only groups the peer
        // can inspect, including any fixed host extensions.
        for level in [Access::ReadOnly, Access::Control] {
            forms.push(Form::capabilities(&forms, level));
        }
        forms
    }

    pub fn groups(forms: &[Form], access: Access) -> BTreeSet<&str> {
        forms
            .iter()
            .filter(|form| form.visible(access))
            .filter_map(|form| form.action.group())
            .collect()
    }

    pub fn form(&self, access: Access, tool: ToolId, args: &Object) -> Result<&Form, InputError> {
        let visible = self
            .forms()
            .iter()
            .filter(|f| f.tool == tool && f.visible(access));
        let form = visible
            .clone()
            .find(|f| f.matches(args))
            .ok_or_else(|| InputError::selection(visible.collect(), args))?;
        form.validate(args)?;
        Ok(form)
    }

    pub fn summary(&self, access: Access) -> Value {
        let profile = self.registration.profile();
        json!({"camera":self.name,"profile":profile.capabilities().profile_id.map_or("custom", |id|id.as_str()),
            "model":profile.name(),"target":self.registration.target(),"status":self.status(),
            "access":access,"uri":self.uri("capabilities")})
    }
}
