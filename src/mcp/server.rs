//! MCP transport adapter. All call paths use the same target and form
//! selection before preparing any request or connecting to a camera.

use rmcp::{model::*, service::SubscriptionContext, ErrorData, ServerHandler};
use serde_json::{json, Value};
use std::sync::Arc;

use super::{
    catalog::invalid,
    discovery::Action,
    intent::ToolId,
    resources::{self, SKILL_URI},
    result, Context, Object, Target, ViscaServer,
};

pub(super) type Rpc<T> = Result<T, ErrorData>;

pub(super) fn params(error: crate::Error) -> ErrorData {
    ErrorData::invalid_params(error.to_string(), Some(result::failure(&error)))
}

pub(super) fn first_page(request: Option<PaginatedRequestParams>) -> Rpc<()> {
    if request.is_some_and(|p| p.cursor.is_some()) {
        return Err(ErrorData::invalid_params("Unknown cursor", None));
    }
    Ok(())
}

fn camera(args: &Object) -> crate::Result<Option<&str>> {
    args.get("camera")
        .map(|v| {
            v.as_str()
                .ok_or_else(|| invalid("camera must be a configured string name"))
        })
        .transpose()
}

impl ViscaServer {
    pub(super) fn cameras(&self, ctx: &Context) -> Value {
        json!({"status":"configured","cameras":self.visible(ctx).map(|(t,a)|t.summary(a)).collect::<Vec<_>>()})
    }

    pub(super) async fn call(
        &self,
        request: CallToolRequestParams,
        ctx: Context,
        links: bool,
    ) -> Rpc<CallToolResponse> {
        // Routing errors are protocol errors. Once routed, bad arguments,
        // unsupported controls and permission failures are tool results.
        let Some(tool) = ToolId::from_name(&request.name) else {
            return Err(ErrorData::invalid_params(
                "Unknown tool. Check tools/list.",
                None,
            ));
        };
        // Preserve the original representation for exact approval binding.
        let mut arguments = request.arguments.clone().unwrap_or_default();
        arguments
            .values_mut()
            .for_each(super::schema::normalize_integer);
        let args = &arguments;
        let selection = if tool == ToolId::Cameras {
            Ok(None)
        } else {
            camera(args)
                .and_then(|name| self.select(&ctx, name))
                .map(Some)
        };
        let selected = selection.as_ref().ok().copied().flatten();
        let run = async {
            let continuation = self.resume(&ctx, &request)?;
            let Some((target, access)) = selection? else {
                if !args.is_empty() {
                    return Err(invalid("visca_cameras takes no arguments"));
                }
                return Ok(result::response(self.cameras(&ctx), links));
            };
            let form = match target.form(access, tool, args) {
                Ok(form) => form,
                Err(problem) => {
                    let mut value = result::call_failure(selected, tool, args, &problem.error);
                    problem.explain(&mut value);
                    return Ok(result::response(value, links));
                }
            };
            let action = &form.action;
            let value = match action {
                Action::Capabilities(_) => target.capabilities(
                    access,
                    self.fleet.policy.confirmation,
                    args,
                    self.fleet.targets.len() > 1,
                ),
                Action::Read(source) => target.read(source, args, false).await?,
                Action::Write(row) => {
                    let row = form.bind(row, args);
                    target.prepare(None, row, args, false)?;
                    let confirm = action.confirm(self.fleet.policy.confirmation);
                    if confirm && continuation.is_none() {
                        Self::require_form(&ctx)?;
                    }
                    let live = target.live().await?;
                    if confirm {
                        match continuation {
                            Some(generation) if generation != live.generation => {
                                return Err(invalid("Session changed during approval"))
                            }
                            None => {
                                if let Some(prompt) = self
                                    .confirm(
                                        &ctx,
                                        target,
                                        live.generation,
                                        &request,
                                        super::approval::confirmation_message(
                                            &target.name,
                                            row,
                                            args,
                                        ),
                                    )
                                    .await?
                                {
                                    return Ok(prompt);
                                }
                            }
                            _ => {}
                        }
                    }
                    let reply = self
                        .write(&ctx, target, &live, row, args)
                        .await
                        .inspect_err(|e| target.failed(live.generation, e))?;
                    result::command(target, row, &super::guidance::requested(args), reply)
                }
                Action::Stop => {
                    let live = target.live().await?;
                    // No confirmation, ordinary queue or operation lock in front
                    // of the owner's dedicated, all-axis halt transaction.
                    let report = live
                        .camera
                        .motion()
                        .stop_all()
                        .await
                        .inspect_err(|e| target.failed(live.generation, e))?;
                    let mut value = result::halt(report, false);
                    if let Some(check) = target.check_motion(Some(crate::AffectedAxes::MOVEMENT)) {
                        value["next_call"] = check;
                    }
                    result::scoped(target, "motion", value)
                }
                Action::Motion(observation) => {
                    result::scoped(target, "motion", target.motion(*observation, args).await?)
                }
                Action::Wait { .. } | Action::Cancel => {
                    self.observe(&ctx, target, args, matches!(action, Action::Cancel))
                        .await?
                }
            };
            Ok(result::response(value, links))
        };
        let mut closing = self.fleet.closing.subscribe();
        let reply = tokio::select! {
            biased;
            _ = ctx.ct.cancelled() => return Err(ErrorData::invalid_request("Request cancelled", None)),
            _ = closing.wait_for(|v| *v) => return Err(ErrorData::invalid_request("Service shutting down", None)),
            reply = run => reply,
        };
        Ok(reply.unwrap_or_else(|error| {
            let value = result::call_failure(selected, tool, args, &error);
            result::response(value, links)
        }))
    }

