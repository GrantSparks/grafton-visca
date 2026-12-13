//! Composition at rmcp's handler boundary keeps protocol negotiation,
//! result shaping, metadata validation and subscription sinks in the SDK.

use super::{
    resources::{prompt_name, split_uri, SKILL_URI, TEMPLATE},
    server::{params, Rpc},
    Context, ViscaServer,
};
use rmcp::{
    handler::server::{
        prompt::PromptContext,
        router::{
            prompt::{PromptRoute, PromptRouter},
            tool::{ToolRoute, ToolRouter},
            Router,
        },
        tool::ToolCallContext,
    },
    model::*,
    service::{NotificationContext, RequestContext, SubscriptionContext},
    ErrorData, RoleServer, ServerHandler,
};
use std::{borrow::Cow, fmt, sync::Arc};

/// The complete camera interface mounted on a host. The host supplies the
/// server identity, lifecycle and any non-camera routes. Reserve the documented
/// camera tool and prompt names and the `visca://cameras/` URI namespace.
pub struct Mounted<H> {
    host: Arc<H>,
    router: Option<Arc<Router<H>>>,
    cameras: ViscaServer,
}

impl<H> Clone for Mounted<H> {
    fn clone(&self) -> Self {
        Self {
            host: self.host.clone(),
            router: self.router.clone(),
            cameras: self.cameras.clone(),
        }
    }
}

impl<H> fmt::Debug for Mounted<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mounted")
            .field("cameras", &self.cameras)
            .finish_non_exhaustive()
    }
}

impl ViscaServer {
    /// Mount the complete interface on an existing handler. Retain a clone
    /// of this server for [shutdown](Self::shutdown).
    pub fn mount<H: ServerHandler>(&self, host: H) -> Mounted<H> {
        Mounted {
            host: Arc::new(host),
            router: None,
            cameras: self.clone(),
        }
    }

    /// Mount the complete interface on an rmcp router, retaining its service,
    /// tool routes, prompt routes and change notifier.
    pub fn mount_router<H: ServerHandler>(&self, router: Router<H>) -> Mounted<H> {
        Mounted {
            host: router.service.clone(),
            router: Some(Arc::new(router)),
            cameras: self.clone(),
        }
    }

    /// Tool routes alone, without MCP resource link content. Merge these
    /// into the host's `ToolRouter`. With dynamic authorization use
    /// [`tool_router_for`](Self::tool_router_for) for per-request discovery.
    pub fn tool_router<S: Send + Sync + 'static>(&self) -> ToolRouter<S> {
        self.tool_routes(None)
    }

    /// Tool routes visible to the given request. Build these for each list
    /// or call instead of caching one peer's discovery across clients.
    pub fn tool_router_for<S: Send + Sync + 'static>(
        &self,
        ctx: &RequestContext<RoleServer>,
    ) -> ToolRouter<S> {
        self.tool_routes(Some(ctx))
    }

    fn tool_routes<S: Send + Sync + 'static>(&self, ctx: Option<&Context>) -> ToolRouter<S> {
        let mut router = ToolRouter::new();
        for tool in self.tools(ctx) {
            let server = self.clone();
            router.add_route(ToolRoute::new_dyn(
                tool,
                move |call: ToolCallContext<'_, S>| {
                    let server = server.clone();
                    let mut request = CallToolRequestParams::new(call.name);
                    request.arguments = call.arguments;
                    request.input_responses = call.input_responses;
                    request.request_state = call.request_state;
                    Box::pin(async move { server.call(request, call.request_context, false).await })
                },
            ));
        }
        router
    }

    /// Read-only prompts alone. For dynamic authorization use
    /// [`prompt_router_for`](Self::prompt_router_for).
    pub fn prompt_router<S: Send + Sync + 'static>(&self) -> PromptRouter<S> {
        self.prompt_routes(None)
    }

    /// Read-only prompt routes visible to the given request.
    pub fn prompt_router_for<S: Send + Sync + 'static>(
        &self,
        ctx: &RequestContext<RoleServer>,
    ) -> PromptRouter<S> {
        self.prompt_routes(Some(ctx))
    }

    fn prompt_routes<S: Send + Sync + 'static>(&self, ctx: Option<&Context>) -> PromptRouter<S> {
        let mut router = PromptRouter::new();
        for prompt in self.prompts(ctx) {
            let server = self.clone();
            router.add_route(PromptRoute::new_dyn(
                prompt,
                move |call: PromptContext<'_, S>| {
                    let server = server.clone();
                    Box::pin(async move {
                        server
                            .prompt(
                                &call.context,
                                &call.name,
                                call.arguments.unwrap_or_default(),
                                false,
                            )
                            .await
                            .map_err(params)
                    })
                },
            ));
        }
        router
    }

    fn owns_tool(&self, name: &str) -> bool {
        name == "visca_cameras"
            || self
                .fleet
                .targets
                .values()
                .any(|t| t.forms().iter().any(|f| f.tool == name))
    }
}

