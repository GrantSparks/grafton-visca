//! Keep the actual owner receipt on a bounded, session-scoped lease.
//! Re-observation never re-encodes, resubmits or retries the move.

use rmcp::model::ProgressNotificationParam;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, Notify},
    time::Instant,
};
use uuid::Uuid;

use super::{
    approval::Scope,
    catalog::{invalid, Job, Kind, Row},
    discovery::axes,
    events, guidance, lock,
    read::{millis, text, DEFAULT_TIMEOUT},
    result,
    session::Live,
    Context, Object, Target, ViscaServer,
};
use crate::{
    completion::{AppliedOnly, Targeted},
    observability::{DiagnosticEvent, DiagnosticPhase},
    r#async::Operation,
    CancellationOutcome, Error, OperationId, Result, Settlement,
};

const TTL: Duration = Duration::from_secs(120);
const CAPACITY: usize = 256;

enum Handle {
    Applied(Box<Operation<AppliedOnly>>),
    Targeted(Box<Operation<Targeted>>),
}

impl Handle {
    fn id(&self) -> OperationId {
        match self {
            Self::Applied(op) => op.id(),
            Self::Targeted(op) => op.id(),
        }
    }

    async fn applied(&mut self, timeout: Duration) -> Result<()> {
        match self {
            Self::Applied(op) => op.applied_with_timeout(timeout).await,
            Self::Targeted(op) => op.applied_with_timeout(timeout).await,
        }
    }

    async fn cancel(&mut self, timeout: Duration) -> Result<CancellationOutcome> {
        match self {
            Self::Applied(op) => op.cancel_with_timeout(timeout).await,
            Self::Targeted(op) => op.cancel_with_timeout(timeout).await,
        }
    }
}

struct Tracked {
    scope: Scope,
    generation: Uuid,
    expires: Instant,
    row: &'static Row,
    requested: Object,
    id: OperationId,
    handle: AsyncMutex<Handle>,
    applied: AtomicBool,
    ack: AtomicBool,
    interrupt: Notify,
}

#[derive(Default)]
pub(super) struct Operations(Mutex<HashMap<Uuid, Arc<Tracked>>>);

impl Operations {
    pub fn clear(&self) {
        lock(&self.0).clear();
    }

    fn insert(self: &Arc<Self>, tracked: Arc<Tracked>) -> Uuid {
        let reference = Uuid::new_v4();
        let expires = tracked.expires;
        let mut entries = lock(&self.0);
        // Only the reaper removes the last entry (or shutdown clears the
        // registry). One timer per nonempty registry bounds background work
        // even if a burst of admissions repeatedly evicts old references.
        let start = entries.is_empty();
        // Check the generation at lookup. An admission from the previous
        // connection can finish late and must never clear the new registry.
        if entries.len() >= CAPACITY {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, op)| op.expires)
                .map(|(key, _)| *key)
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(reference, tracked);
        if start {
            let registry = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut deadline = expires;
                loop {
                    tokio::time::sleep_until(deadline).await;
                    let Some(registry) = registry.upgrade() else {
                        break;
                    };
                    let mut entries = lock(&registry.0);
                    let now = Instant::now();
                    entries.retain(|_, op| op.expires > now);
                    let Some(next) = entries.values().map(|op| op.expires).min() else {
                        break;
                    };
                    deadline = next;
                }
            });
        }
        reference
    }
}

pub(super) async fn progress(ctx: &Context, step: u8, message: impl Into<String>) {
    if let Some(token) = ctx.meta.get_progress_token() {
        let notification =
            ProgressNotificationParam::new(token, f64::from(step)).with_message(message);
        let _ = tokio::time::timeout(
            Duration::from_millis(100),
            ctx.peer.notify_progress(notification),
        )
        .await;
    }
}

fn settlement(value: Settlement) -> Value {
    match value {
        Settlement::ProfileCompletion { axes: set } => {
            json!({"evidence":"profile_completion","axes":axes(Some(set))})
        }
        Settlement::ObservedStable {
            axes: set,
            window,
            tolerance,
        } => json!({"evidence":"observed_stable",
            "axes":axes(Some(set)),"window_ms":window.as_millis(),"tolerance":tolerance}),
    }
}

