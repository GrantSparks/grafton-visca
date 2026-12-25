//! Native blocking owner worker and its handle (D24, #780).
//!
//! Every blocking session runs one native worker thread that owns the
//! transport and the shared [`OwnerShellCore`]. Callers talk to it through the
//! same bounded boundary lanes as the async actor, so overlapping callers never
//! contend for the transport, and timers, reads and correlation cleanup make
//! progress with no caller inside the session. The `blocking` feature stays
//! executor-free (#723): the worker is a `std` thread, and every wait below is
//! a `flume` channel operation, a sleep, or a bounded transport read.
//!
//! The worker and its handles read time and wait through one [`Clock`]: the
//! system clock in production, or a test's virtual clock.
//!
//! The worker loop is the async actor's loop without an executor. A selection
//! walks [`Selection::order`] once per pass: boundary lanes are polled without
//! blocking, the timer is compared with the clock, and the receive source is
//! one bounded transport read. A read cannot be interrupted, so it is kept
//! short: a [`READY_PROBE`] when a later source in the order is already ready,
//! otherwise at most a [`CONTROL_SLICE`]. A read that times out leaves the
//! receive pending and the same pass continues down the order, exactly as a
//! pending receive future does; only a full read timeout without data and
//! without a ready boundary, or an eager transport that answers "no data"
//! before its timeout, is an idle
//! receive event (#675). One read keeps the worker away from its boundary
//! lanes for at most one slice. Queued boundaries, writes and protocol
//! eligibility can add to a control or STOP request's total latency.

