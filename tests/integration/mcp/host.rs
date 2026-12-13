//! Use plain ServerHandler and Router hosts without rmcp's code-generation macros.
use super::*;
use rmcp::{
    handler::server::router::{prompt::PromptRoute, tool::ToolRoute, Router},
    service::SubscriptionContext,
    ServerHandler,
};

const HOST_URI: &str = "studio://plan";
type Context = RequestContext<RoleServer>;
type Params = Option<PaginatedRequestParams>;
type Rpc<T> = Result<T, ErrorData>;

struct Studio;

fn tool(name: &'static str) -> Tool {
    Tool::new(
        name,
        "Studio tool",
        json!({"type":"object"}).as_object().unwrap().clone(),
    )
}

fn page(req: Params) -> bool {
    match req.and_then(|r| r.cursor) {
        Some(cursor) => {
            assert_eq!(cursor, "visca/50");
            false
        }
        None => true,
    }
}

impl ServerHandler for Studio {
    fn get_info(&self) -> ServerConfig {
        let caps = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_resources_subscribe()
            .enable_resources_list_changed()
            .build();
        ServerConfig::new(caps)
            .with_server_info(Implementation::new("studio", "7.0.0"))
            .with_instructions("Stage manager instructions")
    }
    async fn list_tools(&self, req: Params, _: Context) -> Rpc<ListToolsResult> {
        let first = page(req);
        let mut result = ListToolsResult::with_all_items(vec![tool(if first {
            "host_first"
        } else {
            "host_last"
        })]);
        if first {
            result.next_cursor = Some("visca/50".into());
        }
        Ok(result)
    }
    async fn call_tool(&self, req: CallToolRequestParams, _: Context) -> Rpc<CallToolResponse> {
        assert!(req.name.starts_with("host_"));
        Ok(CallToolResult::structured(json!({"host":req.name})).into())
    }
    async fn list_resources(&self, req: Params, _: Context) -> Rpc<ListResourcesResult> {
        let first = page(req);
        let uri = if first { HOST_URI } else { "studio://script" };
        let mut result = ListResourcesResult::with_all_items(vec![Resource::new(uri, "Stage")]);
        if first {
            result.next_cursor = Some("visca/50".into());
        }
        Ok(result)
    }
    async fn read_resource(
        &self,
        req: ReadResourceRequestParams,
        _: Context,
    ) -> Rpc<ReadResourceResponse> {
        assert!(req.uri.starts_with("studio://"));
        Ok(
            ReadResourceResult::new(vec![ResourceContents::text("{\"studio\":true}", req.uri)])
                .into(),
        )
    }
    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        assert!(requested
            .resource_subscriptions
            .iter()
            .flatten()
            .all(|uri| uri.starts_with("studio://")));
        Some(
            SubscriptionFilter::builder()
                .resource_subscription(HOST_URI)
                .resources_list_changed()
                .build(),
        )
    }
    async fn listen(&self, ctx: SubscriptionContext) -> Rpc<()> {
        ctx.sink().notify_resource_updated(HOST_URI).await.unwrap();
        ctx.cancelled().await;
        Ok(())
    }
}

fn route<S: Send + Sync + 'static>() -> ToolRoute<S> {
    ToolRoute::new_dyn(tool("routed"), |_| {
        Box::pin(async { Ok(CallToolResult::structured(json!({"router":true})).into()) })
    })
}