impl Tracked {
    async fn wait(
        &self,
        ctx: &Context,
        deadline: Instant,
        settle: bool,
        cancel: bool,
    ) -> Result<Value> {
        let remaining = || deadline.saturating_duration_since(Instant::now());
        if cancel {
            // Wake observers holding the receipt and those already queued
            // for it. Otherwise the FIFO receipt lock can delay cancellation
            // by the sum of the outstanding observation budgets.
            self.interrupt.notify_waiters();
            let mut handle = self.handle.lock().await;
            let outcome = handle.cancel(remaining()).await?;
            if outcome == CancellationOutcome::Completed {
                self.applied.store(true, Ordering::Release);
            }
            return Ok(
                json!({"status":"cancellation_resolved","outcome":outcome,"rest":"unverified"}),
            );
        }
        let observe = async {
            let mut handle = self.handle.lock().await;
            handle.applied(remaining()).await?;
            self.applied.store(true, Ordering::Release);
            if let (true, Handle::Targeted(op)) = (settle, &mut *handle) {
                progress(ctx, 3, "Protocol application confirmed").await;
                let evidence = op.settled_with_timeout(remaining()).await?;
                Ok(json!({"status":"settled","settlement":settlement(evidence)}))
            } else {
                Ok(json!({"status":"applied","rest":"unverified"}))
            }
        };
        tokio::select! {
            biased;
            _ = self.interrupt.notified() => Ok(json!({
                "status": "observation_interrupted",
                "error": {
                    "kind": "cancelled",
                    "message": "A cancellation request interrupted this wait.",
                    "recovery": "wait_again",
                    "requires_new_session": false,
                    "stage": "observation"
                },
                "rest": "unverified",
                "next_action": "Check the visca_cancel result or use visca_wait on this operation. Do not repeat the write."
            })),
            result = observe => result,
        }
    }

    /// Follow matching diagnostics only during an active observation.
    /// A resumed wait can see a later ACK without retaining a subscription
    /// for the entire lifetime of an idle reference.
    async fn watch_ack(&self, ctx: &Context, target: &Target, events: Option<events::Receiver>) {
        if self.row.stop()
            || self.ack.load(Ordering::Acquire)
            || self.applied.load(Ordering::Acquire)
        {
            return;
        }
        let mut rx = match events {
            Some(rx) => rx,
            None => {
                let Some(live) = target.current().filter(|l| l.generation == self.generation)
                else {
                    return;
                };
                let Ok(rx) = target.bus.events.subscribe(&live).await else {
                    return;
                };
                rx
            }
        };
        while let Some(update) = rx.recv().await {
            if matches!(update, events::Update::Event(DiagnosticEvent::Transition {
                id, to: DiagnosticPhase::Executing, ..
            }) if id == self.id)
            {
                if !self.ack.swap(true, Ordering::AcqRel) && !self.applied.load(Ordering::Acquire) {
                    progress(ctx, 2, "VISCA ACK observed").await;
                }
                break;
            }
        }
    }

    async fn observe(
        &self,
        ctx: &Context,
        target: &Target,
        reference: Uuid,
        args: &Object,
        cancel: bool,
        events: Option<events::Receiver>,
    ) -> Value {
        let wait = args
            .get("wait")
            .and_then(Value::as_str)
            .unwrap_or("applied");
        let deadline = Instant::now() + millis(args, "timeout_ms", DEFAULT_TIMEOUT);
        progress(
            ctx,
            1,
            format!("{} admitted operation {reference}", target.name),
        )
        .await;
        // A camera may offer both kinds of receipt. Only the referenced
        // operation can tell us which evidence is available for this wait.
        let unsupported_settlement = wait == "settled" && self.row.kind != Kind::Targeted;
        let mut value = if unsupported_settlement {
            let mut value = result::failure(&invalid(
                "This operation supports wait=applied. Only targeted moves support settlement.",
            ));
            value["error"]["field"] = json!("wait");
            value["error"]["expected"] = json!({"type":"string","const":"applied"});
            value
        } else if wait == "admitted" {
            json!({"status":"admitted","rest":"unverified"})
        } else {
            let observe = self.wait(ctx, deadline, wait == "settled", cancel);
            tokio::pin!(observe);
            let result = tokio::time::timeout_at(deadline, async {
                tokio::select! {
                    biased;
                    result = &mut observe => result,
                    _ = self.watch_ack(ctx, target, events), if !cancel => observe.await,
                }
            })
            .await
            .unwrap_or_else(|_| Err(Error::observation_timeout(self.id)));
            result.unwrap_or_else(|error| {
                target.failed(self.generation, &error);
                result::failure(&error)
            })
        };
        match value["status"].as_str() {
            Some("applied") => progress(ctx, 3, "Protocol application confirmed").await,
            Some("settled") => progress(ctx, 4, "Settlement evidence obtained").await,
            _ => {}
        }
        value["operation"] = json!(reference.to_string());
        value["admitted"] = json!(true);
        value["ack_observed"] = json!(self.ack.load(Ordering::Acquire));
        value["applied"] = json!(self.applied.load(Ordering::Acquire));
        value["expires_in_ms"] = json!(self
            .expires
            .saturating_duration_since(Instant::now())
            .as_millis());
        if unsupported_settlement
            || matches!(
                value["status"].as_str(),
                Some("admitted" | "observation_timeout" | "observation_interrupted")
            )
        {
            guidance::continue_observing(
                target,
                &mut value,
                wait == "settled" && !unsupported_settlement,
            );
        }
        value
    }
}

