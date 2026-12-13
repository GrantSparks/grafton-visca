//! Project the same request constructors, decoders, gates and ledger as the
//! two native facades. Preparing a call never polls a future or opens a port.

use std::{future::Future, pin::Pin, time::Duration};

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

use crate::{
    command::{
        self,
        semantics::{BuiltinAxisSelection, BuiltinCommand, BuiltinRequestContract, StopCommand},
        surface::RowGate,
    },
    completion::{AppliedOnly, Targeted},
    noun_facade::{noun_inquiry_request, noun_request},
    prepared::{self, ClassSelection, PreparedCommand, PreparedInquiry, PreparedOperation},
    runtime::owner::AsyncOwnerHandle,
    session_config::ValidatedTuning,
    state_cache::StateKey,
    types, AffectedAxes, Error, ProfileSpec, Result, TargetRegistration,
};

use super::{
    intent::{intent, Intent, Selector, ToolId},
    schema, Object,
};

type ReadFuture = Pin<Box<dyn Future<Output = Result<Value>> + Send>>;
pub(super) type Inquiry = Box<dyn FnOnce(AsyncOwnerHandle) -> ReadFuture + Send>;

pub(super) enum Job {
    Read(Inquiry),
    Plain(PreparedCommand),
    Applied(PreparedOperation<AppliedOnly>),
    Targeted(Box<PreparedOperation<Targeted>>),
}

impl Job {
    pub(super) fn read<R: Serialize + Send + 'static>(
        prepared: PreparedInquiry<R>,
        property: &'static str,
    ) -> Self {
        Self::Read(Box::new(move |owner| {
            Box::pin(async move {
                let response = owner.submit_inquiry(prepared).await?.wait().await?;
                let value = serde_json::to_value(response).map_err(|e| invalid(e.to_string()))?;
                if property == "separate_duration" {
                    let duration: Duration =
                        serde_json::from_value(value).map_err(|e| invalid(e.to_string()))?;
                    return Ok(json!(duration.as_millis()));
                }
                Ok(value)
            })
        }))
    }
}

pub(super) fn invalid(reason: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::InvalidRequest {
        reason: reason.into(),
    }
}

pub(super) struct Input<'a> {
    pub registration: &'a TargetRegistration,
    pub tuning: ValidatedTuning,
    pub class: ClassSelection,
    pub args: &'a Object,
}

impl Input<'_> {
    fn argument<T: DeserializeOwned + Serialize>(&self, method: &str, name: &str) -> Result<T> {
        let key = parameter(method, name);
        let args = if method == "set_limit" {
            self.args
                .get("limit")
                .and_then(Value::as_object)
                .filter(|o| o.len() == 2)
                .ok_or_else(|| invalid("limit requires corner and position"))?
        } else {
            self.args
        };
        let value = args
            .get(key)
            .ok_or_else(|| invalid(format!("Missing {key}")))?;
        let value = if name == "duration" {
            let millis = value
                .as_u64()
                .ok_or_else(|| invalid("Expected integer milliseconds"))?;
            json!(Duration::from_millis(millis))
        } else {
            value.clone()
        };
        let typed: T =
            serde_json::from_value(value.clone()).map_err(|e| invalid(format!("{key}: {e}")))?;
        // Serde can accept positional arrays for Rust records and ignore
        // extra fields. MCP exposes a single named shape for each record.
        if (value.is_object() || value.is_array()) && !same_shape(&value, &json!(typed)) {
            return Err(invalid(format!(
                "Use the exact fields and object shape for {key}"
            )));
        }
        Ok(typed)
    }
}

fn same_shape(input: &Value, typed: &Value) -> bool {
    match (input, typed) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|t| same_shape(v, t)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(v, t)| same_shape(v, t))
        }
        // The public checked type decides numeric precision and range.
        (Value::Number(_), Value::Number(_)) => true,
        _ => input == typed,
    }
}

