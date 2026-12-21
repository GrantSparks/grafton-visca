//! A cheap index first, then the exact call contract for the chosen camera.
//! All three views (index, detail and tools/list) use the same filtered forms.

use super::{
    discovery::{axes, Action, Form},
    intent::Selector,
    result, schema, tools, Access, Confirmation, Object, Target,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
struct Group<'a> {
    properties: BTreeMap<&'a str, &'a Form>,
    actions: BTreeMap<&'a str, Vec<&'a Form>>,
}

fn inventory(forms: &[Form], access: Access) -> BTreeMap<&str, Group<'_>> {
    let mut groups = BTreeMap::<_, Group>::new();
    for form in forms.iter().filter(|form| form.visible(access)) {
        let Some(name) = form.action.group() else {
            continue;
        };
        let group = groups.entry(name).or_default();
        if let Some(source) = form.property() {
            group.properties.insert(source.names().1, form);
        } else if let Some(action) = form.action.name() {
            group.actions.entry(action).or_default().push(form);
        }
    }
    groups
}

fn names<'a>(items: impl Iterator<Item = &'a &'a str>) -> Value {
    let keys = items.collect::<Vec<_>>();
    if keys.is_empty() {
        Value::Bool(false)
    } else {
        json!({"enum":keys})
    }
}

impl Form {
    pub fn capabilities(forms: &[Form], access: Access) -> Self {
        let groups = inventory(forms, access);
        let mut form = Self::new(Action::Capabilities(access)).field(
            "include_profile",
            json!({"type":"boolean","default":false,
                "description":"Include the detailed hardware profile, mount and wire format."}),
            false,
        );
        if groups.is_empty() {
            return form;
        }
        form = form.field(
            "group",
            json!({"type":"string","enum":groups.keys().collect::<Vec<_>>(),
            "description":"Choose a group for its call details. Omit for the compact index."}),
            false,
        );
        for (field, visible, description) in [
            (
                "property",
                groups.values().any(|g| !g.properties.is_empty()),
                "One readable property in the group.",
            ),
            (
                "action",
                groups.values().any(|g| !g.actions.is_empty()),
                "One supported action in the group.",
            ),
        ] {
            if visible {
                form = form.field(
                    field,
                    json!({"type":"string","description":description}),
                    false,
                );
            }
        }
        // Selectors are meaningful only in their group. Compile this exact
        // constraint for both dispatch and discovery, including custom rows.
        let mut variants = vec![json!({"not":{"required":["group"]}})];
        for (name, group) in groups {
            variants.push(json!({"properties":{
                "group":{"const":name},
                "property":names(group.properties.keys()),
                "action":names(group.actions.keys()),
            }}));
        }
        form.rules.insert("anyOf".into(), json!(variants));
        form.rules.insert(
            "dependentRequired".into(),
            json!({"action":["group"],"property":["group"]}),
        );
        form.rules
            .insert("not".into(), json!({"required":["action","property"]}));
        form
    }
}

impl Target {
    pub fn profile_info(&self, access: Access) -> Value {
        let mut value = self.summary(access);
        let profile = self.registration.profile();
        value["facts"] = json!(profile.capabilities());
        value["envelope"] = json!(profile.envelope());
        value["mount"] = json!(self.registration.mount());
        result::scoped(self, "profile", value)
    }

    fn motion_info(&self, access: Access) -> Value {
        let profile = self.registration.profile();
        let stop_axes = if access == Access::Control {
            self.stop_axes()
        } else {
            None
        };
        json!({
            "observable_axes":self.observable_axes(),
            "settlement_axes":axes(profile.settlement_axes()),
            "stop_all":stop_axes.is_some(),
            "stop_axes":axes(stop_axes),
            "command_cancel":access == Access::Control && profile.supports_command_cancel()
        })
    }

    fn call_details(&self, forms: &[&Form], multi: bool) -> Value {
        let rows = forms
            .iter()
            .map(|f| (*f, self.name.as_str()))
            .collect::<Vec<_>>();
        let mut schema = tools::input_schema(&rows, multi);
        let example = schema["examples"][0].take();
        if let Some(object) = schema.as_object_mut() {
            object.remove("examples");
        }
        let tool = forms[0].tool;
        json!({"tool":tool.name(), "title":tool.title(), "input_schema":schema,
            "example":{"name":tool.name(),"arguments":example}})
    }

    fn action_details(&self, forms: &[&Form], multi: bool, policy: Confirmation) -> Value {
        let mut detail = self.call_details(forms, multi);
        let primary = forms[0];
        let action = &primary.action;
        detail["confirmation"] = json!(action.confirm(policy));
        detail["description"] = json!(primary.tool.description());
        if let Action::Motion(observation) = action {
            detail["title"] = json!(observation.title());
        } else if matches!(action, Action::Stop) {
            detail["axes"] = json!(axes(self.stop_axes()));
            detail["completion"] = json!("halt_report");
            detail["verification"] = self.halt_verification();
        } else if let Action::Write(row) = action {
            if row.intent.selector == Selector::Action {
                detail["title"] = json!(row.action_title());
                detail["description"] = json!(row.summary());
            }
            detail["axes"] = json!(axes(row.axes(self.registration.profile())));
            detail["completion"] = json!(if row.drive().is_some() {
                "drive_and_stop"
            } else if action.supports_settlement() {
                "applied_or_settled"
            } else {
                "applied"
            });
            let example = detail["example"]["arguments"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            detail["verification"] = self.verification(row, &example);
        }
        detail
    }

    pub fn capabilities(
        &self,
        access: Access,
        policy: Confirmation,
        args: &Object,
        multi: bool,
    ) -> Value {
        let mut value = self.summary(access);
        value["profile_uri"] = json!(self.uri("profile"));
        if args.get("include_profile").is_some_and(|v| v == true) {
            value["profile_info"] = self.profile_info(access);
        }
        let groups = inventory(self.forms(), access);
        let Some(name) = args.get("group").and_then(Value::as_str) else {
            let mut index = json!({});
            for (name, group) in groups {
                let actions: BTreeMap<_, _> = group
                    .actions
                    .into_iter()
                    .map(|(key, forms)| (key, forms[0].tool.name()))
                    .collect();
                index[name] = json!({"uri":self.uri(name),
                    "properties":group.properties.keys().collect::<Vec<_>>(), "actions":actions});
            }
            value["groups"] = index;
            value["motion"] = self.motion_info(access);
            value["next_action"] = json!("Choose a group and one action or property in visca_capabilities for its limits and example call.");
            return value;
        };
        let mut properties = json!({});
        let mut actions = json!({});
        let property = args.get("property").and_then(Value::as_str);
        let action = args.get("action").and_then(Value::as_str);
        if let Some(group) = groups.get(name) {
            for (&key, &form) in &group.properties {
                if action.is_some() || property.is_some_and(|p| p != key) {
                    continue;
                }
                if let Some(source) = form.property() {
                    let mut entry = self.call_details(&[form], multi);
                    entry["title"] = json!(source.title());
                    entry["source"] = json!(source.label());
                    entry["unit"] = json!(schema::unit(name, key));
                    entry["schema"] = source.shape(self);
                    entry["automatic"] = json!(source.automatic());
                    properties[key] = entry;
                }
            }
            for (&key, forms) in &group.actions {
                if property.is_some() || action.is_some_and(|a| a != key) {
                    continue;
                }
                actions[key] = self.action_details(forms, multi, policy);
            }
        }
        value["group"] = json!(name);
        value["properties"] = properties;
        value["actions"] = actions;
        if name == "motion" {
            value["motion"] = self.motion_info(access);
        }
        value
    }
}
