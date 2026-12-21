//! One producer per observed URI. Slow listeners coalesce updates in a
//! watch channel and never hold up a camera or another peer.

use super::{
    events, lock, resources::split_uri, result, server::Rpc, Access, Context, Fleet, Target,
    ViscaServer,
};
use crate::{
    observability::{DiagnosticEvent, DiagnosticOutcome},
    IndividualCameraId,
};
use rmcp::{
    model::{InitializeRequestParams, ResourceUpdatedNotificationParam, SubscriptionFilter},
    service::{SubscriptionContext, SubscriptionSink},
    ErrorData,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::watch,
    task::{AbortHandle, JoinSet},
};

struct Sample {
    session: Option<uuid::Uuid>,
    data: Value,
    time: SystemTime,
}

type Feed = watch::Sender<Option<Sample>>;

#[derive(Default)]
pub(super) struct Feeds(Mutex<BTreeMap<String, Weak<Feed>>>);

impl Target {
    pub fn latest(&self, noun: &str) -> Option<Value> {
        let feed = lock(&self.feeds.0).get(noun)?.upgrade()?;
        let session = self.current().map(|live| live.generation);
        let current = feed.borrow();
        let sample = current.as_ref().filter(|s| s.session == session)?;
        let mut value = sample.data.clone();
        value["sampled_at_ms"] = json!(sample.time.duration_since(UNIX_EPOCH).ok()?.as_millis());
        Some(value)
    }

    fn publish(&self, tx: &Feed, data: Value, force: bool) {
        let session = self.current().map(|live| live.generation);
        tx.send_if_modified(move |current| {
            let changed = force
                || current
                    .as_ref()
                    .is_none_or(|s| s.session != session || s.data != data);
            *current = Some(Sample {
                session,
                data,
                time: SystemTime::now(),
            });
            changed
        });
    }
}

fn belongs_to(event: &DiagnosticEvent, id: IndividualCameraId) -> bool {
    use DiagnosticEvent::*;
    match event {
        Admitted { target, .. }
        | AdmissionRejected { target, .. }
        | FrameReceived { target, .. }
        | Transition { target, .. }
        | WriteFinished { target, .. }
        | RetryScheduled { target, .. }
        | DeadlineExpired { target, .. }
        | CancellationRecorded { target, .. }
        | CancellationObserved { target, .. }
        | AppliedState { target, .. }
        | StateInvalidated { target, .. }
        | Terminal { target, .. } => *target == id,
        SessionEnded { .. } => true,
        Ignored { .. } => false,
    }
}