// A setter takes the same property name as visca_read and the resource.
// Keep the contextual arguments of compound requests (preset, corner, domain).
fn parameter<'a>(method: &'a str, name: &'a str) -> &'a str {
    match (method, name) {
        ("set_limit", _) | (_, "preset" | "domain") => name,
        _ => method.strip_prefix("set_").unwrap_or(name),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Read,
    Plain,
    Applied,
    Targeted,
}

pub(super) struct Argument {
    name: &'static str,
    schema: fn() -> Value,
}

pub(super) struct Row {
    pub group: Group,
    pub method: &'static str,
    pub kind: Kind,
    pub intent: Intent,
    docs: &'static str,
    gate: RowGate,
    commands: &'static [BuiltinCommand],
    arguments: &'static [Argument],
    response: Option<fn() -> Value>,
    pub prepare: fn(&Input<'_>) -> Result<Job>,
}

impl Row {
    /// Titles are shown in focused discovery and in confirmation forms.
    /// Keep overloaded names such as "mode" in their camera group.
    pub fn action_title(&self) -> String {
        if self.intent.selector != Selector::Action {
            return self.intent.tool.title().to_owned();
        }
        use Group::*;
        let group = self.group.name().replace('_', " ");
        let label = match (self.group, self.method) {
            (Power, "on") => "Turn on power",
            (Power, "standby") => "Enter standby",
            (PanTilt, "home") => "Move to the home position",
            (PanTilt, "reset") => "Reset the pan/tilt mechanism",
            (PanTilt, "clear_limit") => "Clear a movement limit",
            (Focus, "one_push") => "Trigger one-push autofocus",
            (Focus, "infinity") => "Focus at infinity",
            (Focus, "toggle_mode") => "Toggle autofocus",
            (Focus, "snap") => "Trigger snap focus",
            (Focus, "push_auto_focus_release") => "Release push autofocus",
            (WhiteBalance, "one_push") => "Measure white balance",
            (Menu, "enter") => "Select the current menu item",
            (Menu, "back") => "Go back in the menu",
            (Menu, "direct") => "Press a menu button",
            (Menu, "toggle_visible") => "Toggle the menu",
            (Zoom, "stop_high_resolution") => "Stop high-resolution zoom",
            (_, "stop") => return format!("Stop {group}"),
            _ => {
                let action = self.intent.name;
                for (suffix, verb) in [
                    ("_up", "Increase"),
                    ("_down", "Decrease"),
                    ("_reset", "Reset"),
                    ("_up_by", "Increase"),
                    ("_down_by", "Decrease"),
                ] {
                    if let Some(name) = action.strip_suffix(suffix) {
                        return format!("{verb} {}", name.replace('_', " "));
                    }
                }
                let setting = self.setting().unwrap_or(action).replace('_', " ");
                return format!("Set {group} {setting}");
            }
        };
        label.to_owned()
    }

    /// Reuse the native effect where possible. Explain models whose Rust
    /// docs lead with type names or hardware-specific ranges in plain terms.
    pub fn summary(&self) -> String {
        let detail = match self.method {
            "set_speed_mode" => "Choose the pan and tilt speed scale for future movements.",
            "set_speed_selection" => "Use one common recall speed or each preset's own transition.",
            "set_separate_speed" => "Choose a recall speed for this preset.",
            "set_memory_red_gain"
            | "set_memory_blue_gain"
            | "set_master_black"
            | "set_red_black"
            | "set_blue_black" => {
                "Adjust the signed value in tenths of a displayed unit. Zero is neutral."
            }
            "set_memory_tint"
            | "set_atw_color_temperature_offset"
            | "set_atw_tint_offset"
            | "set_knee_slope" => "Adjust the signed level. Zero is neutral.",
            "set_preset_white" => "Set the preset white balance temperature in kelvin.",
            "set_memory_color_temperature" => {
                "Set the white balance temperature in kelvin for memory A."
            }
            "set_knee_point" => "Choose the knee point as a percentage.",
            "set_detail" => "Enable or disable detail processing. Sharpness controls its level.",
            "set_knee" => "Enable or disable knee correction.",
            name if name.ends_with("_up_by") || name.ends_with("_down_by") => {
                return format!("{} by the requested number of steps.", self.action_title());
            }
            _ => {
                let prose = self.docs.split_whitespace().collect::<Vec<_>>().join(" ");
                let prose = prose.split(" (R7 ").next().unwrap_or(&prose);
                let sentence = prose.split(". ").next().unwrap_or(prose);
                return format!("{}.", sentence.trim_end_matches('.'));
            }
        };
        detail.to_owned()
    }

    pub fn permits(&self, profile: &ProfileSpec) -> bool {
        if self.kind == Kind::Read {
            profile.capabilities().inquiries && self.gate.validate(profile, self.method).is_ok()
        } else {
            self.commands
                .iter()
                .any(|&command| crate::request::builtin::validate_row(command, profile).is_ok())
                && self
                    .drive()
                    .is_none_or(|stop| stop.validate(profile).is_ok())
        }
    }

    pub fn cache_key(&self) -> Option<StateKey> {
        self.commands.iter().find_map(|cmd| {
            cmd.classification()
                .state_effect()
                .map(|effect| effect.state())
        })
    }

    pub fn stop(&self) -> bool {
        self.commands
            .iter()
            .any(|cmd| cmd.classification().is_stop())
    }

    pub fn tracked(&self) -> bool {
        matches!(self.kind, Kind::Applied | Kind::Targeted) && self.drive().is_none()
    }

    /// A STOP goes directly to the owner and waits for application. Its
    /// receipt is still observable if the original wait times out.
    pub fn selectable_wait(&self) -> bool {
        self.tracked() && !self.stop()
    }

    pub fn axes(&self, profile: &ProfileSpec) -> Option<AffectedAxes> {
        match self.commands.first()?.classification().axes()? {
            BuiltinAxisSelection::Exact(axes) => Some(axes),
            BuiltinAxisSelection::ProfilePresetRecall => profile.preset_recall_axes(),
        }
    }

    /// Required STOP for continuous movement, including a held button.
    pub fn drive(&self) -> Option<StopCommand> {
        let command = *self.commands.first()?;
        if command.is_pan_tilt_drive() && !command.classification().is_stop() {
            Some(StopCommand::PanTiltStop)
        } else {
            crate::runtime::engine::DriveFamily::for_command(command).map(|family| family.stop())
        }
    }

    pub fn parameters(&self, reg: &TargetRegistration) -> Object {
        let fields: Object = self
            .arguments
            .iter()
            .map(|arg| {
                let key = parameter(self.method, arg.name);
                let shape = schema::narrow(reg, self, key, (arg.schema)());
                (key.to_owned(), shape)
            })
            .collect();
        if self.method == "set_limit" {
            let shape = schema::object(&fields, &["corner".to_owned(), "position".to_owned()]);
            let shape = schema::describe(self.group.name(), "limit", shape);
            Object::from_iter([("limit".to_owned(), shape)])
        } else {
            fields
        }
    }

    /// Use the checked decoder's domain. A profile may restrict writes
    /// more narrowly, even for the same named property.
    pub fn response(&self) -> Option<Value> {
        self.response
            .map(|shape| match (self.group.name(), self.method) {
                ("presets", "separate_duration") => schema::preset_duration(),
                _ => shape(),
            })
    }

    pub fn setting(&self) -> Option<&'static str> {
        self.intent.name.strip_prefix("set_")
    }

    pub fn has_parameters(&self) -> bool {
        !self.arguments.is_empty()
    }
}

macro_rules! read_request {
    ($input:ident, $request:ident; with_decoder [$($inner:tt)*] => $decoder:path) => {
        prepared::prepare_inquiry_with_decoder(
            &$request,
            $input.registration,
            $input.tuning,
            $input.class,
            $decoder,
        )
    };
    ($input:ident, $request:ident; $($inner:tt)*) => {
        prepared::prepare_inquiry(&$request, $input.registration, $input.tuning, $input.class)
    };
}

macro_rules! prepare {
    ($input:ident, inquiry, $method:ident, $ret:ty, $($request:tt)*) => {{
        let request = noun_inquiry_request!(
            $input.registration.profile(), $input.registration; $($request)*
        )?;
        let prepared: PreparedInquiry<$ret> = read_request!($input, request; $($request)*)?;
        Job::read(prepared, stringify!($method))
    }};
    ($input:ident, $kind:ident, $method:ident, $ret:ty, $($request:tt)*) => {{
        let request = noun_request!(
            $input.registration.profile(), $input.registration; $ret; $($request)*
        )?;
        prepare!(@command $kind, request, $input)
    }};
    (@command plain, $req:ident, $input:ident) => {
        Job::Plain(prepared::prepare_command(&$req, $input.registration, $input.tuning, $input.class)?)
    };
    (@command applied, $req:ident, $input:ident) => {
        Job::Applied(prepared::prepare_operation(&$req, $input.registration, $input.tuning, $input.class)?)
    };
    (@command targeted, $req:ident, $input:ident) => {
        Job::Targeted(Box::new(prepared::prepare_operation(&$req, $input.registration, $input.tuning, $input.class)?))
    };
}

macro_rules! catalog {
    (@kind inquiry) => { Kind::Read };
    (@kind plain) => { Kind::Plain };
    (@kind applied) => { Kind::Applied };
    (@kind targeted) => { Kind::Targeted };
    (@response inquiry, $ret:ty) => { Some(schema::shape::<$ret>) };
    (@response $kind:ident, $ret:ty) => { None };
    (@ledger inquiry, $ret:ty) => { &[] };
    (@ledger $kind:ident, $ret:ty) => { <$ret as BuiltinRequestContract>::LEDGER_ROWS };
    (
        $(
            @noun $noun:ident {
                accessor: $accessor:ident,
                getter: $getter:ident,
                title: $title:literal,
                gate: $base:tt,
                doc: $doc:literal $(,)?
            };
            $(
                $(#[doc = $row_doc:literal])*
                $kind:ident [$($command:ident)?] $method:ident($($(#[$coercion:ident])? $arg:ident: $ty:ty),*) -> $ret:ty
                    $(where $gate:ident $(+ $extra:ident)*)? = [$($request:tt)*];
            )*
        )*
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Group { $($noun,)* }
        impl Group {
            pub const fn name(self) -> &'static str {
                match self { $(Self::$noun => stringify!($getter),)* }
            }
            pub fn title(name: &str) -> Option<&'static str> {
                match name { $(stringify!($getter) => Some($title),)* _ => None }
            }
        }
        pub(super) static ROWS: &[Row] = &[
            $($(
                Row {
                    group: Group::$noun,
                    method: stringify!($method),
                    kind: catalog!(@kind $kind),
                    intent: intent!($kind, $noun, $method),
                    docs: concat!($($row_doc, "\n",)*),
                    gate: crate::command::surface::noun_row_gate!([$($gate $(, $extra)*)?], $base),
                    commands: catalog!(@ledger $kind, $ret),
                    arguments: &[$(Argument { name: stringify!($arg), schema: schema::shape::<$ty> }),*],
                    response: catalog!(@response $kind, $ret),
                    prepare: |input| {
                        $(let $arg: $ty = input.argument(stringify!($method), stringify!($arg))?;)*
                        Ok(prepare!(input, $kind, $method, $ret, $($request)*))
                    },
                },
            )*)*
        ];
    };
}

crate::noun_table::noun_table!(catalog);