#[tokio::test(start_paused = true)]
async fn full_mount_preserves_host_pages_identity_routes_and_subscription_filter() {
    let fake = FakeCamera::new(|frame, answer| {
        assert_eq!(frame, READ_ZOOM);
        answer.reply([0x90, 0x50, 0, 1, 0, 0, 0xff]);
    });
    let session = session(&fake).await;
    let mut builder =
        ViscaServer::builder().camera("lectern", session.camera::<AnyProfile>(CAMERA).unwrap());
    for i in 1..=5 {
        let cfg = SessionConfig::from_compile_time::<PtzOpticsG2>()
            .unwrap()
            .with_transport(grafton_visca::config::TransportOptions::tcp(format!(
                "192.0.2.{i}"
            )));
        builder = builder.connection(cfg, [(format!("wide{i}"), CAMERA)]);
    }
    let server = builder.access(Access::Control).build().unwrap();
    let client = connect(server.mount(Studio), Operator::default(), false).await;
    let info = client.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "studio");
    assert_eq!(
        info.instructions.as_deref(),
        Some("Stage manager instructions")
    );
    assert_eq!(
        info.capabilities.resources.as_ref().unwrap().list_changed,
        Some(true)
    );
    assert!(info.capabilities.skills().is_none());
    assert_eq!(
        call(&client, "host_first", json!({})).await["host"],
        "host_first"
    );
    let mut router = Router::new(Studio);
    router.tool_router.add_route(route());
    router.prompt_router.add_route(PromptRoute::new_dyn(
        Prompt::new("stage", Some("Stage"), None),
        |_| {
            Box::pin(async {
                Ok(
                    GetPromptResult::new(vec![PromptMessage::new_text(Role::User, "Stage prompt")])
                        .into(),
                )
            })
        },
    ));
    let modern = connect(server.mount_router(router), Operator::default(), true).await;
    let info = modern.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "studio");
    assert!(info.capabilities.resources.is_some());
    let tools = modern.list_all_tools().await.unwrap();
    let direct = connect(server.clone(), Operator::default(), true).await;
    let camera_tools = direct.list_all_tools().await.unwrap();
    assert!(camera_tools.len() > direct.list_tools(None).await.unwrap().tools.len());
    assert_eq!(json!(&tools[3..]), json!(camera_tools));
    for name in ["visca_cameras", "host_first", "host_last", "routed"] {
        assert_eq!(tools.iter().filter(|t| t.name == name).count(), 1);
    }
    assert_eq!(call(&modern, "routed", json!({})).await["router"], true);
    assert!(modern
        .get_prompt(GetPromptRequestParams::new("stage"))
        .await
        .is_ok());
    assert!(modern.list_all_prompts().await.unwrap().len() >= 3);
    let items = modern.list_all_resources().await.unwrap();
    assert!(items.len() > 50);
    assert_eq!(
        items.len(),
        items
            .iter()
            .map(|r| &r.uri)
            .collect::<std::collections::HashSet<_>>()
            .len()
    );
    assert_eq!(resource(&modern, HOST_URI).await, json!({"studio":true}));
    let filter = SubscriptionFilter::builder()
        .resource_subscriptions([HOST_URI, LECTERN])
        .build();
    let mut events = modern.listen(filter).await.unwrap();
    let mut changed = Vec::new();
    for _ in 0..2 {
        let ServerNotification::ResourceUpdatedNotification(note) = timeout(BUDGET, events.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
        else {
            panic!("update")
        };
        changed.push(note.params.uri);
    }
    assert!(changed.iter().any(|s| s == HOST_URI) && changed.iter().any(|s| s == LECTERN));
    events.cancel().await.unwrap();
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

pub(super) struct Empty;
impl ServerHandler for Empty {}

#[tokio::test(start_paused = true)]
async fn tools_and_prompts_can_be_merged_independently() {
    let fake = FakeCamera::new(|frame, answer| {
        if frame == READ_ZOOM {
            answer.reply([0x90, 0x50, 1, 0, 0, 0, 0xff]);
        } else {
            assert_eq!(frame, SET_ZOOM);
            answer.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
    });
    let session = session(&fake).await;
    let server = server(&session);
    let mut router = Router::new(Empty);
    router.tool_router.add_route(route());
    router.tool_router.merge(server.tool_router());
    let client = connect(router, Operator::default(), true).await;
    let info = client.peer_info().unwrap();
    assert!(
        info.capabilities.tools.is_some()
            && info.capabilities.resources.is_none()
            && info.capabilities.prompts.is_none()
    );
    assert_eq!(call(&client, "routed", json!({})).await["router"], true);
    let caps = call(
        &client,
        "visca_capabilities",
        json!({"group":"zoom","property":"position"}),
    )
    .await;
    assert_eq!(caps["properties"]["position"]["unit"], "position_code");
    call(&client, "visca_set_zoom", json!({"position":4096})).await;
    let reading = result(
        &client,
        "visca_read",
        json!({"group":"zoom","property":"position"}),
    )
    .await;
    assert_eq!(reading.structured_content.unwrap()["value"], 4096);
    assert!(!reading
        .content
        .iter()
        .any(|v| v.as_resource_link().is_some()));
    let mut router = Router::new(Empty);
    router.prompt_router.merge(server.prompt_router());
    let client = connect(router, Operator::default(), false).await;
    let prompt = client
        .get_prompt(GetPromptRequestParams::new("visca_preflight"))
        .await
        .unwrap();
    assert_eq!(prompt.messages.len(), 1);
    assert!(prompt.messages[0]
        .content
        .as_text()
        .unwrap()
        .text
        .contains("4096"));
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn unknown_tool_is_a_protocol_error_and_known_invalid_input_is_a_tool_error() {
    let fake = FakeCamera::silent();
    let camera = session(&fake).await;
    let server = server(&camera);
    let mut router = Router::new(Empty);
    router.tool_router.merge(server.tool_router());
    let clients = [
        connect(server.clone(), Operator::default(), false).await,
        connect(server.mount(Empty), Operator::default(), true).await,
        connect(router, Operator::default(), false).await,
    ];
    for client in clients {
        for args in [json!({}), json!({"camera":"lectern"})] {
            let answer = client.call_tool(request("visca_unknown_tool", args)).await;
            assert!(
                matches!(answer, Err(rmcp::service::ServiceError::McpError(err))
                if err.code == ErrorCode::INVALID_PARAMS)
            );
        }
        for value in [32767, 55555] {
            let invalid = error(&client, "visca_set_zoom", json!({"position":value})).await;
            assert_eq!(invalid["camera"], "lectern");
            assert_eq!(invalid["error"]["expected"]["maximum"], 16384);
        }
    }
    assert!(fake.writes().is_empty());
    server.shutdown().await.unwrap();
    camera.close().await.unwrap();
}
