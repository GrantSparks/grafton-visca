//! Expose one or more named cameras through the Model Context Protocol.
//!
//! The `mcp` feature adds a Tokio-backed [`rmcp::ServerHandler`] and the
//! `grafton-visca-mcp` stdio binary. `mcp-http` adds loopback Streamable HTTP.
//! Read-only is the default. Control can move real equipment. Keep the
//! movement area clear and provide an independent means of stopping it.
//!
//! ```no_run
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! use grafton_visca::{
//!     mcp::{Access, ViscaServer}, profiles::PtzOpticsG2,
//!     r#async::CameraSession, runtime::TokioRuntime,
//! };
//! use rmcp::ServiceExt;
//!
//! let session = CameraSession::<PtzOpticsG2>::connect_tcp(
//!     "192.0.2.10", TokioRuntime::from_current()?,
//! ).await?;
//! let server = ViscaServer::builder()
//!     .camera("lectern", session.camera())
//!     .access(Access::ReadOnly)
//!     .build()?;
//! server.clone().serve(rmcp::transport::stdio_pipes()).await?.waiting().await?;
//! server.shutdown().await?;
//! session.close().await?;
//! # Ok(()) }
//! ```
//!
//! See the [client and embedding guide](https://github.com/GrantSparks/grafton-visca/blob/main/docs/mcp.md)
//! for schemas, permissions, examples, recovery and shutdown.

mod approval;
mod capabilities;
mod catalog;
mod discovery;
mod drive;
mod events;
mod guidance;
#[cfg(feature = "mcp-http")]
mod http;
mod intent;
mod mount;
mod operation;
mod read;
mod resources;
mod result;
mod schema;
mod server;
mod session;
mod subscriptions;
mod tools;

pub use mount::Mounted;

use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, MutexGuard},
};

use rmcp::{service::RequestContext, RoleServer};
use serde_json::Value;

use crate::{profiles::CameraProfile, r#async::Camera, IndividualCameraId, Result, SessionConfig};

use self::session::Target;

type Context = RequestContext<RoleServer>;
type Object = serde_json::Map<String, Value>;
type Authorizer = dyn Fn(&Context, &str) -> Access + Send + Sync;
type Principal = dyn Fn(&Context) -> String + Send + Sync;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Maximum access to a named camera. Applies to discovery and execution.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[non_exhaustive]
pub enum Access {
    /// Omit this camera and refuse direct requests for it.
    Hidden,
    /// Permit discovery, inquiries, state reads and motion observation.
    #[default]
    ReadOnly,
    /// Also permit typed commands, operation management and explicit STOP.
    Control,
}

/// Which writes require a fresh, affirmative MCP form response.
/// STOP and release commands are always exempt for authorized controllers.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[non_exhaustive]
pub enum Confirmation {
    /// Rely on host authorization alone.
    #[default]
    None,
    /// Confirm preset store/clear and saving camera settings.
    Persistent,
    /// Confirm every write except STOP and release.
    All,
}

#[derive(Default)]
struct Policy {
    access: Access,
    authorize: Option<Arc<Authorizer>>,
    principal: Option<Arc<Principal>>,
    confirmation: Confirmation,
    skill: bool,
}

impl Policy {
    fn access(&self, ctx: &Context, name: &str) -> Access {
        self.authorize
            .as_ref()
            .map_or(self.access, |hook| self.access.min(hook(ctx, name)))
    }
}

/// Collects camera views and connection plans. Construction performs no I/O.
/// See the [module example](self).
#[derive(Default)]
#[must_use]
pub struct ViscaServerBuilder {
    views: Vec<(String, Camera)>,
    plans: Vec<(SessionConfig, Vec<(String, IndividualCameraId)>)>,
    raw: Vec<(String, String, Vec<u8>)>,
    policy: Policy,
}

impl fmt::Debug for ViscaServerBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViscaServerBuilder")
            .field("views", &self.views.len())
            .field("connections", &self.plans.len())
            .field("access", &self.policy.access)
            .finish_non_exhaustive()
    }
}

impl ViscaServerBuilder {
    /// Create an empty, read-only builder, as with [`ViscaServer::builder`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a typed or runtime-selected view, retaining the session, bus
    /// address, mount, tuning and submission class selected by the host.
    /// The host retains responsibility for closing the session.
    pub fn camera<P: CameraProfile>(
        mut self,
        name: impl Into<String>,
        camera: impl std::borrow::Borrow<Camera<P>>,
    ) -> Self {
        self.views
            .push((name.into(), camera.borrow().clone().into_any()));
        self
    }

