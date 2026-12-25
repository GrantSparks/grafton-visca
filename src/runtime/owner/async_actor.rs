//! Runtime-neutral async owner actor and its handle over the shared boundary.

#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
use super::TransmissionMeta;
use std::{
    future::Future,
    pin::{pin, Pin},
    sync::Arc,
    task::Poll,
    time::{Duration, Instant},
};

use flume::r#async::RecvStream;
use futures_lite::{future, Stream, StreamExt};

use crate::{
    executor::{Executor, ResettableTimer},
    Error,
};

use super::boundary::{
    AdmissionBoundary, BoundaryReceivers, CancellationBoundary, ControlBoundary, OwnerHandleCore,
    OwnerSnapshot, RetainedBoundary,
};
use super::receipt::{ObservationWake, OperationReceipt, TerminalWake};
use super::shell::{
    ClassifiedEvent, NonBoundaryEvent, OwnerEvent, OwnerShellCore, SelectedOwnerInput, TurnStep,
};
use super::{
    CancellationObserver, OwnerPolicy, OwnerReceive, OwnerState, RetainedStreamInput,
    TerminalObserver, WireWrite, WriteOutcome,
};

#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
use super::turn::Source;
use super::turn::{
    BoundaryPoll, BoundarySource, NonBoundarySource, PlannedTurn, ReceiveArm, Selection,
    SelectionPoll, TimerArm, TurnOutcome, TurnPlan,
};
#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
use super::{receipt::CommandReceipt, CancellationRequest, ReceiptCore, RuntimeRequest};
#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
use super::{
    MAXIMUM_TRANSIENT_RECEIVE_PAUSE, TRANSIENT_RECEIVE_FAULT_LIMIT, TRANSIENT_RECEIVE_FAULT_RESET,
    TRANSIENT_RECEIVE_FAULT_SPAN, TRANSIENT_RECEIVE_PAUSE,
};
use crate::runtime::engine::Effect;

/// Select one actor event as planned by the [`OwnerCoordinator`]. The caller
/// has already mapped the selection's receive and timer arms onto `receive`
/// and `timer`. A disconnected shutdown, cancellation or control lane never
/// becomes ready; a disconnected admission lane is reported.
async fn select_actor_event<'a, Receive, Timer>(
    selection: Selection,
    turn: PlannedTurn<'a, RetainedBoundary>,
    receive: Receive,
    lanes: &mut ActorLanes,
    timer: Timer,
) -> SelectedOwnerInput<'a>
where
    Receive: Future<Output = NonBoundaryEvent>,
    Timer: Future<Output = NonBoundaryEvent>,
{
    let mut receive = pin!(receive);
    let mut timer = pin!(timer);
    let mut turn = Some(turn);
    future::poll_fn(|context| {
        let Some(planned) = turn.take() else {
            return Poll::Pending;
        };
        match planned.poll_in_order(
            selection,
            context,
            |_, source, context| match source {
                NonBoundarySource::Receive => receive.as_mut().poll(context),
                NonBoundarySource::Timer => timer.as_mut().poll(context),
                NonBoundarySource::Shutdown => match lanes.shutdown.as_mut().poll_next(context) {
                    Poll::Ready(Some(())) => Poll::Ready(NonBoundaryEvent::Shutdown),
                    Poll::Ready(None) | Poll::Pending => Poll::Pending,
                },
                NonBoundarySource::Control => match lanes.control.as_mut().poll_next(context) {
                    Poll::Ready(Some(value)) => Poll::Ready(NonBoundaryEvent::Control(value)),
                    Poll::Ready(None) | Poll::Pending => Poll::Pending,
                },
            },
            |source, context| match source {
                BoundarySource::Cancellation => {
                    match lanes.cancellations.as_mut().poll_next(context) {
                        Poll::Ready(Some(value)) => {
                            let _ = lanes.halt_capacity.try_send(());
                            Poll::Ready(BoundaryPoll::Boundary(RetainedBoundary::Cancellation(
                                value,
                            )))
                        }
                        Poll::Ready(None) | Poll::Pending => Poll::Pending,
                    }
                }
                BoundarySource::Admission if lanes.draining_drives => Poll::Pending,
                BoundarySource::Admission => {
                    lanes
                        .admissions
                        .as_mut()
                        .poll_next(context)
                        .map(|value| match value {
                            Some(value) => {
                                BoundaryPoll::Boundary(RetainedBoundary::Admission(value))
                            }
                            None => BoundaryPoll::Other(NonBoundaryEvent::AdmissionDisconnected),
                        })
                }
            },
        ) {
            SelectionPoll::Ready(input) => Poll::Ready(input),
            SelectionPoll::Pending(parked) => {
                turn = Some(parked);
                Poll::Pending
            }
        }
    })
    .await
}

