//! Read-only projections of the same forms used by tools/call. A resource
//! never guesses arguments for an indexed inquiry or executes a raw extension.

use std::{collections::BTreeSet, sync::Arc};

use rmcp::{model::*, ErrorData};
use serde_json::{json, Value};

use super::{
    catalog::invalid,
    discovery::Action,
    read::{text, Observation, Property},
    result,
    server::{params, Rpc},
    Access, Context, Object, Target, ViscaServer,
};
use crate::Result;

pub(super) const TEMPLATE: &str = "visca://cameras/{camera}/{group}";
pub(super) const SKILL_URI: &str = "skill://visca-workflow/SKILL.md";
const WORKFLOW: &str = include_str!("workflow.md");
const PREFLIGHT: &str = "visca_preflight";
const SHOT: &str = "visca_shot_plan";

pub(super) fn skill() -> Skill {
    Skill::new(
        SKILL_URI,
        SkillFrontmatter::new(
            "visca-workflow",
            "Plan, control and verify a shot on one named VISCA camera.",
        ),
        SkillResources::Files(vec![SkillResource::from_bytes(
            SKILL_URI,
            WORKFLOW.as_bytes(),
        )]),
    )
}

pub(super) fn prompt_name(name: &str) -> bool {
    matches!(name, PREFLIGHT | SHOT)
}

pub(super) fn split_uri(uri: &str) -> Option<(&str, &str)> {
    uri.strip_prefix("visca://cameras/")?.split_once('/')
}

fn unknown() -> ErrorData {
    ErrorData::invalid_params("Unknown or inaccessible camera resource", None)
}

impl Target {
    fn nouns(&self, access: Access) -> BTreeSet<&str> {
        let mut names = Self::groups(self.forms(), access);
        names.extend(["capabilities", "diagnostics", "profile"]);
        names
    }

    pub fn subscribable(&self, noun: &str) -> bool {
        // Subscriptions only concern automatically observable state. In
        // particular access-dependent raw extensions never run in a poll.
        matches!(noun, "diagnostics" | "capabilities")
            || self.forms().iter().any(|f| {
                matches!(f.action, Action::Motion(_)) && noun == "motion"
                    || f.property()
                        .is_some_and(|s| s.names().0 == noun && s.automatic())
            })
    }

    fn automatic(&self) -> impl Iterator<Item = &Property> {
        self.properties().filter(|source| source.automatic())
    }

    pub async fn snapshot(&self, noun: &str, background: bool) -> Value {
        if noun == "motion" {
            let value = self
                .motion(Observation::IsMoving, &Object::new())
                .await
                .unwrap_or_else(|e| result::failure(&e));
            return result::scoped(self, noun, value);
        }
        let mut properties = json!({});
        let mut failed = None;
        for source in self.properties().filter(|p| p.names().0 == noun) {
            let (_, key) = source.names();
            let reading =
                if !source.automatic() {
                    source.reading(self, json!({
                    "status":"explicit_only",
                    "next_action":"Use visca_read with the arguments from visca_capabilities."
                }))
                } else if let Some(error) = failed
                    .as_ref()
                    .filter(|_| !matches!(source, Property::Cache(_)))
                {
                    self.unavailable(source, error)
                } else if matches!(source, Property::Mirror(_))
                    && properties["flip_mode"]["status"] == "fresh"
                {
                    let mut reading = properties["flip_mode"].clone();
                    reading["property"] = json!("mirror");
                    reading["value"] = super::read::mirror(&reading["value"]);
                    reading
                } else {
                    self.read(source, &Object::new(), background)
                        .await
                        .unwrap_or_else(|error| {
                            let value = self.unavailable(source, &error);
                            // Do not reopen a failed connection for every property.
                            if self.current().is_none() {
                                failed = Some(error);
                            }
                            value
                        })
                };
            properties[key] = reading;
        }
        let status = if properties == json!({}) {
            "unsupported"
        } else {
            "snapshot"
        };
        result::scoped(
            self,
            noun,
            json!({"status":status,"group":noun,"properties":properties}),
        )
    }
}