use std::{
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::Error;

use super::boundary::{BoundaryReceivers, OwnerHandleCore, OwnerSnapshot, RetainedBoundary};
use super::clock::{Clock, Select};
use super::receipt::{ObservationWake, OperationReceipt, TerminalWake};
use super::shell::{
    ClassifiedEvent, NonBoundaryEvent, OwnerEvent, OwnerShellCore, SelectedOwnerInput, TurnStep,
};
use super::turn::{
    BoundaryPoll, BoundarySource, NonBoundarySource, PlannedTurn, ReceiveArm, Selection,
    SelectionPoll, Source, TimerArm, TurnOutcome, TurnPlan,
};
use super::{
    CancellationObserver, OwnerBuffers, OwnerPolicy, OwnerReceive, OwnerState, RetainedStreamInput,
    TerminalObserver, WireWrite, WriteOutcome,
};
use crate::runtime::engine::Effect;

/// The longest one transport read keeps the worker away from its boundary
/// lanes when nothing else is ready. This bounds the contribution of one idle
/// read to boundary latency, at the cost of about a hundred timed-out reads
/// a second.
pub(crate) const CONTROL_SLICE: Duration = Duration::from_millis(10);

/// The read taken when a source later in the selection order is already
/// ready: long enough for any transport to honor, short enough that the ready
/// source is selected almost at once when the transport has nothing.
pub(crate) const READY_PROBE: Duration = Duration::from_millis(1);

/// Blocking transport/framing driver owned by the worker thread.
pub(crate) trait BlockingOwnerDriver: Send + RetainedStreamInput {
    /// Write one framed request, bounded by the owner's write timeout.
    fn write(&mut self, write: WireWrite<'_>, write_timeout: Duration) -> WriteOutcome;

    /// Return complete frames the framer still holds, or read once for at
    /// most `timeout`. A read that times out reports [`OwnerReceive::NoProgress(crate::runtime::owner::NoProgressReason::EagerIdle)`].
    fn receive(&mut self, buffers: &mut OwnerBuffers, timeout: Duration) -> OwnerReceive;
}

/// The worker thread's state. The driver lives on the thread's stack, so the
/// worker can drop it before the shell core's liveness sender.
struct BlockingOwnerWorker {
    core: OwnerShellCore,
    io: BlockingOwnerIo,
}

impl BlockingOwnerWorker {
    super::driver::owner_turn_driver! {
        async: [],
        await: [],
        driver: BlockingOwnerDriver,
    }
}

struct BlockingOwnerIo {
    clock: Clock,
}

impl BlockingOwnerIo {
    fn now(&self) -> Instant {
        self.clock.now()
    }

    fn cooperative_handoff(&self) {}

    fn write<D: BlockingOwnerDriver>(
        &mut self,
        driver: &mut D,
        write: WireWrite<'_>,
        write_timeout: Duration,
    ) -> WriteOutcome {
        // Native transports bound their write directly; no future or
        // executor is introduced by the common turn-driver expansion.
        driver.write(write, write_timeout)
    }

    /// Select one event in the planned order. A pass polls every source once;
    /// a pass in which nothing was ready is repeated, so the selection stays
    /// the one the coordinator planned until a source is ready.
    fn select_event<'a, D>(
        &mut self,
        state: &mut OwnerState,
        receivers: &BoundaryReceivers,
        selection: Selection,
        mut turn: PlannedTurn<'a, RetainedBoundary>,
        driver: &mut D,
    ) -> SelectedOwnerInput<'a>
    where
        D: BlockingOwnerDriver,
    {
        use std::task::{Context, Poll, Waker};
        let mut context = Context::from_waker(Waker::noop());
        let read_timeout = state.facts().read_timeout.get();
        let draining = state.engine.draining_drives;
        // Time this selection has spent reading without data. Like the async
        // read under its timeout, it restarts with every selection.
        let mut idle = Duration::ZERO;
        loop {
            let mut read = false;
            let mut idle_elapsed_at = None;
            let selected = turn.poll_in_order(
                selection,
                &mut context,
                |position, source, _| {
                    let event = match source {
                        NonBoundarySource::Receive => match selection.receive {
                            // The exact no-input probe for this release set is
                            // done: the receive source is immediately ready with
                            // the timer event instead of another read.
                            ReceiveArm::ProofComplete => Some(NonBoundaryEvent::Wake),
                            // An idle or faulted read paces the next one; the
                            // other sources stay live while this one waits.
                            ReceiveArm::Paced { until } if self.clock.now() < until => None,
                            ReceiveArm::Poll | ReceiveArm::Paced { .. } => {
                                read = true;
                                let later_ready = selection
                                    .order()
                                    .skip(position.saturating_add(1))
                                    .filter(|later| {
                                        !draining || !matches!(later, Source::Admission)
                                    })
                                    .any(|later| self.is_ready(receivers, later, selection.timer));
                                let timeout = if later_ready {
                                    READY_PROBE
                                } else {
                                    read_slice(
                                        selection.timer,
                                        read_timeout.saturating_sub(idle),
                                        self.clock.now(),
                                    )
                                };
                                match receive(
                                    state,
                                    driver,
                                    &self.clock,
                                    ReadBudget {
                                        timeout,
                                        read_timeout,
                                    },
                                    &mut idle,
                                ) {
                                    ReadVerdict::Event {
                                        result,
                                        received_at,
                                    } => Some(NonBoundaryEvent::Receive {
                                        result,
                                        received_at,
                                    }),
                                    ReadVerdict::Pending {
                                        idle_elapsed,
                                        received_at,
                                    } => {
                                        idle_elapsed_at = idle_elapsed.then_some(received_at);
                                        None
                                    }
                                }
                            }
                        },
                        NonBoundarySource::Timer => timer_ready(selection.timer, self.clock.now())
                            .then_some(NonBoundaryEvent::Wake),
                        lane => self.try_other_lane(receivers, lane),
                    };
                    event.map_or(Poll::Pending, Poll::Ready)
                },
                |source, _| match source {
                    BoundarySource::Admission if draining => Poll::Pending,
                    _ => self.try_boundary_lane(receivers, source),
                },
            );
            match selected {
                SelectionPoll::Ready(input) => return input,
                SelectionPoll::Pending(parked) => turn = parked,
            }
            if let Some(received_at) = idle_elapsed_at {
                // A timed-out read remains pending while the same pass polls
                // its boundaries. Only an otherwise idle pass lets the read
                // timeout win, matching the async operation-versus-lanes race.
                // Preserve the read's sampled instant for raw hold proofs;
                // polling boundary lanes supplies no later receive evidence.
                return turn.into_other(NonBoundaryEvent::Receive {
                    result: OwnerReceive::NoProgress(
                        crate::runtime::owner::NoProgressReason::IdleTimeout,
                    ),
                    received_at,
                });
            }
            if !read {
                // Receive is paced and no other source is ready: wait for the
                // pace, the timer or the next slice, whichever comes first.
                self.clock.sleep(paced_wait(selection, self.clock.now()));
            }
        }
    }

    /// Whether `source` would be selected now, without consuming anything.
    fn is_ready(&self, receivers: &BoundaryReceivers, source: Source, timer: TimerArm) -> bool {
        match source {
            Source::Shutdown => !receivers.shutdown.is_empty(),
            Source::Cancellation => !receivers.cancellations.is_empty(),
            // A disconnected admission lane is itself the terminal event.
            Source::Admission => {
                !receivers.admissions.is_empty() || receivers.admissions.is_disconnected()
            }
            Source::Control => !receivers.control.is_empty(),
            Source::Timer => timer_ready(timer, self.clock.now()),
            Source::Receive => false,
        }
    }

    /// Poll one boundary lane without blocking. A disconnected shutdown,
    /// cancellation or control lane never becomes ready; a disconnected
    /// admission lane is reported, since it means every handle is gone.
    fn try_other_lane(
        &self,
        receivers: &BoundaryReceivers,
        source: NonBoundarySource,
    ) -> Option<NonBoundaryEvent> {
        match source {
            NonBoundarySource::Shutdown => receivers
                .shutdown
                .try_recv()
                .ok()
                .map(|()| NonBoundaryEvent::Shutdown),
            NonBoundarySource::Control => receivers
                .control
                .try_recv()
                .ok()
                .map(NonBoundaryEvent::Control),
            NonBoundarySource::Receive | NonBoundarySource::Timer => None,
        }
    }

    fn try_boundary_lane(
        &self,
        receivers: &BoundaryReceivers,
        source: BoundarySource,
    ) -> std::task::Poll<BoundaryPoll<RetainedBoundary, NonBoundaryEvent>> {
        use std::task::Poll;
        match source {
            BoundarySource::Cancellation => receivers
                .cancellations
                .try_recv()
                .ok()
                .inspect(|_| {
                    let _ = receivers.halt_capacity.try_send(());
                })
                .map(|value| BoundaryPoll::Boundary(RetainedBoundary::Cancellation(value)))
                .map_or(Poll::Pending, Poll::Ready),
            BoundarySource::Admission => match receivers.admissions.try_recv() {
                Ok(value) => {
                    Poll::Ready(BoundaryPoll::Boundary(RetainedBoundary::Admission(value)))
                }
                Err(flume::TryRecvError::Disconnected) => {
                    Poll::Ready(BoundaryPoll::Other(NonBoundaryEvent::AdmissionDisconnected))
                }
                Err(flume::TryRecvError::Empty) => Poll::Pending,
            },
        }
    }
}

/// The bounds of one transport read.
#[derive(Debug, Clone, Copy)]
struct ReadBudget {
    /// How long this read may wait.
    timeout: Duration,
    /// The caller's read timeout, after which a selection's reads without
    /// data are an idle receive.
    read_timeout: Duration,
}

/// A complete receive event or a read still pending after its bounded slice.
enum ReadVerdict {
    Event {
        result: OwnerReceive,
        received_at: Instant,
    },
    Pending {
        idle_elapsed: bool,
        received_at: Instant,
    },
}

/// One bounded read. A timed-out slice stays pending until the selection has
/// polled its remaining sources, even when the full read timeout has elapsed.
fn receive<D>(
    state: &mut OwnerState,
    driver: &mut D,
    clock: &Clock,
    budget: ReadBudget,
    idle: &mut Duration,
) -> ReadVerdict
where
    D: BlockingOwnerDriver,
{
    let ReadBudget {
        timeout,
        read_timeout,
    } = budget;
    let started = clock.now();
    let result = driver.receive(state.buffers(), timeout);
    // Sampled after the read returns: only this instant proves that input was
    // sampled at or after a raw hold deadline.
    let received_at = clock.now();
    if matches!(
        result,
        OwnerReceive::NoProgress(crate::runtime::owner::NoProgressReason::EagerIdle)
    ) {
        let waited = received_at.saturating_duration_since(started);
        *idle = idle.saturating_add(waited);
        // A read that answered sooner than asked is an eager idle transport,
        // whose idle answer is itself the receive event and is paced (#675).
        if waited >= timeout {
            return ReadVerdict::Pending {
                idle_elapsed: *idle >= read_timeout,
                received_at,
            };
        }
    }
    ReadVerdict::Event {
        result,
        received_at,
    }
}

/// Whether the planned timer is due at `now`.
fn timer_ready(timer: TimerArm, now: Instant) -> bool {
    match timer {
        TimerArm::Engine { due: true, .. } => true,
        TimerArm::Engine { at, due: false } => at.is_some_and(|at| at <= now),
        TimerArm::Grace { until } => until <= now,
    }
}

/// The time until the planned timer is due, or a whole slice without one.
fn until_timer(timer: TimerArm, now: Instant) -> Duration {
    let deadline = match timer {
        TimerArm::Engine { at, .. } => at,
        TimerArm::Grace { until } => Some(until),
    };
    deadline.map_or(CONTROL_SLICE, |deadline| {
        deadline.saturating_duration_since(now)
    })
}

/// A read slice: at most [`CONTROL_SLICE`], the rest of the selection's read
/// timeout, and the time to the planned timer, but never shorter than
/// [`READY_PROBE`], since a zero read timeout means "wait forever" to an OS
/// socket.
fn read_slice(timer: TimerArm, idle_budget: Duration, now: Instant) -> Duration {
    CONTROL_SLICE
        .min(idle_budget)
        .min(until_timer(timer, now))
        .max(READY_PROBE)
}

/// How long to wait while receive is paced and nothing else is ready.
fn paced_wait(selection: Selection, now: Instant) -> Duration {
    let pace = match selection.receive {
        ReceiveArm::Paced { until } => until.saturating_duration_since(now),
        ReceiveArm::Poll | ReceiveArm::ProofComplete => CONTROL_SLICE,
    };
    CONTROL_SLICE
        .min(pace)
        .min(until_timer(selection.timer, now))
}

/// Cloneable blocking owner handle: the shared boundary core plus the worker
/// thread a consuming close joins.
#[derive(Debug, Clone)]
pub(crate) struct BlockingOwnerHandle {
    core: OwnerHandleCore,
    /// The clock the worker runs on and every handle wait is measured
    /// against.
    clock: Clock,
    /// Retained after another closer takes the join handle, so a transport
    /// callback can never wait for its own worker's teardown.
    worker_id: thread::ThreadId,
    /// Taken by the first `close`; every other clone waits on the liveness
    /// lane instead. Dropping the last handle detaches the worker, which then
    /// stops on its own because every boundary lane has disconnected.
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl BlockingOwnerHandle {
    /// Start the worker thread over `driver`, keeping time on `clock`.
    ///
    /// Every failure, including a failed thread spawn, drops the driver (and
    /// its transport) and returns the error; no handle and no partially
    /// started worker remain. `Ok` means the worker is running.
    pub(crate) fn spawn<D>(policy: OwnerPolicy, driver: D, clock: Clock) -> Result<Self, Error>
    where
        D: BlockingOwnerDriver + 'static,
    {
        let state = OwnerState::new(policy, clock.now())?;
        let (core, ends) = OwnerHandleCore::new(&state);
        let worker = BlockingOwnerWorker {
            core: OwnerShellCore::new(state, ends),
            io: BlockingOwnerIo {
                clock: clock.clone(),
            },
        };
        // Registered before the spawn, so a virtual clock never advances
        // while the worker is starting.
        let registration = clock.register_thread();
        let worker = thread::Builder::new()
            .name("grafton-visca-owner".into())
            .spawn(move || {
                let _participation = registration.enter();
                let _ = worker.run(driver);
            })?;
        Ok(Self {
            core,
            clock,
            worker_id: worker.thread().id(),
            worker: Arc::new(Mutex::new(Some(worker))),
        })
    }

    fn bind_diagnostics(
        &self,
        mut subscription: super::DiagnosticSubscription,
    ) -> super::DiagnosticSubscription {
        subscription.clock = self.clock.clone();
        subscription.worker_id = Some(self.worker_id);
        subscription
    }

    /// The owner clock every handle wait is measured against.
    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    fn sleep(&self, duration: Duration) {
        self.clock.sleep(duration);
    }

    /// A worker callback cannot wait for work only this worker can perform.
    fn off_worker(&self, call: &str) -> Result<(), Error> {
        if self.worker_id == thread::current().id() {
            return Err(Error::InvalidState {
                reason: format!("blocking owner worker cannot call {call} on its own session")
                    .into(),
            });
        }
        Ok(())
    }

    /// A wait for one boundary reply, or for the worker's disappearance.
    ///
    /// #626: the worker answers every boundary message its final drain can
    /// still see, then drops its receivers. A message that reaches a queue
    /// after that drain is stranded, and waiting on its reply alone would
    /// never return. Teardown drops the worker's liveness sender after the
    /// drain and driver drop, which resolves that wait with the session's
    /// terminal error instead. The reply is re-checked once the worker is
    /// gone, so a message the drain did answer still returns its answer.
    fn reply<'a, T: 'a>(&'a self, reply: &'a flume::Receiver<T>) -> Select<'a, Result<T, Error>> {
        self.clock
            .select()
            .recv(reply, |answer| {
                resolve_selected_receive(reply, answer).map_err(|_| self.core.disconnected_error())
            })
            // Nothing is ever sent on this lane, so it fires exactly once,
            // when worker teardown drops its end after the driver.
            .recv(&self.core.actor_alive, |_| {
                reply.try_recv().map_err(|_| self.core.disconnected_error())
            })
    }

    fn boundary_reply<T>(&self, reply: &flume::Receiver<T>) -> Result<T, Error> {
        self.reply(reply).wait()
    }

    /// [`Self::boundary_reply`], or `None` once `deadline` passes first.
    fn boundary_reply_until<T>(
        &self,
        reply: &flume::Receiver<T>,
        deadline: Instant,
    ) -> Option<Result<T, Error>> {
        self.reply(reply).wait_until(deadline)
    }

    fn send_lane<T>(&self, lane: &flume::Sender<T>, message: T) -> Result<(), Error> {
        lane.send(message)
            .map_err(|_| self.core.disconnected_error())
    }

    /// [`Self::send_lane`], or `None` once a full lane outlasts `deadline`.
    fn send_lane_until<T>(
        &self,
        lane: &flume::Sender<T>,
        message: T,
        deadline: Instant,
    ) -> Option<Result<(), Error>> {
        self.clock
            .send_until(lane, message, deadline)
            .map(|sent| sent.map_err(|_| self.core.disconnected_error()))
    }

    /// Waits for the next event on an operation's observation slots: the
    /// terminal slot, the cancellation slot, worker liveness or the observer
    /// deadline. Each arm only reads a slot, and the caller records every
    /// wake before re-reading the verdict, so the order in which
    /// simultaneous wakes are reported does not matter.
    fn next_terminal<T: super::TerminalLane>(
        &self,
        terminal: &TerminalObserver<T>,
        deadline: Instant,
    ) -> TerminalWake<T> {
        self.clock
            .select()
            .recv(terminal.receiver(), |outcome| {
                TerminalWake::Terminal(resolve_selected_receive(terminal.receiver(), outcome).ok())
            })
            .recv(&self.core.actor_alive, |_| TerminalWake::OwnerGone)
            .wait_until(deadline)
            .unwrap_or(TerminalWake::Deadline)
    }

    fn next_observation(
        &self,
        terminal: &TerminalObserver,
        cancellation: Option<&CancellationObserver>,
        deadline: Instant,
    ) -> ObservationWake {
        let selector = self
            .clock
            .select()
            .recv(terminal.receiver(), |outcome| {
                ObservationWake::Terminal(
                    resolve_selected_receive(terminal.receiver(), outcome).ok(),
                )
            })
            // Nothing is ever sent on this lane. It fires when the worker has
            // dropped its sender, including an unwind before it could publish
            // a terminal owner error.
            .recv(&self.core.actor_alive, |_| ObservationWake::OwnerGone);
        let selector = match cancellation {
            Some(observer) => selector.recv(observer.receiver(), |error| {
                ObservationWake::Cancellation(
                    resolve_selected_receive(observer.receiver(), error).ok(),
                )
            }),
            None => selector,
        };
        selector
            .wait_until(deadline)
            .unwrap_or(ObservationWake::Deadline)
    }

    /// Request shutdown and wait for the worker to release its transport.
    ///
    /// The first close joins the worker thread. All external callers wait on
    /// the liveness lane, which the worker drops after the transport. A close
    /// issued on the worker thread itself by a custom transport calling into its
    /// session, requests shutdown but returns [`Error::InvalidState`] because
    /// it cannot wait for its own teardown. An external caller can still join
    /// it. Every external close returns the shared verdict. Successful
    /// shutdown includes transport release. A panic reports
    /// [`Error::OwnerTerminated`] unless an earlier failure already set the
    /// verdict.
    pub(crate) fn close(&self) -> Result<(), Error> {
        let _ = self.shutdown();
        if self.worker_id == thread::current().id() {
            return Err(Error::InvalidState {
                reason: "blocking owner worker cannot close its own session".into(),
            });
        }
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        // Nothing is ever sent on this lane; it disconnects once the worker
        // has dropped its transport, including on an unwind. Waiting for that
        // first keeps the join itself on the owner's clock.
        self.clock.await_disconnect(&self.core.actor_alive);
        if let Some(worker) = worker {
            // The owner publishes the close verdict even when the worker
            // unwinds. Joining is needed only to collect the thread.
            let _ = worker.join();
        }
        self.core.closed_result()
    }
}

/// A blocking operation receipt, as the public blocking `Operation` holds it.
pub(crate) type BlockingOperationReceipt<K> = OperationReceipt<K, BlockingOwnerHandle>;

super::handle::owner_handle_methods! {
    handle: BlockingOwnerHandle,
    async: [],
    await: [],
    block: [],
}

/// A selector can observe Empty, then a final send followed by disconnection,
/// and report Disconnected while that last value is still queued. Recover it
/// before interpreting the event as owner loss or an empty observation slot.
fn resolve_selected_receive<T>(
    receiver: &flume::Receiver<T>,
    selected: Result<T, flume::RecvError>,
) -> Result<T, flume::RecvError> {
    selected.or_else(|_| {
        receiver
            .try_recv()
            .map_err(|_| flume::RecvError::Disconnected)
    })
}

#[cfg(test)]
mod tests;