/// Yield one poll to the current executor without depending on a runtime.
///
/// A ready transport can otherwise keep this actor inside one executor poll:
/// merely placing the pending boundary futures first still falls through to the
/// ready receive.  Returning `Pending` once lets callers and timers enqueue
/// before the forced boundary-first turn is selected.
async fn cooperative_yield() {
    let mut yielded = false;
    std::future::poll_fn(move |context| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

trait OwnerClock: Send + Sync + 'static {
    fn now(&self) -> Instant;
    fn diagnostic_timer(&self, deadline: Instant) -> Pin<Box<dyn ResettableTimer>>;
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

impl<R> OwnerClock for R
where
    R: Executor,
{
    fn now(&self) -> Instant {
        Executor::now(self)
    }

    fn diagnostic_timer(&self, deadline: Instant) -> Pin<Box<dyn ResettableTimer>> {
        Box::pin(Executor::timer(self, deadline))
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(Executor::sleep(self, duration))
    }
}

#[derive(Clone)]
pub(crate) struct BoundClock(Arc<dyn OwnerClock>);

impl BoundClock {
    fn from_shared<R: Executor>(runtime: Arc<R>) -> Self {
        Self(runtime)
    }

    pub(crate) fn now(&self) -> Instant {
        self.0.now()
    }

    pub(crate) fn diagnostic_timer(&self, deadline: Instant) -> Pin<Box<dyn ResettableTimer>> {
        self.0.diagnostic_timer(deadline)
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.0.sleep(duration)
    }
}

impl std::fmt::Debug for BoundClock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("BoundClock").finish_non_exhaustive()
    }
}

/// Async transport/framing adapter. Both operations finish outside any mutable
/// engine borrow. A receive may return multiple decoded frames in source order.
pub(crate) trait AsyncOwnerDriver: Send + RetainedStreamInput {
    fn write(&mut self, write: WireWrite<'_>) -> impl Future<Output = WriteOutcome> + Send;

    fn receive(
        &mut self,
        buffers: &mut super::OwnerBuffers,
    ) -> impl Future<Output = OwnerReceive> + Send;
}

/// An async operation receipt, as the public [`crate::r#async::Operation`] holds it.
pub(crate) type AsyncOperationReceipt<K> = OperationReceipt<K, AsyncOwnerHandle>;

super::handle::owner_handle_methods! {
    handle: AsyncOwnerHandle,
    async: [async],
    await: [.await],
    block: [async move],
}

/// Cloneable async owner handle: the shared boundary core plus the
/// executor clock its waits are measured against.
#[derive(Debug, Clone)]
pub(crate) struct AsyncOwnerHandle {
    core: OwnerHandleCore,
    clock: BoundClock,
}

impl AsyncOwnerHandle {
    #[cfg(feature = "mcp")]
    pub(crate) fn same_session(&self, other: &Self) -> bool {
        self.core.admissions.same_channel(&other.core.admissions)
    }

    /// The terminal verdict already published if spawning dropped the actor.
    pub(crate) fn terminal_error(&self) -> Option<Error> {
        self.core.terminal_error()
    }

    fn bind_diagnostics(
        &self,
        subscription: super::DiagnosticSubscription,
    ) -> super::DiagnosticSubscription {
        subscription
    }

    /// Clones only the selected executor clock, without retaining owner liveness.
    pub(crate) fn diagnostic_clock(&self) -> BoundClock {
        self.clock.clone()
    }

    /// Wait until the owner actor has finished its teardown.
    ///
    /// The liveness lane is disconnected only after [`AsyncOwnerActor::run`]
    /// has drained its boundary queues and explicitly dropped its driver.  A
    /// caller that needs a deterministic transport-release barrier (the async
    /// session's consuming `close`) waits here instead of relying on a
    /// detached executor task's completion semantics.
    pub(crate) async fn wait_closed(&self) -> Result<(), Error> {
        // Nothing is ever sent on this lane.  It resolves when the actor drops
        // its sender, after the driver/transport has been dropped.
        self.owner_gone().await;
        self.core.closed_result()
    }