impl ViscaServer {
    /// Page at camera boundaries. Looking up a continuation in the sorted
    /// registry avoids constructing a full fleet of resources for each page.
    pub(super) fn resource_page(
        &self,
        ctx: &Context,
        cursor: Option<&str>,
    ) -> Rpc<ListResourcesResult> {
        use std::ops::Bound;
        const PAGE_SIZE: usize = 50;

        let start = match cursor {
            None => Bound::Unbounded,
            Some(cursor) => {
                let name = cursor.strip_prefix("visca/").ok_or_else(unknown)?;
                self.select(ctx, Some(name)).map_err(|_| unknown())?;
                Bound::Included(name)
            }
        };
        let mut page = ListResourcesResult::default().with_cache_scope(CacheScope::Private);
        if cursor.is_none() && self.fleet.policy.skill {
            page.resources
                .push(Resource::new(SKILL_URI, "VISCA workflow").with_mime_type("text/markdown"));
        }
        for (name, target) in self
            .fleet
            .targets
            .range::<str, _>((start, Bound::Unbounded))
        {
            let access = self.fleet.policy.access(ctx, name);
            if access == Access::Hidden {
                continue;
            }
            let nouns = target.nouns(access);
            if !page.resources.is_empty() && page.resources.len() + nouns.len() > PAGE_SIZE {
                page.next_cursor = Some(format!("visca/{name}"));
                break;
            }
            page.resources.extend(
                nouns
                    .into_iter()
                    .map(|noun| result::resource(&target.uri(noun))),
            );
        }
        Ok(page)
    }

