//! Project exact per-camera forms into one stable, named tool per intent.

use super::{
    discovery::{Action, Form},
    intent::ToolId,
    result, Access, Confirmation, Context, Target, ViscaServer,
};
use rmcp::{
    model::{CacheScope, ListToolsResult, Tool, ToolAnnotations},
    ErrorData,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

fn tool(id: ToolId, forms: &[(&Form, &str)], multi: bool, confirmation: Confirmation) -> Tool {
    let annotations = ToolAnnotations::new()
        .read_only(id.read_only())
        .destructive(!id.read_only())
        .idempotent(id.read_only())
        .open_world(!id.local());
    let input = if forms.is_empty() {
        json!({"type":"object","properties":{},"additionalProperties":false,"examples":[{}]})
    } else {
        input_schema(forms, multi)
    };
    let mut description = id.description().to_owned();
    if forms
        .iter()
        .any(|(form, _)| form.action.confirm(confirmation))
    {
        if forms
            .iter()
            .all(|(form, _)| form.action.confirm(confirmation))
        {
            description.push_str(" Requires confirmation.");
        } else {
            description.push_str(" Check confirmation for the selected action.");
        }
    }
    let output = result::output_schema(id, forms);
    Tool::new(
        id.name(),
        description,
        input.as_object().cloned().unwrap_or_default(),
    )
    .with_title(id.title())
    .with_annotations(annotations)
    .with_raw_output_schema(Arc::new(output))
}

/// Actions differing only by name (for example, in and out) can share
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
            .entry((cameras, &form.required, &form.rules, fields))
            .or_insert(groups.len());
        if index == groups.len() {
            groups.push((form, cameras, Vec::new()));
        }
        if let Some((_, value)) = selector {
            groups[index].2.push(value);
        }
    }
    let single = groups.len() == 1;
    groups
        .into_iter()
        .map(|(form, names, choices)| {
            let shared = !single && names.len() == camera_count;
            let selector = if shared { json!({}) } else { camera(names) };
            let mut variant = form.schema(selector, multi && !shared);
            if choices.len() > 1 {
                if let Some((key, _)) = form.action.selectors().last() {
                    variant["properties"][key] = json!({"type":"string","enum":choices});
                }
            }
            variant
        })
        .collect()
}

fn camera(names: impl serde::Serialize) -> Value {
    json!({"type":"string","enum":names,"description":"Camera name from visca_cameras. Applies to this call only."})
}

/// Expose every field to clients that initially render just properties.
/// Branches constrain exactly which fields and ranges go together.
fn fleet_schema(mut variants: Vec<Value>, cameras: &BTreeSet<&str>, multi: bool) -> Value {
    if variants.len() == 1 {
        return variants.remove(0);
    }
    let mut required = BTreeSet::new();
    let mut shapes = BTreeMap::<String, Vec<Value>>::new();
    for variant in &variants {
        for (name, field) in variant["properties"].as_object().into_iter().flatten() {
            if name == "camera" {
                continue;
            }
            let choices = shapes.entry(name.clone()).or_default();
            if !choices.contains(field) {
                choices.push(field.clone());
            }
        }
    }
    let mut properties = json!({"camera":camera(cameras)});
    if multi {
        required.insert("camera".to_owned());
    }
    for (field, mut choices) in shapes {
        if variants.iter().all(|v| {
            v["required"]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|k| k == &field))
        }) {
            required.insert(field.clone());
        }
        if choices.len() == 1 {
            properties[&field] = choices.remove(0);
            // The root now enforces the common shape. Keep the field in
            // each closed branch only where it is an allowed argument.
            for variant in &mut variants {
                if let Some(value) = variant["properties"].get_mut(&field) {
                    *value = json!({});
                }
            }
        } else if choices
            .iter()
            .all(|c| c["const"].is_string() || c["enum"].is_array())
        {
            let mut values = Vec::new();
            for choice in &choices {
                for v in choice
                    .get("const")
                    .into_iter()
                    .chain(choice["enum"].as_array().into_iter().flatten())
                {
                    if !values.contains(v) {
                        values.push(v.clone());
                    }
                }
            }
            properties[&field] = json!({"enum":values});
            if values.iter().all(Value::is_string) {
                properties[&field]["type"] = json!("string");
            }
        } else {
            let mut shape = json!({"anyOf":choices});
            for key in ["type", "description", "x-unit", "default"] {
                if let Some(value) = choices.first().and_then(|c| c.get(key)) {
                    if choices.iter().all(|c| &c[key] == value) {
                        shape[key] = value.clone();
                    }
                }
            }
            properties[&field] = shape;
        }
    }
    // The root already checks these constraints. Keeping a branch closed
    // is still essential: e.g. "domain" applies only to normalized zoom.
    for variant in variants.iter_mut().filter_map(Value::as_object_mut) {
        variant.remove("type");
        if let Some(keys) = variant.get_mut("required").and_then(Value::as_array_mut) {
            keys.retain(|key| key.as_str().is_none_or(|k| !required.contains(k)));
            if keys.is_empty() {
                variant.remove("required");
            }
        }
        for (key, field) in variant["properties"].as_object_mut().into_iter().flatten() {
            for attr in ["description", "x-unit", "default", "type"] {
                if field[attr] == properties[key][attr] {
                    if let Some(obj) = field.as_object_mut() {
                        obj.remove(attr);
                    }
                }
            }
        }
    }
    let mut root = json!({"type":"object","properties":properties,"required":required});
    for key in ["not", "dependentRequired"] {
        if let Some(rule) = variants.first().and_then(|v| v.get(key)) {
            if variants.iter().all(|v| &v[key] == rule) {
                root[key] = rule.clone();
                for object in variants.iter_mut().filter_map(Value::as_object_mut) {
                    object.remove(key);
                }
            }
        }
    }
    root["oneOf"] = Value::Array(variants);
    root
}