    /// Retain one liveness hook for this wait, including any defensive
    /// re-polls before the owner drops the lane's sole sender.
    async fn owner_gone(&self) {
        let mut liveness = self.core.actor_alive.stream();
        while liveness.next().await.is_some() {}
    }

    // Shared handle methods guard blocking worker re-entry. Async callers
    // yield to the actor rather than blocking its worker thread.
    #[allow(clippy::unnecessary_wraps)]
    fn off_worker(&self, _call: &str) -> Result<(), Error> {
        Ok(())
    }

    /// Await one boundary reply, or the actor's disappearance, whichever
    /// happens first.
    ///
    /// #626: `run` answers every boundary message its final drain can still
    /// see, then drops its receivers. A message that reaches a queue between
    /// that drain and that drop is stranded — this handle's own sender keeps
    /// flume's queue alive, and with it the reply sender embedded in the
    /// stranded message, so waiting on the reply alone never disconnects and
    /// never returns. Teardown drops the actor's liveness sender after the
    /// boundary drain and driver drop, which resolves that wait with the
    /// session's terminal error instead.
    ///
    /// The reply is polled first, and re-checked once the actor is gone, so a
    /// message the drain *did* answer still returns its real answer.
    async fn boundary_reply<T>(&self, reply: &flume::Receiver<T>) -> Result<T, Error>
    where
        T: Send,
    {
        let answered = async {
            reply
                .stream()
                .next()
                .await
                .ok_or_else(|| self.core.disconnected_error())
        };
        let actor_gone = async {
            // Nobody ever sends on this lane, so this resolves exactly once,
            // when actor teardown drops its end after the driver.
            self.owner_gone().await;
            reply.try_recv().map_err(|_| self.core.disconnected_error())
        };
        future::or(answered, actor_gone).await
    }

    /// [`Self::boundary_reply`], or `None` once `deadline` passes first.
    async fn boundary_reply_until<T>(
        &self,
        reply: &flume::Receiver<T>,
        deadline: Instant,
    ) -> Option<Result<T, Error>>
    where
        T: Send,
    {
        self.until(deadline, self.boundary_reply(reply)).await
    }

    async fn send_lane<T>(&self, lane: &flume::Sender<T>, message: T) -> Result<(), Error>
    where
        T: Send,
    {
        lane.send_async(message)
            .await
            .map_err(|_| self.core.disconnected_error())
    }

    /// [`Self::send_lane`], or `None` once a full lane outlasts `deadline`.
    async fn send_lane_until<T>(
        &self,
        lane: &flume::Sender<T>,
        message: T,
        deadline: Instant,
    ) -> Option<Result<(), Error>>
    where
        T: Send,
    {
        self.until(deadline, self.send_lane(lane, message)).await
    }

    /// `work`'s output, or `None` once `deadline` passes on the owner clock
    /// first. The work is polled first, so one ready at the deadline wins.
    async fn until<T>(&self, deadline: Instant, work: impl Future<Output = T>) -> Option<T> {
        let remaining = deadline.saturating_duration_since(self.now());
        crate::timeout::within(work, self.sleep(remaining)).await
    }

    /// The owner clock every handle wait is measured against.
    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    pub(crate) fn sleep(
        &self,
        duration: Duration,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.clock.sleep(duration)
    }

    /// Waits for the next event on an operation's observation slots. This is
    /// the one race every async receipt wait uses: the terminal slot, then the
    /// cancellation slot, then actor liveness, then the observer deadline, in
    /// left-biased order. Each arm only reads a slot; flume leaves an unread
    /// value queued if this future is dropped.
    async fn next_terminal<T: super::TerminalLane>(
        &self,
        terminal: &TerminalObserver<T>,
        deadline: Instant,
    ) -> TerminalWake<T> {
        let terminal = async { TerminalWake::Terminal(terminal.recv_observed_async().await) };
        let owner_gone = async {
            self.owner_gone().await;
            TerminalWake::OwnerGone
        };
        let timer = self.sleep(deadline.saturating_duration_since(self.now()));
        crate::timeout::within(future::or(terminal, owner_gone), timer)
            .await
            .unwrap_or(TerminalWake::Deadline)
    }

