//! One connection lock per IP endpoint or serial bus. No lock is held
//! across a camera operation, inquiry, confirmation or client notification.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{watch, Mutex as AsyncMutex};
use uuid::Uuid;

use super::{
    catalog::{invalid, Input, Job, Kind, Row, ROWS},
    lock, Fleet, Object, ViscaServer, ViscaServerBuilder,
};
use crate::{
    async_session::camera_owner,
    config::TransportOptions,
    prepared::{self, ClassSelection},
    r#async::{Camera, Session},
    raw::InquiryRequest,
    request::{InquiryRetryClass, SubmissionClass},
    runtime::TokioRuntime,
    session_config::ValidatedTuning,
    state_cache::StateKey,
    Result, SessionConfig, TargetRegistration,
};

#[derive(Default)]
struct Connection {
    session: Option<Session>,
    generation: Uuid,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Bus {
    pub events: super::events::Events,
    config: Option<SessionConfig>,
    state: Mutex<Connection>,
    connect: AsyncMutex<()>,
}

impl Bus {
    async fn close(&self) -> Result<()> {
        let _guard = self.connect.lock().await;
        let session = lock(&self.state).session.take();
        if let Some(session) = session {
            session.close().await?;
        }
        Ok(())
    }
}

pub(super) struct Target {
    pub name: String,
    pub feeds: super::subscriptions::Feeds,
    pub drives: super::drive::Drives,
    pub operations: Arc<super::operation::Operations>,
    pub registration: TargetRegistration,
    pub bus: Arc<Bus>,
    view: Option<Camera>,
    pub raw: BTreeMap<String, InquiryRequest<Vec<u8>>>,
    pub last: Mutex<BTreeMap<(String, String), (Uuid, serde_json::Value)>>,
    forms: std::sync::OnceLock<Vec<super::discovery::Form>>,
    pub rows: Vec<&'static Row>,
    pub cache: Vec<StateKey>,
    pub closing: watch::Receiver<bool>,
}

#[derive(Clone)]
pub(super) struct Live {
    pub camera: Camera,
    pub generation: Uuid,
}

impl Live {
    pub fn owner(&self) -> &crate::runtime::owner::AsyncOwnerHandle {
        camera_owner(&self.camera)
    }
}

impl Target {
    pub(super) fn new(
        name: String,
        registration: TargetRegistration,
        bus: Arc<Bus>,
        view: Option<Camera>,
        closing: watch::Receiver<bool>,
    ) -> Result<Self> {
        if !valid_name(&name) {
            return Err(invalid(
                "Use a 1–64 character camera name with ASCII letters, digits, _ or -",
            ));
        }
        let profile = registration.profile();
        let rows: Vec<_> = ROWS.iter().filter(|row| row.permits(profile)).collect();
        // A write-only projection is a fallback only. A real inquiry wins
        // even if another profile stores the same property in StateCache.
        let cache = StateKey::ALL
            .iter()
            .copied()
            .filter(|key| {
                rows.iter().any(|row| row.cache_key() == Some(*key))
                    && !rows.iter().any(|r| {
                        r.kind == Kind::Read
                            && r.group.name() == key.noun_name()
                            && r.method == key.property_name()
                    })
            })
            .collect();
        Ok(Self {
            feeds: Default::default(),
            operations: Arc::default(),
            drives: Default::default(),
            last: Default::default(),
            forms: Default::default(),
            name,
            registration,
            bus,
            view,
            rows,
            cache,
            raw: BTreeMap::new(),
            closing,
        })
    }

    pub fn forms(&self) -> &[super::discovery::Form] {
        self.forms.get_or_init(|| self.build_forms())
    }

    pub fn uri(&self, noun: &str) -> String {
        format!("visca://cameras/{}/{noun}", self.name)
    }

    pub fn row(&self, noun: &str, method: &str) -> Option<&'static Row> {
        self.rows
            .iter()
            .copied()
            .find(|r| r.group.name() == noun && r.method == method)
    }

    pub fn generation(&self) -> Uuid {
        lock(&self.bus.state).generation
    }