impl<H: ServerHandler> Mounted<H> {
    fn capabilities(&self, caps: &mut ServerCapabilities, legacy: bool) {
        let tools = caps.tools.get_or_insert_with(Default::default);
        if legacy && self.router.is_some() {
            tools.list_changed = Some(true);
        }
        caps.prompts.get_or_insert_with(Default::default);
        caps.completions.get_or_insert_with(Default::default);
        caps.resources
            .get_or_insert_with(Default::default)
            .subscribe = Some(true);
        if self.cameras.fleet.policy.skill {
            caps.extensions
                .get_or_insert_with(Default::default)
                .entry(SKILLS_EXTENSION_ID.to_owned())
                .or_default();
        }
    }

    fn initialized(&self, mut info: InitializeResult) -> InitializeResult {
        self.capabilities(&mut info.capabilities, true);
        info
    }
}

macro_rules! delegate_requests {
    ($($method:ident($params:ty) -> $result:ty),* $(,)?) => {$(
        async fn $method(&self,request:$params,ctx:Context)->Rpc<$result> {
            self.host.$method(request,ctx).await
        }
    )*};
}

macro_rules! delegate_notifications {
    ($($method:ident($params:ty)),* $(,)?) => {$(
        async fn $method(&self,notification:$params,ctx:NotificationContext<RoleServer>) {
            self.host.$method(notification,ctx).await;
        }
    )*};
}

// Keep host pages intact and append camera and router entries only once,
// at the end. Only resources have a second, independent series of pages.
macro_rules! combined_list {
    ($method:ident,$result:ident,$items:ident,$capability:ident,$routes:ident) => {
        async fn $method(&self, req: Option<PaginatedRequestParams>, ctx: Context) -> Rpc<$result> {
            let mut page = if self.host.get_info().capabilities.$capability.is_some() {
                self.host.$method(req, ctx.clone()).await?
            } else {
                super::server::first_page(req)?;
                $result::default()
            };
            if page.next_cursor.is_none() {
                if let Some(router) = &self.router {
                    page.$items.extend(router.$routes.list_all());
                }
                page.$items
                    .extend(self.cameras.$method(None, ctx).await?.$items);
                page.cache_scope = Some(CacheScope::Private);
                page.ttl_ms = Some(0);
            }
            Ok(page)
        }
    };
}