    async fn next_observation(
        &self,
        terminal: &TerminalObserver,
        cancellation: Option<&CancellationObserver>,
        deadline: Instant,
    ) -> ObservationWake {
        let remaining = deadline.saturating_duration_since(self.now());
        let terminal = async { ObservationWake::Terminal(terminal.recv_observed_async().await) };
        let cancellation = async {
            match cancellation {
                Some(observer) => {
                    ObservationWake::Cancellation(observer.recv_observed_async().await)
                }
                None => future::pending().await,
            }
        };
        let owner_gone = async {
            // Nothing is ever sent on this lane. It resolves when the actor has
            // dropped its sender, including an unwind before `run` can latch a
            // terminal owner error.
            self.owner_gone().await;
            ObservationWake::OwnerGone
        };
        crate::timeout::within(
            future::or(terminal, future::or(cancellation, owner_gone)),
            self.sleep(remaining),
        )
        .await
        .unwrap_or(ObservationWake::Deadline)
    }

    /// Admits `request` under the inquiry or completion timeout its own
    /// context configures.
    // Used only by owner unit tests; the public session uses the typed seams.
    #[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
    pub(crate) async fn submit(
        &self,
        request: RuntimeRequest,
    ) -> Result<ReceiptCore<super::RuntimeOutcome>, Error> {
        let timeout = test_observer_timeout(&request);
        self.submit_with_timeout(request.into(), timeout).await
    }

    /// Non-waiting admission used by capacity-sensitive owner tests. Failure
    /// occurs before an observer or engine ID is created.
    #[cfg(all(test, feature = "runtime-tokio"))]
    pub(crate) fn try_submit(
        &self,
        request: RuntimeRequest,
    ) -> Result<
        impl Future<Output = Result<ReceiptCore<super::RuntimeOutcome>, Error>> + Send + '_,
        Error,
    > {
        let timeout = test_observer_timeout(&request);
        let pending = self.core.admit(request)?;
        Ok(async move {
            let reply = self.boundary_reply(pending.reply()).await;
            pending.receipt(reply, timeout)
        })
    }

    /// Requests cancellation of an admitted receipt's request. Owner tests
    /// observe the outcome on the receipt's terminal slot and a failed
    /// cancellation on the returned observer.
    #[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
    pub(crate) async fn cancel_test(
        &self,
        id: super::CommandRequestId,
    ) -> Result<CancellationObserver, Error> {
        let (observer, cell) = CancellationObserver::pair();
        let deadline = self.deadline_after(Duration::from_secs(3600))?;
        self.request_cancellation(CancellationRequest { id, observer: cell }, deadline)
            .await?;
        Ok(observer)
    }

    // Used only by owner unit tests.
    #[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
    pub(crate) async fn snapshot(&self) -> Result<OwnerSnapshot, Error> {
        self.control_request(ControlBoundary::Snapshot).await
    }
}

/// The observer timeout owner tests admit a raw request under: its context's
/// inquiry or completion timeout.
#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
fn test_observer_timeout(request: &RuntimeRequest) -> Duration {
    if request.is_inquiry() {
        request.context().timeout.inquiry.get()
    } else {
        request.context().timeout.completion.get()
    }
}

#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
impl CommandReceipt<AsyncOwnerHandle> {
    /// Waits for the command's outcome within `timeout` instead of its
    /// configured observer deadline.
    pub(crate) async fn wait_with_timeout(self, timeout: Duration) -> Result<(), Error> {
        let deadline = self.owner.deadline_after(timeout)?;
        self.wait_until(deadline).await
    }
}

/// Each actor owns one pinned receive stream per boundary lane. A pending
/// stream keeps its channel hook across selections; only consuming an item
/// resets that lane's hook. Ineligible lanes are not polled or dequeued.
struct ActorLanes {
    draining_drives: bool,
    shutdown: Pin<Box<RecvStream<'static, ()>>>,
    cancellations: Pin<Box<RecvStream<'static, CancellationBoundary>>>,
    halt_capacity: flume::Sender<()>,
    admissions: Pin<Box<RecvStream<'static, AdmissionBoundary>>>,
    control: Pin<Box<RecvStream<'static, ControlBoundary>>>,
}

impl ActorLanes {
    fn new(receivers: &BoundaryReceivers) -> Self {
        Self {
            draining_drives: false,
            shutdown: Box::pin(receivers.shutdown.clone().into_stream()),
            cancellations: Box::pin(receivers.cancellations.clone().into_stream()),
            halt_capacity: receivers.halt_capacity.clone(),
            admissions: Box::pin(receivers.admissions.clone().into_stream()),
            control: Box::pin(receivers.control.clone().into_stream()),
        }
    }
}

/// Each actor owns four pinned timers for its lifetime. Re-arming a timer
/// never constructs another future, even when a selection loses its race.
struct ActorTimers<T> {
    read: Pin<Box<T>>,
    wake: Pin<Box<T>>,
    pace: Pin<Box<T>>,
    write: Pin<Box<T>>,
}

impl<T: ResettableTimer> ActorTimers<T> {
    fn new(runtime: &impl Executor<Timer = T>) -> Self {
        let initial = Executor::now(runtime);
        Self {
            read: Box::pin(runtime.timer(initial)),
            wake: Box::pin(runtime.timer(initial)),
            pace: Box::pin(runtime.timer(initial)),
            write: Box::pin(runtime.timer(initial)),
        }
    }
}

/// The async owner shell: an executor-driven I/O dispatcher over the shared
/// [`OwnerShellCore`], which makes every arbitration and turn decision.
pub(crate) struct AsyncOwnerActor<R>
where
    R: Executor,
{
    core: OwnerShellCore,
    io: AsyncOwnerIo<R>,
}

impl<R: Executor> std::fmt::Debug for AsyncOwnerActor<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AsyncOwnerActor")
            .field("core", &self.core)
            .finish_non_exhaustive()
    }
}

