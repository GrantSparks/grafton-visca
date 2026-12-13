//! Cross-check the MCP projection against the public Rust contract. Wire
//! assertions with literal frames live in the integration suite.

use super::{
    catalog::{Kind, ROWS},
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
    let mut actual: BTreeSet<_> = ROWS.iter().map(|r| (r.noun, r.method)).collect();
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

#[test]
fn every_advertised_action_and_property_has_a_preparable_example() -> crate::Result<()> {
    let mut failures = vec![];
    for &id in ProfileId::all() {
        let target = target(id)?;
        let mut properties = BTreeSet::new();
        for form in target.forms() {
            if let Some(property) = form.property() {
                let (noun, key) = property.names();
                assert!(
                    properties.insert((noun, key)),
                    "duplicate {id:?} {noun}.{key}"
                );
            }
            let args = form.example();
            let action = &target
                .form(Access::Control, &form.tool, &args)
                .map_err(|problem| problem.error)?
                .action;
            let row = match action {
                Action::Read(super::read::Property::Inquiry(row)) | Action::Write(row) => row,
                _ => continue,
            };
            if let Err(e) = target.prepare(None, row, &args, false) {
                failures.push(format!("{id} {}.{} {args:?} => {e}", row.noun, row.method));
            }
            if row.kind == Kind::Read {
                continue;
            }
            if let Some(property) = row.method.strip_prefix("set_") {
                assert!(
                    args.contains_key(property),
                    "{id}: {}.{} needs {property}",
                    row.noun,
                    row.method
                );
            }
            assert!(target.form(Access::ReadOnly, &form.tool, &args).is_err());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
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
            let validator = jsonschema::validator_for(&read)
                .map_err(|error| super::catalog::invalid(error.to_string()))?;
            let sample = &setter.example()[key];
            assert!(
                validator.is_valid(sample),
                "{id}: {group}.{key} {sample} must be readable as {read}"
            );
            assert_eq!(
                field["description"],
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