impl Target {
    fn feed(self: &Arc<Self>, noun: &str) -> watch::Receiver<Option<Sample>> {
        let mut feeds = lock(&self.feeds.0);
        if let Some(tx) = feeds
            .get(noun)
            .and_then(Weak::upgrade)
            .filter(|tx| tx.receiver_count() > 0)
        {
            let mut rx = tx.subscribe();
            if rx.borrow().is_some() {
                rx.mark_changed();
            }
            return rx;
        }
        let (tx, rx) = watch::channel(None);
        let tx = Arc::new(tx);
        feeds.insert(noun.to_owned(), Arc::downgrade(&tx));
        let target = self.clone();
        let noun = noun.to_owned();
        let mut closing = self.closing.clone();
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _=tx.closed()=>{},
                _=closing.wait_for(|v|*v)=>{},
                _=target.poll(&noun,&tx)=>{},
            }
        });
        rx
    }

    async fn poll(&self, noun: &str, tx: &Feed) {
        let period = self
            .registration
            .profile()
            .timing()
            .inquiry_spacing()
            .max(Duration::from_millis(500));
        let mut events: Option<events::Receiver> = None;
        let mut gap = false;
        loop {
            if noun == "diagnostics" && events.is_none() {
                let stream = async {
                    let live = self.live().await?;
                    self.bus.events.subscribe(&live).await
                }
                .await;
                match stream {
                    Ok(rx) => events = Some(rx),
                    Err(e) => {
                        self.publish(tx, result::scoped(self, noun, result::failure(&e)), false)
                    }
                }
            } else if noun == "capabilities" {
                // Changes to availability invalidate this resource. Its
                // contents always use the requesting peer's access level.
                self.publish(tx, json!(self.status()), false);
            } else if noun != "diagnostics" {
                let data = self.snapshot(noun, true).await;
                self.publish(tx, data, gap);
                gap = false;
                if events.is_none() {
                    if let Some(live) = self.current() {
                        events = self.bus.events.subscribe(&live).await.ok();
                    }
                }
            }
            let Some(rx) = &mut events else {
                tokio::time::sleep(period).await;
                continue;
            };
            let tick = tokio::time::sleep(period);
            tokio::pin!(tick);
            loop {
                let received = tokio::select! {
                    biased;
                    _=&mut tick=>break,
                    event=rx.recv()=>event,
                };
                // A buffered event from a retired connection can never
                // invalidate, or be presented as, evidence for its replacement.
                if rx.generation != self.generation() {
                    events = None;
                    gap = true;
                    break;
                }
                match received {
                    Some(events::Update::Event(event))
                        if belongs_to(&event, self.registration.target()) =>
                    {
                        if noun == "diagnostics" {
                            self.publish(
                                tx,
                                result::scoped(
                                    self,
                                    noun,
                                    json!({"status":"observed","event":event}),
                                ),
                                true,
                            );
                        } else if match event {
                            DiagnosticEvent::AppliedState { key, .. }
                            | DiagnosticEvent::StateInvalidated { key, .. } => {
                                key.noun_name() == noun
                            }
                            DiagnosticEvent::Terminal {
                                outcome: DiagnosticOutcome::Applied,
                                ..
                            }
                            | DiagnosticEvent::SessionEnded { .. } => true,
                            _ => false,
                        } {
                            break;
                        }
                    }
                    Some(events::Update::Event(_)) => {}
                    Some(events::Update::Gap) | None => {
                        gap = true;
                        if noun == "diagnostics" {
                            self.publish(
                                tx,
                                result::scoped(
                                    self,
                                    noun,
                                    json!({"status":"gap","next_action":"Read current state with visca_read."}),
                                ),
                                true,
                            );
                        }
                        if received.is_none() {
                            events = None;
                            tokio::time::sleep(period).await;
                        }
                        break;
                    }
                }
            }
        }
    }
}

struct Legacy {
    peer: Weak<InitializeRequestParams>,
    uri: String,
    task: AbortHandle,
}

impl Drop for Legacy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(super) struct LegacySubscriptions(Mutex<Vec<Legacy>>);

async fn forward(
    fleet: Weak<Fleet>,
    ctx: Context,
    uri: String,
    sink: Option<SubscriptionSink>,
    mut feed: watch::Receiver<Option<Sample>>,
) {
    let Some((name, _)) = split_uri(&uri) else {
        return;
    };
    loop {
        let changed = tokio::select! {
            change=feed.changed()=>if change.is_err() {return;} else {true},
            _=tokio::time::sleep(Duration::from_millis(500))=>false,
        };
        if ctx.peer.is_transport_closed()
            || fleet.upgrade().is_none_or(|f| {
                *f.closing.borrow() || f.policy.access(&ctx, name) == Access::Hidden
            })
        {
            return;
        }
        if !changed {
            continue;
        }
        let send = async {
            if let Some(sink) = &sink {
                sink.notify_resource_updated(uri.clone()).await.is_ok()
            } else {
                #[allow(deprecated)]
                ctx.peer
                    .notify_resource_updated(ResourceUpdatedNotificationParam::new(uri.clone()))
                    .await
                    .is_ok()
            }
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(5), send).await,
            Ok(true)
        ) {
            return;
        }
    }
}