    pub(super) fn resolve<'a>(
        &self,
        ctx: &Context,
        uri: &'a str,
    ) -> Rpc<(&Arc<Target>, Access, &'a str)> {
        let (name, noun) = split_uri(uri).ok_or_else(unknown)?;
        let (target, access) = self.select(ctx, Some(name)).map_err(|_| unknown())?;
        if !target.nouns(access).contains(noun) {
            return Err(unknown());
        }
        Ok((target, access, noun))
    }

    pub(super) async fn resource(&self, ctx: &Context, uri: &str) -> Rpc<ReadResourceResponse> {
        let contents = if uri == SKILL_URI && self.fleet.policy.skill {
            ResourceContents::text(WORKFLOW, uri).with_mime_type("text/markdown")
        } else {
            let (target, access, noun) = self.resolve(ctx, uri)?;
            let value = if noun == "capabilities" {
                target.capabilities(
                    access,
                    self.fleet.policy.confirmation,
                    &Object::new(),
                    self.fleet.targets.len() > 1,
                )
            } else if noun == "profile" {
                target.profile_info(access)
            } else if let Some(value) = target.latest(noun) {
                value
            } else if noun == "diagnostics" {
                result::scoped(
                    target,
                    noun,
                    json!({"status":"unknown","next_action":"Subscribe to receive live camera diagnostics."}),
                )
            } else {
                tokio::select! {
                    _ = ctx.ct.cancelled()=>return Err(ErrorData::invalid_request("Request cancelled",None)),
                    value = target.snapshot(noun,false)=>value,
                }
            };
            ResourceContents::text(value.to_string(), uri).with_mime_type("application/json")
        };
        Ok(ReadResourceResult::new(vec![contents])
            .with_cache_scope(CacheScope::Private)
            .with_ttl_ms(0)
            .into())
    }

    pub(super) fn prompts(&self, ctx: Option<&Context>) -> Vec<Prompt> {
        let mut visible = self
            .fleet
            .targets
            .values()
            .filter(|t| self.route_access(ctx, t) != Access::Hidden)
            .peekable();
        if visible.peek().is_none() {
            return vec![];
        }
        let camera = PromptArgument::new("camera")
            .with_description("Configured camera name")
            .with_required(self.fleet.targets.len() > 1);
        let mut prompts = vec![Prompt::new(
            PREFLIGHT,
            Some("Inspect one camera and report evidence for a property without making changes."),
            Some(vec![
                camera.clone(),
                PromptArgument::new("group").with_description("Control group for the property"),
                PromptArgument::new("property")
                    .with_description("An unindexed property from visca_capabilities"),
            ]),
        )];
        if visible.any(|t| t.row("zoom", "position").is_some()) {
            prompts.push(Prompt::new(SHOT,Some("Plan a zoom shot from a fresh reading and the camera's limits. Leaves the camera unchanged."),
                Some(vec![camera,PromptArgument::new("position").with_description("Optional decimal zoom position code")])));
        }
        prompts
    }

    pub(super) async fn prompt(
        &self,
        ctx: &Context,
        name: &str,
        args: Object,
        links: bool,
    ) -> Result<GetPromptResponse> {
        let (target, access) = self.prompt_camera(ctx, &args)?;
        let shot = name == SHOT;
        if !prompt_name(name)
            || args.iter().any(|(key, v)| {
                !v.is_string()
                    || !(key == "camera"
                        || if shot {
                            key == "position"
                        } else {
                            key == "group" || key == "property"
                        })
            })
        {
            return Err(invalid(
                "Unknown prompt or invalid arguments. Use strings and omit unused fields",
            ));
        }
        let zoom = || {
            target
                .automatic()
                .find(|p| p.names() == ("zoom", "position"))
        };
        let property = if shot {
            zoom()
                .ok_or_else(|| invalid("This camera has no zoom position inquiry"))?
                .into()
        } else if args.contains_key("group") || args.contains_key("property") {
            let pair = (text(&args, "group")?, text(&args, "property")?);
            Some(
                target
                    .automatic()
                    .find(|p| p.names() == pair)
                    .ok_or_else(|| invalid("Choose a supported property without arguments"))?,
            )
        } else {
            zoom().or_else(|| target.automatic().next())
        };
        let mut observation = json!({});
        if let Some(source) = property {
            observation["read_schema"] = source.shape(target);
            let setter = target.setter("zoom", "position");
            if shot {
                observation["can_control"] = json!(access == Access::Control && setter.is_some());
                if let Some(setter) = setter {
                    observation["write_schema"] = setter.fields["position"].clone();
                }
            }
            if let Some(position) = args.get("position") {
                let code = position
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| invalid("Expected a decimal position code"))?;
                let setter =
                    setter.ok_or_else(|| invalid("This camera cannot set zoom position"))?;
                let mut fields = setter.example();
                fields.insert("position".to_owned(), json!(code));
                setter.validate(&fields).map_err(|problem| problem.error)?;
                observation["requested_position"] = json!(code);
                observation["within_range"] = json!(true);
            }
            let arguments = Object::new();
            observation["reading"] = tokio::select! {
                _ = ctx.ct.cancelled()=>return Err(invalid("Request cancelled")),
                reading = target.read(source,&arguments,false)=>reading.unwrap_or_else(|e|target.unavailable(source,&e)),
            };
        }
        // A first inquiry may have connected the bus. Its successful result
        // was checked against that connection generation in Target::read.
        let mut data = target.summary(access);
        if let (Value::Object(data), Value::Object(fields)) = (&mut data, observation) {
            data.extend(fields);
        }
        let instruction = if shot {
            "Plan this shot within the zoom range. Describe how to verify the result. Leave the camera unchanged."
        } else {
            "Summarize this camera's readiness and what was verified. Distinguish fresh inquiries, last applied values and uncertainty. Leave the camera unchanged."
        };
        let mut messages = vec![PromptMessage::new_text(
            Role::User,
            format!("{instruction}\n{data}"),
        )];
        if links {
            messages.push(PromptMessage::new_resource_link(
                Role::User,
                result::resource(&target.uri("capabilities")),
            ));
        }
        Ok(GetPromptResult::new(messages).into())
    }

    pub(super) fn completions(
        &self,
        ctx: &Context,
        req: &CompleteRequestParams,
    ) -> Rpc<CompleteResult> {
        let prompt = req.r#ref.as_prompt_name();
        let resource = req.r#ref.as_resource_uri() == Some(TEMPLATE);
        if !resource && !prompt.is_some_and(prompt_name) {
            return Err(params(invalid("Unknown completion reference")));
        }
        let context = |key: &str| {
            req.context
                .as_ref()
                .and_then(|c| c.get_argument(key))
                .map(String::as_str)
        };
        let mut values = BTreeSet::new();
        for (target, access) in self.visible(ctx) {
            let zoom = target.row("zoom", "position");
            if prompt == Some(SHOT) && zoom.is_none() {
                continue;
            }
            if req.argument.name == "camera" {
                values.insert(target.name.clone());
                continue;
            }
            if context("camera").is_some_and(|n| n != target.name) {
                continue;
            }
            match req.argument.name.as_str() {
                "group" if resource => {
                    values.extend(target.nouns(access).into_iter().map(str::to_owned))
                }
                "group" if prompt == Some(PREFLIGHT) => {
                    values.extend(target.automatic().map(|p| p.names().0.to_owned()))
                }
                "property" if prompt == Some(PREFLIGHT) => values.extend(
                    target
                        .automatic()
                        .filter(|p| context("group").is_none_or(|v| v == p.names().0))
                        .map(|p| p.names().1.to_owned()),
                ),
                "position" if prompt == Some(SHOT) => {
                    if let Some(setter) = target.setter("zoom", "position") {
                        if let Some(max) = setter.fields["position"]["maximum"].as_u64() {
                            values.extend(
                                [0, 4096, max]
                                    .into_iter()
                                    .filter(|n| *n <= max)
                                    .map(|n| n.to_string()),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        values.retain(|s| s.starts_with(&req.argument.value));
        let total = u32::try_from(values.len()).ok();
        let more = values.len() > CompletionInfo::MAX_VALUES;
        let values = values
            .into_iter()
            .take(CompletionInfo::MAX_VALUES)
            .collect();
        Ok(CompleteResult::new(
            CompletionInfo::with_pagination(values, total, more).map_err(|e| params(invalid(e)))?,
        ))
    }
}