impl<R> AsyncOwnerActor<R>
where
    R: Executor,
{
    pub(crate) fn new(policy: OwnerPolicy, runtime: R) -> Result<(AsyncOwnerHandle, Self), Error> {
        let state = OwnerState::new(policy, Executor::now(&runtime))?;
        let runtime = Arc::new(runtime);
        let timers = ActorTimers::new(runtime.as_ref());
        let (core, ends) = OwnerHandleCore::new(&state);
        Ok((
            AsyncOwnerHandle {
                core,
                clock: BoundClock::from_shared(Arc::clone(&runtime)),
            },
            Self {
                core: OwnerShellCore::new(state, ends),
                io: AsyncOwnerIo {
                    runtime,
                    timers,
                    lanes: None,
                },
            },
        ))
    }

    super::driver::owner_turn_driver! {
        async: [async],
        await: [.await],
        driver: AsyncOwnerDriver,
    }
}

/// Executor-specific clock, selection and bounded I/O. It borrows the core
/// only while selecting input, separately from the core's write-buffer borrow.
struct AsyncOwnerIo<R: Executor> {
    runtime: Arc<R>,
    timers: ActorTimers<R::Timer>,
    // Initialize when selection first starts, so constructing an actor does
    // not create additional receiver owners before it begins running.
    lanes: Option<ActorLanes>,
}

impl<R: Executor> AsyncOwnerIo<R> {
    fn now(&self) -> Instant {
        Executor::now(self.runtime.as_ref())
    }

    async fn cooperative_handoff(&mut self) {
        cooperative_yield().await;
    }

