//! A legacy form is awaited in its originating request. Request-scoped MCP
//! uses an opaque, single-use continuation for the very same form and intent.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ElicitRequest, ElicitRequestParams, ElicitResult,
    ElicitationAction, InitializeRequestParams, InputRequest, InputRequests, InputRequiredResult,
};
use serde_json::{json, Value};
use tokio::time::Instant;
use uuid::Uuid;

use super::{
    catalog::{invalid, Row},
    intent::ToolId,
    lock, Context, Object, Policy, Target, ViscaServer,
};
use crate::Result;

const APPROVAL_TTL: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 128;

pub(super) struct Scope {
    session: Option<Weak<InitializeRequestParams>>,
    principal: Option<String>,
}

impl Policy {
    pub fn scope(&self, ctx: &Context) -> Scope {
        // Streamable HTTP also synthesizes peer info for a single stateless
        // POST. Its identity lasts one request, not the whole exchange.
        let session = ctx
            .peer
            .peer_info()
            .filter(|info| info.protocol_version.has_initialize())
            .map(|info| Arc::downgrade(&info));
        Scope {
            session,
            principal: self.principal.as_ref().map(|hook| hook(ctx)),
        }
    }
}

impl PartialEq for Scope {
    fn eq(&self, other: &Self) -> bool {
        self.principal == other.principal
            && match (&self.session, &other.session) {
                (None, None) => true,
                (Some(a), Some(b)) => Weak::ptr_eq(a, b),
                _ => false,
            }
    }
}

struct Pending {
    scope: Scope,
    camera: String,
    generation: Uuid,
    tool: String,
    args: Option<Object>,
    deadline: Instant,
}

#[derive(Default)]
pub(super) struct Approvals(Mutex<HashMap<String, Pending>>);

fn accepted(result: &ElicitResult) -> bool {
    result.action == ElicitationAction::Accept
        && result.content.as_ref() == Some(&json!({"approve":true}))
}

fn denied() -> crate::Error {
    invalid("Confirmation missing, expired, declined or changed. No write was sent")
}

/// Present the consequences of the checked command. Approval still binds
/// the complete original call, including omitted fields and wait options.
pub(super) fn confirmation_message(camera: &str, row: &Row, args: &Object) -> String {
    use ToolId::*;

    fn display(value: &Value) -> String {
        match value {
            Value::String(name) => name.replace('_', " "),
            Value::Bool(true) => "on".to_owned(),
            Value::Bool(false) => "off".to_owned(),
            Value::Number(n) => n.to_string(),
            Value::Object(map) => map
                .iter()
                .map(|(name, v)| format!("{} {}", name.replace('_', " "), display(v)))
                .collect::<Vec<_>>()
                .join(", "),
            Value::Array(values) => values.iter().map(display).collect::<Vec<_>>().join(", "),
            Value::Null => String::new(),
        }
    }
    let field = |key: &str| args.get(key).map(display).unwrap_or_default();
    let preset = field("preset");
    let direction = field("direction");
    let duration = field("duration_ms");
    let speed = args
        .get("speed")
        .map(|v| format!(" at speed {}", display(v)))
        .unwrap_or_default();
    match row.intent.tool {
        StorePreset => format!("Store the current shot in preset {preset} on {camera}? This can overwrite the saved shot."),
        ClearPreset => format!("Clear preset {preset} on {camera}? This deletes the saved shot."),
        RecallPreset => format!("Recall preset {preset} on {camera}? The camera can move to the saved shot."),
        SaveSettings => format!("Save the current settings on {camera}? This changes settings stored in camera memory."),
        SetZoom => format!("Move zoom on {camera} to position code {}?", field("position")),
        SetFocus => format!("Move focus on {camera} to position code {}?", field("position")),
        SetZoomNormalized => format!("Move zoom on {camera} to {} of the {} range?", field("normalized"), field("domain")),
        DriveZoom | DriveZoomHighResolution => format!("Zoom {direction} on {camera}{speed} for {duration} ms, then stop zoom?"),
        DriveFocus => format!("Drive focus {direction} on {camera}{speed} for {duration} ms, then stop focus?"),
        HoldAutoFocus => format!("Hold push autofocus on {camera} for {duration} ms, then release it?"),
        SetPanTilt => format!("Aim {camera} at {} degrees{speed}?", field("position")),
        OffsetPanTilt => format!("Move {camera} by {} degrees{speed}? This adds to the current position.", field("offset")),
        DrivePanTilt => format!("Move {camera} {direction}{speed} for {duration} ms, then stop pan and tilt?"),
        NavigateMenu => format!("Navigate {direction} on {camera} for {duration} ms? The camera can move if the menu is closed."),
        _ => {
            let mut text = format!("{} on {camera}?", row.action_title());
            let fields = super::guidance::requested(args);
            if !fields.is_empty() {
                let values = fields.iter().map(|(k,v)| {
                    let unit = match super::schema::unit(row.group.name(), k) {
                        "kelvin" => " K",
                        "milliseconds" => " ms",
                        "degrees" => " degrees",
                        "percent" => "%",
                        _ => "",
                    };
                    format!("{} {}{unit}", k.replace('_', " "), display(v))
                }).collect::<Vec<_>>();
                text.push_str(&format!(" Use {}.", values.join(", ")));
            }
            text.push(' ');
            text.push_str(&row.summary());
            text
        }
    }
}