    /// Register a lazy standard connection. Give every address in the
    /// [`SessionConfig`] a unique name. A serial bus uses one plan and one
    /// owner. A failed connection can be reopened by a subsequent call.
    pub fn connection(
        mut self,
        config: SessionConfig,
        targets: impl IntoIterator<Item = (impl Into<String>, IndividualCameraId)>,
    ) -> Self {
        self.plans.push((
            config,
            targets.into_iter().map(|(n, id)| (n.into(), id)).collect(),
        ));
        self
    }

    /// Set the access ceiling for this server. Defaults to [`Access::ReadOnly`].
    pub fn access(mut self, access: Access) -> Self {
        self.policy.access = access;
        self
    }

    /// Further restrict access by request and camera. Use authenticated host
    /// context, never a name or credential supplied in tool arguments.
    pub fn authorize(
        mut self,
        hook: impl Fn(&RequestContext<RoleServer>, &str) -> Access + Send + Sync + 'static,
    ) -> Self {
        self.policy.authorize = Some(Arc::new(hook));
        self
    }

    /// Bind request-scoped continuations to an authenticated host identity.
    /// Without this hook, request-scoped references are short-lived bearer
    /// capabilities. Legacy sessions are additionally matched by peer.
    pub fn principal(
        mut self,
        hook: impl Fn(&RequestContext<RoleServer>) -> String + Send + Sync + 'static,
    ) -> Self {
        self.policy.principal = Some(Arc::new(hook));
        self
    }

    /// Select optional human confirmation. Defaults to [`Confirmation::None`].
    pub fn confirmation(mut self, confirmation: Confirmation) -> Self {
        self.policy.confirmation = confirmation;
        self
    }

    /// Expose the read-only camera workflow as an MCP skill.
    pub fn workflow_skill(mut self, enabled: bool) -> Self {
        self.policy.skill = enabled;
        self
    }

    /// Add a host-reviewed, fixed VISCA inquiry to a camera's `raw` noun.
    /// Only control peers can use it. No peer can provide bytes, addresses,
    /// decoders or transport settings. The host must verify inquiry semantics.
    pub fn raw_inquiry(
        mut self,
        camera: impl Into<String>,
        property: impl Into<String>,
        frame: impl Into<Vec<u8>>,
    ) -> Self {
        self.raw
            .push((camera.into(), property.into(), frame.into()));
        self
    }

    /// Validate names, target registrations, connection plans and fixed
    /// inquiries. The first live call opens a managed connection.
    pub fn build(self) -> Result<ViscaServer> {
        session::build(self)
    }
}

struct Fleet {
    static_tools: std::sync::OnceLock<Vec<rmcp::model::Tool>>,
    subscriptions: subscriptions::LegacySubscriptions,
    approvals: approval::Approvals,
    targets: BTreeMap<String, Arc<Target>>,
    policy: Policy,
    closing: tokio::sync::watch::Sender<bool>,
}

/// A cloneable MCP handler. Clones share camera owners, operation tracking
/// and polling. Each request independently resolves access and target.
#[derive(Clone)]
pub struct ViscaServer {
    fleet: Arc<Fleet>,
}

impl fmt::Debug for ViscaServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViscaServer")
            .field("cameras", &self.fleet.targets.keys())
            .field("access", &self.fleet.policy.access)
            .finish_non_exhaustive()
    }
}

impl ViscaServer {
    /// Start with no cameras and read-only access. See the [module example](self).
    pub fn builder() -> ViscaServerBuilder {
        ViscaServerBuilder::default()
    }

    fn visible<'a>(&'a self, ctx: &'a Context) -> impl Iterator<Item = (&'a Arc<Target>, Access)> {
        self.fleet.targets.values().filter_map(|t| {
            let access = self.fleet.policy.access(ctx, &t.name);
            (access != Access::Hidden).then_some((t, access))
        })
    }

    fn select(&self, ctx: &Context, camera: Option<&str>) -> Result<(&Arc<Target>, Access)> {
        if *self.fleet.closing.borrow() {
            return Err(catalog::invalid("The camera service is shutting down"));
        }
        let target = match camera {
            Some(name) => self.fleet.targets.get(name),
            None if self.fleet.targets.len() == 1 => self.fleet.targets.values().next(),
            None => {
                return Err(catalog::invalid(
                    "Specify camera on every call. Use visca_cameras for names",
                ))
            }
        };
        target
            .and_then(|target| {
                let access = self.fleet.policy.access(ctx, &target.name);
                (access != Access::Hidden).then_some((target, access))
            })
            .ok_or_else(|| catalog::invalid("Unknown or inaccessible camera. Check visca_cameras"))
    }
}

#[cfg(test)]
mod tests;