#[allow(deprecated)] // Delegate the legacy protocol's lifecycle too.
impl<H: ServerHandler> ServerHandler for Mounted<H> {
    fn get_info(&self) -> ServerConfig {
        self.initialized(self.host.get_info())
    }
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        self.host.supported_protocol_versions()
    }
    fn negotiate_initialize(&self, req: &InitializeRequestParams) -> Rpc<InitializeResult> {
        self.host
            .negotiate_initialize(req)
            .map(|info| self.initialized(info))
    }
    async fn initialize(
        &self,
        req: InitializeRequestParams,
        ctx: Context,
    ) -> Rpc<InitializeResult> {
        self.host
            .initialize(req, ctx)
            .await
            .map(|info| self.initialized(info))
    }
    async fn discover(&self, ctx: Context) -> Rpc<DiscoverResult> {
        let mut info = self.host.discover(ctx).await?;
        self.capabilities(&mut info.capabilities, false);
        Ok(info)
    }

    combined_list!(list_tools, ListToolsResult, tools, tools, tool_router);
    combined_list!(
        list_prompts,
        ListPromptsResult,
        prompts,
        prompts,
        prompt_router
    );

    fn get_tool(&self, name: &str) -> Option<Tool> {
        if self.cameras.owns_tool(name) {
            return self.cameras.get_tool(name);
        }
        self.router
            .as_ref()
            .and_then(|r| r.tool_router.get(name).cloned())
            .or_else(|| self.host.get_tool(name))
    }
    async fn call_tool(&self, req: CallToolRequestParams, ctx: Context) -> Rpc<CallToolResponse> {
        if self.cameras.owns_tool(&req.name) {
            return self.cameras.call_tool(req, ctx).await;
        }
        if let Some(router) = &self.router {
            if router.tool_router.map.contains_key(req.name.as_ref()) {
                return router
                    .tool_router
                    .call(ToolCallContext::new(&self.host, req, ctx))
                    .await;
            }
        }
        self.host.call_tool(req, ctx).await
    }
    async fn get_prompt(
        &self,
        req: GetPromptRequestParams,
        ctx: Context,
    ) -> Rpc<GetPromptResponse> {
        if prompt_name(&req.name) {
            return self.cameras.get_prompt(req, ctx).await;
        }
        if let Some(router) = &self.router {
            if router.prompt_router.has_route(&req.name) {
                return router
                    .prompt_router
                    .get_prompt(PromptContext::new(&self.host, req.name, req.arguments, ctx))
                    .await;
            }
        }
        self.host.get_prompt(req, ctx).await
    }
    async fn complete(&self, req: CompleteRequestParams, ctx: Context) -> Rpc<CompleteResult> {
        if req.r#ref.as_resource_uri() == Some(TEMPLATE)
            || req.r#ref.as_prompt_name().is_some_and(prompt_name)
        {
            return self.cameras.complete(req, ctx).await;
        }
        self.host.complete(req, ctx).await
    }
    async fn list_resources(
        &self,
        mut req: Option<PaginatedRequestParams>,
        ctx: Context,
    ) -> Rpc<ListResourcesResult> {
        if self.host.get_info().capabilities.resources.is_none() {
            return self.cameras.list_resources(req, ctx).await;
        }
        if let Some(cursor) = req.as_mut().and_then(|p| p.cursor.as_mut()) {
            if cursor.starts_with("visca/") {
                return self.cameras.list_resources(req, ctx).await;
            }
            *cursor = cursor
                .strip_prefix("host/")
                .ok_or_else(|| ErrorData::invalid_params("Invalid resource cursor", None))?
                .to_owned();
        }
        let mut page = self.host.list_resources(req, ctx.clone()).await?;
        if let Some(cursor) = page.next_cursor.as_mut() {
            cursor.insert_str(0, "host/");
        } else {
            let cameras = self.cameras.list_resources(None, ctx).await?;
            page.resources.extend(cameras.resources);
            page.next_cursor = cameras.next_cursor;
            page.cache_scope = Some(CacheScope::Private);
            page.ttl_ms = Some(0);
        }
        Ok(page)
    }
    async fn list_resource_templates(
        &self,
        req: Option<PaginatedRequestParams>,
        ctx: Context,
    ) -> Rpc<ListResourceTemplatesResult> {
        if self.host.get_info().capabilities.resources.is_none() {
            return self.cameras.list_resource_templates(req, ctx).await;
        }
        let mut page = self.host.list_resource_templates(req, ctx.clone()).await?;
        if page.next_cursor.is_none() {
            page.resource_templates.extend(
                self.cameras
                    .list_resource_templates(None, ctx)
                    .await?
                    .resource_templates,
            );
        }
        Ok(page)
    }
    async fn read_resource(
        &self,
        req: ReadResourceRequestParams,
        ctx: Context,
    ) -> Rpc<ReadResourceResponse> {
        if split_uri(&req.uri).is_some() || self.cameras.fleet.policy.skill && req.uri == SKILL_URI
        {
            return self.cameras.read_resource(req, ctx).await;
        }
        self.host.read_resource(req, ctx).await
    }
    async fn list_skills(
        &self,
        req: Option<PaginatedRequestParams>,
        ctx: Context,
    ) -> Rpc<ListSkillsResult> {
        if self.host.get_info().capabilities.skills().is_none() {
            return self.cameras.list_skills(req, ctx).await;
        }
        let mut page = self.host.list_skills(req, ctx.clone()).await?;
        if page.next_cursor.is_none() && self.cameras.fleet.policy.skill {
            page.skills
                .extend(self.cameras.list_skills(None, ctx).await?.skills);
        }
        Ok(page)
    }
    async fn get_skill(&self, req: GetSkillRequestParams, ctx: Context) -> Rpc<GetSkillResult> {
        if self.cameras.fleet.policy.skill && req.uri == SKILL_URI {
            return self.cameras.get_skill(req, ctx).await;
        }
        self.host.get_skill(req, ctx).await
    }

    fn accepted_subscription_filter(&self, req: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        let mut host = req.clone();
        if let Some(uris) = &mut host.resource_subscriptions {
            uris.retain(|uri| split_uri(uri).is_none());
        }
        let mut accepted = self
            .host
            .accepted_subscription_filter(&host)
            .unwrap_or_default()
            .intersection(&host);
        if let Some(uris) = self.cameras.filter(req).resource_subscriptions {
            accepted
                .resource_subscriptions
                .get_or_insert_default()
                .extend(uris);
        }
        Some(accepted)
    }
    async fn listen(&self, ctx: SubscriptionContext) -> Rpc<()> {
        let _listeners = self.cameras.listeners(&ctx)?;
        let accepted = ctx.accepted();
        if accepted.tools_list_changed == Some(true)
            || accepted.prompts_list_changed == Some(true)
            || accepted.resources_list_changed == Some(true)
            || accepted
                .resource_subscriptions
                .iter()
                .flatten()
                .any(|uri| split_uri(uri).is_none())
        {
            return self.host.listen(ctx).await;
        }
        ctx.cancelled().await;
        Ok(())
    }
    async fn subscribe(&self, req: SubscribeRequestParams, ctx: Context) -> Rpc<()> {
        if split_uri(&req.uri).is_some() {
            return self.cameras.subscribe(req, ctx).await;
        }
        self.host.subscribe(req, ctx).await
    }
    async fn unsubscribe(&self, req: UnsubscribeRequestParams, ctx: Context) -> Rpc<()> {
        if split_uri(&req.uri).is_some() {
            return self.cameras.unsubscribe(req, ctx).await;
        }
        self.host.unsubscribe(req, ctx).await
    }
    async fn on_initialized(&self, ctx: NotificationContext<RoleServer>) {
        if let Some(router) = &self.router {
            let _ = rmcp::Service::handle_notification(
                router.as_ref(),
                ClientNotification::InitializedNotification(InitializedNotification::default()),
                ctx,
            )
            .await;
        } else {
            self.host.on_initialized(ctx).await;
        }
    }
    async fn ping(&self, ctx: Context) -> Rpc<()> {
        self.host.ping(ctx).await
    }
    async fn on_roots_list_changed(&self, ctx: NotificationContext<RoleServer>) {
        self.host.on_roots_list_changed(ctx).await;
    }
    delegate_requests! {
        set_level(SetLevelRequestParams)->(),
        on_custom_request(CustomRequest)->CustomResult,
        get_task(GetTaskParams)->GetTaskResult,
        update_task(UpdateTaskParams)->(),
        cancel_task(CancelTaskParams)->(),
        read_resource_directory(ReadResourceDirectoryRequestParams)->ReadResourceDirectoryResult,
    }
    delegate_notifications! {
        on_cancelled(CancelledNotificationParam),
        on_progress(ProgressNotificationParam),
        on_custom_notification(CustomNotification),
    }
}