impl ViscaServer {
    /// Consume continuation state before dispatch, even if the caller
    /// changed an argument or switched to a different tool or camera.
    pub(super) fn resume(
        &self,
        ctx: &Context,
        request: &CallToolRequestParams,
    ) -> Result<Option<Uuid>> {
        let Some(state) = &request.request_state else {
            return if request.input_responses.is_some() {
                Err(denied())
            } else {
                Ok(None)
            };
        };
        let saved = lock(&self.fleet.approvals.0)
            .remove(state)
            .ok_or_else(denied)?;
        let responses = request
            .input_responses
            .as_ref()
            .filter(|map| map.len() == 1)
            .ok_or_else(denied)?;
        let response: ElicitResult =
            serde_json::from_value(responses.get("confirm").cloned().ok_or_else(denied)?)
                .map_err(|_| denied())?;
        if Instant::now() >= saved.deadline
            || !accepted(&response)
            || saved.tool != request.name
            || saved.args != request.arguments
            || saved.scope != self.fleet.policy.scope(ctx)
            || !self
                .fleet
                .targets
                .get(&saved.camera)
                .is_some_and(|t| t.is_current(saved.generation))
        {
            return Err(denied());
        }
        Ok(Some(saved.generation))
    }

    /// Check peer support before opening an offline camera connection.
    pub(super) fn require_form(ctx: &Context) -> Result<()> {
        let form = ctx
            .client_capabilities()
            .and_then(|caps| caps.elicitation)
            .is_some_and(|e| e.form.is_some() || e.url.is_none());
        if !form {
            return Err(invalid(
                "A client supporting MCP form confirmation is required. No write was sent",
            ));
        }
        Ok(())
    }

    pub(super) async fn confirm(
        &self,
        ctx: &Context,
        target: &Target,
        generation: Uuid,
        request: &CallToolRequestParams,
        message: String,
    ) -> Result<Option<CallToolResponse>> {
        let params = ElicitRequestParams::FormElicitationParams {
            meta: None,
            message,
            requested_schema: serde_json::from_value(json!({
                "type":"object","properties":{"approve":{"type":"boolean","title":"Approve this write"}},"required":["approve"]
            })).map_err(|e|invalid(e.to_string()))?,
        };
        if ctx.protocol_version().is_some_and(|v| !v.has_initialize()) {
            let mut requests = InputRequests::new();
            requests.insert(
                "confirm".into(),
                InputRequest::Elicitation(ElicitRequest::new(params)),
            );
            let token = Uuid::new_v4().to_string();
            let pending = Pending {
                camera: target.name.clone(),
                generation,
                scope: self.fleet.policy.scope(ctx),
                tool: request.name.to_string(),
                args: request.arguments.clone(),
                deadline: Instant::now() + APPROVAL_TTL,
            };
            let mut approvals = lock(&self.fleet.approvals.0);
            approvals.retain(|_, v| v.deadline > Instant::now());
            if approvals.len() >= MAX_PENDING {
                return Err(invalid("Too many pending approvals. No write was sent"));
            }
            approvals.insert(token.clone(), pending);
            return Ok(Some(
                InputRequiredResult::new(Some(requests), Some(token)).into(),
            ));
        }
        let response = ctx
            .peer
            .create_elicitation_with_timeout(params, Some(APPROVAL_TTL))
            .await
            .map_err(|_| denied())?;
        if !accepted(&response) || !target.is_current(generation) {
            return Err(denied());
        }
        Ok(None)
    }
}