/// Identical forms share a camera selector. The same builder is used for
/// the focused input schema in visca_capabilities.
pub(super) fn input_schema(forms: &[(&Form, &str)], multi: bool) -> Value {
    let mut unique = Vec::<(&Form, Vec<&str>)>::new();
    let mut seen = HashMap::new();
    let mut cameras = BTreeSet::new();
    for &(form, name) in forms {
        cameras.insert(name);
        let i = *seen
            .entry((&form.fields, &form.required, &form.rules))
            .or_insert(unique.len());
        if i == unique.len() {
            unique.push((form, vec![name]));
        } else {
            unique[i].1.push(name);
        }
    }
    let mut shape = fleet_schema(branches(&unique, multi, cameras.len()), &cameras, multi);
    let preferred = forms
        .iter()
        .find(|(f, _)| matches!(&f.action, Action::Read(p) if p.names() == ("zoom", "position")));
    if let Some((form, name)) = preferred.or_else(|| forms.first()) {
        let mut example = form.example();
        example.insert("camera".into(), json!(name));
        shape["examples"] = json!([example]);
    }
    shape
}

impl ViscaServer {
    /// Start with camera selection, inspection, observation, urgent STOP
    /// and direct zoom. Cursors identify the next visible tool, never a
    /// saved list belonging to a different caller.
    pub(super) fn tool_page(
        &self,
        ctx: &Context,
        cursor: Option<&str>,
    ) -> super::server::Rpc<ListToolsResult> {
        const PAGE_SIZE: usize = 8;
        let tools = self.tools(Some(ctx));
        let start = match cursor {
            None => 0,
            Some(cursor) => cursor
                .strip_prefix("visca/tools/")
                .and_then(|name| tools.iter().position(|tool| tool.name == name))
                .filter(|&i| i != 0 && i.is_multiple_of(PAGE_SIZE))
                .ok_or_else(|| ErrorData::invalid_params("Invalid or expired tool cursor", None))?,
        };
        let next = tools
            .get(start + PAGE_SIZE)
            .map(|t| format!("visca/tools/{}", t.name));
        let items = tools.into_iter().skip(start).take(PAGE_SIZE).collect();
        let mut page = ListToolsResult::with_all_items(items).with_cache_scope(CacheScope::Private);
        page.next_cursor = next;
        Ok(page)
    }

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
        let confirmation = self.fleet.policy.confirmation;
        let mut tools = vec![tool(ToolId::Cameras, &[], multi, confirmation)];
        let mut groups = BTreeMap::<ToolId, Vec<(&Form, &str)>>::new();
        for target in self.fleet.targets.values() {
            let access = self.route_access(ctx, target);
            for form in target.forms().iter().filter(|f| f.visible(access)) {
                groups
                    .entry(form.tool)
                    .or_default()
                    .push((form, &target.name));
            }
        }
        for (name, forms) in groups {
            tools.push(tool(name, &forms, multi, confirmation));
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
