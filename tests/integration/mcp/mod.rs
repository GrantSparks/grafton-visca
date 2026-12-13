//! Exercise the public MCP contract with rmcp's own clients. Scripted
//! camera expectations are literal VISCA frames independent of discovery.

use std::{sync::Arc, time::Duration};

use grafton_visca::{
    config::SessionConfig,
    mcp::{Access, Confirmation, ViscaServer},
    profiles::{AnyProfile, ProfileId, PtzOpticsG2},
    r#async::Session,
    runtime::TokioExecutor,
    types::IndividualCameraId,
};
use grafton_visca_test_support::fake_camera::{self, FakeCamera};
use rmcp::{
    model::*,
    service::{NotificationContext, RequestContext, RunningService},
    ClientHandler, ClientLifecycleMode, ClientServiceExt, ErrorData, RoleClient, RoleServer,
    Service, ServiceExt,
};
use serde_json::{json, Value};
use tokio::{sync::broadcast, time::timeout};

mod approval;
mod connections;
mod discovery;
mod host;
mod motion;
mod subscriptions;
mod transport;
mod wire;
mod workflow;

const BUDGET: Duration = Duration::from_secs(10);
const LECTERN: &str = "visca://cameras/lectern/zoom";
const READ_ZOOM: &[u8] = &[0x81, 0x09, 0x04, 0x47, 0xff];
const SET_ZOOM: &[u8] = &[0x81, 0x01, 0x04, 0x47, 1, 0, 0, 0, 0xff];
const CAMERA: IndividualCameraId = IndividualCameraId::CAMERA_1;

type Client = RunningService<RoleClient, Operator>;

fn mode(modern: bool) -> ClientLifecycleMode {
    if modern {
        ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        }
    } else {
        ClientLifecycleMode::Initialize
    }
}

#[derive(Clone)]
struct Operator {
    name: &'static str,
    approve: Option<bool>,
    updates: broadcast::Sender<String>,
    forms: broadcast::Sender<String>,
    progress: broadcast::Sender<f64>,
    delay: Option<Arc<tokio::sync::Notify>>,
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            name: "operator",
            approve: Some(true),
            updates: broadcast::channel(32).0,
            forms: broadcast::channel(32).0,
            progress: broadcast::channel(32).0,
            delay: None,
        }
    }
}

impl ClientHandler for Operator {
    fn get_info(&self) -> ClientConfig {
        let caps = if self.approve.is_some() {
            ClientCapabilities::builder().enable_elicitation().build()
        } else {
            ClientCapabilities::default()
        };
        ClientConfig::new(caps, Implementation::new(self.name, "1.0.0"))
            .with_protocol_version(ProtocolVersion::V_2025_11_25)
    }

    async fn create_elicitation(
        &self,
        req: ElicitRequestParams,
        _: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        let ElicitRequestParams::FormElicitationParams { message, .. } = req else {
            panic!("expected a form")
        };
        let _ = self.forms.send(message);
        if let Some(delay) = &self.delay {
            delay.notified().await;
        }
        if self.approve == Some(true) {
            Ok(ElicitResult::new(ElicitationAction::Accept).with_content(json!({"approve":true})))
        } else {
            Ok(ElicitResult::new(ElicitationAction::Decline))
        }
    }

    async fn on_resource_updated(
        &self,
        p: ResourceUpdatedNotificationParam,
        _: NotificationContext<RoleClient>,
    ) {
        let _ = self.updates.send(p.uri);
    }
    async fn on_progress(&self, p: ProgressNotificationParam, _: NotificationContext<RoleClient>) {
        let _ = self.progress.send(p.progress);
    }
}

async fn connect(service: impl Service<RoleServer>, operator: Operator, modern: bool) -> Client {
    let (a, b) = tokio::io::duplex(65536);
    tokio::spawn(async move {
        let server = service.serve(a).await.expect("MCP handler");
        server.waiting().await.expect("MCP shutdown");
    });
    timeout(BUDGET, operator.serve_with_lifecycle(b, mode(modern)))
        .await
        .expect("handshake")
        .expect("client")
}

async fn session(fake: &FakeCamera) -> Session {
    Session::open(
        fake.async_wire(),
        &SessionConfig::from_compile_time::<PtzOpticsG2>().unwrap(),
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .expect("open session")
}

fn server(session: &Session) -> ViscaServer {
    ViscaServer::builder()
        .camera("lectern", session.camera::<PtzOpticsG2>(CAMERA).unwrap())
        .access(Access::Control)
        .build()
        .unwrap()
}

fn read(camera: &str) -> Value {
    json!({"camera":camera,"group":"zoom","property":"position"})
}

fn request(tool: &str, args: Value) -> CallToolRequestParams {
    CallToolRequestParams::new(tool.to_owned()).with_arguments(args.as_object().unwrap().clone())
}

async fn result(client: &Client, tool: &str, args: Value) -> CallToolResult {
    timeout(BUDGET, client.call_tool(request(tool, args)))
        .await
        .expect("tools/call deadline")
        .expect("tool result")
}

async fn call(client: &Client, tool: &str, args: Value) -> Value {
    let answer = result(client, tool, args).await;
    let data = answer.structured_content.expect("structuredContent");
    assert_ne!(answer.is_error, Some(true), "{tool} failed: {data}");
    let text = &answer.content[0].as_text().expect("text fallback").text;
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), data);
    data
}

async fn follow(client: &Client, next: &Value) -> Value {
    call(
        client,
        next["name"].as_str().expect("tool name"),
        next["arguments"].clone(),
    )
    .await
}

async fn error(client: &Client, tool: &str, args: Value) -> Value {
    let answer = result(client, tool, args).await;
    let data = answer.structured_content.expect("structured error");
    assert_eq!(answer.is_error, Some(true), "{tool} succeeded: {data}");
    assert!(data["next_action"].is_string(), "{data}");
    data
}

async fn resource(client: &Client, uri: &str) -> Value {
    let answer = timeout(
        BUDGET,
        client.read_resource(ReadResourceRequestParams::new(uri)),
    )
    .await
    .unwrap()
    .unwrap();
    let ResourceContents::TextResourceContents {
        uri: actual, text, ..
    } = &answer.contents[0]
    else {
        panic!("JSON resource")
    };
    assert_eq!(actual, uri);
    serde_json::from_str(text).unwrap()
}
