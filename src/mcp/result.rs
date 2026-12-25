//! One projection for calls, prompts, resources and operation observations.

use super::{
    catalog::Row,
    discovery::{axes, Action, Form},
    guidance,
    intent::ToolId,
    read::text,
    schema, Access, Object, Target,
};
use crate::{error::Recovery, Error, HaltOutcome, HaltReport};
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock, Resource};
use serde_json::{json, Value};

pub(super) fn failure(error: &Error) -> Value {
    let recovery = error.recovery();
    let next = match recovery {
        Recovery::Resubmit { .. } => {
            "The request had no effect. Check the delay and camera before another attempt."
        }
        Recovery::WaitAgain => {
            "Continue observing the same operation if available. Do not repeat the write."
        }
        Recovery::Reconcile => "Read fresh camera state before deciding. Do not replay the write.",
        Recovery::ReopenSession => {
            "Reopen the session and check camera state. Never replay a write on reconnect."
        }
        Recovery::Abandon => "Check camera access, profile and arguments with visca_capabilities.",
    };
    // Transport errors can contain operator-only device paths and endpoints.
    let message = match error {
        Error::InvalidRequest { .. }
        | Error::InvalidParameter { .. }
        | Error::ParameterOutOfRange { .. }
        | Error::FeatureNotSupported { .. }
        | Error::MotionSuperseded { .. }
        | Error::SettlementSuperseded { .. }
        | Error::ObservationTimeout { .. } => error.to_string(),
        _ => format!("Camera request failed ({:?})", error.kind()),
    };
    let mut value = json!({"status":"error","error":{"kind":error.kind(),"message":message,
        "recovery":recovery,"requires_new_session":error.requires_new_session()},"next_action":next});
    if let Recovery::Resubmit { after } = recovery {
        value["error"]["recovery"] = json!("resubmit");
        // Round up so a client respecting the delay cannot retry early.
        value["error"]["retry_after_ms"] = json!(after.as_nanos().div_ceil(1_000_000));
    }
    match error {
        Error::ObservationTimeout { .. } => {
            value["status"] = json!("observation_timeout");
        }
        Error::MotionSuperseded { axes: set, .. }
        | Error::SettlementSuperseded { axes: set, .. } => {
            value["status"] = json!("superseded");
            value["axes"] = json!(axes(Some(*set)));
            value["rest"] = json!("unverified");
            value["next_action"] = json!("A newer motion or STOP prevents attribution. Verify current state without repeating the move.");
        }
        Error::SettlementObservationFailed { source, .. } => {
            value["status"] = json!("settlement_unconfirmed");
            value["error"]["cause"] = failure(source)["error"].take();
            value["next_action"] = json!(
                "Application was confirmed. Read fresh positions before deciding how to proceed."
            );
        }
        _ => {}
    }
    if let Some(context) = error.failure_context() {
        value["error"]["stage"] = json!(context.stage);
        value["error"]["certainty"] = json!(context.certainty);
    }
    value
}

/// Failure before admission. Resolve the caller and target only once, even
/// when the host implements dynamic authorization.
pub(super) fn call_failure(
    selected: Option<(&std::sync::Arc<Target>, Access)>,
    tool: ToolId,
    args: &Object,
    error: &Error,
) -> Value {
    let mut value = failure(error);
    let Some((target, access)) = selected else {
        value["next_call"] = guidance::call(ToolId::Cameras, json!({}));
        return value;
    };
    let group = args
        .get("group")
        .and_then(Value::as_str)
        .filter(|g| Target::groups(target.forms(), access).contains(*g));
    value["next_call"] = target.correction(access, tool, args, group);
    if tool == ToolId::Read {
        if let (Ok(noun), Ok(property)) = (text(args, "group"), text(args, "property")) {
            value["group"] = json!(noun);
            value["property"] = json!(property);
            let source = target
                .forms()
                .iter()
                .filter(|form| form.visible(access))
                .filter_map(Form::property)
                .find(|source| source.names() == (noun, property));
            if let Some(source) = source {
                return source.reading(target, value);
            }
            value["status"] = json!("unsupported");
        }
    }
    scoped(target, "capabilities", value)
}