    async fn select_event<'a, D: AsyncOwnerDriver>(
        &mut self,
        state: &mut OwnerState,
        receivers: &BoundaryReceivers,
        selection: Selection,
        turn: PlannedTurn<'a, RetainedBoundary>,
        driver: &mut D,
    ) -> SelectedOwnerInput<'a> {
        let runtime = &self.runtime;
        let now = Executor::now(runtime.as_ref());
        let read_timeout = state.facts().read_timeout.get();
        let lanes = self.lanes.get_or_insert_with(|| ActorLanes::new(receivers));
        lanes.draining_drives = state.engine.draining_drives;

        let receive = async {
            match selection.receive {
                // The exact no-input probe for this release set is
                // done: the receive source is immediately ready
                // with the timer event instead of another read.
                ReceiveArm::ProofComplete => return NonBoundaryEvent::Wake,
                // An idle or faulted read paces the next one; the
                // other sources stay live while this one waits.
                ReceiveArm::Paced { until } => {
                    self.timers.pace.as_mut().reset(until);
                    self.timers.pace.as_mut().await;
                }
                ReceiveArm::Poll => {}
            }
            let result = Self::receive_within(
                driver,
                state.buffers(),
                runtime.as_ref(),
                read_timeout,
                self.timers.read.as_mut(),
            )
            .await;
            NonBoundaryEvent::Receive {
                result,
                received_at: Executor::now(runtime.as_ref()),
            }
        };
        let wake = async {
            match selection.timer {
                TimerArm::Grace { until } => {
                    if until > now {
                        self.timers.wake.as_mut().reset(until);
                        self.timers.wake.as_mut().await;
                    }
                    NonBoundaryEvent::Wake
                }
                TimerArm::Engine { at, due } => {
                    // Do not rely on a zero-duration executor
                    // sleep being ready on its first poll: the
                    // plan already established that this timer is
                    // due, and `NonBoundaryEvent::Wake` remains the only
                    // path that advances engine time.
                    if !due {
                        match at {
                            Some(deadline) => {
                                self.timers.wake.as_mut().reset(deadline);
                                self.timers.wake.as_mut().await;
                            }
                            None => future::pending::<()>().await,
                        }
                    }
                    NonBoundaryEvent::Wake
                }
            }
        };
        select_actor_event(selection, turn, receive, lanes, wake).await
    }

    async fn write<D: AsyncOwnerDriver>(
        &mut self,
        driver: &mut D,
        write: WireWrite<'_>,
        write_timeout: Duration,
    ) -> WriteOutcome {
        Self::write_frame(
            driver,
            write,
            self.runtime.as_ref(),
            write_timeout,
            self.timers.write.as_mut(),
        )
        .await
    }

    /// Run one transport read under the session's read timeout, expressed as a
    /// left-biased race so the caller's advertised knob is live on the async
    /// surface, where the runtime-agnostic transports carry no timer of their
    /// own (#675). A read that produces data always wins the left bias; only a
    /// read that outlasts `read_timeout` yields the idle branch, which consumed
    /// nothing and so reports no data rather than a fault. Free of `self`, with
    /// explicit borrows, so the spawned actor future stays `Send` for any
    /// lifetime.
    async fn receive_within<D>(
        driver: &mut D,
        buffers: &mut super::OwnerBuffers,

        runtime: &R,
        read_timeout: Duration,
        mut idle_after_timeout: Pin<&mut R::Timer>,
    ) -> OwnerReceive
    where
        D: AsyncOwnerDriver,
    {
        let receive = driver.receive(buffers);
        let deadline = crate::timeout::saturating_deadline(Executor::now(runtime), read_timeout);
        idle_after_timeout.as_mut().reset(deadline);
        let received = crate::timeout::within(receive, idle_after_timeout.as_mut()).await;
        match received {
            Some(OwnerReceive::NoProgress(super::NoProgressReason::EagerIdle)) => {
                // A custom transport may enforce the same timeout itself. Its
                // idle answer needs no extra pause when the owner timer is ready.
                let elapsed = future::poll_fn(|context| {
                    Poll::Ready(idle_after_timeout.as_mut().poll(context).is_ready())
                })
                .await;
                OwnerReceive::NoProgress(if elapsed {
                    super::NoProgressReason::IdleTimeout
                } else {
                    super::NoProgressReason::EagerIdle
                })
            }
            Some(result) => result,
            None => OwnerReceive::NoProgress(super::NoProgressReason::IdleTimeout),
        }
    }

    /// Run one transport write under the session's write timeout so a stalled
    /// peer (a zero receive window, serial flow control) cannot park the actor
    /// and block `close()` forever (#675). A timeout surfaces as a write
    /// failure, which the engine turns into a byte-stream poison or an isolated
    /// datagram failure exactly as an underlying `send` error would — never an
    /// indefinite park. Free of `self` so it can run while the `WireWrite`
    /// borrows the owner state.
    async fn write_frame<D>(
        driver: &mut D,
        write: WireWrite<'_>,
        runtime: &R,
        write_timeout: Duration,
        mut timeout: Pin<&mut R::Timer>,
    ) -> WriteOutcome
    where
        D: AsyncOwnerDriver,
    {
        // The shared timeout helper keeps the operation-first rule independent
        // of the executor borrow's lifetime, so this spawned future stays Send.
        let deadline = crate::timeout::saturating_deadline(Executor::now(runtime), write_timeout);
        timeout.as_mut().reset(deadline);
        crate::timeout::within(driver.write(write), timeout.as_mut())
            .await
            .unwrap_or_else(|| WriteOutcome::Failed(Error::io_timeout()))
    }
}

#[cfg(all(test, any(feature = "runtime-tokio", feature = "runtime-smol")))]
mod tests;

#[cfg(all(test, feature = "test-utils"))]
#[path = "async_actor/tests/waiter_rejection.rs"]
mod waiter_rejection;
