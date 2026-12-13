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
            let action = target.action(Access::Control, &form.tool, &args)?;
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
            assert!(target.action(Access::ReadOnly, &form.tool, &args).is_err());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn a_read_and_its_setter_share_property_names_and_schemas() -> crate::Result<()> {
    let mut count = 0;
    for &id in ProfileId::all() {
        let target = target(id)?;
        for source in target.properties() {
            let (noun, key) = source.names();
            let Some(setter) = target.row(noun, &format!("set_{key}")) else {
                continue;
            };
            let fields = setter.parameters(&target.registration);
            let mut value = source.shape(&target);
            let mut field = fields[key].clone();
            if (noun, key) == ("pan_tilt", "limit") {
                let position = &mut value["properties"]["position"];
                assert_eq!(position["anyOf"][1]["type"], "null", "clear_limit");
                *position = position["anyOf"][0].take();
            }
            for shape in [&mut value, &mut field] {
                if let Some(s) = shape.as_object_mut() {
                    s.remove("description");
                }
            }
            if (noun, key) == ("image", "picture_effect") {
                // The decoder preserves even unlisted extension codes.
                assert_eq!(
                    value,
                    super::schema::shape::<crate::types::PictureEffectMode>()
                );
                let caps = target.registration.profile().capabilities();
                assert_eq!(
                    field["enum"],
                    serde_json::json!(caps.image.as_ref().map(|i| &i.picture_effects))
                );
                continue;
            }
            assert_eq!(value, field, "{id}: {noun}.{key}");
            count += 1;
        }
    }
    assert!(count > 40);
    Ok(())
}