fn with_verification(mut value: Value, verification: Value) -> Value {
    if value.get("next_call").is_none() && verification["call"].is_object() {
        value["next_call"] = verification["call"].clone();
    }
    value["verification"] = verification;
    value
}

pub(super) fn stop_all(target: &Target, report: HaltReport) -> Value {
    let value = with_verification(halt(report), target.halt_verification());
    scoped(target, "motion", value)
}

pub(super) fn command(target: &Target, row: &Row, requested: &Object, mut value: Value) -> Value {
    value["group"] = json!(row.group.name());
    value["action"] = json!(row.intent.name);
    value["requested"] = json!(requested);
    if let Some(key) = row.setting() {
        value["unit"] = json!(schema::unit(row.group.name(), key));
    }
    if row.axes(target.registration.profile()).is_some() {
        value["rest"] = json!("unverified");
    }
    let value = with_verification(value, target.verification(row, requested));
    scoped(target, row.group.name(), value)
}

pub(super) fn halt(report: HaltReport) -> Value {
    let axis = |outcome: &HaltOutcome| match outcome {
        HaltOutcome::Applied => json!({"status":"applied"}),
        HaltOutcome::NotRequested => json!({"status":"not_requested"}),
        HaltOutcome::Unsupported => json!({"status":"unsupported"}),
        HaltOutcome::Failed(error) => failure(error),
    };
    let mut value = json!({
        "status":"completed",
        "rest":"unverified",
        "halt_report":{
            "pan_tilt":axis(&report.pan_tilt),
            "zoom":axis(&report.zoom),
            "focus":axis(&report.focus),
            "focus_stop":axis(report.focus_stop()),
            "push_auto_focus_release":axis(report.push_auto_focus_release())
        }
    });
    if value["halt_report"]
        .as_object()
        .is_some_and(|o| o.values().any(|v| v.get("error").is_some()))
    {
        value["status"] = json!("partial_failure");
        value["next_action"] =
            json!("Check each failed STOP or button release. Rest is unverified.");
    }
    value
}

pub(super) fn scoped(target: &Target, noun: &str, mut value: Value) -> Value {
    value["camera"] = json!(target.name);
    value["uri"] = json!(target.uri(noun));
    value
}

pub(super) fn resource(uri: &str) -> Resource {
    let (camera, group) = super::resources::split_uri(uri).unwrap_or_default();
    let (title, description) = match group {
        "capabilities" => ("Capabilities", "Available groups, properties and actions for this caller."),
        "profile" => ("Hardware profile", "Configured camera features, mount and transport framing."),
        "diagnostics" => ("Diagnostics", "Subscribe for camera session events and gaps."),
        "motion" => ("Motion", "Check movement using position samples on observable axes."),
        "raw" => ("Custom inquiries", "Host-defined inquiries available by explicit request only."),
        _ => (super::catalog::Group::title(group).unwrap_or(group),
              "Camera readings with sources, units and freshness. Indexed properties require an explicit read."),
    };
    Resource::new(uri, uri.trim_start_matches("visca://cameras/"))
        .with_title(format!("{camera} — {title}"))
        .with_description(description)
        .with_mime_type("application/json")
}

pub(super) fn response(value: Value, links: bool) -> CallToolResponse {
    let failed = value.get("error").is_some()
        || matches!(
            value["status"].as_str(),
            Some("partial_failure" | "unconfirmed")
        );
    let link = links
        .then(|| value.get("uri").and_then(Value::as_str).map(resource))
        .flatten();
    let mut result = if failed {
        CallToolResult::structured_error(value)
    } else {
        CallToolResult::structured(value)
    };
    if let Some(resource) = link {
        result.content.push(ContentBlock::resource_link(resource));
    }
    result.into()
}