impl ViscaServer {
    // rmcp negotiates this filter before providing a request context.
    // With dynamic authorization match only the namespace here, so the
    // acknowledgement cannot reveal whether a name is configured.
    pub(super) fn filter(&self, requested: &SubscriptionFilter) -> SubscriptionFilter {
        let mut accepted = SubscriptionFilter::new();
        let uris: BTreeSet<_> = requested
            .resource_subscriptions
            .iter()
            .flatten()
            .filter(|uri| {
                split_uri(uri).is_some_and(|(name, noun)| {
                    self.fleet.policy.authorize.is_some()
                        || self.fleet.targets.get(name).is_some_and(|t| {
                            self.fleet.policy.access != Access::Hidden && t.subscribable(noun)
                        })
                })
            })
            .cloned()
            .collect();
        if !uris.is_empty() {
            accepted.resource_subscriptions = Some(uris.into_iter().collect());
        }
        accepted
    }

    fn subscription<'a>(&self, ctx: &Context, uri: &'a str) -> Rpc<(&Arc<Target>, &'a str)> {
        let (target, _, noun) = self.resolve(ctx, uri)?;
        if !target.subscribable(noun) {
            return Err(ErrorData::invalid_params(
                "Resource has no live state",
                None,
            ));
        }
        Ok((target, noun))
    }

    pub(super) fn listeners(&self, ctx: &SubscriptionContext) -> Rpc<JoinSet<()>> {
        let mut jobs = JoinSet::new();
        let request = ctx.request_context();
        let uris = ctx
            .accepted()
            .resource_subscriptions
            .iter()
            .flatten()
            .filter(|uri| split_uri(uri).is_some())
            .collect::<BTreeSet<_>>();
        // Validate the whole set before starting any I/O.
        let selected = uris
            .into_iter()
            .map(|uri| self.subscription(request, uri).map(|(t, n)| (uri, t, n)))
            .collect::<Rpc<Vec<_>>>()?;
        for (uri, target, noun) in selected {
            jobs.spawn(forward(
                Arc::downgrade(&self.fleet),
                request.clone(),
                uri.clone(),
                Some(ctx.sink().clone()),
                target.feed(noun),
            ));
        }
        Ok(jobs)
    }

    pub(super) fn legacy_subscription(&self, ctx: Context, uri: String, add: bool) -> Rpc<()> {
        let peer = ctx
            .peer
            .peer_info()
            .ok_or_else(|| ErrorData::invalid_request("Use subscriptions/listen", None))?;
        let peer = Arc::downgrade(&peer);
        let mut active = lock(&self.fleet.subscriptions.0);
        active.retain(|s| !s.task.is_finished() && (add || s.uri != uri || !s.peer.ptr_eq(&peer)));
        if !add || active.iter().any(|s| s.uri == uri && s.peer.ptr_eq(&peer)) {
            return Ok(());
        }
        let (target, noun) = self.subscription(&ctx, &uri)?;
        let task = tokio::spawn(forward(
            Arc::downgrade(&self.fleet),
            ctx,
            uri.clone(),
            None,
            target.feed(noun),
        ));
        active.push(Legacy {
            peer,
            uri,
            task: task.abort_handle(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_republish_unchanged_values_and_retired_session_samples_are_invisible(
    ) -> crate::Result<()> {
        let target = super::super::tests::target(crate::profiles::ProfileId::PtzOpticsG2)?;
        let (tx, mut rx) = watch::channel(None);
        let tx = Arc::new(tx);
        lock(&target.feeds.0).insert("zoom".into(), Arc::downgrade(&tx));
        let data = json!({"status":"snapshot"});
        target.publish(&tx, data.clone(), false);
        rx.borrow_and_update();
        target.publish(&tx, data.clone(), false);
        assert!(matches!(rx.has_changed(), Ok(false)));
        target.publish(&tx, data, true);
        assert!(matches!(rx.has_changed(), Ok(true)));
        assert!(target.latest("zoom").is_some());
        tx.send_modify(|sample| {
            if let Some(sample) = sample {
                sample.session = Some(uuid::Uuid::new_v4());
            }
        });
        assert!(target.latest("zoom").is_none());
        Ok(())
    }
}