impl ViscaServer {
    pub(super) async fn observe(
        &self,
        ctx: &Context,
        target: &Target,
        args: &Object,
        cancel: bool,
    ) -> Result<Value> {
        let reference = Uuid::parse_str(text(args, "operation")?)
            .map_err(|_| invalid("Expected the returned operation reference"))?;
        let scope = self.fleet.policy.scope(ctx);
        let op = lock(&target.operations.0).get(&reference).cloned();
        let op = op
            .filter(|op| {
                op.expires > Instant::now() && scope == op.scope && target.is_current(op.generation)
            })
            .ok_or_else(|| {
                invalid("Unknown, expired or inaccessible operation. Check the camera, session and caller")
            })?;
        let value = op.observe(ctx, target, reference, args, cancel, None).await;
        Ok(result::command(target, op.row, &op.requested, value))
    }

    pub(super) async fn write(
        &self,
        ctx: &Context,
        target: &Arc<Target>,
        live: &Live,
        row: &'static Row,
        args: &Object,
    ) -> Result<Value> {
        let events = if row.selectable_wait() && args.get("wait").is_none_or(|v| v != "admitted") {
            // Subscribe before admission so an immediate ACK can be seen.
            target.bus.events.subscribe(live).await.ok()
        } else {
            None
        };
        if ctx.ct.is_cancelled()
            || !target.is_current(live.generation)
            || self.fleet.policy.access(ctx, &target.name) != super::Access::Control
        {
            return Err(invalid(
                "Request cancelled, camera reconnected or permission changed before submission",
            ));
        }
        let job = target.prepare(Some(live), row, args, false)?;
        let owner = live.owner();
        let handle = match job {
            Job::Plain(prepared) => {
                let receipt = owner.submit_command(prepared).await?;
                progress(ctx, 1, "Command admitted").await;
                return Ok(match receipt.wait().await {
                    Ok(()) => json!({"status":"applied","admitted":true,"applied":true}),
                    Err(error) => {
                        target.failed(live.generation, &error);
                        let mut value = result::failure(&error);
                        value["admitted"] = json!(true);
                        value["applied"] = json!(false);
                        value
                    }
                });
            }
            Job::Applied(prepared) => {
                if let Some(drive) = row.drive() {
                    return target
                        .drive(
                            live,
                            drive,
                            millis(args, "duration_ms", Duration::ZERO),
                            prepared,
                        )
                        .await;
                }
                Handle::Applied(Box::new(Operation::from_receipt(
                    owner.submit_operation(prepared).await?,
                )))
            }
            Job::Targeted(prepared) => Handle::Targeted(Box::new(Operation::from_receipt(
                owner.submit_operation(*prepared).await?,
            ))),
            Job::Read(_) => return Err(invalid("Expected a write")),
        };
        let tracked = Arc::new(Tracked {
            scope: self.fleet.policy.scope(ctx),
            generation: live.generation,
            expires: Instant::now() + TTL,
            row,
            requested: guidance::requested(args),
            id: handle.id(),
            handle: AsyncMutex::new(handle),
            applied: AtomicBool::new(false),
            ack: AtomicBool::new(false),
            interrupt: Notify::new(),
        });
        let reference = target.operations.insert(tracked.clone());
        Ok(tracked
            .observe(ctx, target, reference, args, false, events)
            .await)
    }
}