    pub(super) fn prompt_camera(
        &self,
        ctx: &Context,
        args: &Object,
    ) -> crate::Result<(&Arc<Target>, super::Access)> {
        self.select(ctx, camera(args)?)
    }
}

impl ServerHandler for ViscaServer {
    fn get_info(&self) -> ServerConfig {
        let builder = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_resources_subscribe()
            .enable_prompts()
            .enable_completions();
        let caps = if self.fleet.policy.skill {
            builder.enable_skills().build()
        } else {
            builder.build()
        };
        ServerConfig::new(caps)
            .with_server_info(Implementation::new("grafton-visca-mcp",env!("CARGO_PKG_VERSION")).with_title("VISCA camera control"))
            .with_instructions("Start with visca_cameras. Name one camera on each call. Inspect a group and action with visca_capabilities before moving. Check verification and follow next_call without replaying a write. Use visca_stop_all for urgent stopping and verify rest separately.")
    }

    async fn list_tools(
        &self,
        req: Option<PaginatedRequestParams>,
        ctx: Context,
    ) -> Rpc<ListToolsResult> {
        self.tool_page(&ctx, req.and_then(|r| r.cursor).as_deref())
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools(None).into_iter().find(|t| t.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        ctx: Context,
    ) -> Rpc<CallToolResponse> {
        self.call(request, ctx, true).await
    }

    async fn list_resources(
        &self,
        req: Option<PaginatedRequestParams>,
        ctx: Context,
    ) -> Rpc<ListResourcesResult> {
        self.resource_page(&ctx, req.and_then(|r| r.cursor).as_deref())
    }

    async fn list_resource_templates(
        &self,
        req: Option<PaginatedRequestParams>,
        _: Context,
    ) -> Rpc<ListResourceTemplatesResult> {
        first_page(req)?;
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new(resources::TEMPLATE, "VISCA camera state")
                .with_title("Inspect a camera")
                .with_description("Choose a camera and group for its readings, capabilities, hardware profile or diagnostics.")
                .with_mime_type("application/json"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        ctx: Context,
    ) -> Rpc<ReadResourceResponse> {
        self.resource(&ctx, &request.uri).await
    }

    async fn list_prompts(
        &self,
        req: Option<PaginatedRequestParams>,
        ctx: Context,
    ) -> Rpc<ListPromptsResult> {
        first_page(req)?;
        Ok(ListPromptsResult::with_all_items(self.prompts(Some(&ctx)))
            .with_cache_scope(CacheScope::Private))
    }

    async fn get_prompt(
        &self,
        req: GetPromptRequestParams,
        ctx: Context,
    ) -> Rpc<GetPromptResponse> {
        self.prompt(&ctx, &req.name, req.arguments.unwrap_or_default(), true)
            .await
            .map_err(params)
    }

    async fn complete(&self, req: CompleteRequestParams, ctx: Context) -> Rpc<CompleteResult> {
        self.completions(&ctx, &req)
    }

    async fn list_skills(
        &self,
        req: Option<PaginatedRequestParams>,
        _: Context,
    ) -> Rpc<ListSkillsResult> {
        first_page(req)?;
        if !self.fleet.policy.skill {
            return Err(ErrorData::method_not_found::<ListSkillsRequestMethod>());
        }
        Ok(ListSkillsResult::with_all_items(vec![resources::skill()]))
    }

    async fn get_skill(&self, req: GetSkillRequestParams, _: Context) -> Rpc<GetSkillResult> {
        if !self.fleet.policy.skill || req.uri != SKILL_URI {
            return Err(ErrorData::invalid_params("Unknown skill", None));
        }
        Ok(GetSkillResult::new(resources::skill()))
    }

    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(self.filter(requested))
    }

    async fn listen(&self, ctx: SubscriptionContext) -> Rpc<()> {
        let _listeners = self.listeners(&ctx)?;
        ctx.cancelled().await;
        Ok(())
    }

    async fn subscribe(&self, request: SubscribeRequestParams, ctx: Context) -> Rpc<()> {
        self.legacy_subscription(ctx, request.uri, true)
    }

    async fn unsubscribe(&self, request: UnsubscribeRequestParams, ctx: Context) -> Rpc<()> {
        self.legacy_subscription(ctx, request.uri, false)
    }
}
