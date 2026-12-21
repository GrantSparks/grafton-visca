//! Cross-check the MCP projection against the public Rust contract. Wire
//! assertions with literal frames live in the integration suite.

use super::{
    catalog::{invalid, Kind, ROWS},
    discovery::Action,
    Access, Target,
};
use crate::{
    noun_metadata::{self, NounKind},
    profiles::ProfileId,
    TargetRegistration,
};
use std::collections::BTreeSet;

pub(super) fn target(id: ProfileId) -> crate::Result<Target> {
    let spec = id.spec()?;
    let reg = TargetRegistration::from_profile(spec.capabilities().default_camera_id.into(), spec);
    Target::new(
        "camera".to_owned(),
        reg,
        Default::default(),
        None,
        tokio::sync::watch::channel(false).1,
    )
}

#[test]
fn every_public_method_is_accounted_for() -> crate::Result<()> {
    let expected: BTreeSet<_> = noun_metadata::rows()
        .iter()
        .map(|r| (r.noun, r.method))
        .collect();
    let mut actual: BTreeSet<_> = ROWS.iter().map(|r| (r.group.name(), r.method)).collect();
    assert_eq!(actual.len(), ROWS.len(), "duplicate projection");
    for name in ["stop_all", "wait_until_idle", "is_moving"] {
        actual.insert(("motion", name));
    }
    assert_eq!(expected, actual);
    let mut mismatches = vec![];
    for &id in ProfileId::all() {
        let target = target(id)?;
        for row in noun_metadata::rows()
            .iter()
            .filter(|r| r.kind != NounKind::Motion)
        {
            let profile = target.registration.profile();
            let expected = row.permits(profile)
                && (row.kind != NounKind::Inquiry || profile.capabilities().inquiries);
            if target.row(row.noun, row.method).is_some() != expected {
                mismatches.push((id, row.noun, row.method, expected));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

fn check_call(target: &Target, access: Access, call: &serde_json::Value) -> crate::Result<()> {
    use super::intent::ToolId;
    let tool = call["name"]
        .as_str()
        .and_then(ToolId::from_name)
        .ok_or_else(|| invalid(format!("Unknown tool in {call}")))?;
    let args = call["arguments"]
        .as_object()
        .ok_or_else(|| invalid("Expected call arguments"))?;
    assert_eq!(args["camera"], target.name);
    assert!(tool.read_only(), "follow-up would write: {call}");
    target.form(access, tool, args).map_err(|problem| {
        invalid(format!(
            "{}: {call} => {}",
            target.registration.profile().name(),
            problem.error
        ))
    })?;
    Ok(())
}

#[test]
fn every_advertised_action_and_property_has_a_preparable_example() -> crate::Result<()> {
    use super::{schema, tools};
    use serde_json::json;
    for &id in ProfileId::all() {
        let target = target(id)?;
        let mut properties = BTreeSet::new();
        let mut covered = BTreeSet::new();
        let mut validators = std::collections::BTreeMap::new();
        for form in target.forms().iter().filter(|f| f.visible(Access::Control)) {
            if let Some(property) = form.property() {
                let (group, key) = property.names();
                assert!(
                    properties.insert((group, key)),
                    "duplicate {id:?} {group}.{key}"
                );
            }
            if let std::collections::btree_map::Entry::Vacant(slot) = validators.entry(form.tool) {
                let variants = target
                    .forms()
                    .iter()
                    .filter(|f| f.visible(Access::Control) && f.tool == form.tool)
                    .map(|f| (f, target.name.as_str()))
                    .collect::<Vec<_>>();
                slot.insert(
                    jsonschema::validator_for(&tools::input_schema(&variants, true))
                        .map_err(|e| invalid(e.to_string()))?,
                );
            }
            let listed = &validators[&form.tool];
            let mut examples = vec![form.example()];
            // The single drive tool selects both native speed variants.
            if let Some(speed) = form.fields.get("speed") {
                if !examples[0].contains_key("speed") {
                    let mut variable = form.example();
                    variable.insert("speed".to_owned(), schema::sample(speed));
                    examples.push(variable);
                }
            }
            for mut args in examples {
                args.insert("camera".to_owned(), json!(target.name));
                assert!(
                    listed.is_valid(&json!(args)),
                    "{id}: {:?} {args:?}",
                    form.tool
                );
                let selected = target
                    .form(Access::Control, form.tool, &args)
                    .map_err(|problem| problem.error)?;
                assert!(
                    std::ptr::eq(selected, form),
                    "ambiguous {id}: {:?} {args:?}",
                    form.tool
                );
                let row = match selected.action {
                    Action::Read(super::read::Property::Inquiry(row)) => row,
                    Action::Write(row) => selected.bind(row, &args),
                    Action::Stop => {
                        let verification = target.halt_verification();
                        if let Some(call) = verification.get("call") {
                            check_call(&target, Access::Control, call)?;
                        } else {
                            assert_eq!(verification["source"], "unavailable");
                        }
                        continue;
                    }
                    _ => continue,
                };
                assert!(covered.insert((row.group.name(), row.method)));
                target.prepare(None, row, &args, false).map_err(|e| {
                    invalid(format!(
                        "{id} {}.{} {args:?} => {e}",
                        row.group.name(),
                        row.method
                    ))
                })?;
                if row.kind == Kind::Read {
                    continue;
                }
                if let Some(property) = row.setting() {
                    assert!(
                        args.contains_key(property),
                        "{id}: {}.{} needs {property}",
                        row.group.name(),
                        row.method
                    );
                }
                assert!(target.form(Access::ReadOnly, form.tool, &args).is_err());
                let message = super::approval::confirmation_message("lectern", row, &args);
                assert!(
                    message.contains("lectern") && !message.contains(['{','}', '`']) && !message.contains("visca_"),
                    "Explain the action without exposing the Rust or transport representation: {message}"
                );
                let verification = target.verification(row, &args);
                if let Some(call) = verification.get("call") {
                    check_call(&target, Access::Control, call)?;
                } else {
                    assert_eq!(verification["source"], "unavailable");
                }
                check_call(
                    &target,
                    Access::Control,
                    &target.correction(Access::Control, form.tool, &args, None),
                )?;
            }
        }
        let expected: BTreeSet<_> = target
            .rows
            .iter()
            .map(|r| (r.group.name(), r.method))
            .collect();
        assert_eq!(
            expected, covered,
            "{id} must expose each supported Rust method"
        );
    }
    Ok(())
}

#[test]
fn reads_and_setters_share_representations_and_units_but_have_distinct_domains() -> crate::Result<()>
{
    let mut count = 0;
    for &id in ProfileId::all() {
        let target = target(id)?;
        for source in target.properties() {
            let (group, key) = source.names();
            let Some(setter) = target.setter(group, key) else {
                continue;
            };
            let read = source.shape(&target);
            let field = &setter.fields[key];
            let validator =
                jsonschema::validator_for(&read).map_err(|error| invalid(error.to_string()))?;
            let sample = &setter.example()[key];
            assert!(
                validator.is_valid(sample),
                "{id}: {group}.{key} {sample} must be readable as {read}"
            );
            assert_eq!(
                field["x-unit"].as_str().unwrap_or("camera_value"),
                super::schema::unit(group, key),
                "{group}.{key}"
            );
            if (group, key) == ("pan_tilt", "limit") {
                assert_eq!(
                    read["properties"]["position"]["anyOf"][1]["type"], "null",
                    "clear_limit"
                );
            }
            if (group, key) == ("zoom", "position") && id == ProfileId::PtzOpticsG2 {
                assert_eq!(read["maximum"], 0x7fff);
                assert_eq!(field["maximum"], 0x4000);
            }
            count += 1;
        }
    }
    assert!(count > 40);
    Ok(())
}