    pub fn current(&self) -> Option<Live> {
        let state = lock(&self.bus.state);
        let camera = match &self.view {
            Some(camera) => camera.clone(),
            None => state
                .session
                .as_ref()?
                .camera(self.registration.target())
                .ok()?,
        };
        if camera_owner(&camera).terminal_error().is_some() || state.failed {
            return None;
        }
        Some(Live {
            camera,
            generation: state.generation,
        })
    }

    pub fn status(&self) -> &'static str {
        if self.current().is_some() {
            "online"
        } else if self.view.is_some() || {
            let state = lock(&self.bus.state);
            state.failed || state.session.is_some()
        } {
            "offline"
        } else {
            "unconnected"
        }
    }

    pub fn is_current(&self, generation: Uuid) -> bool {
        self.current()
            .is_some_and(|live| live.generation == generation)
            && !*self.closing.borrow()
    }

    pub fn failed(&self, generation: Uuid, error: &crate::Error) {
        if error.requires_new_session() {
            let mut state = lock(&self.bus.state);
            if state.generation == generation {
                state.failed = true;
            }
        }
    }

    pub async fn live(&self) -> Result<Live> {
        if *self.closing.borrow() {
            return Err(invalid("Service shutting down"));
        }
        if let Some(live) = self.current() {
            return Ok(live);
        }
        let Some(config) = &self.bus.config else {
            return Err(invalid(
                "Session offline. The embedding host must reopen it",
            ));
        };
        let _guard = self.bus.connect.lock().await;
        if *self.closing.borrow() {
            return Err(invalid("Service shutting down"));
        }
        if let Some(live) = self.current() {
            return Ok(live);
        }
        let old = lock(&self.bus.state).session.take();
        if let Some(session) = old {
            // Await transport release before reopening the same device.
            let _ = session.close().await;
        }
        let runtime = TokioRuntime::from_current()?;
        let result =
            tokio::time::timeout(Duration::from_secs(5), Session::connect(config, runtime)).await;
        let mut state = lock(&self.bus.state);
        state.failed = true;
        let session = result
            .map_err(|_| invalid("Camera connection timed out. Check the configured target"))??;
        let camera = session.camera(self.registration.target())?;
        let generation = Uuid::new_v4();
        *state = Connection {
            session: Some(session),
            generation,
            failed: false,
        };
        Ok(Live { camera, generation })
    }

    /// Prepare before any lazy connect, and repeat on the actual registered
    /// view after authorization. This also respects host changes to live tuning.
    pub fn prepare(
        &self,
        live: Option<&Live>,
        row: &Row,
        args: &Object,
        background: bool,
    ) -> Result<Job> {
        let (registration, tuning, mut class) = match live {
            Some(live) => {
                let camera = &live.camera;
                (
                    camera.registration(),
                    live.owner().validated_tuning(),
                    ClassSelection::from_handle_default(camera.submission_class()),
                )
            }
            None => {
                let tuning = self
                    .bus
                    .config
                    .as_ref()
                    .map(SessionConfig::tuning)
                    .unwrap_or_default();
                (
                    &self.registration,
                    ValidatedTuning::validate(tuning, [self.registration.profile()])?,
                    ClassSelection::Request,
                )
            }
        };
        if background {
            class = ClassSelection::Handle(SubmissionClass::Background);
        }
        (row.prepare)(&Input {
            registration,
            tuning,
            class,
            args,
        })
    }

    pub fn raw_job(&self, live: &Live, property: &str) -> Result<Job> {
        let request = self
            .raw
            .get(property)
            .ok_or_else(|| invalid("Unknown host inquiry"))?;
        let prepared = prepared::prepare_inquiry(
            request,
            live.camera.registration(),
            live.owner().validated_tuning(),
            ClassSelection::Request,
        )?;
        Ok(Job::read(prepared, "raw"))
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(super) fn build(builder: ViscaServerBuilder) -> Result<ViscaServer> {
    let (closing, rx) = watch::channel(false);
    let mut targets = BTreeMap::<String, Target>::new();
    for (name, view) in builder.views {
        let mut bus = Arc::default();
        for other in targets.values() {
            if let Some(camera) = &other.view {
                if camera_owner(&view).same_session(camera_owner(camera)) {
                    if view.target() == camera.target() {
                        return Err(invalid("Register each camera address only once"));
                    }
                    bus = other.bus.clone();
                }
            }
        }
        let target = Target::new(
            name.clone(),
            view.registration().clone(),
            bus,
            Some(view),
            rx.clone(),
        )?;
        if targets.insert(name, target).is_some() {
            return Err(invalid("Duplicate camera name"));
        }
    }

    let mut endpoints = BTreeSet::new();
    for (config, names) in builder.plans {
        let plan = config.connection_plan()?;
        let serial = matches!(config.transport(), TransportOptions::Serial { .. });
        if serial && !cfg!(feature = "transport-serial-tokio") {
            return Err(invalid("Serial connections require transport-serial-tokio"));
        }
        let endpoint = plan.transport.endpoint();
        let key = if serial {
            endpoint
        } else {
            endpoint.to_ascii_lowercase()
        };
        if !endpoints.insert((serial, key)) {
            return Err(invalid(
                "Duplicate endpoint. Register serial addresses in one connection",
            ));
        }
        let mut remaining: BTreeSet<_> = config.targets().collect();
        let bus = Arc::new(Bus {
            config: Some(config.clone()),
            ..Bus::default()
        });
        for (name, id) in names {
            if !remaining.remove(&id) {
                return Err(invalid("Unknown or duplicate camera address"));
            }
            let reg = config
                .registration(id)
                .ok_or_else(|| invalid("Unknown address"))?;
            let target = Target::new(name.clone(), reg.clone(), bus.clone(), None, rx.clone())?;
            if targets.insert(name, target).is_some() {
                return Err(invalid("Duplicate camera name"));
            }
        }
        if !remaining.is_empty() {
            return Err(invalid("Give every registered camera an individual name"));
        }
    }
    if targets.is_empty() {
        return Err(invalid("Register at least one camera"));
    }
    for (name, property, frame) in builder.raw {
        let target = targets
            .get_mut(&name)
            .ok_or_else(|| invalid("Unknown raw inquiry camera"))?;
        if !valid_name(&property)
            || frame.get(1) != Some(&0x09)
            || frame.first().copied() != Some(0x80 + target.registration.target().value())
            || frame[..frame.len() - 1].contains(&0xff)
        {
            return Err(invalid(
                "Expected a named, single inquiry addressed to this camera",
            ));
        }
        let request = InquiryRequest::from_fn(
            frame,
            |reply| Ok(reply.to_vec()),
            InquiryRetryClass::Never,
            SubmissionClass::Normal,
        )?;
        prepared::prepare_inquiry(
            &request,
            &target.registration,
            ValidatedTuning::validate(Default::default(), [target.registration.profile()])?,
            ClassSelection::Request,
        )?;
        if target.raw.insert(property, request).is_some() {
            return Err(invalid("Duplicate raw inquiry"));
        }
    }
    let targets = targets.into_iter().map(|(n, t)| (n, Arc::new(t))).collect();
    Ok(ViscaServer {
        fleet: Arc::new(Fleet {
            static_tools: Default::default(),
            subscriptions: Default::default(),
            approvals: Default::default(),
            targets,
            policy: builder.policy,
            closing,
        }),
    })
}

impl ViscaServer {
    /// Stop accepting calls, drain outstanding drive safeguards, then close
    /// managed buses. Host-provided sessions remain open. Await this before
    /// shutting down Tokio. An error means motion may still need attention.
    pub async fn shutdown(&self) -> Result<()> {
        self.fleet.closing.send_replace(true);
        let mut result = Ok(());
        for target in self.fleet.targets.values() {
            result = result.and(target.drives.drain().await);
        }
        for target in self.fleet.targets.values() {
            target.operations.clear();
            result = result.and(target.bus.close().await);
        }
        result
    }
}