/// Describe both structured successes and actionable failures. Validation
/// errors can occur before a target is selected, so only the former require
/// an identified camera. Value domains are per property and per profile.
pub(super) fn output_schema(id: ToolId, forms: &[(&Form, &str)]) -> Object {
    let mut properties = json!({
        "status":{"type":"string"},
        "camera":{"type":"string"},
        "uri":{"type":"string","format":"uri"},
        "error":{"type":"object","required":["kind","message","recovery","requires_new_session"],
            "properties":{
                "kind":{"type":"string"},"message":{"type":"string"},
                "recovery":{"enum":["resubmit","wait_again","reconcile","reopen_session","abandon"]},
                "requires_new_session":{"type":"boolean"},
                "stage":{"type":"string"},"certainty":{"type":"string"},
                "retry_after_ms":{"type":"integer","minimum":0}
            }},
        "next_call":{"type":"object","required":["name","arguments"]},
        "next_action":{"type":"string"}
    });
    let summary = || {
        json!({
            "camera":{"type":"string"},
            "uri":{"type":"string","format":"uri"},
            "profile":{"type":"string"},
            "model":{"type":"string"},
            "target":{"type":"integer","minimum":1,"maximum":7},
            "access":{"enum":["control","read_only"]}
        })
    };
    let availability = ["unconnected", "offline", "online"];
    // Only offer outcomes reachable through this peer's visible actions.
    let mut operation = matches!(id, ToolId::Wait | ToolId::Cancel);
    let mut drive = false;
    let mut applied = false;
    let mut admitted = false;
    let mut targeted = false;
    for (form, _) in forms {
        targeted |= form.action.supports_settlement();
        if let Action::Write(row) = form.action {
            if row.drive().is_some() {
                drive = true;
            } else {
                applied = true;
                operation |= row.tracked();
                admitted |= row.selectable_wait();
            }
        }
    }
    let mut required = vec!["camera", "uri"];
    let mut statuses = vec![];
    match id {
        ToolId::Cameras => {
            let mut fields = summary();
            fields["status"] = json!({"enum":availability});
            properties["cameras"] = json!({"type":"array","items":{"type":"object",
                "properties":fields,
                "required":["camera","profile","model","target","access","status","uri"]}});
            required = vec!["cameras"];
            statuses.push("configured");
        }
        ToolId::Capabilities => {
            for (key, shape) in summary().as_object().into_iter().flatten() {
                properties[key] = shape.clone();
            }
            properties["profile_uri"] = json!({"type":"string","format":"uri"});
            properties["profile_info"] =
                json!({"type":"object","required":["facts","mount","envelope"]});
            properties["groups"] = json!({"type":"object","additionalProperties":{
                "type":"object","required":["uri","properties","actions"],
                "properties":{"uri":{"type":"string","format":"uri"},"properties":{"type":"array","items":{"type":"string"}},
                    "actions":{"type":"object","additionalProperties":{"type":"string"}}}}});
            properties["group"] = json!({"type":"string"});
            for key in ["properties", "actions"] {
                properties[key] = json!({"type":"object","additionalProperties":{"type":"object",
                    "required":["tool","title","input_schema","example"]}});
            }
            properties["motion"] = json!({"type":"object","required":[
                "observable_axes","settlement_axes","stop_all","stop_axes","command_cancel"
            ]});
            required.extend(["profile", "model", "target", "access", "profile_uri"]);
            statuses.extend(availability);
        }
        ToolId::Read => {
            for key in ["property", "group", "unit"] {
                properties[key] = json!({"type":"string"});
            }
            properties["source"] = json!({"enum":["inquiry","state_cache"]});
            properties["arguments"] = json!({"type":"object"});
            properties["write_warning"] = json!({"type":"object","required":["message","allowed"]});
            properties["value"] = json!({"description":"Value in the property schema and unit from visca_capabilities."});
            required.extend(["group", "property", "source", "unit"]);
            statuses.extend(["fresh", "last_applied", "unknown"]);
        }
        ToolId::Motion => {
            properties["action"] = json!({"type":"string"});
            properties["evidence"] = json!({"const":"position_samples"});
            properties["moving"] = json!({"type":"boolean"});
            properties["axes"] = json!({"type":"array","items":{"type":"string"}});
            required.extend(["action", "moving", "axes", "evidence"]);
            statuses.push("observed");
        }
        ToolId::StopAll => {
            required.extend(["halt_report", "rest"]);
            statuses.extend(["completed", "partial_failure"]);
        }
        _ => {
            properties["group"] = json!({"type":"string"});
            properties["action"] = json!({"type":"string"});
            properties["admitted"] = json!({"type":"boolean"});
            properties["applied"] = json!({"type":"boolean","description":"True only when protocol application was confirmed."});
            properties["requested"] = json!({"type":"object"});
            properties["unit"] = json!({"type":"string"});
            required.extend(["group", "action", "admitted", "applied", "requested"]);
            if operation {
                properties["operation"] = json!({"type":"string","format":"uuid"});
                properties["expires_in_ms"] = json!({"type":"integer","minimum":0});
                properties["ack_observed"] =
                    json!({"type":"boolean","description":"A matching VISCA ACK was observed."});
            }
            if targeted {
                properties["settlement"] = json!({"type":"object","required":["evidence","axes"],
                    "properties":{
                        "evidence":{"enum":["profile_completion","observed_stable"]},
                        "axes":{"type":"array","items":{"type":"string"}}
                    }
                });
                statuses.push("settled");
            }
            match id {
                ToolId::Wait => {
                    required.push("operation");
                    statuses.push("applied");
                }
                ToolId::Cancel => {
                    properties["outcome"] = json!({"enum":["cancelled","completed"]});
                    required.extend(["operation", "outcome", "rest"]);
                    statuses.push("cancellation_resolved");
                }
                _ => {
                    if applied {
                        statuses.push("applied");
                    }
                    if admitted {
                        statuses.push("admitted");
                    }
                    if drive {
                        properties["stop_reason"] =
                            schema::shape::<crate::operation::DriveStopReason>();
                        properties["cleanup"] = schema::shape::<crate::operation::DriveCleanup>();
                        properties["duration_ms"] = schema::drive_duration();
                        properties["replacement_unconfirmed"] = json!({"type":"boolean"});
                        statuses.extend(["completed", "partial_failure", "unconfirmed"]);
                    }
                }
            }
        }
    }
    if id == ToolId::StopAll || applied || operation || drive {
        properties["verification"] = json!({"type":"object","required":["source","description"]});
        required.push("verification");
    }
    if id == ToolId::StopAll || drive {
        properties["halt_report"] = json!({"type":"object",
            "required":["pan_tilt","zoom","focus","focus_stop","push_auto_focus_release"],
            "description":"Focus combines the individual manual STOP and Push AF release outcomes. Check both for recovery.",
            "additionalProperties":{"type":"object","required":["status"]}});
    }
    if id == ToolId::StopAll || operation || drive {
        properties["rest"] = json!({"const":"unverified"});
    }
    let mut success = json!({"required":required,"properties":{"status":{"enum":statuses}}});
    if id == ToolId::Capabilities {
        success["oneOf"] =
            json!([{"required":["groups","motion"]},{"required":["group","properties","actions"]}]);
    }
    if targeted {
        success["if"] = json!({"properties":{"status":{"const":"settled"}}});
        success["then"] = json!({"required":["settlement"]});
    }
    if id == ToolId::Read {
        success["if"] = json!({"properties":{"status":{"enum":["fresh","last_applied"]}}});
        success["then"] = json!({"required":["value"]});
    }
    Object::from_iter([
        ("type".into(), json!("object")),
        ("properties".into(), properties),
        ("required".into(), json!(["status"])),
        (
            "anyOf".into(),
            json!([success,{"required":["error","next_action"]}]),
        ),
    ])
}
