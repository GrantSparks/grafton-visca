//! Deterministic, synchronous, runtime-neutral VISCA protocol engine.
//!
//! This is the sole authority for admitted request lifecycle, dispatch, timing,
//! retry, correlation, and protocol cancellation. It performs no I/O and knows
//! nothing about channels, executors, facade cameras, or observers.

mod correlation;
mod holds;
mod inquiry_shape;
mod lifecycle;
mod occupancy;
mod stream;
mod stream_ledger;
pub(crate) use lifecycle::*;
mod drive;
mod motion_writes;
pub(crate) use motion_writes::{MotionWrite, MotionWrites};
mod types;

use correlation::{CorrelationMode, CorrelationRef, CorrelationState};
use holds::StreamScope;
use inquiry_shape::InquiryShapes;
pub(crate) use inquiry_shape::MAX_RAW_INQUIRY_SHAPE_CLASSES_PER_TARGET;
use occupancy::Occupancy;
use stream::{DatagramContext, StreamContext};

pub(crate) use drive::DriveFamily;
use drive::{DriveHistory, DriveWrite};
use stream_ledger::{
    Answer, Answered, Evidence, LaneState, NamedFrame, Outstanding, Owes, Resolved, Retro,
    Standing, StreamLedger,
};
pub(crate) use types::*;

use std::{
    cmp::Ordering,
    num::{NonZeroU32, NonZeroU64},
    sync::Arc,
    time::{Duration, Instant},
};

use smallvec::SmallVec;

use crate::protocol::framer::RawIncompletePrefix;
use crate::protocol::{
    response::{CameraErrorCode, REPLY_FRAME_OVERHEAD},
    sony::PayloadType,
};
use crate::target::{PerTarget, TargetSlot};
pub(crate) use crate::transport::envelope::FrameSequence;
use crate::{
    Certainty, CommandSocketCount, Error, FailureContext, FailureStage, PayloadShape, ViscaSocket,
};

mod decision;
mod entry_table;
use decision::Decision;
use entry_table::{
    EntryChange, EntryPlacement, EntryTable, SequenceSlots, SocketClaim, SocketedLifecycle,
    SonyCancellationAuthority, SonySocketEvidence, UnsocketedLifecycle,
};
mod framing;
pub(crate) use framing::{ProtocolEncoder, WireProtocol, WriteFraming};

#[cfg(test)]
mod tests;

/// The response scope retained when a raw command becomes unconfirmable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnconfirmedScope {
    Lifecycle,
    /// Camera evidence supersedes the command's socket ownership.
    Displaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CorrelationKind {
    Request,
    Cancellation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CorrelationOwner {
    request: RequestId,
    kind: CorrelationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SequenceRecord {
    sequence: u32,
    kind: CorrelationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TransmissionOwner {
    request: RequestId,
    write: ActiveWrite,
}

/// One raw-VISCA correlation scope retained after its live owner can no longer
/// safely consume unsequenced input.
///
/// Every bounded quarantine is keyed through this vocabulary. `Socket` is an
/// exact command-completion identity, `PreAck` is the target-local positional
/// command slot, `Inquiry(shape)` retains the exact inquiry declaration, and
/// `AllResponses` is the broad hold left by a command that never earned a wire
/// identity. `UnassignedExecution` retains a terminal that may name either
/// socket or omit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawHoldScope {
    Socket(ViscaSocket),
    PreAck,
    Inquiry(PayloadShape),
    AllResponses,
    UnassignedExecution,
}

impl RawHoldScope {
    const fn order(self) -> (u8, usize) {
        match self {
            Self::Socket(ViscaSocket::S1) => (0, 0),
            Self::Socket(ViscaSocket::S2) => (1, 0),
            Self::PreAck => (2, 0),
            Self::Inquiry(PayloadShape::Unknown) => (3, 0),
            Self::Inquiry(PayloadShape::Bytes(length)) => (4, length.get()),
            Self::Inquiry(PayloadShape::Nibbles(length)) => (5, length.get()),
            Self::AllResponses => (6, 0),
            Self::UnassignedExecution => (7, 0),
        }
    }
}

/// Stable private ordering key without imposing ordering traits on the public
/// `TargetSlot` or `ViscaSocket` API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawHoldKey {
    target: TargetSlot,
    scope: RawHoldScope,
}

impl RawHoldKey {
    const fn new(target: TargetSlot, scope: RawHoldScope) -> Self {
        Self { target, scope }
    }
}

impl Ord for RawHoldKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.target.camera().value(), self.scope.order())
            .cmp(&(other.target.camera().value(), other.scope.order()))
    }
}

impl PartialOrd for RawHoldKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// One time-bounded entry in the engine's authoritative raw quarantine table.
///
/// `owner` is retained when exactly one request supplied the hold. Overlapping
/// holds from different requests deliberately collapse it to `None`: the scope
/// remains unsafe until the later deadline, but no request identity may be
/// guessed from that overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawHold {
    until: Instant,
    owner: Option<RequestId>,
}

/// What a raw stream camera's completions show about socket nibbles (#795).
/// A camera whose completions name their sockets (`z0 5y FF`) completes a
/// socketed command that way, so its socketless completion is a
/// `CompletionOnly` command's; one that omits the nibble could send either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompletionSockets {
    /// Nothing learned yet: socketless completions take the conservative
    /// path.
    Unknown { dropped: u32, retired: u32 },
    /// A completion named its socket; prior ambiguous completions await payment.
    Named { unpaid: u32 },
    /// A socketless completion arrived with no `CompletionOnly` command
    /// outstanding. Permanent for the session.
    Omitted,
}

impl Default for CompletionSockets {
    fn default() -> Self {
        Self::Unknown {
            dropped: 0,
            retired: 0,
        }
    }
}

impl CompletionSockets {
    const fn is_named(self) -> bool {
        matches!(self, Self::Named { .. })
    }

    fn learn_named(&mut self) {
        if let Self::Unknown { dropped, .. } = *self {
            *self = Self::Named { unpaid: dropped };
        }
    }

    fn drop_ambiguous(&mut self) {
        if let Self::Unknown { dropped, .. } = self {
            *dropped = dropped.saturating_add(1);
        }
    }

    fn retire_completion(&mut self) {
        if let Self::Unknown { retired, .. } = self {
            *retired = retired.saturating_add(1);
        }
    }
}

/// The scheduler or an input frame can expose an overdue request.
#[derive(Clone, Copy)]
enum DueOrigin {
    Scheduler,
    Frame,
}

/// Time-bounded retained-input decision for one due raw release (#713).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawReleaseGate {
    releases: RawCorrelationReleaseSet,
    await_until: Instant,
}

/// Socketless completions that could belong to a held predecessor or a live
/// holder. Identity snapshots prevent an old frame from completing a successor
/// after socket reuse; only a complete count proves that every candidate ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingSocketlessCompletions {
    candidates: [Option<RequestId>; 2],
    count: u8,
}

/// Whole-request history retained after a written attempt enters retry waiting.
/// Its nonzero count and cause exist together; only `EntryChange::Retry` writes it.
#[derive(Debug)]
struct PriorAttempts {
    count: NonZeroU32,
    cause: Error,
    possibly_applied: bool,
}

/// Evidence supplied by the boundary ending the current attempt. Physical
/// writes and pre-write refusals do not mutate whole-request retry history.
#[derive(Debug, Clone, Copy)]
enum AttemptEvidence {
    Lifecycle,
    Unwritten,
    Written,
    Rejected,
}

/// One decision for the correlation and retry consequences of an ending attempt.
#[derive(Debug, Clone, Copy)]
enum AttemptEnd {
    Queued,
    RawCommand,
    // Raw datagram inquiries retain their bounded shape hold even when the
    // prepared policy permits retry. Stream reply debt never permits replay.
    RawInquiry {
        retry: Option<(RetryEligibility, Backoff)>,
    },
    Sequenced {
        retry: Option<(RetryEligibility, Backoff)>,
    },
}

/// Only the actual camera-error ingress can classify an attempt as rejected.
/// A transport error with the same public `Error` variant proves no rejection.
#[derive(Debug)]
enum RetryCause {
    CameraRejection(Error),
    Unconfirmed(Error),
}

/// The one authoritative lifecycle record for an admitted request.
#[derive(Debug)]
pub(crate) struct Entry {
    request: RuntimeRequest,
    lifecycle: EntryPlacement,
    submitted_at: Instant,
    prior: Option<PriorAttempts>,
    pan_tilt_drive_written_at: Option<Instant>,
    sony_socket: SonySocketEvidence,
    sequences: SequenceSlots,
}

impl Entry {
    const fn lifecycle(&self) -> Lifecycle {
        self.lifecycle.logical()
    }

    fn active_write(&self, transmission: TransmissionId) -> Option<ActiveWrite> {
        self.lifecycle.active()?.active_write(transmission)
    }

    fn sony_named_socket(&self) -> Option<ViscaSocket> {
        self.sony_socket.named_ack_after?;
        self.lifecycle().socket()
    }

    fn reply_family(&self) -> SendingReply {
        SendingReply::new(&self.request)
    }

    fn attempt_end(
        &self,
        mode: CorrelationRef<'_>,
        evidence: AttemptEvidence,
        due: Option<DueAction>,
    ) -> AttemptEnd {
        if self.lifecycle().is_off_wire() || matches!(evidence, AttemptEvidence::Unwritten) {
            return AttemptEnd::Queued;
        }
        let replayable = self.request.context().retry.max_retries > 0;
        let retry = match due {
            Some(DueAction::Ack { retry, .. }) => replayable.then_some((retry, Backoff::AckCapped)),
            Some(DueAction::Completion(CompletionDeadline::Unacknowledged { retry })) => {
                replayable.then_some((retry, Backoff::Uncapped))
            }
            Some(DueAction::InquiryReply { retry }) => {
                (replayable && !mode.is_stream()).then_some((retry, Backoff::Uncapped))
            }
            Some(
                DueAction::Completion(
                    CompletionDeadline::Accepted | CompletionDeadline::Cancelling { .. },
                )
                | DueAction::CancellationResolution { .. }
                | DueAction::CancellationObservation { .. }
                | DueAction::RetryBudget
                | DueAction::RetryReady { .. },
            )
            | None => None,
        };
        if mode.is_raw() {
            if self.reply_family() == SendingReply::Inquiry {
                AttemptEnd::RawInquiry { retry }
            } else {
                AttemptEnd::RawCommand
            }
        } else {
            AttemptEnd::Sequenced { retry }
        }
    }

    fn retry_count(&self) -> u32 {
        self.prior.as_ref().map_or(0, |prior| prior.count.get())
    }

    fn retry_cause(&self) -> Option<&Error> {
        self.prior.as_ref().map(|prior| &prior.cause)
    }

    /// Before ACK, a rejection may return a halt STOP to Ready while its
    /// retry budget allows another attempt.
    fn writable_halt(&self, now: Instant) -> Option<(crate::AffectedAxes, u64)> {
        let context = self.request.context();
        let lifecycle = self.lifecycle();
        if self.request.is_stop()
            && context
                .dispatch_deadline
                .is_some_and(|deadline| now < deadline)
            && (lifecycle.is_off_wire()
                || lifecycle.is_sending()
                || (lifecycle.is_awaiting_ack()
                    && lifecycle.cancellation_ambiguity().is_none()
                    && self.retry_count() < context.retry.max_retries))
        {
            context
                .motion
                .map(|motion| (motion.axes, context.submission_order))
        } else {
            None
        }
    }

    /// A later cause cannot erase an earlier possible camera effect.
    fn terminal_error(&self, cause: Error, evidence: AttemptEvidence) -> Error {
        if self.certainty(evidence) == Certainty::Unconfirmed
            && cause.failure_context()
                != Some(FailureContext::new(
                    FailureStage::Terminal,
                    Certainty::Unconfirmed,
                ))
        {
            Error::request_unconfirmed(cause)
        } else {
            cause
        }
    }

    /// Replays use the request's live Sony sequence. A read-only inquiry can
    /// retire it after a timed-out replay. Cancellation uses its own slot.
    fn current_sequence(&self) -> Option<u32> {
        self.sequences.get(CorrelationKind::Request)
    }

    /// An exact Sony sequence proves a previous written attempt while the
    /// request waits off the wire. ACKs require the ACK-bearing reply family;
    /// completions additionally accept `CompletionOnly` (which has no ACK).
    fn previous_written_attempt(&self) -> Option<AttemptFacts> {
        self.prior.as_ref()?;
        self.current_sequence()?;
        self.lifecycle().previous_attempt()
    }

    /// The one derivation of a request's terminal certainty (D20/D21/D28).
    ///
    /// Inquiries have no physical effect and fail conclusively. A command may
    /// have applied if a prior attempt remains unconfirmed, if this boundary
    /// reports a physical write, or if its current lifecycle is on the wire.
    /// A pre-write refusal or an unwritten halt STOP cannot contribute a new
    /// effect; neither can a conclusive pre-ACK camera rejection. A confirmed
    /// ACK has already proved possible effect, even when a later error ends it.
    /// Queued and backed-off requests therefore use only their prior history.
    fn certainty(&self, evidence: AttemptEvidence) -> Certainty {
        if self.reply_family() == SendingReply::Inquiry {
            return Certainty::FailedConclusively;
        }
        if self.current_attempt_may_have_effect(evidence)
            || self
                .prior
                .as_ref()
                .is_some_and(|prior| prior.possibly_applied)
        {
            Certainty::Unconfirmed
        } else {
            Certainty::NotAccepted
        }
    }

    fn current_attempt_may_have_effect(&self, evidence: AttemptEvidence) -> bool {
        match evidence {
            AttemptEvidence::Unwritten | AttemptEvidence::Rejected => {
                self.lifecycle().is_accepted()
            }
            AttemptEvidence::Written => true,
            AttemptEvidence::Lifecycle => self.lifecycle().attempt().is_some(),
        }
    }

    fn may_have_effect(&self, evidence: AttemptEvidence) -> bool {
        self.certainty(evidence) != Certainty::NotAccepted
    }

    fn retry_budget_deadline(&self) -> Option<Instant> {
        self.lifecycle()
            .retry_budget_deadline(self.submitted_at, self.request.context().retry.total_budget)
    }
    fn correlated_response_deadline(&self) -> Option<Instant> {
        self.lifecycle()
            .correlated_response_deadline(self.retry_budget_deadline())
    }
    fn dispatched_socket_capacity(&self) -> Option<CommandSocketCount> {
        self.lifecycle()
            .attempt()
            .and_then(|attempt| attempt.socket_capacity)
    }
    fn stream_order(&self) -> Option<u64> {
        self.lifecycle()
            .attempt()
            .and_then(|attempt| attempt.stream_order)
    }
    fn cancel_attempted_socket(&self) -> Option<ViscaSocket> {
        self.lifecycle().attempted_socket()
    }
    fn cancellation_observation_open(&self) -> bool {
        self.lifecycle().observer_open()
    }

    fn due(&self, id: RequestId) -> Option<DueWork> {
        let (at, action) = self
            .lifecycle
            .active()?
            .due_action(self.retry_budget_deadline())?;
        Some(DueWork {
            at,
            action,
            request: id,
        })
    }

    /// Test projection of the entry's phase, read by `runtime::engine::tests`
    /// and `OwnerState::request_state`.
    #[cfg(test)]
    pub(crate) fn phase(&self) -> Phase {
        self.lifecycle().phase()
    }

    /// Test projection of the entry's cancellation state.
    #[cfg(test)]
    pub(crate) const fn cancellation(&self) -> CancelState {
        self.lifecycle().cancellation()
    }
}

#[derive(Debug)]
struct IdAllocator {
    next: u64,
}

impl IdAllocator {
    const fn new() -> Self {
        Self { next: 1 }
    }

    #[cfg(test)]
    const fn seeded(next: u64) -> Self {
        Self { next }
    }

    fn candidate(&mut self) -> Option<NonZeroU64> {
        // Zero is the exhausted sentinel.  Once MAX has been issued, this
        // allocator must never wrap and hand a stale owner input a reusable
        // identity.
        let value = NonZeroU64::new(self.next)?;
        self.next = if value.get() == u64::MAX {
            0
        } else {
            value.get() + 1
        };
        Some(value)
    }
}

#[derive(Debug, Clone, Copy)]
struct DispatchSelection {
    request: RequestId,
}

#[derive(Debug, Clone, Copy)]
struct DueWork {
    at: Instant,
    action: DueAction,
    request: RequestId,
}

/// One owner-sampled instant shared by an ordered external-input turn.
///
/// A turn lets the serialized owner apply every decoded frame from one wire
/// read, and recursively apply identified transmission results produced while
/// draining each frame's effects, before scheduler deadlines or ordinary
/// dispatch run. The token deliberately owns the timestamp so every input in
/// the turn is evaluated at exactly the same monotonic instant.
#[derive(Debug)]
pub(crate) struct InputTurn {
    now: Instant,
}

impl DueWork {
    fn key(self) -> (Instant, RequestId) {
        (self.at, self.request)
    }
}

const HALT_AXES: [crate::AffectedAxes; 5] = [
    crate::AffectedAxes::PAN_TILT,
    crate::AffectedAxes::ZOOM,
    crate::AffectedAxes::FOCUS,
    crate::AffectedAxes::IRIS,
    crate::AffectedAxes::ND_FILTER,
];

#[derive(Debug, Default)]
struct TargetState {
    policy: Option<TargetPolicy>,
    motion_fences: [u64; HALT_AXES.len()],
    pan_tilt_drive_restart: PanTiltDriveRestart,
    drive: DriveHistory,
}

#[derive(Debug, Default)]
enum PanTiltDriveRestart {
    #[default]
    Open,
    After(Instant),
    Unconfirmed,
}

impl TargetState {
    fn pan_tilt_drive_cancel_interval(&self, context: &RequestContext) -> Option<Duration> {
        if !context.pan_tilt_drive {
            return None;
        }
        self.policy?
            .pan_tilt_drive_cancellation_ms
            .map(|ms| Duration::from_millis(u64::from(ms.get())))
    }

    fn pan_tilt_drive_restart_unconfirmed(&self, request: &RuntimeRequest) -> bool {
        request.context().pan_tilt_drive
            && matches!(
                self.pan_tilt_drive_restart,
                PanTiltDriveRestart::Unconfirmed
            )
    }
}

fn pan_tilt_drive_restart_error(
    target: TargetSlot,
    stage: FailureStage,
    certainty: Certainty,
) -> Error {
    Error::PanTiltDriveRestartBlocked {
        camera: target.individual_camera(),
        context: FailureContext::new(stage, certainty),
    }
}

/// Pure state machine implementing the issue #542 protocol boundary.
#[derive(Debug)]
pub(crate) struct ProtocolEngine {
    core: EngineCore,
    correlation: CorrelationMode,
}

#[derive(Debug)]
pub(crate) struct EngineCore {
    pub(crate) motion_writes: MotionWrites,
    // After orderly shutdown the owner keeps pumping replies and STOPs
    // until its existing drives are accounted for. Never start new work.
    pub(crate) draining_drives: bool,
    policy: ProtocolPolicy,
    targets: PerTarget<TargetState>,
    entries: EntryTable,
    next_request_id: IdAllocator,
    next_transmission_id: IdAllocator,
    jitter: Jitter,
    pacing: Pacing,
    session: EngineSession,
}

/// Lane timestamps record completed transport attempts. The session-wide
/// floor is derived from them.
#[derive(Debug, Default)]
struct Pacing {
    last_command: Option<Instant>,
    last_inquiry: Option<Instant>,
    inquiry_cooldown_until: Option<Instant>,
}

impl Pacing {
    fn record(&mut self, lane: Lane, now: Instant) {
        *match lane {
            Lane::Command => &mut self.last_command,
            Lane::Inquiry => &mut self.last_inquiry,
        } = Some(now);
    }

    fn last_request(&self) -> Option<Instant> {
        self.last_command.max(self.last_inquiry)
    }
}

impl std::ops::Deref for ProtocolEngine {
    type Target = EngineCore;
    fn deref(&self) -> &EngineCore {
        &self.core
    }
}
impl std::ops::DerefMut for ProtocolEngine {
    fn deref_mut(&mut self) -> &mut EngineCore {
        &mut self.core
    }
}

trait EngineAccess: std::ops::Deref<Target = EngineCore> + std::ops::DerefMut {
    fn mode(&self) -> CorrelationRef<'_>;
    fn split(&mut self) -> (&mut EngineCore, CorrelationState<'_>);
}
impl EngineAccess for ProtocolEngine {
    fn mode(&self) -> CorrelationRef<'_> {
        self.correlation.as_ref()
    }
    fn split(&mut self) -> (&mut EngineCore, CorrelationState<'_>) {
        (&mut self.core, self.correlation.as_mut())
    }
}

impl ProtocolEngine {
    /// Constructs an empty session engine with its complete target table.
    pub(crate) fn new(
        policy: ProtocolPolicy,
        targets: PerTarget<Option<TargetPolicy>>,
        now: Instant,
    ) -> Result<Self, Error> {
        policy.validate_at(now)?;
        let correlation = CorrelationMode::new(policy.wire.kind(), policy.transport);
        Ok(Self {
            correlation,
            core: EngineCore {
                motion_writes: MotionWrites::default(),
                draining_drives: false,
                policy,
                targets: PerTarget::from_fn(|target| TargetState {
                    policy: targets[target],
                    ..TargetState::default()
                }),
                entries: EntryTable::new(),
                next_request_id: IdAllocator::new(),
                next_transmission_id: IdAllocator::new(),
                jitter: Jitter::new(),
                pacing: Pacing::default(),
                session: EngineSession::Running,
            },
        })
    }

    pub(crate) fn retune(
        &mut self,
        command_spacing: Duration,
        inquiry_spacing: Duration,
        command_sockets: PerTarget<Option<CommandSocketCount>>,
        now: Instant,
    ) -> Result<(), Error> {
        EngineMethods::retune(self, command_spacing, inquiry_spacing, command_sockets, now)
    }

    #[cfg(feature = "test-utils")]
    pub(crate) const fn command_spacing(&self) -> Duration {
        self.core.policy.command_spacing
    }

    #[cfg(feature = "test-utils")]
    pub(crate) fn envelope_kind(&self) -> EnvelopeKind {
        self.core.policy.wire.kind()
    }

    #[cfg(test)]
    pub(crate) fn operational_limits_for_test(
        &self,
    ) -> (Duration, Duration, PerTarget<Option<CommandSocketCount>>) {
        (
            self.core.policy.command_spacing,
            self.core.policy.inquiry_spacing,
            PerTarget::from_fn(|target| {
                self.core.targets[target]
                    .policy
                    .map(|policy| policy.command_sockets)
            }),
        )
    }

    pub(crate) const fn state(&self) -> SessionState {
        self.core.session.state()
    }

    /// Evidence retained for abnormal owner teardown. A staged write owns a
    /// sending attempt, even if the driver never returned its outcome.
    #[cfg(any(feature = "async", feature = "blocking"))]
    pub(crate) fn may_have_applied(&self, id: RequestId) -> Option<bool> {
        self.entries
            .get(&id)
            .map(|entry| entry.may_have_effect(AttemptEvidence::Lifecycle))
    }

    /// Identify motion at the owner write boundary using the same active
    /// transmission identity that governs protocol receipt handling.
    pub(crate) fn active_write_motion(
        &self,
        request: RequestId,
        transmission: TransmissionId,
    ) -> Option<(TargetSlot, crate::AffectedAxes, u64, bool)> {
        let entry = self.entries.get(&request)?;
        let context = entry.request.context();
        let motion = context.motion?;
        entry.active_write(transmission)?;
        Some((
            context.target,
            motion.axes,
            context.submission_order,
            entry.request.is_stop(),
        ))
    }

    pub(crate) fn focus_halt(&self, target: TargetSlot) -> (bool, bool) {
        self.targets[target].drive.focus_halt()
    }

    pub(crate) fn offer_alternate_stop(&mut self, id: RequestId, wire: Arc<EncodedMessage>) {
        self.entries.offer_alternate_stop(id, wire);
    }

    /// Project the retained cause from the engine's complete terminal verdict.
    /// Terminal effects carry that same verdict directly to their consumers.
    pub(crate) const fn terminal_error(&self) -> Option<&Error> {
        self.core.session.terminal_error()
    }

    #[cfg(test)]
    pub(crate) fn entry(&self, id: RequestId) -> Option<&Entry> {
        EngineMethods::entry(self, id)
    }

    #[cfg(test)]
    pub(crate) fn active_len(&self) -> usize {
        EngineMethods::active_len(self)
    }

    #[cfg(test)]
    pub(crate) fn assert_input_boundary(&self) -> Result<(), Box<str>> {
        EngineMethods::assert_input_boundary(self)
    }

    // Test drivers collect effects; production always appends to owner-owned storage.
    #[cfg(test)]
    pub(crate) fn handle(&mut self, input: Input, now: Instant) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.handle_into(input, now, &mut effects);
        effects
    }

    pub(crate) fn handle_into(&mut self, input: Input, now: Instant, effects: &mut Vec<Effect>) {
        EngineMethods::handle_into(self, input, now, effects);
    }

    #[cfg(test)]
    pub(crate) fn handle_turn(
        &mut self,
        input: Input,
        now: Instant,
        engine_turn: EngineTurn,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.handle_turn_into(input, now, engine_turn, &mut effects);
        effects
    }

    pub(crate) fn handle_turn_into(
        &mut self,
        input: Input,
        now: Instant,
        engine_turn: EngineTurn,
        effects: &mut Vec<Effect>,
    ) {
        EngineMethods::handle_turn_into(self, input, now, engine_turn, effects);
    }

    pub(crate) fn begin_input_turn(&self, now: Instant) -> InputTurn {
        EngineMethods::begin_input_turn(self, now)
    }

    #[cfg(test)]
    pub(crate) fn handle_in_turn(&mut self, turn: &InputTurn, input: Input) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.handle_in_turn_into(turn, input, &mut effects);
        effects
    }

    pub(crate) fn handle_in_turn_into(
        &mut self,
        turn: &InputTurn,
        input: Input,
        effects: &mut Vec<Effect>,
    ) {
        EngineMethods::handle_in_turn_into(self, turn, input, effects);
    }

    #[cfg(test)]
    pub(crate) fn admit_in_turn(
        &mut self,
        turn: &InputTurn,
        request: RuntimeRequest,
    ) -> Result<RequestId, Error> {
        EngineMethods::admit_in_turn(self, turn, request)
    }

    pub(crate) fn admit_owner_in_turn(
        &mut self,
        turn: &InputTurn,
        request: RuntimeRequest,
    ) -> Result<AdmittedId, Error> {
        let lane = request.lane();
        let id = EngineMethods::admit_in_turn(self, turn, request)?;
        Ok(match lane {
            Lane::Command => AdmittedId::Command(CommandRequestId::issued(id)),
            Lane::Inquiry => AdmittedId::Inquiry(id),
        })
    }

    #[cfg(test)]
    pub(crate) fn command_id(&self, id: RequestId) -> CommandRequestId {
        let admitted = self
            .entry(id)
            .is_some_and(|entry| entry.request.lane() == Lane::Command);
        assert!(admitted, "test cancellation requires an admitted command");
        CommandRequestId::issued(id)
    }

    #[cfg(test)]
    fn cancel_input(&self, id: RequestId) -> Input {
        Input::Cancel {
            id: self.command_id(id),
        }
    }

    pub(crate) fn cancel_in_turn_into(
        &mut self,
        turn: &InputTurn,
        id: CommandRequestId,
        effects: &mut Vec<Effect>,
    ) -> Result<(), Error> {
        EngineMethods::cancel_in_turn_into(self, turn, id, effects)
    }

    #[cfg(test)]
    pub(crate) fn finish_input_turn(
        &mut self,
        input_turn: InputTurn,
        engine_turn: EngineTurn,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.finish_input_turn_into(input_turn, engine_turn, &mut effects);
        effects
    }

    pub(crate) fn finish_input_turn_into(
        &mut self,
        input_turn: InputTurn,
        engine_turn: EngineTurn,
        effects: &mut Vec<Effect>,
    ) {
        EngineMethods::finish_input_turn_into(self, input_turn, engine_turn, effects);
    }

    #[cfg(test)]
    pub(crate) fn advance(&mut self, now: Instant) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.advance_into(now, &mut effects);
        effects
    }

    pub(crate) fn advance_into(&mut self, now: Instant, effects: &mut Vec<Effect>) {
        EngineMethods::advance_into(self, now, effects);
    }

    #[cfg(test)]
    pub(crate) fn advance_turn(&mut self, now: Instant, turn: EngineTurn) -> Vec<Effect> {
        let mut effects = Vec::new();
        EngineMethods::advance_turn_into(self, now, turn, &mut effects);
        effects
    }

    #[cfg(test)]
    pub(crate) fn halt_in_turn(
        &mut self,
        turn: &InputTurn,
        target: TargetSlot,
        axes: crate::AffectedAxes,
        cutoff: u64,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.halt_in_turn_into(turn, target, axes, cutoff, &mut effects);
        effects
    }

    pub(crate) fn halt_in_turn_into(
        &mut self,
        turn: &InputTurn,
        target: TargetSlot,
        axes: crate::AffectedAxes,
        cutoff: u64,
        effects: &mut Vec<Effect>,
    ) {
        EngineMethods::halt_in_turn_into(self, turn, target, axes, cutoff, effects);
    }

    #[cfg(test)]
    pub(crate) fn expire_unwritten_halt(
        &mut self,
        request: RequestId,
        transmission: TransmissionId,
        now: Instant,
    ) -> Option<Vec<Effect>> {
        let mut effects = Vec::new();
        self.expire_unwritten_motion_into(request, transmission, now, false, &mut effects)
            .then_some(effects)
    }

    pub(crate) fn expire_unwritten_motion_into(
        &mut self,
        request: RequestId,
        transmission: TransmissionId,
        now: Instant,
        drive_disarmed: bool,
        effects: &mut Vec<Effect>,
    ) -> bool {
        EngineMethods::expire_unwritten_motion_into(
            self,
            request,
            transmission,
            now,
            drive_disarmed,
            effects,
        )
    }

    pub(crate) fn raw_correlation_releases_due(&self, now: Instant) -> RawCorrelationReleaseSet {
        EngineMethods::raw_correlation_releases_due(self, now)
    }

    #[cfg(test)]
    pub(crate) fn raw_prefix_disposition(
        &self,
        releases: RawCorrelationReleaseSet,
        evidence: RawPrefixEvidence,
    ) -> RawPrefixDisposition {
        EngineMethods::raw_prefix_disposition(self, releases, evidence)
    }

    pub(crate) fn resolve_raw_release_gate(
        &mut self,
        now: Instant,
        evidence: Option<RawPrefixEvidence>,
    ) -> RawReleaseGateAction {
        EngineMethods::resolve_raw_release_gate(self, now, evidence)
    }

    pub(crate) fn next_wake(&self, now: Instant) -> Option<Instant> {
        EngineMethods::next_wake(self, now)
    }

    #[cfg(test)]
    pub(crate) fn assert_invariants(&self) -> Result<(), Box<str>> {
        EngineMethods::assert_invariants(self)
    }
}

/// Shared operations are reusable by a processor borrowing an exact mode.
trait EngineMethods: EngineAccess {
    fn stop_wait_bound_in(&self, entry: &Entry) -> Option<Instant> {
        self.mode()
            .stream()
            .and_then(|stream| stream.stop_wait_bound(entry))
    }
    fn pre_ack_bypass_in(&self, entry: &Entry, target: TargetSlot, occupancy: &Occupancy) -> bool {
        entry.request.is_stop()
            && (!self.mode().is_raw() || occupancy.targets[target].unacknowledged == 0)
    }
    fn used_capacity_in(&self, target: TargetSlot, occupancy: &Occupancy) -> usize {
        occupancy.targets[target]
            .commands
            .saturating_add(if self.mode().is_stream() {
                0
            } else {
                self.raw_socket_hold_count(target)
            })
    }
    fn hold_blocks_in(&self, entry: &Entry, target: TargetSlot, occupancy: &Occupancy) -> bool {
        let stop = entry.request.is_stop();
        let response_bearing = entry.reply_family() != SendingReply::NoReply;
        (response_bearing && !stop && self.raw_hold(target, RawHoldScope::AllResponses).is_some())
            || entry
                .request
                .payload_shape()
                .is_some_and(|shape| self.raw_inquiry_hold_deadline(target, shape).is_some())
            || (entry.reply_family() != SendingReply::Inquiry
                && !self.pre_ack_bypass_in(entry, target, occupancy)
                && self.raw_hold(target, RawHoldScope::PreAck).is_some())
            || (entry.reply_family() != SendingReply::Inquiry
                && !self.mode().is_stream()
                && !stop
                && occupancy.targets[target].commands < self.command_sockets(target).get()
                && self.used_capacity_in(target, occupancy) >= self.command_sockets(target).get())
    }
    fn command_gate_in(
        &self,
        entry: &Entry,
        target: TargetSlot,
        now: Instant,
        occupancy: &Occupancy,
    ) -> bool {
        let raw = self.mode().is_raw();
        let state = &occupancy.targets[target];
        let urgent_bypass = raw
            && entry.request.is_stop()
            && !(self.mode().is_stream() && self.mode().ledger().forbids_crossing(target))
            && state.urgent_bypass(entry, self.mode().is_stream());
        (raw && state.unacknowledged > 0 && !urgent_bypass)
            || (raw
                && !entry.request.is_stop()
                && (state.unassigned_command
                    || self
                        .raw_hold(target, RawHoldScope::UnassignedExecution)
                        .is_some()))
            || ((self.raw_hold(target, RawHoldScope::PreAck).is_some()
                || self.mode().ledger().lane_state(target, Lane::Command) != LaneState::Clear)
                && !self.pre_ack_bypass_in(entry, target, occupancy))
            || self.latched_raw_lane_error(&entry.request, now).is_some()
    }
    fn uncorrelated_shape_blocked_in(
        &self,
        entry: &Entry,
        target: TargetSlot,
        now: Instant,
        occupancy: &Occupancy,
    ) -> bool {
        let state = &occupancy.targets[target];
        match (&self.mode(), entry.reply_family()) {
            (CorrelationRef::Sequenced, _) => false,
            (_, SendingReply::Inquiry) => state.uncorrelated_command,
            (_, SendingReply::NoReply) => {
                self.used_capacity_in(target, occupancy) > 0 || state.inquiries > 0
            }
            (mode, SendingReply::CompletionOnly) => {
                self.used_capacity_in(target, occupancy) > 0
                    || state.inquiries > 0
                    || self.raw_target_hold_active(target)
                    || mode.ledger().owes_rejection(target)
                    || (self.raw_socket_hold_running(target, now)
                        && !matches!(mode, CorrelationRef::RawStream(stream) if stream.learning[target].completion_sockets.is_named()))
            }
            (_, SendingReply::Stop | SendingReply::AckThenCompletion) => false,
        }
    }
    fn dispatch_blocked_in(
        &self,
        id: RequestId,
        entry: &Entry,
        now: Instant,
        occupancy: &Occupancy,
    ) -> bool {
        let target = entry.request.context().target;
        let state = &occupancy.targets[target];
        match entry.request.lane() {
            Lane::Inquiry => {
                self.hold_blocks_in(entry, target, occupancy)
                    || self.uncorrelated_shape_blocked_in(entry, target, now, occupancy)
                    || (self.mode().is_raw()
                        && entry.request.payload_shape().is_some_and(|shape| {
                            state.overlaps(shape)
                                || self.mode().ledger().inquiry_state(target, shape)
                                    != LaneState::Clear
                        }))
                    || self.mode().ledger().forbids_crossing(target)
            }
            Lane::Command => {
                let Some(policy) = self.targets[target].policy else {
                    return true;
                };
                if state.halt_stop_blocks(&entry.request) {
                    return true;
                }
                !self
                    .stop_wait_bound_in(entry)
                    .is_some_and(|bound| now >= bound)
                    && (state.state_write_blocks(id, &entry.request)
                        || self.hold_blocks_in(entry, target, occupancy)
                        || self.command_gate_in(entry, target, now, occupancy)
                        || (if entry.request.is_stop() {
                            state.commands
                        } else {
                            self.used_capacity_in(target, occupancy)
                        }) >= policy.command_sockets.get()
                        || self.uncorrelated_shape_blocked_in(entry, target, now, occupancy))
            }
        }
    }

    /// Replaces the session-wide pacing floor and per-target socket capacity.
    ///
    /// Target *registration* is still immutable: a slot that was never
    /// registered stays unregistered, and `command_sockets` is only replaced
    /// where a target policy already exists. Nothing else about an admitted
    /// request changes, so this cannot reorder, cancel, or re-time work that is
    /// already awaiting a protocol deadline; it only changes when the scheduler
    /// is next willing to put a frame on the wire. Lowering socket capacity
    /// below the number of commands currently in flight is therefore safe: the
    /// excess drains normally and no further dispatch happens until it has.
    fn retune(
        &mut self,
        command_spacing: Duration,
        inquiry_spacing: Duration,
        command_sockets: PerTarget<Option<CommandSocketCount>>,
        now: Instant,
    ) -> Result<(), Error> {
        let mut policy = self.policy.clone();
        policy.command_spacing = command_spacing;
        policy.inquiry_spacing = inquiry_spacing;
        policy.validate_at(now)?;
        self.policy.command_spacing = command_spacing;
        self.policy.inquiry_spacing = inquiry_spacing;
        for (target, slot) in self.targets.iter_mut() {
            if let (Some(policy), Some(sockets)) = (slot.policy.as_mut(), command_sockets[target]) {
                policy.command_sockets = sockets;
            }
        }
        self.debug_assert_invariants();
        Ok(())
    }

    // Read-only inspection seams for engine and owner tests.
    #[cfg(test)]
    fn entry(&self, id: RequestId) -> Option<&Entry> {
        self.entries.get(&id)
    }

    #[cfg(test)]
    fn active_len(&self) -> usize {
        self.entries.len()
    }

    /// Audits every derived index against the authoritative entries.
    ///
    /// Issue #636: [`Self::assert_invariants`] had no production call site at
    /// all — it was a test auditor, so an index corruption on a path no test
    /// happened to exercise could ship. This hook closes each mutation entry
    /// point over it. `debug_assert!` is compiled out of a release build, so a
    /// shipped binary pays nothing; a debug build and every `cargo test` run
    /// audit the full index set after every single input.
    #[inline]
    fn debug_assert_invariants(&self) {
        debug_assert!(
            self.assert_invariants().is_ok(),
            "engine invariant violated: {}",
            self.assert_invariants()
                .err()
                .unwrap_or_else(|| Box::from("unknown"))
        );
    }

    /// A returned transmit is performed immediately. Its identified result is
    /// the only permitted input until that write has finished.
    fn staged_write(&self) -> bool {
        self.entries
            .values()
            .any(|entry| entry.lifecycle().staged_write())
    }

    fn assert_input_boundary(&self) -> Result<(), Box<str>> {
        if self.staged_write() {
            return Err("no write may be staged at an input boundary".into());
        }
        Ok(())
    }

    fn debug_assert_input_boundary(&self) {
        debug_assert!(
            self.assert_input_boundary().is_ok(),
            "no write may be staged at an input boundary"
        );
    }

    /// Applies one ordered external input first, then all work due at `now`.
    fn handle_into(&mut self, input: Input, now: Instant, effects: &mut Vec<Effect>) {
        self.handle_turn_into(input, now, EngineTurn::Complete, effects);
    }

    /// Apply one external input and append its complete turn to the owner's sink.
    /// Every emitted transmit must be written and completed before another input.
    fn handle_turn_into(
        &mut self,
        input: Input,
        now: Instant,
        engine_turn: EngineTurn,
        effects: &mut Vec<Effect>,
    ) {
        let input_turn = self.begin_input_turn(now);
        self.handle_in_turn_into(&input_turn, input, effects);
        self.finish_input_turn_into(input_turn, engine_turn, effects);
    }

    /// Starts an ordered external-input turn at one owner-sampled instant.
    ///
    /// The owner must fully drain the effects returned for one input before it
    /// applies the next input in the turn. Once every frame in wire order is
    /// applied, the owner calls [`Self::finish_input_turn_into`] with the
    /// selected [`EngineTurn`] boundary. A write staged by the scheduler is
    /// completed in its own turn at the sampled write-return instant.
    fn begin_input_turn(&self, now: Instant) -> InputTurn {
        InputTurn { now }
    }

    /// Applies one input without running due deadlines or ordinary dispatch.
    ///
    /// The owner drains the effects of each input in order before passing the
    /// next wire frame in an active [`InputTurn`].
    fn handle_in_turn_into(&mut self, turn: &InputTurn, input: Input, sink: &mut Vec<Effect>) {
        if !matches!(input, Input::TransmissionFinished { .. }) {
            self.debug_assert_input_boundary();
        }
        #[cfg(test)]
        if let Input::Cancel { id } = input {
            let _ = self.cancel_in_turn_into(turn, id, sink);
            return;
        }
        let mut effects = Decision::new(sink);
        self.apply_input(input, turn.now, &mut effects);
        self.finish_decision(turn.now, effects);
    }

    /// Returns the admission verdict inside the caller's sampled input turn.
    /// Admission produces no effects, deadlines or dispatch work.
    fn admit_in_turn(
        &mut self,
        turn: &InputTurn,
        request: RuntimeRequest,
    ) -> Result<RequestId, Error> {
        self.debug_assert_input_boundary();
        let verdict = self.admit(request, turn.now);
        self.debug_assert_invariants();
        verdict
    }

    /// Applies cancellation in an input turn and returns synchronous refusal
    /// directly, so the owner does not need a parallel refusal latch.
    fn cancel_in_turn_into(
        &mut self,
        turn: &InputTurn,
        id: CommandRequestId,
        sink: &mut Vec<Effect>,
    ) -> Result<(), Error> {
        self.debug_assert_input_boundary();
        let mut effects = Decision::new(sink);
        let result = self.cancel(id, turn.now, &mut effects);
        self.finish_decision(turn.now, effects);
        result
    }

    /// Ends an ordered input turn, then runs due work, pending cancellation,
    /// and one ordinary dispatch.
    ///
    /// External inputs at the turn timestamp therefore win over deadlines at
    /// that same timestamp, while frame and recursively produced effect order
    /// remains owner-controlled and deterministic.
    fn finish_input_turn_into(
        &mut self,
        input_turn: InputTurn,
        engine_turn: EngineTurn,
        sink: &mut Vec<Effect>,
    ) {
        // Input-only turns were already audited as each input was applied.
        if engine_turn.runs_due() {
            let mut effects = Decision::new(sink);
            self.scheduler_tail(input_turn.now, &mut effects);
            self.finish_decision(input_turn.now, effects);
        }
    }

    fn finish_decision(&mut self, now: Instant, mut decision: Decision<'_>) {
        while decision.has_deferred() {
            self.apply_retro(now, &mut decision);
        }
        if let (core, CorrelationState::RawStream(stream)) = self.split() {
            let mut context = StreamContext { core, stream };
            for target in TargetSlot::ALL {
                context.release_idle_sockets(target);
            }
        }
        self.debug_assert_invariants();
        #[cfg(test)]
        tests::assert_occupancy_agrees(self, now);
    }

    fn apply_input(&mut self, input: Input, now: Instant, effects: &mut Decision) {
        match input {
            #[cfg(test)]
            Input::Admit { ticket, request } => {
                let turn = self.begin_input_turn(now);
                effects.push(match self.admit_in_turn(&turn, request) {
                    Ok(id) => Effect::Admitted { ticket, id },
                    Err(error) => Effect::AdmissionRejected { ticket, error },
                });
            }
            Input::TransmissionFinished {
                request,
                transmission,
                result,
            } => self.transmission_finished(request, transmission, result, now, effects),
            Input::Frame(frame) => {
                let target = frame.target;
                self.frame(frame, now, effects);
                // A named completion attributes earlier ambiguous completions
                // to this target's CompletionOnly debt. Pay after the named
                // frame, before another frame or a read boundary can change
                // the order of terminal delivery and ACK diagnostics (#998).
                let (core, mode) = self.split();
                if let CorrelationState::RawStream(stream) = mode {
                    StreamContext { core, stream }
                        .pay_learned_completions_for_target(target, now, effects);
                }
            }
            #[cfg(test)]
            Input::Cancel { id } => {
                let _ = self.cancel(id, now, effects);
            }
            Input::ReceiveFault { error } => self.receive_fault(&error, now, effects),
            Input::Shutdown(reason) => match reason {
                ShutdownReason::Explicit => self.terminate_session(
                    EndStatus::Shutdown,
                    Error::RuntimeShutdown,
                    now,
                    effects,
                ),
                ShutdownReason::TransportClosed { cause } => self.terminate_session(
                    EndStatus::Closed,
                    Error::connection_closed(cause),
                    now,
                    effects,
                ),
                ShutdownReason::FramingFailure { cause } => self.terminate_session(
                    EndStatus::Poisoned,
                    Error::stream_poisoned(cause),
                    now,
                    effects,
                ),
            },
            #[cfg(test)]
            Input::Wake => {}
        }
    }

    /// Runs due internal work, pending cancellation, and ordinary dispatch.
    fn advance_into(&mut self, now: Instant, sink: &mut Vec<Effect>) {
        self.advance_turn_into(now, EngineTurn::Complete, sink);
    }

    /// Runs the scheduler work selected by `turn` at `now`.
    fn advance_turn_into(&mut self, now: Instant, turn: EngineTurn, sink: &mut Vec<Effect>) {
        let mut effects = Decision::new(sink);
        if turn.runs_due() {
            self.scheduler_tail(now, &mut effects);
        }
        self.finish_decision(now, effects)
    }

    /// Due work and ordinary dispatch require every immediate write to have
    /// finished. A cancellation drain may stage several ordered writes; its
    /// last receipt resumes the tail before any ordinary request can send.
    fn scheduler_tail(&mut self, now: Instant, effects: &mut Decision) {
        if self.staged_write() {
            return;
        }
        self.run_due(now, effects);
        if self.staged_write() {
            return;
        }
        self.drain_pending_cancellations(now, effects);
        if !self.staged_write() {
            self.dispatch_one(now, effects);
        }
    }

    /// Establish a one-time owner halt fence without dispatching or discarding
    /// correlation for writes already in flight. Ready/retry work is terminal;
    /// future retry decisions consult the same bounded fence table.
    fn halt_in_turn_into(
        &mut self,
        turn: &InputTurn,
        target: TargetSlot,
        axes: crate::AffectedAxes,
        cutoff: u64,
        sink: &mut Vec<Effect>,
    ) {
        self.halt_inner(target, axes, cutoff, turn.now, sink);
        self.debug_assert_invariants();
    }

    fn halt_inner(
        &mut self,
        target: TargetSlot,
        axes: crate::AffectedAxes,
        cutoff: u64,
        now: Instant,
        sink: &mut Vec<Effect>,
    ) {
        let fences = &mut self.targets[target].motion_fences;
        for (fence, axis) in fences.iter_mut().zip(HALT_AXES) {
            if axes.contains(axis) {
                *fence = (*fence).max(cutoff);
            }
        }
        let superseded: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.lifecycle().is_off_wire())
            .filter_map(|(id, entry)| {
                let axes = self.motion_superseded(&entry.request)?;
                Some((*id, axes, entry.certainty(AttemptEvidence::Unwritten)))
            })
            .collect();
        let mut effects = Decision::new(sink);
        for (id, axes, certainty) in superseded {
            // A queued or backed-off request is not on the wire. It can have
            // affected the camera only through an earlier attempt that the
            // camera did not conclusively reject.
            self.finish(
                id,
                Error::MotionSuperseded {
                    axes,
                    context: superseded_context(certainty),
                },
                now,
                &mut effects,
            );
        }
        self.finish_decision(now, effects)
    }

    /// A staged write is still unsent. Expire a timed drive or halt STOP here,
    /// without fabricating a transport failure or poisoning a healthy stream.
    fn expire_unwritten_motion_into(
        &mut self,
        request: RequestId,
        transmission: TransmissionId,
        now: Instant,
        drive_disarmed: bool,
        sink: &mut Vec<Effect>,
    ) -> bool {
        let expired =
            self.expire_unwritten_motion_inner(request, transmission, now, drive_disarmed, sink);
        self.debug_assert_invariants();
        expired
    }

    fn expire_unwritten_motion_inner(
        &mut self,
        request: RequestId,
        transmission: TransmissionId,
        now: Instant,
        drive_disarmed: bool,
        sink: &mut Vec<Effect>,
    ) -> bool {
        let Some(owner) = self.transmission_owner(request, transmission) else {
            sink.push(Effect::Ignored(IgnoreReason::StaleTransmission));
            return true;
        };
        if owner.write.kind() != CorrelationKind::Request {
            return false;
        }
        let Some(entry) = self.entries.get(&owner.request) else {
            sink.push(Effect::Ignored(IgnoreReason::StaleTransmission));
            return true;
        };
        if !drive_disarmed
            && entry
                .request
                .context()
                .dispatch_deadline
                .is_none_or(|deadline| now < deadline)
        {
            return false;
        }
        let error = terminal_timeout(entry, AttemptEvidence::Unwritten);
        let mut effects = Decision::new(sink);
        self.finish_observed(
            owner.request,
            error,
            AttemptEvidence::Unwritten,
            now,
            &mut effects,
        );
        // A STOP that never left may decide a dispute naming it.
        self.apply_retro(now, &mut effects);
        self.finish_decision(now, effects);
        true
    }

    fn motion_superseded(&self, request: &RuntimeRequest) -> Option<crate::AffectedAxes> {
        let context = request.context();
        let motion = context.motion.filter(|_| !request.is_stop())?;
        let fenced = self.targets[context.target]
            .motion_fences
            .into_iter()
            .zip(HALT_AXES)
            .filter_map(|(cutoff, axis)| {
                (cutoff != 0 && context.submission_order <= cutoff).then_some(axis)
            })
            .reduce(crate::AffectedAxes::union)?;
        motion.axes.intersection(fenced)
    }

    fn admit(&mut self, request: RuntimeRequest, now: Instant) -> Result<RequestId, Error> {
        if let EngineSession::Ended(end) = &self.session {
            return Err(end.cause.clone());
        }
        let context = *request.context();
        context.validate_at(now)?;
        if self.targets[context.target].pan_tilt_drive_restart_unconfirmed(&request) {
            return Err(pan_tilt_drive_restart_error(
                context.target,
                FailureStage::PreAdmission,
                Certainty::NotAccepted,
            ));
        }
        if let Some(axes) = self.motion_superseded(&request) {
            return Err(Error::MotionSuperseded {
                axes,
                context: FailureContext::new(FailureStage::PreAdmission, Certainty::NotAccepted),
            });
        }
        if let Some(shape) = request.payload_shape().filter(|_| self.mode().is_raw()) {
            let max_payload = self
                .policy
                .recv_buffer_size
                .saturating_sub(REPLY_FRAME_OVERHEAD);
            match shape {
                PayloadShape::Bytes(length) | PayloadShape::Nibbles(length)
                    if length.get() > max_payload =>
                {
                    return Err(Error::invalid_parameter(
                        "payload_shape",
                        length.to_string(),
                        format!("raw reply payload must be at most {max_payload} bytes"),
                    ));
                }
                _ => {}
            }
            let available = self
                .tracked_inquiry_shapes(context.target)
                .is_ok_and(|tracked| {
                    tracked.contains(shape)
                        || tracked.len() < MAX_RAW_INQUIRY_SHAPE_CLASSES_PER_TARGET
                });
            if !available {
                return Err(Error::inquiry_shape_capacity_exhausted(
                    context.target.individual_camera(),
                    MAX_RAW_INQUIRY_SHAPE_CLASSES_PER_TARGET,
                ));
            }
        }
        if let Some(error) = self.latched_raw_lane_error(&request, now) {
            return Err(error);
        }
        let Some(id) = self.allocate_request_id() else {
            return Err(Error::RuntimeIdentityExhausted);
        };
        if request.wire().drive_family() == Some(DriveFamily::PushAf) {
            self.targets[context.target].drive.reserve_press(id)?;
        }
        self.entries.admit(id, request, now);
        Ok(id)
    }

    fn allocate_request_id(&mut self) -> Option<RequestId> {
        self.next_request_id
            .candidate()
            .map(RequestId::from_nonzero)
    }

    fn allocate_transmission_id(&mut self) -> Option<TransmissionId> {
        self.next_transmission_id
            .candidate()
            .map(TransmissionId::from_nonzero)
    }

    fn select_dispatch(&self, now: Instant) -> Option<DispatchSelection> {
        let occupancy = Occupancy::build(&self.entries, now);
        let request = self
            .entries
            .ready_candidates()
            .find(|id| self.dispatch_eligible(*id, now, &occupancy))?;
        Some(DispatchSelection { request })
    }

    fn dispatch_one(&mut self, now: Instant, effects: &mut Decision) {
        if !matches!(self.session, EngineSession::Running) {
            return;
        }
        if let Some(selected) = self.select_dispatch(now) {
            self.dispatch_selected(selected, now, effects);
        }
    }

    /// Stages eligible cancellations before ordinary work, in request-ID
    /// order. With command spacing, the first write's result determines
    /// when the next cancellation can send.
    fn drain_pending_cancellations(&mut self, now: Instant, effects: &mut Decision) {
        if self.draining_drives || !matches!(self.session, EngineSession::Running) {
            return;
        }
        loop {
            let pending = self
                .entries
                .iter()
                .filter_map(|(id, entry)| {
                    let pending = entry.lifecycle().pending_cancellation()?;
                    if self.cancellation_send_at(entry) > now {
                        return None;
                    }
                    Some((*id, pending))
                })
                .min_by_key(|(id, _)| *id);
            let Some((id, pending)) = pending else {
                return;
            };
            self.emit_cancel(id, pending, now, effects);
            if !self.policy.command_spacing.is_zero() {
                return;
            }
        }
    }

    fn dispatch_selected(
        &mut self,
        selected: DispatchSelection,
        now: Instant,
        effects: &mut Decision,
    ) {
        let request = selected.request;
        if let Some(error) = self.entries.get(&request).and_then(|entry| {
            let target = entry.request.context().target;
            self.targets[target]
                .pan_tilt_drive_restart_unconfirmed(&entry.request)
                .then(|| {
                    pan_tilt_drive_restart_error(
                        target,
                        FailureStage::Terminal,
                        entry.certainty(AttemptEvidence::Unwritten),
                    )
                })
        }) {
            self.finish_terminal_error(request, error, AttemptEvidence::Unwritten, now, effects);
            return;
        }
        let Some(transmission) = self.allocate_transmission_id() else {
            self.finish(request, Error::RuntimeIdentityExhausted, now, effects);
            return;
        };
        if let Some(target) = self.entries.halt_target(request) {
            let alternate = self.targets[target].drive.high_resolution_zoom();
            self.entries.select_halt_stop(request, alternate);
        }
        let Some(entry) = self.entries.get(&request) else {
            return;
        };
        let target = entry.request.context().target;
        let dispatched_socket_capacity =
            (entry.reply_family() != SendingReply::Inquiry).then(|| {
                self.targets[target]
                    .policy
                    .map_or(CommandSocketCount::ONE, |policy| policy.command_sockets)
            });
        let wire = Arc::clone(entry.request.wire());
        let owes = self.ledger_owes(entry);
        let framing = match self.policy.wire.encoder() {
            ProtocolEncoder::Raw(encoder) => encoder.plan(),
            ProtocolEncoder::Sony(encoder) => encoder.plan(
                entry.current_sequence().map_or(
                    SonyRequestSequence::AllocateFresh,
                    SonyRequestSequence::Replay,
                ),
                entry.request.sony_payload_type(),
            ),
        };
        let requires_extended_pan_tilt_speed =
            entry.request.context().requires_extended_pan_tilt_speed;
        let reply = SendingReply::new(&entry.request);
        let stream_order = match self.split().1 {
            CorrelationState::RawStream(stream) => {
                owes.map(|owes| stream.ledger.push(target, request, owes))
            }
            CorrelationState::Sequenced | CorrelationState::RawDatagram(_) => None,
        };
        let lifecycle = UnsocketedLifecycle::Sending {
            transmission,
            started_at: now,
            attempt: AttemptFacts {
                socket_capacity: dispatched_socket_capacity,
                stream_order,
            },
            reply,
        };
        self.transition(request, lifecycle, now, effects);
        effects.push(Effect::Transmit {
            transmission,
            request,
            kind: Transmission::Request {
                target,
                wire,
                framing,
                requires_extended_pan_tilt_speed,
            },
        });
    }

    /// The per-lane dispatch gate: whether protocol state, rather than
    /// pacing, keeps ready `entry` from being written. Raw holds, protocol
    /// capacity, ordered state writes, live halt STOPs, the raw command gate,
    /// the stream ledger and uncorrelated raw shapes each block. A byte-stream
    /// STOP that has waited out its [`Self::stop_wait_bound_in`] by `now`
    /// bypasses the command gates.
    /// Pacing (spacing and the inquiry cooldown) is [`Self::candidate_send_at`]'s
    /// alone.
    #[cfg(test)]
    fn dispatch_blocked(&self, id: RequestId, entry: &Entry, now: Instant) -> bool {
        let target = entry.request.context().target;
        match entry.request.lane() {
            Lane::Inquiry => {
                self.raw_hold_blocks_dispatch(entry, target)
                    || self.uncorrelated_raw_shape_blocked(entry, target, now)
                    || (self.mode().is_raw()
                        && entry.request.payload_shape().is_some_and(|shape| {
                            self.overlapping_raw_inquiry_inflight(target, shape)
                                || self.mode().ledger().inquiry_state(target, shape)
                                    != LaneState::Clear
                        }))
                    || self.mode().ledger().forbids_crossing(target)
            }
            Lane::Command => {
                let Some(policy) = self.targets[target].policy else {
                    return true;
                };
                let state_key = entry.request.applied_state_key();
                let state_conflict = self.entries.iter().any(|(other_id, other)| {
                    if other.request.context().target != target {
                        return false;
                    }
                    let Some(other_key) = other.request.applied_state_key() else {
                        return false;
                    };
                    (*other_id < id && state_key == Some(other_key))
                        || (other_key == crate::StateKey::PanTiltSpeedMode
                            && entry.request.context().requires_extended_pan_tilt_speed
                            && (*other_id < id
                                || other.prior.is_some()
                                || !other.lifecycle().is_ready()))
                });
                let context = entry.request.context();
                let halt_conflict = !entry.request.is_stop()
                    && context.motion.is_some_and(|motion| {
                        self.entries.values().any(|other| {
                            other.request.context().target == target
                                && other.writable_halt(now).is_some_and(|(axes, cutoff)| {
                                    cutoff < context.submission_order
                                        && axes.intersection(motion.axes).is_some()
                                })
                        })
                    });
                if halt_conflict {
                    return true;
                }
                !self.stop_wait_ended(entry, now)
                    && (state_conflict
                        || self.raw_hold_blocks_dispatch(entry, target)
                        || self.raw_command_gate_blocks(entry, target, now)
                        || self.command_capacity_used_by(entry, target)
                            >= policy.command_sockets.get()
                        || self.uncorrelated_raw_shape_blocked(entry, target, now))
            }
        }
    }

    fn dispatch_eligible(&self, id: RequestId, now: Instant, occupancy: &Occupancy) -> bool {
        self.entries.get(&id).is_some_and(|entry| {
            if self.draining_drives && !entry.request.is_stop() {
                return false;
            }
            let target = &self.targets[entry.request.context().target];
            target.pan_tilt_drive_restart_unconfirmed(&entry.request)
                || (!self.pan_tilt_drive_cancel_pending(entry, occupancy)
                    && self.candidate_send_at(entry) <= now
                    && !self.dispatch_blocked_in(id, entry, now, occupancy))
        })
    }

    fn pan_tilt_drive_cancel_pending(&self, entry: &Entry, occupancy: &Occupancy) -> bool {
        let context = entry.request.context();
        self.targets[context.target]
            .pan_tilt_drive_cancel_interval(context)
            .is_some()
            && occupancy.targets[context.target].pan_tilt_drive_cancel_pending
    }

    fn candidate_send_at(&self, entry: &Entry) -> Instant {
        let request_spacing = self
            .policy
            .command_spacing
            .max(entry.request.context().control.minimum_spacing);
        // Urgent controls retain command-to-command physical pacing, but an
        // inquiry does not start their safety-lane clock (#712). Ordinary work
        // keeps the established session-wide pacing floor.
        let last_spacing_write = if entry.request.is_stop() {
            self.pacing.last_command
        } else {
            self.pacing.last_request()
        };
        let mut at = last_spacing_write.map_or(entry.submitted_at, |last| {
            add_duration(last, request_spacing)
        });
        if entry.reply_family() == SendingReply::Inquiry {
            if let Some(last) = self.pacing.last_inquiry {
                at = at.max(add_duration(last, self.policy.inquiry_spacing));
            }
            if let Some(cooldown) = self.pacing.inquiry_cooldown_until {
                at = at.max(cooldown);
            }
        }
        let context = entry.request.context();
        if context.pan_tilt_drive {
            if let PanTiltDriveRestart::After(restart_at) =
                self.targets[context.target].pan_tilt_drive_restart
            {
                at = at.max(restart_at);
            }
        }
        at
    }

    /// Earliest wire time for an owner-issued cancellation.  Unlike ordinary
    /// requests, cancellation does not inherit the request's control-class
    /// spacing. A profile may additionally pace socket cancellation of drive.
    fn cancellation_send_at(&self, entry: &Entry) -> Instant {
        let shared = self.pacing.last_command.map_or(entry.submitted_at, |last| {
            add_duration(last, self.policy.command_spacing)
        });
        let context = entry.request.context();
        let drive = self.targets[context.target]
            .pan_tilt_drive_cancel_interval(context)
            .zip(entry.pan_tilt_drive_written_at)
            .map(|(interval, written)| add_duration(written, interval));
        drive.map_or(shared, |at| at.max(shared))
    }

    /// Independent per-target inquiry count for the occupancy model.
    #[cfg(test)]
    fn inquiries_inflight_for(&self, target: TargetSlot) -> usize {
        self.entries
            .values()
            .filter(|entry| {
                entry.request.context().target == target && entry.lifecycle().is_live_inquiry()
            })
            .count()
    }

    #[cfg(test)]
    fn commands_inflight(&self, target: TargetSlot) -> usize {
        let belongs = |entry: &&Entry| {
            entry.reply_family() != SendingReply::Inquiry
                && entry.request.context().target == target
                && entry.lifecycle().is_command_on_wire()
        };
        let ungrouped = self
            .entries
            .values()
            .filter(belongs)
            .filter(|entry| entry.sony_named_socket().is_none())
            .count();
        let grouped = [ViscaSocket::S1, ViscaSocket::S2]
            .into_iter()
            .filter(|socket| {
                self.entries
                    .values()
                    .filter(belongs)
                    .any(|entry| entry.sony_named_socket() == Some(*socket))
            })
            .count();
        ungrouped + grouped
    }

    /// Command sockets in use on `target`: live work, and on a datagram
    /// transport its exact socket holds. A byte stream's socket hold only
    /// identifies a late answer; if the camera is still busy there it
    /// allocates another socket or answers buffer-full, so the hold takes no
    /// capacity.
    #[cfg(test)]
    fn command_capacity_used(&self, target: TargetSlot) -> usize {
        let held = if self.mode().is_stream() {
            0
        } else {
            self.raw_socket_hold_count(target)
        };
        self.commands_inflight(target).saturating_add(held)
    }

    /// The command capacity `entry` finds used: a STOP is never held back by
    /// a socket hold (the camera allocates a free socket or answers
    /// buffer-full).
    #[cfg(test)]
    fn command_capacity_used_by(&self, entry: &Entry, target: TargetSlot) -> usize {
        if entry.request.is_stop() {
            self.commands_inflight(target)
        } else {
            self.command_capacity_used(target)
        }
    }

    /// When a STOP queued on a raw byte stream stops waiting for the rules
    /// that keep its answers decisive (#714 crossing, sibling STOPs, a
    /// dispute, socket capacity) and is written anyway: one ACK interval
    /// plus one ambiguity interval after admission, and never later than
    /// half way to its dispatch deadline. The stream ledger still binds
    /// every frame by write order, so the cost is only decisiveness: a frame
    /// it makes ambiguous binds to neither request, and the STOP may end
    /// unconfirmed (#795). The scheduler reaches dispatch only after every
    /// local write has finished.
    #[cfg(test)]
    fn stop_wait_bound(&self, entry: &Entry) -> Option<Instant> {
        self.mode()
            .stream()
            .and_then(|stream| stream.stop_wait_bound(entry))
    }

    /// Whether `entry`, a STOP on a raw byte stream, has waited out
    /// [`Self::stop_wait_bound_in`] by `now` and is written whatever else waits.
    #[cfg(test)]
    fn stop_wait_ended(&self, entry: &Entry, now: Instant) -> bool {
        self.stop_wait_bound(entry)
            .is_some_and(|bound| now >= bound)
    }

    fn raw_hold(&self, target: TargetSlot, scope: RawHoldScope) -> Option<RawHold> {
        self.mode()
            .holds()
            .get(&RawHoldKey::new(target, scope))
            .copied()
    }

    /// Whether a target terminal tombstone prevents this ready request from
    /// dispatching.
    ///
    /// A broad uncorrelatable-command tombstone blocks response-bearing work;
    /// the narrow inquiry skew blocks only another inquiry. A second `NoReply`
    /// consumes no response at all, so it can safely write and extend a broad
    /// hold.
    fn raw_inquiry_holds(
        &self,
        target: TargetSlot,
    ) -> impl Iterator<Item = (PayloadShape, RawHold)> + '_ {
        self.mode()
            .holds()
            .iter()
            .filter_map(move |(key, hold)| match key.scope {
                RawHoldScope::Inquiry(shape) if key.target == target => Some((shape, *hold)),
                _ => None,
            })
    }

    fn raw_inquiry_hold_deadline(
        &self,
        target: TargetSlot,
        shape: PayloadShape,
    ) -> Option<Instant> {
        self.raw_inquiry_holds(target)
            .filter(|(held, _)| held.overlaps(shape))
            .map(|(_, hold)| hold.until)
            .max()
    }

    /// Derives the exact reservation union at this instant. Queued inquiries
    /// reserve their declaration without excluding disjoint wire scheduling;
    /// retired requests retain it through their debt or reply-skew hold.
    fn tracked_inquiry_shapes(&self, target: TargetSlot) -> Result<InquiryShapes, Box<str>> {
        let mut shapes = InquiryShapes::default();
        let admitted = self
            .entries
            .values()
            .filter(|entry| entry.request.context().target == target)
            .filter_map(|entry| entry.request.payload_shape());
        let owed = self.mode().ledger().inquiry_shapes(target);
        let held = self.raw_inquiry_holds(target).map(|(shape, _)| shape);
        for shape in admitted.chain(owed).chain(held) {
            if !shapes.try_insert(shape) {
                return Err("raw inquiry declaration reservation exceeds its bound".into());
            }
        }
        Ok(shapes)
    }

    #[cfg(test)]
    fn overlapping_raw_inquiry_inflight(&self, target: TargetSlot, shape: PayloadShape) -> bool {
        self.entries.values().any(|entry| {
            entry.request.context().target == target
                && entry
                    .request
                    .payload_shape()
                    .is_some_and(|live| live.overlaps(shape))
                && entry.lifecycle().is_live_inquiry()
        })
    }

    #[cfg(test)]
    fn raw_hold_blocks_dispatch(&self, entry: &Entry, target: TargetSlot) -> bool {
        self.raw_hold_dispatch_deadline_for(entry, target).is_some()
    }

    #[cfg(test)]
    fn raw_hold_dispatch_deadline_for(&self, entry: &Entry, target: TargetSlot) -> Option<Instant> {
        let response_bearing = entry.reply_family() != SendingReply::NoReply;
        // A STOP is never held back by a hold (#795): a frame it makes
        // ambiguous binds to neither request.
        let stop = entry.request.is_stop();
        let all_responses = (response_bearing && !stop)
            .then(|| self.raw_hold(target, RawHoldScope::AllResponses))
            .flatten()
            .map(|hold| hold.until);
        // A late inquiry reply has only target/data correlation. It can bind
        // to a later inquiry, but it cannot be mistaken for the ACK of an
        // ordinary or urgent command (#712).
        let inquiry_unkeyed = entry
            .request
            .payload_shape()
            .and_then(|shape| self.raw_inquiry_hold_deadline(target, shape));
        let pre_ack = (entry.reply_family() != SendingReply::Inquiry
            && !self.raw_preack_hold_bypass_available(entry, target))
        .then(|| self.raw_hold(target, RawHoldScope::PreAck))
        .flatten()
        .map(|hold| hold.until);
        // Exact socket holds consume physical command capacity. If live work
        // alone still leaves room, the earliest held socket release is the
        // deterministic point at which this request can be reconsidered.
        let socket_capacity =
            if entry.reply_family() == SendingReply::Inquiry || self.mode().is_stream() || stop {
                None
            } else {
                let capacity = self.command_sockets(target).get();
                let live = self.commands_inflight(target);
                let held = self.raw_socket_hold_count(target);
                (live < capacity && live.saturating_add(held) >= capacity)
                    .then(|| self.raw_socket_hold_wake(target))
                    .flatten()
            };
        all_responses
            .into_iter()
            .chain(inquiry_unkeyed)
            .chain(pre_ack)
            .chain(socket_capacity)
            .max()
    }

    #[cfg(test)]
    fn raw_preack_hold_bypass_available(&self, entry: &Entry, target: TargetSlot) -> bool {
        entry.request.is_stop() && self.raw_unacknowledged_command_count(target) == 0
    }

    fn raw_socket_hold_count(&self, target: TargetSlot) -> usize {
        [ViscaSocket::S1, ViscaSocket::S2]
            .into_iter()
            .filter(|socket| {
                self.raw_hold(target, RawHoldScope::Socket(*socket))
                    .is_some()
            })
            .count()
    }

    /// Whether a socket hold on `target` is still within its deadline.
    fn raw_socket_hold_running(&self, target: TargetSlot, now: Instant) -> bool {
        [ViscaSocket::S1, ViscaSocket::S2]
            .into_iter()
            .any(|socket| {
                self.raw_hold(target, RawHoldScope::Socket(socket))
                    .is_some_and(|hold| hold.until > now)
            })
    }

    #[cfg(test)]
    fn raw_socket_hold_wake(&self, target: TargetSlot) -> Option<Instant> {
        [ViscaSocket::S1, ViscaSocket::S2]
            .into_iter()
            .filter_map(|socket| {
                self.raw_hold(target, RawHoldScope::Socket(socket))
                    .map(|hold| hold.until)
            })
            .min()
    }

    /// Whether a raw completion-only command can be made the target's sole
    /// response-bearing command.  Besides live commands/inquiries, a terminal
    /// tombstone is incompatible: a socketless completion from the older
    /// command would otherwise be indistinguishable from this new command's
    /// terminal frame.
    fn raw_target_hold_active(&self, target: TargetSlot) -> bool {
        self.raw_hold(target, RawHoldScope::AllResponses).is_some()
            || self.raw_inquiry_holds(target).next().is_some()
    }

    /// Raw VISCA has no request identity before the camera assigns a socket.
    /// Keep one command per target in that unacknowledged window so a later
    /// ACK can never require temporal guessing between multiple candidates.
    ///
    /// A completion-only command (issue #700) is uncorrelated for its whole
    /// lifetime — it never earns a socket — so its [`Phase::AwaitingCompletion`]
    /// is included here: while it is in flight no other command may be
    /// dispatched to the target, which is what keeps its completion (and any
    /// socketless error) attributable to it alone.
    fn raw_command_unacknowledged(&self, target: TargetSlot) -> bool {
        self.mode().is_raw()
            && self.entries.values().any(|entry| {
                entry.request.context().target == target
                    && raw_unacknowledged_command_candidate(entry)
            })
    }

    #[cfg(test)]
    fn raw_unacknowledged_command_count(&self, target: TargetSlot) -> usize {
        match &self.mode() {
            CorrelationRef::Sequenced => 0,
            CorrelationRef::RawDatagram(_) | CorrelationRef::RawStream(_) => self
                .entries
                .values()
                .filter(|entry| {
                    entry.request.context().target == target
                        && raw_unacknowledged_command_candidate(entry)
                })
                .count(),
        }
    }

    /// Whether this request may create the one audited two-candidate raw state.
    ///
    /// An urgent safety command may cross one existing positional command
    /// candidate (#714). While both are open, the exact raw ACK/error resolvers
    /// see multiple candidates and bind to neither; no temporal guess is made.
    /// A third candidate is never admitted through this exception.
    #[cfg(test)]
    fn raw_urgent_gate_bypass_available(&self, entry: &Entry, target: TargetSlot) -> bool {
        self.mode().is_raw()
            && entry.request.is_stop()
            && self.raw_unacknowledged_command_count(target) == 1
            // A disputed STOP's own answer must stay decisive, and behind a
            // `CompletionOnly` command that may still be rejected any dispute
            // must involve one STOP (#795).
            && !(self.mode().is_stream() && self.mode().ledger().forbids_crossing(target))
            // The #714 safety lane can cross only an ordinary ACK-bearing
            // positional candidate, or on a byte stream a completion-only one
            // (the ledger keeps the two apart, #795). Otherwise completion-only
            // and no-reply commands have no response identity and retain the
            // #700 exclusive target lane.
            && self.entries.values().all(|candidate| {
                candidate.request.context().target != target
                    || !raw_unacknowledged_command_candidate(candidate)
                    || (self.mode().is_stream()
                        && candidate.reply_family() == SendingReply::CompletionOnly)
                    || (matches!(candidate.reply_family(), SendingReply::Stop | SendingReply::AckThenCompletion)
                        // Sibling STOPs in one halt may dispatch after ACK,
                        // without awaiting completion. Crossing each other's
                        // pre-ACK window would destroy raw attribution.
                        && !(entry.request.context().dispatch_deadline.is_some()
                            && candidate.request.context().dispatch_deadline.is_some()
                            && entry.request.context().submission_order == candidate.request.context().submission_order))
            })
    }

    /// Whether `target`'s raw command gate keeps `entry` from dispatching. A
    /// command lane that owes an answer blocks a command whether it waits
    /// (`Window`) or has latched: a latched lane's queued work fails in the
    /// due pass, and must never be written in between. A `NoReply` command
    /// is no exception on a byte stream: its possible rejection is owed too,
    /// and could not be told from the owed answer.
    #[cfg(test)]
    fn raw_command_gate_blocks(&self, entry: &Entry, target: TargetSlot, now: Instant) -> bool {
        let owed = self.mode().ledger().lane_state(target, Lane::Command) != LaneState::Clear;
        (self.mode().is_raw() && !entry.request.is_stop() && self.raw_execution_unassigned(target))
            || (self.raw_command_unacknowledged(target)
                && !self.raw_urgent_gate_bypass_available(entry, target))
            || ((self.raw_hold(target, RawHoldScope::PreAck).is_some() || owed)
                && !self.raw_preack_hold_bypass_available(entry, target))
            || self.latched_raw_lane_error(&entry.request, now).is_some()
    }

    /// Whether an uncorrelatable raw command is still occupying `target`.
    ///
    /// `CompletionOnly` has no socket through its whole lifecycle; `NoReply`
    /// has none during its local write. Both must keep same-target work from
    /// starting: a socketless error received during either phase otherwise has
    /// two possible owners.
    #[cfg(test)]
    fn raw_uncorrelated_command_inflight(&self, target: TargetSlot) -> bool {
        self.mode().is_raw()
            && self.entries.values().any(|entry| {
                entry.reply_family() != SendingReply::Inquiry
                    && entry.request.context().target == target
                    && match entry.reply_family() {
                        SendingReply::NoReply => entry.lifecycle().is_sending(),
                        SendingReply::CompletionOnly => {
                            entry.lifecycle().is_sending()
                                || entry.lifecycle().is_awaiting_completion()
                        }
                        SendingReply::Inquiry
                        | SendingReply::Stop
                        | SendingReply::AckThenCompletion => false,
                    }
            })
    }

    /// Whether `entry` is barred by raw uncorrelatable-shape exclusivity
    /// (issue #700).
    ///
    /// `CompletionOnly` earns no socket, and `NoReply` has no response identity
    /// during its write. Their completion/error traffic can be attributed only
    /// while they are the sole in-flight request on the target. They may start
    /// only when no command or inquiry is live, and same-target work may not
    /// start while either occupies the target. Other commands are already
    /// stopped by [`Self::raw_command_unacknowledged`]. A `CompletionOnly`
    /// command also waits while a `NoReply` command's possible rejection is
    /// owed on a byte stream (until a later first answer settles it: no
    /// window proves it will not come), and while a socket hold's deadline
    /// runs: the held
    /// command may still complete, and a camera that omits the socket nibble
    /// would make the socketless completion ambiguous. (A byte stream keeps
    /// the hold past its deadline for late frames naming the socket; it no
    /// longer delays work.) The rule is raw-only: Sony correlates by
    /// sequence, so these shapes need no exclusivity there.
    #[cfg(test)]
    fn uncorrelated_raw_shape_blocked(
        &self,
        entry: &Entry,
        target: TargetSlot,
        now: Instant,
    ) -> bool {
        match (&self.mode(), entry.reply_family()) {
            (CorrelationRef::Sequenced, _) => false,
            (_, SendingReply::Inquiry) => self.raw_uncorrelated_command_inflight(target),
            (_, SendingReply::NoReply) => {
                self.command_capacity_used(target) > 0 || self.raw_inquiry_inflight(target)
            }
            (mode, SendingReply::CompletionOnly) => {
                self.command_capacity_used(target) > 0
                    || self.raw_inquiry_inflight(target)
                    || self.raw_target_hold_active(target)
                    || mode.ledger().owes_rejection(target)
                    || (self.raw_socket_hold_running(target, now)
                        && !matches!(mode, CorrelationRef::RawStream(stream) if stream.learning[target].completion_sockets.is_named()))
            }
            (_, SendingReply::Stop | SendingReply::AckThenCompletion) => false,
        }
    }

    fn transition(
        &mut self,
        id: RequestId,
        to: impl Into<EntryChange>,
        _now: Instant,
        effects: &mut Decision,
    ) {
        if let Some(changed) = self.entries.transition(id, to.into()) {
            effects.push(Effect::Transition {
                id,
                from: changed.from,
                to: changed.to,
            });
        }
    }

    /// A write receipt is owned by the named entry's active sending phase.
    /// Transmission identities never repeat, so a retired phase cannot accept
    /// a late receipt and needs no second ownership map.
    fn transmission_owner(
        &self,
        request: RequestId,
        transmission: TransmissionId,
    ) -> Option<TransmissionOwner> {
        Some(TransmissionOwner {
            request,
            write: self.entries.get(&request)?.active_write(transmission)?,
        })
    }

    fn transmission_finished(
        &mut self,
        request: RequestId,
        transmission: TransmissionId,
        result: WriteOutcome,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(owner) = self.transmission_owner(request, transmission) else {
            let reason = if self
                .entries
                .active_entries()
                .any(|(id, _)| self.transmission_owner(*id, transmission).is_some())
            {
                IgnoreReason::IncompatibleTransmissionResult
            } else {
                IgnoreReason::StaleTransmission
            };
            effects.push(Effect::Ignored(reason));
            return;
        };
        // Even a failed or late I/O attempt may have put bytes on the wire.
        if !matches!(&result, WriteOutcome::NotSent(_)) {
            let lane = match owner.write {
                ActiveWrite::Request {
                    reply: SendingReply::Inquiry,
                    ..
                } => Lane::Inquiry,
                ActiveWrite::Request { .. } | ActiveWrite::Cancellation(_) => Lane::Command,
            };
            self.pacing.record(lane, now);
            if lane == Lane::Command
                && self.is_sony_datagram()
                && matches!(owner.write, ActiveWrite::Request { .. })
            {
                self.entries.sony_command_written(request, transmission);
            }
            if matches!(owner.write, ActiveWrite::Request { .. }) {
                let drive = self.entries.get(&request).and_then(|entry| {
                    let family = entry.request.wire().drive_family()?;
                    let write = DriveWrite::new(transmission, family);
                    Some((entry.request.context().target, write))
                });
                if let Some((target, write)) = drive {
                    self.targets[target].drive.record(request, write);
                }
            }
        }
        match result {
            WriteOutcome::NotSent(error) => self.transmission_not_sent(owner, error, now, effects),
            // Failure means bytes may have left. Its certainty and correlation
            // treatment cannot depend on when the write result is delivered.
            WriteOutcome::Failed(error) => self.failed_transmission(owner, error, now, effects),
            WriteOutcome::Sent(meta) => {
                if !self.write_result_after_total_budget(owner, now, effects) {
                    self.successful_transmission(owner, meta, now, effects);
                }
            }
        }
    }

    fn transmission_not_sent(
        &mut self,
        owner: TransmissionOwner,
        source: Error,
        now: Instant,
        effects: &mut Decision,
    ) {
        if let ActiveWrite::Cancellation(write) = owner.write {
            self.failed_cancellation_transmission(owner.request, write, source, now, effects);
            return;
        }
        let Some(entry) = self.entries.get(&owner.request) else {
            return;
        };
        let error =
            Error::transmission_not_sent(source, entry.certainty(AttemptEvidence::Unwritten));
        let ending = entry.attempt_end(self.mode(), AttemptEvidence::Unwritten, None);
        self.end_attempt(
            owner.request,
            ending,
            Some(error),
            AttemptEvidence::Unwritten,
            now,
            effects,
        );
    }

    /// Applies the admission-to-terminal budget before an active request write
    /// result may mutate protocol state.
    ///
    /// An input sampled exactly at the deadline remains input-first, but a
    /// result sampled strictly later is outside the request's total budget.
    /// Once a successful result is late, a raw command write can no longer
    /// prove whether the camera observed the frame, while a Sony write must
    /// not register a sequence. Failed writes always use the same evidence-led
    /// [`Self::failed_transmission`] path, independent of this budget.
    /// Cancellation writes deliberately
    /// bypass this guard because their ambiguity window, rather than the
    /// request retry budget, owns the active cancellation lifecycle.
    ///
    /// Keeping this at the engine's one transmission-result ingress also makes
    /// an [`EngineTurn::InputOnly`] write-result turn obey the same boundary
    /// as an ordinary [`Self::handle_into`] turn.
    fn write_result_after_total_budget(
        &mut self,
        owner: TransmissionOwner,
        now: Instant,
        effects: &mut Decision,
    ) -> bool {
        let Some(entry) = self.entries.get(&owner.request) else {
            return false;
        };
        if owner.write.kind() != CorrelationKind::Request
            || entry
                .retry_budget_deadline()
                .is_none_or(|deadline| deadline >= now)
        {
            return false;
        }
        let ending = entry.attempt_end(self.mode(), AttemptEvidence::Written, None);
        self.mark_stream_answer_written(owner.request, false);
        self.end_attempt(
            owner.request,
            ending,
            None,
            AttemptEvidence::Written,
            now,
            effects,
        );
        true
    }

    fn successful_transmission(
        &mut self,
        owner: TransmissionOwner,
        meta: TransmissionMeta,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(context) = self
            .entries
            .get(&owner.request)
            .map(|entry| *entry.request.context())
        else {
            return;
        };
        let drive_cancellation =
            self.targets[context.target].pan_tilt_drive_cancel_interval(&context);
        let kind = owner.write.kind();
        self.entries.transition(
            owner.request,
            EntryChange::Written {
                receipt: meta,
                kind,
                pan_tilt_drive_written_at: (kind == CorrelationKind::Request
                    && drive_cancellation.is_some())
                .then_some(now),
            },
        );
        self.mark_stream_answer_written(
            owner.request,
            owner.write.kind() == CorrelationKind::Cancellation,
        );
        match owner.write {
            ActiveWrite::Request { attempt, reply, .. } => {
                let timeout = context.timeout;
                match reply {
                    SendingReply::Inquiry => {
                        self.transition(
                            owner.request,
                            UnsocketedLifecycle::AwaitingReply {
                                sent_at: now,
                                deadline: add_duration(now, timeout.inquiry.get()),
                                attempt,
                            },
                            now,
                            effects,
                        );
                    }
                    SendingReply::Stop | SendingReply::AckThenCompletion => {
                        self.transition(
                            owner.request,
                            UnsocketedLifecycle::AwaitingAck {
                                sent_at: now,
                                deadline: add_duration(now, timeout.ack.get()),
                                attempt,
                                cancellation: None,
                            },
                            now,
                            effects,
                        );
                    }
                    SendingReply::CompletionOnly => {
                        self.transition(
                            owner.request,
                            UnsocketedLifecycle::AwaitingCompletion {
                                sent_at: now,
                                deadline: add_duration(now, timeout.completion.get()),
                                attempt,
                            },
                            now,
                            effects,
                        );
                    }
                    SendingReply::NoReply => {
                        self.quarantine_raw_terminal(owner.request, now);
                        self.finish_observed(
                            owner.request,
                            CommandOutcome::Written,
                            AttemptEvidence::Written,
                            now,
                            effects,
                        );
                    }
                }
            }
            ActiveWrite::Cancellation(write) => {
                let observation_deadline = add_duration(now, context.timeout.cancellation.get());
                self.transition(
                    owner.request,
                    write.written(observation_deadline),
                    now,
                    effects,
                );
            }
        }
    }

    /// Applies one failed transport write.
    ///
    /// **Datagram**: exactly one request fails and the session keeps running.
    /// The write may have reached the camera. Raw commands therefore retain
    /// an inert correlation hold and finish unconfirmed (or poison under the
    /// strict opt-in); raw inquiries retain their reply-skew hold. Sony command
    /// errors retain their transport cause under an unconfirmed terminal.
    ///
    /// **Stream**: the session is poisoned. This is a deliberate, explicit
    /// policy rather than an accident. Public transport sends return
    /// `Result<(), Error>`, so a physical `WriteOutcome::Failed` cannot prove
    /// that no byte of the frame reached the wire;
    /// a partially written frame desynchronizes the camera's parser for every
    /// frame that follows, which makes the byte-stream position unknowable.
    /// Fail-one-command would therefore leave the caller believing a session
    /// that is already unusable is healthy, and [`Error::StreamPoisoned`] is
    /// the one terminal error that answers
    /// [`Error::requires_new_session`](crate::Error::requires_new_session)
    /// correctly (issue #564). Refusal before transport I/O has its own
    /// `WriteOutcome::NotSent` path and never enters this handler.
    ///
    /// The exact transport cause is never lost: it is carried in the poison
    /// source chain. The failed command is failed individually and the stream
    /// session is poisoned, because after an unconfirmed write the byte stream
    /// can no longer be trusted to be frame-aligned.
    fn failed_transmission(
        &mut self,
        owner: TransmissionOwner,
        error: Error,
        now: Instant,
        effects: &mut Decision,
    ) {
        if self.policy.transport == TransportKind::Stream {
            self.terminate_session(
                EndStatus::Poisoned,
                Error::stream_poisoned(error),
                now,
                effects,
            );
            return;
        }
        match owner.write {
            ActiveWrite::Request { .. } => {
                let Some(entry) = self.entries.get(&owner.request) else {
                    return;
                };
                let ending = entry.attempt_end(self.mode(), AttemptEvidence::Written, None);
                self.end_attempt(
                    owner.request,
                    ending,
                    Some(error),
                    AttemptEvidence::Written,
                    now,
                    effects,
                );
            }
            ActiveWrite::Cancellation(write) => {
                // A failed datagram write cannot prove the cancel stayed off wire.
                self.mark_unconfirmed_pan_tilt_cancellation(owner.request);
                self.failed_cancellation_transmission(owner.request, write, error, now, effects);
            }
        }
    }

    fn failed_cancellation_transmission(
        &mut self,
        request: RequestId,
        write: CancellationWrite,
        error: Error,
        now: Instant,
        effects: &mut Decision,
    ) {
        // Retire only the staged cancellation answer. The proof preserves the
        // acknowledged operation's original socket and completion deadline.
        self.retire_answers(request, now, effects);
        self.transition(request, write.refused(), now, effects);
        effects.push(Effect::CancellationObservation {
            id: request,
            observation: CancellationObservation::AttemptFailed(error),
        });
    }

    /// Applies one transient receive-side transport failure.
    ///
    /// The engine acts on the fault only for requests whose envelope supplies
    /// safe evidence. A sequenced Sony command
    /// still waiting for its ACK is retried under its own bounded retry policy.
    ///
    /// A raw command awaiting its ACK has no sequence key to replay, but a
    /// transient receive fault consumes nothing and cannot desynchronize raw
    /// framing (the recovery doc downgrades a fatal read to a close on exactly
    /// that fact). So by default (issue #671) the fault does **not** terminalize
    /// the in-flight raw command: it is neither retried (replay is unsafe) nor
    /// failed here, but left to ride to its own ACK deadline, where — if no ACK
    /// arrives — it quarantines per-request rather than poisoning the session.
    /// The read-side pause/escalation the owner already performs handles the
    /// transport itself. The strict opt-in mode instead poisons the whole
    /// session with [`Error::StreamPoisoned`] only when no cancellation intent
    /// is recorded. A cancellation already in flight follows its own live
    /// pre-ACK or socket-resolution deadline and poisons under strict mode only
    /// if that deadline remains unconfirmed. The classic case
    /// is a UDP `recv` returning ECONNREFUSED because an earlier datagram drew
    /// an ICMP port-unreachable.
    ///
    /// The scan is deliberately conservative: inquiries are untouched (only commands are examined),
    /// and a request with cancellation in flight is left to its ambiguity deadline, because
    /// retrying it would abandon the quarantine that owns its socket.
    fn receive_fault(&mut self, error: &Error, now: Instant, effects: &mut Decision) {
        if !matches!(self.session, EngineSession::Running) {
            effects.push(Effect::Ignored(IgnoreReason::SessionNotRunning));
            return;
        }
        let mut affected: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                if entry.reply_family() == SendingReply::Inquiry
                    || !entry.lifecycle().is_awaiting_ack()
                    || entry.lifecycle().cancellation_ambiguity().is_some()
                {
                    return None;
                }
                entry
                    .lifecycle()
                    .retry_eligibility(false)
                    .map(|retry| (*id, retry))
            })
            .collect();
        affected.sort_unstable_by_key(|(id, _)| *id);
        if self.raw_unconfirmed_poison() && !affected.is_empty() {
            self.poison_strict_unconfirmed(now, effects);
            return;
        }
        if self.mode().is_raw() {
            // Default: leave any unacknowledged raw command to its own ACK
            // deadline; never replay an unconfirmed raw command.
            return;
        }
        for (id, retry) in affected {
            self.schedule_retry(
                id,
                retry,
                now,
                RetryCause::Unconfirmed(error.clone()),
                Backoff::Uncapped,
                effects,
            );
        }
    }

    fn resolve_sequence(
        &self,
        target: TargetSlot,
        sequence: FrameSequence,
    ) -> Result<(RequestId, CorrelationKind), IgnoreReason> {
        match sequence {
            FrameSequence::Full32(value) => {
                let exact_candidates = self.entries.exact_owners(value);
                if exact_candidates.is_empty() {
                    return Err(IgnoreReason::UnmatchedSequencedFrame);
                }
                let compatible = unique_requests(
                    exact_candidates
                        .iter()
                        .copied()
                        .filter(|owner| self.owner_target(*owner) == Some(target)),
                );
                match compatible.as_slice() {
                    [owner] => Ok((owner.request, owner.kind)),
                    [] => Err(IgnoreReason::TargetIncompatibleSequence),
                    _ => Err(IgnoreReason::UnmatchedSequencedFrame),
                }
            }
            FrameSequence::MaybeTruncated(value) => {
                let unique = unique_requests(
                    self.entries
                        .lower_owners(value)
                        .iter()
                        .copied()
                        .filter(|owner| self.owner_target(*owner) == Some(target)),
                );
                match unique.as_slice() {
                    [owner] => Ok((owner.request, owner.kind)),
                    [] => Err(IgnoreReason::UnmatchedSequencedFrame),
                    _ => Err(IgnoreReason::AmbiguousLower16Sequence),
                }
            }
        }
    }

    fn owner_target(&self, owner: CorrelationOwner) -> Option<TargetSlot> {
        self.entries
            .get(&owner.request)
            .map(|entry| entry.request.context().target)
    }

    fn frame(&mut self, frame: DecodedFrame, now: Instant, effects: &mut Decision) {
        if !matches!(self.session, EngineSession::Running) {
            effects.push(Effect::Ignored(IgnoreReason::SessionNotRunning));
            return;
        }
        let unmatched = if self.raw_reply_shape_mismatch(&frame) {
            IgnoreReason::ReplyShapeMismatch
        } else {
            IgnoreReason::UnmatchedFrame
        };
        // Sony transport-control replies are observable protocol diagnostics,
        // never VISCA request-correlation evidence.
        if matches!(frame.response, DecodedResponse::SonyControl { .. }) {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        }
        // On a raw byte stream the correlation ledger is the single rule for
        // every unsequenced frame (#795). On a raw datagram transport, an
        // unsequenced terminal response cannot identify which released
        // correlation it answers: check the fixed-size tombstones before the
        // ordinary raw resolver, which could otherwise advance a successor
        // awaiting its ACK, finish a successor inquiry with stale payload, or fail/retry
        // either on a socketless error.
        let resolved = if let Some(sequence) = frame.sequence {
            match self.resolve_sequence(frame.target, sequence) {
                Ok(owner) => {
                    self.retire_stale_correlated_request(owner.0, now, effects);
                    Some(owner)
                }
                Err(reason) => {
                    effects.push(Effect::Ignored(reason));
                    return;
                }
            }
        } else {
            let (core, mode) = self.split();
            match mode {
                CorrelationState::Sequenced => {
                    effects.push(Effect::Ignored(IgnoreReason::MalformedFrame));
                    return;
                }
                CorrelationState::RawStream(stream) => {
                    let mut context = StreamContext { core, stream };
                    context.retire_stale_stream_candidates(&frame, now, effects);
                    if !matches!(context.session, EngineSession::Running) {
                        return;
                    }
                    context
                        .resolve_raw_stream(&frame, now, effects)
                        .map(|id| (id, CorrelationKind::Request))
                }
                CorrelationState::RawDatagram(holds) => {
                    let mut context = DatagramContext { core, holds };
                    if context.raw_held_response(&frame) {
                        effects.push(Effect::Ignored(unmatched));
                        return;
                    }
                    context.resolve_raw(&frame).and_then(|id| {
                        context.retire_stale_correlated_request(id, now, effects);
                        (!context.raw_held_response(&frame))
                            .then_some((id, CorrelationKind::Request))
                    })
                }
            }
        };
        self.apply_retro(now, effects);
        if !matches!(self.session, EngineSession::Running) {
            return;
        }
        let Some((id, correlation_kind)) = resolved else {
            effects.push(Effect::Ignored(unmatched));
            return;
        };
        let Some(entry) = self
            .entries
            .get(&id)
            .filter(|entry| entry.request.context().target == frame.target)
        else {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        };
        if correlation_kind == CorrelationKind::Cancellation {
            self.sony_cancel_response(id, entry.lifecycle(), frame.response, now, effects);
            return;
        }
        match frame.response {
            DecodedResponse::Ack { socket } => self.ack(id, socket, now, effects),
            DecodedResponse::Completion { socket } => self.completion(id, socket, now, effects),
            DecodedResponse::InquiryReply { payload } => {
                let reply = InquiryOutcome::Reply { payload };
                self.inquiry_reply(id, reply, now, effects);
            }
            DecodedResponse::Error { socket, code } => {
                self.camera_error(id, socket, code, now, effects);
            }
            DecodedResponse::SonyControl { .. }
            | DecodedResponse::NetworkChange
            | DecodedResponse::Unknown => {
                effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            }
        }
    }

    /// The cancel sequence answers only the socket-addressed cancel write.
    /// A named NoSocket releases that claim without settling the command.
    fn sony_cancel_response(
        &mut self,
        id: RequestId,
        lifecycle: Lifecycle,
        response: DecodedResponse,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Lifecycle::AwaitingCancellationResolution {
            socket: emitted,
            deadline,
            attempt,
            cancellation: ResolvingCancellation::AwaitingTerminal { observer_open, .. },
        } = lifecycle
        else {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        };
        match response {
            DecodedResponse::Error {
                socket: Some(socket),
                code: CameraErrorCode::Cancelled,
            } if socket == emitted => self.confirm_cancelled(id, now, effects),
            DecodedResponse::Error {
                socket: Some(socket),
                code: CameraErrorCode::NoSocket,
            } if socket == emitted => {
                self.mark_unconfirmed_pan_tilt_cancellation(id);
                self.transition(
                    id,
                    UnsocketedLifecycle::ExecutingDisplaced {
                        started_at: now,
                        deadline,
                        attempt,
                        observe_completion_after_cancel: observer_open,
                    },
                    now,
                    effects,
                );
            }
            _ => effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame)),
        }
    }

    /// Whether an unsequenced raw response must be ignored because a released
    /// terminal predecessor still owns the target's available correlation
    /// evidence.
    ///
    /// A `NoReply`/`CompletionOnly` hold is broad because it has no response
    /// identity at all.  An inquiry hold is intentionally narrower: inquiry
    /// data and socketless errors are unkeyed, but an exact live socket remains
    /// authoritative for a concurrently executing command.  This matters for
    /// raw two-socket cameras, where an inquiry can legitimately finish while
    /// another command is executing on S1 or S2.
    fn raw_held_response(&self, frame: &DecodedFrame) -> bool {
        let target = frame.target;
        let unassigned_terminal = match frame.response {
            DecodedResponse::Completion { .. } => true,
            DecodedResponse::Error {
                socket: Some(_),
                code,
            } => !code.answers_named_cancellation(),
            _ => false,
        };
        if unassigned_terminal
            && self
                .raw_hold(target, RawHoldScope::UnassignedExecution)
                .is_some()
        {
            return true;
        }
        // The commands behind this hold (`NoReply`, `CompletionOnly`) never
        // ACK and earn no socket, so a STOP written inside it (#795) still
        // receives its own ACK, and the completion or execution error naming
        // the socket it executes on (a rejection names a free socket).
        // Anything else stays inert: a socketless error could be either's.
        if self.raw_hold(target, RawHoldScope::AllResponses).is_some() {
            return match &frame.response {
                DecodedResponse::Completion {
                    socket: Some(socket),
                }
                | DecodedResponse::Error {
                    socket: Some(socket),
                    ..
                } => self.socket_owner(target, *socket).is_none(),
                DecodedResponse::Completion { .. }
                | DecodedResponse::InquiryReply { .. }
                | DecodedResponse::Error { .. } => true,
                _ => false,
            };
        }
        let inquiry_unkeyed = self.raw_inquiry_holds(target).next().is_some();
        let pre_ack = self.raw_hold(target, RawHoldScope::PreAck).is_some();
        let any_socket = self.raw_socket_hold_count(target) != 0;
        match &frame.response {
            // A live unique pre-ACK request was admitted before this inquiry
            // hold. Its complete ACK is still attributable; the hold prevents
            // a successor from becoming a competing candidate.
            DecodedResponse::Ack { .. } => {
                (pre_ack || inquiry_unkeyed) && self.unique_raw_command_candidate(target).is_none()
            }
            // An inquiry reply is target/data-correlated and a socketless error
            // has no command/inquiry discriminator, so both remain inert.
            DecodedResponse::InquiryReply { payload } => self
                .raw_inquiry_holds(target)
                .any(|(shape, _)| shape.admits(payload)),
            DecodedResponse::Error { socket: None, .. } => inquiry_unkeyed || pre_ack || any_socket,
            // A named terminal is safe only when the exact socket is still
            // owned. An unowned named frame must not fall through to any
            // successor inquiry while this hold is active.
            DecodedResponse::Completion {
                socket: Some(socket),
            }
            | DecodedResponse::Error {
                socket: Some(socket),
                ..
            } => {
                self.raw_hold(target, RawHoldScope::Socket(*socket))
                    .is_some()
                    || ((inquiry_unkeyed || pre_ack)
                        && self.socket_owner(target, *socket).is_none())
            }
            // Socketless completion is safe solely when an already-live socket
            // owner makes it uniquely attributable. It cannot be stale inquiry
            // data and no successor can dispatch under this hold.
            DecodedResponse::Completion { socket: None } => {
                pre_ack
                    || any_socket
                    || (inquiry_unkeyed && self.sole_socket_holder(target).is_none())
            }
            DecodedResponse::SonyControl { .. }
            | DecodedResponse::NetworkChange
            | DecodedResponse::Unknown => false,
        }
    }

    fn resolve_raw(&self, frame: &DecodedFrame) -> Option<RequestId> {
        let target = frame.target;
        match &frame.response {
            DecodedResponse::Completion { socket } if self.raw_execution_unassigned(target) => {
                if !self.raw_command_unacknowledged(target) {
                    self.sole_raw_execution_candidate(target, *socket)
                } else {
                    None
                }
            }
            DecodedResponse::Ack { .. } => self.unique_raw_command_candidate(target),
            DecodedResponse::Completion { socket } => match socket {
                // A completion-only command owns no socket, so socket ownership
                // resolves nothing for it; because it holds the target's command
                // channel alone (issue #700), a completion that resolves to no
                // socket owner falls back to it. When a socket *is* owned, that
                // ownership is authoritative and wins.
                Some(socket) => self
                    .socket_owner(target, *socket)
                    .or_else(|| self.completion_only_candidate(target)),
                // A camera that answers `90 50 FF` sends no socket nibble, so
                // the frame is attributable to the sole socket holder or, failing
                // that, the sole completion-only command on the target.
                None => self
                    .sole_socket_holder(target)
                    .or_else(|| self.completion_only_candidate(target)),
            },
            DecodedResponse::InquiryReply { payload } => self.raw_inquiry_matching(target, payload),
            DecodedResponse::Error { socket, code } => {
                if let Some(socket) = socket {
                    return self.resolve_raw_named_error(target, *socket, *code);
                }
                let inquiry_owner = self.sole_raw_inquiry(target);
                let inquiry_live = inquiry_owner.is_some() || self.raw_inquiry_inflight(target);
                if self.raw_command_unacknowledged(target) {
                    // A socketless error can identify a command only when it
                    // is the sole possible command owner and no inquiry is
                    // competing for the same frame.  In particular, never
                    // temporally attribute it to an Executing command.
                    if !inquiry_live {
                        return self.unique_raw_error_candidate(target);
                    }
                    return None;
                }
                inquiry_owner
            }
            DecodedResponse::SonyControl { .. }
            | DecodedResponse::NetworkChange
            | DecodedResponse::Unknown => None,
        }
    }

    /// Resolves a raw error that names a socket, on a datagram transport.
    ///
    /// A camera rejects a command it cannot start with `z0 6y ...`, where `y`
    /// is the socket it allocated for that command, and that socket is free
    /// in our index because the command never earned an ACK (a PTZOptics G2
    /// focus STOP in auto-focus mode names its next free rotation socket).
    /// The named socket is therefore exact evidence, in the same way an ACK
    /// naming a free socket is. An inquiry is never allocated a socket: it is
    /// answered on socket 0 (`docs/visca_reference.md` §6.2), so its error is
    /// socketless (§6.3), and a named error is never an inquiry's.
    ///
    /// - `0x04`/`0x05` answer only a cancellation packet, so they route only
    ///   to the request whose emitted cancellation targets that socket.
    /// - A socket owned by a live request routes to that owner (its execution
    ///   error), unless another command on the target is unacknowledged: its
    ///   rejection could name it too. That is the #714 ambiguity: bind to
    ///   neither, never guess by recency.
    /// - A rejection code naming a free socket with no exact-socket hold routes
    ///   to the target's unique unacknowledged ACK-bearing command.
    ///   Target-wide holds have already discarded the frame in
    ///   [`Self::raw_held_response`].
    /// - Anything else identifies no request.
    ///
    /// On a byte stream [`Self::resolve_raw_stream`] decides instead (#795).
    fn resolve_raw_named_error(
        &self,
        target: TargetSlot,
        socket: ViscaSocket,
        code: CameraErrorCode,
    ) -> Option<RequestId> {
        // A `0x04`/`0x05` naming a socket answers only the cancellation
        // packet emitted for it (H1, #795).
        if code.answers_named_cancellation() {
            return self.socket_owner(target, socket).filter(|owner| {
                self.entries
                    .get(owner)
                    .is_some_and(|entry| entry.cancel_attempted_socket() == Some(socket))
            });
        }
        if self.raw_execution_unassigned(target) {
            return if !self.raw_command_unacknowledged(target) {
                self.sole_raw_execution_candidate(target, Some(socket))
            } else {
                None
            };
        }
        if let Some(owner) = self.socket_owner(target, socket) {
            return (!self.raw_command_unacknowledged(target)).then_some(owner);
        }
        if !code.refuses_before_start()
            || self
                .raw_hold(target, RawHoldScope::Socket(socket))
                .is_some()
        {
            return None;
        }
        self.unique_raw_command_candidate(target)
    }

    fn sole_raw_inquiry(&self, target: TargetSlot) -> Option<RequestId> {
        let mut candidates = self
            .entries
            .iter()
            .filter(|(_, entry)| {
                entry.request.context().target == target
                    && entry.request.is_inquiry()
                    && entry.lifecycle().is_awaiting_reply()
            })
            .map(|(id, _)| *id);
        let candidate = candidates.next()?;
        candidates.next().is_none().then_some(candidate)
    }

    fn raw_inquiry_matching(&self, target: TargetSlot, payload: &[u8]) -> Option<RequestId> {
        let mut candidates = self
            .entries
            .iter()
            .filter(|(_, entry)| {
                entry.request.context().target == target
                    && entry
                        .request
                        .payload_shape()
                        .is_some_and(|shape| shape.admits(payload))
                    && entry.lifecycle().is_awaiting_reply()
            })
            .map(|(id, _)| *id);
        let candidate = candidates.next()?;
        // Overlap exclusion guarantees uniqueness. Retaining this closed check
        // also makes an invalid private state fail without guessing an owner.
        candidates.next().is_none().then_some(candidate)
    }

    fn raw_reply_shape_mismatch(&self, frame: &DecodedFrame) -> bool {
        let DecodedResponse::InquiryReply { payload } = &frame.response else {
            return false;
        };
        if !self.mode().is_raw() || frame.sequence.is_some() {
            return false;
        }
        let target = frame.target;
        let live = self
            .entries
            .values()
            .filter(|entry| {
                entry.request.context().target == target && entry.lifecycle().is_live_inquiry()
            })
            .filter_map(|entry| entry.request.payload_shape());
        let mut expected = false;
        for shape in live
            .chain(self.mode().ledger().inquiry_shapes(target))
            .chain(self.raw_inquiry_holds(target).map(|(shape, _)| shape))
        {
            expected = true;
            if shape.admits(payload) {
                return false;
            }
        }
        expected
    }

    /// Whether an inquiry has reached the raw wire on this target. Inquiry
    /// data has structural evidence; a socketless error has none and remains
    /// ambiguous with every outstanding inquiry and pre-ACK command.
    fn raw_inquiry_inflight(&self, target: TargetSlot) -> bool {
        self.entries.values().any(|entry| {
            entry.request.context().target == target && entry.lifecycle().is_live_inquiry()
        })
    }

    fn socket_owner(&self, target: TargetSlot, socket: ViscaSocket) -> Option<RequestId> {
        self.entries.socket_owner(target, socket)
    }

    /// The single request currently holding a command socket on `target`, if
    /// exactly one does.
    fn sole_socket_holder(&self, target: TargetSlot) -> Option<RequestId> {
        match (
            self.socket_owner(target, ViscaSocket::S1),
            self.socket_owner(target, ViscaSocket::S2),
        ) {
            (Some(id), None) | (None, Some(id)) => Some(id),
            (Some(first), Some(second)) if first == second => Some(first),
            _ => None,
        }
    }

    /// The unique raw command on `target` whose ACK-bearing reply has not been
    /// established.
    ///
    /// Raw dispatch normally admits one unacknowledged command per target.
    /// Issue #714 permits one intrinsically Urgent command to cross one open
    /// positional candidate. This resolver is the safety boundary for that
    /// explicit two-candidate state: it returns `None` and never turns
    /// admission order or recency into an ACK/error guess. `AwaitingAck` is
    /// the only phase eligible for a new socket assignment.
    fn sole_raw_candidate(
        &self,
        target: TargetSlot,
        predicate: impl Fn(&Entry) -> bool,
    ) -> Option<RequestId> {
        match self.mode() {
            CorrelationRef::Sequenced => None,
            CorrelationRef::RawDatagram(_) | CorrelationRef::RawStream(_) => {
                let mut candidates = self
                    .entries
                    .iter()
                    .filter(|(_, entry)| {
                        entry.request.context().target == target && predicate(entry)
                    })
                    .map(|(id, _)| *id);
                let first = candidates.next()?;
                candidates.next().is_none().then_some(first)
            }
        }
    }

    /// An accepted raw command without a socket remains a possible occupant
    /// of either socket. A retired command can retain the same ambiguity.
    fn raw_execution_unassigned(&self, target: TargetSlot) -> bool {
        self.raw_hold(target, RawHoldScope::UnassignedExecution)
            .is_some()
            || self.raw_live_unassigned(target)
    }

    fn raw_live_unassigned(&self, target: TargetSlot) -> bool {
        self.entries.values().any(|entry| {
            entry.request.context().target == target
                && matches!(entry.lifecycle(), Lifecycle::ExecutingUnassigned { .. })
        })
    }

    fn sole_raw_execution_candidate(
        &self,
        target: TargetSlot,
        socket: Option<ViscaSocket>,
    ) -> Option<RequestId> {
        if self
            .raw_hold(target, RawHoldScope::UnassignedExecution)
            .is_some()
        {
            return None;
        }
        self.sole_raw_candidate(target, |entry| match entry.lifecycle() {
            Lifecycle::ExecutingUnassigned { .. } => true,
            Lifecycle::Executing { socket: owned, .. }
            | Lifecycle::AwaitingCancellationResolution { socket: owned, .. } => {
                socket.is_none_or(|socket| socket == owned)
            }
            _ => false,
        })
    }

    fn unique_raw_command_candidate(&self, target: TargetSlot) -> Option<RequestId> {
        self.sole_raw_candidate(target, |entry| entry.lifecycle().is_awaiting_ack())
    }

    /// The unique completion-only raw command on `target` awaiting (or about to
    /// await) its completion, if exactly one exists (issue #700).
    ///
    /// A completion-only command owns no socket, so a completion for it cannot be
    /// resolved by [`Self::socket_owner`]/[`Self::sole_socket_holder`]. It is the
    /// sole in-flight command on its target (the dispatch gate guarantees it), so
    /// its completion is unambiguous. It fails closed if a second candidate
    /// exists; `AwaitingCompletion` itself proves the command's reply family.
    fn completion_only_candidate(&self, target: TargetSlot) -> Option<RequestId> {
        self.sole_raw_candidate(target, |entry| entry.lifecycle().is_awaiting_completion())
    }

    /// The unique raw command that may own a socketless camera error on
    /// `target`, if exactly one exists.
    ///
    /// ACK routing deliberately uses [`Self::unique_raw_command_candidate`].
    /// `NoReply` must never be an error candidate because its local-write
    /// terminal ignores every camera response. Error routing has one additional
    /// valid candidate — a completion-only command in
    /// [`Phase::AwaitingCompletion`].  Keep this extension local to errors so
    /// the ordinary ACK candidate and its exclusivity rules remain unchanged.
    /// As with the ACK candidate, a second possible owner fails closed rather
    /// than allowing temporal recency to choose one.
    fn unique_raw_error_candidate(&self, target: TargetSlot) -> Option<RequestId> {
        self.sole_raw_candidate(target, |entry| {
            entry.reply_family() != SendingReply::Inquiry
                && (entry.lifecycle().is_awaiting_ack()
                    || entry.lifecycle().is_awaiting_completion())
        })
    }

    fn command_sockets(&self, target: TargetSlot) -> CommandSocketCount {
        self.targets[target]
            .policy
            .map_or(CommandSocketCount::ONE, |policy| policy.command_sockets)
    }

    /// Claims the named socket if it has no conflicting ownership or hold.
    fn assign_socket(
        &mut self,
        target: TargetSlot,
        socket: ViscaSocket,
        id: RequestId,
    ) -> Option<SocketClaim<'_>> {
        if self
            .raw_hold(target, RawHoldScope::Socket(socket))
            .is_some()
        {
            return None;
        }
        self.entries.claim_socket(id, std::iter::once(socket))
    }

    fn is_sony_datagram(&self) -> bool {
        !self.mode().is_raw() && self.policy.transport == TransportKind::Datagram
    }

    /// Applies the camera's authoritative named socket assignment on raw
    /// transports and on sequenced streams. Sony datagrams require additional
    /// write-order evidence before a named ACK can establish succession.
    fn assign_ack_socket(
        &mut self,
        target: TargetSlot,
        socket: ViscaSocket,
        id: RequestId,
        now: Instant,
        effects: &mut Decision,
    ) -> Option<SocketClaim<'_>> {
        {
            if let Some(stale) = self
                .socket_owner(target, socket)
                .filter(|owner| *owner != id)
            {
                if self.mode().is_raw() {
                    self.terminate_unconfirmed_raw(
                        stale,
                        UnconfirmedScope::Displaced,
                        now,
                        effects,
                    );
                    if !matches!(self.session, EngineSession::Running) {
                        return None;
                    }
                } else {
                    self.displace_sony_socket(stale, now, effects);
                }
            }
            let (core, mode) = self.split();
            match mode {
                CorrelationState::RawDatagram(holds) => {
                    DatagramContext { core, holds }.quarantine_displaced_socket_hold(target, socket)
                }
                CorrelationState::RawStream(stream) => {
                    StreamContext { core, stream }.quarantine_displaced_socket_hold(target, socket)
                }
                CorrelationState::Sequenced => {}
            }
        }
        self.assign_socket(target, socket, id)
    }

    fn displace_sony_socket(&mut self, id: RequestId, now: Instant, effects: &mut Decision) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let next = match entry.lifecycle() {
            Lifecycle::Executing {
                started_at,
                deadline,
                attempt,
                ..
            } => UnsocketedLifecycle::ExecutingDisplaced {
                started_at,
                deadline,
                attempt,
                observe_completion_after_cancel: false,
            },
            Lifecycle::AwaitingCancellationResolution {
                deadline, attempt, ..
            } => UnsocketedLifecycle::ExecutingDisplaced {
                started_at: now,
                deadline,
                attempt,
                observe_completion_after_cancel: false,
            },
            _ => return,
        };
        if entry.cancellation_observation_open() {
            effects.push(Effect::CancellationObservation {
                id,
                observation: CancellationObservation::AttemptFailed(Error::CancellationUnconfirmed),
            });
        }
        self.mark_unconfirmed_pan_tilt_cancellation(id);
        self.transition(id, next, now, effects);
    }

    fn mark_unconfirmed_pan_tilt_cancellation(&mut self, id: RequestId) {
        let context = self.entries.get(&id).and_then(|entry| {
            entry
                .lifecycle()
                .awaiting_cancellation_answer()
                .then_some(*entry.request.context())
        });
        if let Some(context) = context {
            let target = &mut self.targets[context.target];
            if target.pan_tilt_drive_cancel_interval(&context).is_some() {
                target.pan_tilt_drive_restart = PanTiltDriveRestart::Unconfirmed;
            }
        }
    }

    fn ack(
        &mut self,
        id: RequestId,
        socket: Option<ViscaSocket>,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            effects.push(Effect::Ignored(IgnoreReason::UnknownRequest));
            return;
        };
        let (attempt, cancellation) = match (entry.lifecycle(), entry.previous_written_attempt()) {
            (
                Lifecycle::AwaitingAck {
                    attempt,
                    cancellation,
                    ..
                },
                _,
            ) => (attempt, cancellation),
            (Lifecycle::Ready { .. } | Lifecycle::Backoff { .. }, Some(attempt))
                if !self.mode().is_raw()
                    && matches!(
                        entry.reply_family(),
                        SendingReply::Stop | SendingReply::AckThenCompletion
                    ) =>
            {
                (attempt, None)
            }
            _ => {
                effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
                return;
            }
        };
        let context = entry.request.context();
        let target = context.target;
        if socket.is_none()
            && self.targets[target]
                .pan_tilt_drive_cancel_interval(context)
                .is_some()
        {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        }
        let deadline = add_duration(now, context.timeout.completion.get());
        let Some(socket) = socket else {
            self.accept_unassigned_ack(id, now, deadline, attempt, effects);
            return;
        };
        let next = SocketedLifecycle::Executing {
            started_at: now,
            deadline,
            attempt,
            cancellation: cancellation.map_or(
                ExecutingCancellation::None,
                ExecutingCancellation::Requested,
            ),
        };
        if self.is_sony_datagram() {
            while let Some(predecessor) = self.entries.sony_predecessor(id, target, socket) {
                self.displace_sony_socket(predecessor, now, effects);
            }
            if let Some(changed) = self.entries.accept_sony_named_ack(id, socket, next) {
                self.targets[target].drive.retire(id, true);
                effects.push(Effect::Transition {
                    id,
                    from: changed.from,
                    to: changed.to,
                });
            } else {
                // A conclusive pre-ACK rejection ended the previous attempt.
                // A contradictory ACK has no currently admissible write.
                effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            }
            return;
        }
        let Some(claim) = self.assign_ack_socket(target, socket, id, now, effects) else {
            if !matches!(self.session, EngineSession::Running) {
                return;
            }
            effects.push(Effect::Ignored(IgnoreReason::SocketConflict));
            if !self.mode().is_raw() {
                // The exact sequence still proves acceptance. A conflicting
                // local socket index cannot make that command safe to replay.
                self.finish_after_ack(
                    id,
                    Error::InvalidState {
                        reason: "accepted command has no uncontested socket".into(),
                    },
                    true,
                    now,
                    effects,
                );
            }
            return;
        };
        if let Some(changed) = claim.install(next) {
            // Once this attempt is accepted, a later cancellation or error
            // cannot establish that its continuous drive had no effect.
            self.targets[target].drive.retire(id, true);
            effects.push(Effect::Transition {
                id,
                from: changed.from,
                to: changed.to,
            });
        }
    }

    /// Records acceptance without guessing which physical socket is occupied.
    fn accept_unassigned_ack(
        &mut self,
        id: RequestId,
        now: Instant,
        deadline: Instant,
        attempt: AttemptFacts,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let target = entry.request.context().target;
        if entry.cancellation_observation_open() {
            effects.push(Effect::CancellationObservation {
                id,
                observation: CancellationObservation::AttemptFailed(Error::CancellationUnconfirmed),
            });
        }
        self.transition(
            id,
            UnsocketedLifecycle::ExecutingUnassigned {
                started_at: now,
                deadline,
                attempt,
            },
            now,
            effects,
        );
        self.targets[target].drive.retire(id, true);
    }

    fn completion(
        &mut self,
        id: RequestId,
        socket: Option<ViscaSocket>,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            effects.push(Effect::Ignored(IgnoreReason::UnknownRequest));
            return;
        };
        let accept = match entry.lifecycle() {
            Lifecycle::Executing { socket: owned, .. }
            | Lifecycle::AwaitingCancellationResolution { socket: owned, .. } => {
                socket.is_none_or(|socket| socket == owned)
            }
            Lifecycle::AwaitingAck { .. } => !self.mode().is_raw(),
            Lifecycle::Ready { .. } | Lifecycle::Backoff { .. }
                if !self.mode().is_raw()
                    && entry.reply_family() != SendingReply::Inquiry
                    && entry.previous_written_attempt().is_some() =>
            {
                true
            }
            Lifecycle::AwaitingCompletion { .. }
            | Lifecycle::ExecutingUnassigned { .. }
            | Lifecycle::ExecutingDisplaced { .. } => true,
            Lifecycle::Sending { .. }
            | Lifecycle::Ready { .. }
            | Lifecycle::Backoff { .. }
            | Lifecycle::AwaitingReply { .. } => false,
        };
        if !accept {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        }
        self.quarantine_raw_terminal(id, now);
        let keep_cancel_hold = !(self.mode().is_stream() && socket.is_some());
        self.finish_with_cancel_hold(id, CommandOutcome::Applied, keep_cancel_hold, now, effects);
    }

    /// Retains bounded raw-correlation evidence after an uncorrelatable
    /// successful command terminal.
    ///
    /// `NoReply` and `CompletionOnly` earned no response identity, so a later
    /// response-bearing command on that target must wait through the ambiguity
    /// window. Ordinary ACK-then-completion commands deliberately do not add a
    /// terminal hold: the camera may immediately reuse their released socket,
    /// and this protocol surface has no frame identity with which to distinguish
    /// a duplicate from that legitimate next response. On a byte stream a
    /// `CompletionOnly` command's single answer is accounted by the ledger,
    /// so it leaves no hold (#795).
    fn quarantine_raw_terminal(&mut self, id: RequestId, now: Instant) {
        let Some((target, ambiguity)) = self.entries.get(&id).and_then(|entry| {
            let uncorrelatable_command = match entry.reply_family() {
                SendingReply::NoReply => true,
                SendingReply::CompletionOnly => !self.mode().is_stream(),
                SendingReply::Inquiry | SendingReply::Stop | SendingReply::AckThenCompletion => {
                    false
                }
            };
            (self.mode().is_raw() && uncorrelatable_command).then_some((
                entry.request.context().target,
                entry.request.context().timeout.ambiguity.get(),
            ))
        }) else {
            return;
        };
        self.split().1.extend_hold(
            target,
            StreamScope::AllResponses,
            add_duration(now, ambiguity),
            Some(id),
        );
    }

    /// Retains the exact declaration's reply skew after an uncertain raw
    /// datagram release. A matched reply exhausts its response immediately;
    /// unrelated declarations never inherit this quarantine.
    fn quarantine_raw_inquiry_correlation(&mut self, id: RequestId, now: Instant) {
        let Some((target, shape)) = self.entries.get(&id).and_then(|entry| {
            let shape = entry.request.payload_shape()?;
            (self.mode().is_raw() && entry.lifecycle().is_live_inquiry())
                .then_some((entry.request.context().target, shape))
        }) else {
            return;
        };
        let until = add_duration(now, self.policy.raw_inquiry_release_hold);
        self.split()
            .1
            .extend_hold(target, StreamScope::Inquiry(shape), until, Some(id));
    }

    // ---------------------------------------------------------------------
    // The raw byte-stream correlation ledger (#795). See `stream_ledger`.
    // ---------------------------------------------------------------------

    /// The first answer `entry`'s write will be owed, when it is written on a
    /// raw byte stream. A `NoReply` command is owed nothing, but the camera
    /// may still reject it.
    fn ledger_owes(&self, entry: &Entry) -> Option<Owes> {
        self.mode().stream().and_then(|stream| stream.owes(entry))
    }

    /// Keeps the socket of a raw request that ends while its emitted
    /// cancellation is unanswered held, so its late `0x04`/`0x05` cannot meet
    /// a new owner of that socket, and the command's own late completion or
    /// execution error is not taken for a later command's. On a datagram
    /// transport the hold lasts through the cancellation's ambiguity deadline.
    /// On a byte stream the ledger owes the cancellation's answer. The hold
    /// lasts until that answer or other socket-naming evidence arrives. If
    /// the command itself ends with a frame naming the socket, the ledger
    /// handles the late cancellation reply without a separate hold (#1062).
    fn hold_socket_of_unanswered_cancel(&mut self, id: RequestId) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let Some((socket, until)) = entry.lifecycle().unanswered_cancellation() else {
            return;
        };
        let target = entry.request.context().target;
        self.split()
            .1
            .extend_hold(target, StreamScope::Socket(socket), until, Some(id));
    }

    /// Records that a request's (or its cancellation's) write left: from now
    /// on its first answer is owed even if the request ends first.
    fn retire_answers(&mut self, id: RequestId, now: Instant, effects: &mut Decision) {
        let (core, mode) = self.split();
        if let CorrelationState::RawStream(stream) = mode {
            StreamContext { core, stream }.retire_stream_answers(id, now, effects);
        }
    }

    fn mark_stream_answer_written(&mut self, id: RequestId, cancel: bool) {
        if let Some((target, capacity, completion_only)) = self.entries.get(&id).map(|entry| {
            (
                entry.request.context().target,
                entry.dispatched_socket_capacity(),
                !cancel && entry.reply_family() == SendingReply::CompletionOnly,
            )
        }) {
            if let CorrelationState::RawStream(stream) = self.split().1 {
                if let Some(capacity) = capacity {
                    let seen = &mut stream.learning[target].socket_capacity_seen;
                    *seen = (*seen).max(Some(capacity));
                }
                stream.ledger.mark_written(target, id, cancel);
                if completion_only {
                    stream.learning[target].terminals.write_completion_only();
                }
            }
        }
    }

    /// Retains raw inquiry correlation for an inquiry that ends unanswered
    /// after its write. On a stream its reply is owed through the ledger
    /// (`retire_stream_answers`); elsewhere the bounded reply skew applies.
    fn retain_unanswered_inquiry(&mut self, id: RequestId, now: Instant) {
        if !self.mode().is_stream() {
            self.quarantine_raw_inquiry_correlation(id, now);
        }
    }

    /// Preserve evidence even when its owner expired: retire the lifecycle
    /// first, then resolve the frame against the retained identity or debt.
    /// Equality belongs to input, and unrelated requests never advance here.
    fn retire_stale_correlated_request(
        &mut self,
        id: RequestId,
        now: Instant,
        effects: &mut Decision,
    ) {
        if !self.entries.get(&id).is_some_and(|entry| {
            [
                entry.correlated_response_deadline(),
                entry.retry_budget_deadline(),
            ]
            .into_iter()
            .flatten()
            .min()
            .is_some_and(|deadline| deadline < now)
        }) {
            return;
        }
        while let Some(due) = self
            .entries
            .get(&id)
            .and_then(|entry| entry.due(id))
            .filter(|due| due.at < now)
        {
            self.apply_due_from(due, now, DueOrigin::Frame, effects);
        }
    }

    /// Applies the frames a proven dispute assigned to their requests (their
    /// arrival preceded the frame that proved it), to each request that still
    /// awaits it.
    ///
    /// It runs where a decision can occur: after a frame resolves, after due
    /// work (a learned completion, a request ending unwritten), and after an
    /// unwritten halt STOP expires. Applying a frame never decides another
    /// dispute (the dispute it came from is already settled, and a request it
    /// ends was written), so one pass leaves nothing pending.
    fn apply_retro(&mut self, now: Instant, effects: &mut Decision) {
        let deferred = effects.take_deferred();
        for id in deferred.displaced {
            self.terminate_unconfirmed_raw(id, UnconfirmedScope::Displaced, now, effects);
            if !matches!(self.session, EngineSession::Running) {
                return;
            }
        }
        for retro in deferred.retro {
            let awaiting = self
                .entries
                .get(&retro.request)
                .is_some_and(|entry| !entry.lifecycle().is_off_wire());
            if !awaiting {
                continue;
            }
            match retro.evidence {
                Evidence::Ack(socket) => self.ack(retro.request, socket, now, effects),
                Evidence::Error(code) => {
                    self.camera_error(retro.request, None, code, now, effects);
                }
                Evidence::Named(NamedFrame::Completion(socket)) => {
                    self.completion(retro.request, Some(socket), now, effects);
                }
                Evidence::Named(NamedFrame::Error(socket, code)) => {
                    self.camera_error(retro.request, Some(socket), code, now, effects);
                }
                Evidence::Other => {}
            }
            if !matches!(self.session, EngineSession::Running) {
                return;
            }
        }
    }

    /// The error a latched lane gives `request` instead of writing it, if its
    /// target's lane is latched for that kind of request.
    ///
    /// A latched inquiry overlap class fails overlapping inquiries and `CompletionOnly` commands,
    /// whose unkeyed completion the retained inquiry hold also filters
    /// ([`Error::InquiryCorrelationLost`]). A latched command lane fails
    /// ordinary ACK-bearing and `CompletionOnly` commands
    /// and `NoReply` commands ([`Error::CommandCorrelationLost`]). Urgent
    /// STOPs and other targets are never blocked.
    fn latched_raw_lane_error(&self, request: &RuntimeRequest, now: Instant) -> Option<Error> {
        let context = request.context();
        let target = context.target;
        let family = SendingReply::new(request);
        let completion_only = family == SendingReply::CompletionOnly;
        if request.payload_shape().is_some_and(|shape| {
            self.mode().ledger().inquiry_state(target, shape) == LaneState::Latched
        }) || (completion_only
            && self.mode().ledger().lane_state(target, Lane::Inquiry) == LaneState::Latched)
        {
            return Some(Error::inquiry_correlation_lost(target.individual_camera()));
        }
        // A `NoReply` command is refused too: the ledger owes its possible
        // rejection until write order settles it, and that could not be told
        // from the owed answer (nor, at the debt cap, be owed at all).
        let command_lane = !request.is_inquiry() && !request.is_stop();
        // A `CompletionOnly` command's socketless rejection could not be told
        // from a `NoReply` command's still owed past its window.
        let rejection_latched = completion_only && self.mode().ledger().rejection_latched(target);
        // A stream can still owe an accepted command's terminal after the
        // ambiguity window. Fail ordinary commands while that debt is
        // unresolved so their submissions do not wait indefinitely.
        let unassigned_latched = self.mode().is_stream()
            && self
                .raw_hold(target, RawHoldScope::UnassignedExecution)
                .is_some_and(|hold| hold.until <= now);
        ((command_lane
            && (unassigned_latched
                || self.mode().ledger().lane_state(target, Lane::Command) == LaneState::Latched))
            || rejection_latched)
            .then(|| Error::command_correlation_lost(target.individual_camera()))
    }

    /// Fails every queued (`Ready`/`Backoff`) request that a latched target
    /// lane blocks ([`Self::latched_raw_lane_error`]). Such a request was
    /// never written.
    fn fail_latched_raw_lanes(&mut self, now: Instant, effects: &mut Decision) {
        let failed: SmallVec<[(RequestId, Error); 4]> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.lifecycle().is_off_wire())
            .filter_map(|(id, entry)| {
                self.latched_raw_lane_error(&entry.request, now)
                    .map(|error| (*id, error))
            })
            .collect();
        for (id, error) in failed {
            self.finish(id, error, now, effects);
        }
    }

    fn inquiry_reply(
        &mut self,
        id: RequestId,
        reply: InquiryOutcome,
        now: Instant,
        effects: &mut Decision,
    ) {
        let compatible = self.entries.get(&id).is_some_and(|entry| {
            entry.reply_family() == SendingReply::Inquiry && entry.lifecycle().is_awaiting_reply()
        });
        if !compatible {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        }
        self.finish(id, reply, now, effects);
    }

    fn camera_error(
        &mut self,
        id: RequestId,
        socket: Option<ViscaSocket>,
        code: CameraErrorCode,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            effects.push(Effect::Ignored(IgnoreReason::UnknownRequest));
            return;
        };
        if let Some(socket) = socket {
            if entry
                .lifecycle()
                .socket()
                .is_some_and(|owned| owned != socket)
            {
                effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
                return;
            }
        }
        // Sony deliberately keeps the request's prior sequence owners through
        // Backoff, Ready, and Sending so late completions can still be routed
        // without guessing.  A camera error is different: applying one is a
        // state mutation (and a retryable error can spend the retry budget),
        // so it must belong to a response-bearing phase. A delayed duplicate from the attempt that
        // caused Backoff must not schedule another retry while the request is
        // waiting or being written again.
        if !camera_error_phase_compatible(entry) {
            effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
            return;
        }
        let cancellation = entry.lifecycle().cancellation_ambiguity();
        if cancellation.is_some() && code.confirms_cancellation() {
            let context = entry.request.context();
            let drive_cancellation = self.targets[context.target]
                .pan_tilt_drive_cancel_interval(context)
                .is_some();
            let raw = self.mode().is_raw();
            if drive_cancellation
                && (!raw || !entry.lifecycle().awaiting_cancellation_answer() || socket.is_none())
            {
                effects.push(Effect::Ignored(IgnoreReason::UnmatchedFrame));
                return;
            }
            if raw {
                self.confirm_cancelled(id, now, effects);
                return;
            }
        }
        // A rejection proves that a command did not start only before its ACK.
        // Once the camera has acknowledged it, the command may already be
        // moving; writing it again could perform a relative move or preset
        // twice. Any later error therefore ends the request unconfirmed
        // (#795). On the raw envelope a named-socket `0x05` while an emitted
        // cancellation awaits its answer is that cancellation's answer: the
        // camera had no command on the socket to cancel. Raw frames carry no
        // independent cancellation correlation, so a merely recorded,
        // socketless cancel intent instead leaves `0x05` as the original
        // request's retryable rejection below.
        let acknowledged = entry.lifecycle().is_accepted();
        let resolves_sony_write =
            self.is_sony_datagram() && (acknowledged || !entry.sequences.request_replayed());
        if acknowledged {
            let cancellation_answered = self.mode().is_raw()
                && code == CameraErrorCode::NoSocket
                && raw_cancellation_no_socket_response(entry);
            if resolves_sony_write {
                self.entries.sony_command_resolved(id);
            }
            let keep_cancel_hold =
                !(cancellation_answered || (self.mode().is_stream() && socket.is_some()));
            self.finish_after_ack(id, code.into_error(), keep_cancel_hold, now, effects);
            return;
        }
        let retry = code
            .retry_permission(&entry.request)
            .then(|| entry.lifecycle().retry_eligibility(true))
            .flatten();
        let error = code.into_error();
        let evidence = if code.refuses_before_start() {
            AttemptEvidence::Rejected
        } else {
            AttemptEvidence::Lifecycle
        };
        let possibly_applied = entry.certainty(evidence) == Certainty::Unconfirmed;
        if resolves_sony_write && matches!(evidence, AttemptEvidence::Rejected) {
            self.entries.sony_command_resolved(id);
        }
        // A raw inquiry error can race a late data reply. Retain the bounded
        // inquiry-only skew before a retry or terminal failure exposes another
        // inquiry to that stale frame class (#712).
        self.quarantine_raw_inquiry_correlation(id, now);
        if let Some(retry) = retry {
            if cancellation.is_some() && possibly_applied {
                self.finish_observed(id, Error::CancellationUnconfirmed, evidence, now, effects);
            } else if cancellation.is_some() {
                self.finish_observed(
                    id,
                    CommandOutcome::Cancelled,
                    AttemptEvidence::Rejected,
                    now,
                    effects,
                );
            } else {
                self.schedule_retry(
                    id,
                    retry,
                    now,
                    RetryCause::CameraRejection(error),
                    Backoff::Uncapped,
                    effects,
                );
            }
        } else {
            self.finish_terminal_error(id, error, evidence, now, effects);
        }
    }

    /// Ends an acknowledged request with the camera's error. The request may
    /// have started, so its outcome is [`Error::CommandFailedAfterAck`].
    fn finish_after_ack(
        &mut self,
        id: RequestId,
        error: Error,
        keep_cancel_hold: bool,
        now: Instant,
        effects: &mut Decision,
    ) {
        if self
            .entries
            .get(&id)
            .is_some_and(Entry::cancellation_observation_open)
        {
            self.entries.transition(id, EntryChange::CloseObserver);
            effects.push(Effect::CancellationObservation {
                id,
                observation: CancellationObservation::Concluded(CancellationConclusion::Failed(
                    error.kind(),
                )),
            });
        }
        self.finish_with_cancel_hold(
            id,
            Error::command_failed_after_ack(error),
            keep_cancel_hold,
            now,
            effects,
        );
    }

    fn confirm_cancelled(&mut self, id: RequestId, now: Instant, effects: &mut Decision) {
        if let Some(context) = self.entries.get(&id).map(|entry| *entry.request.context()) {
            let target = &mut self.targets[context.target];
            if let Some(interval) = target.pan_tilt_drive_cancel_interval(&context) {
                let restart_at = add_duration(now, interval);
                let restart = &mut target.pan_tilt_drive_restart;
                match *restart {
                    PanTiltDriveRestart::Open => *restart = PanTiltDriveRestart::After(restart_at),
                    PanTiltDriveRestart::After(previous) => {
                        *restart = PanTiltDriveRestart::After(previous.max(restart_at));
                    }
                    PanTiltDriveRestart::Unconfirmed => {}
                }
            }
        }
        self.finish_with_cancel_hold(id, CommandOutcome::Cancelled, false, now, effects);
    }

    fn cancel(
        &mut self,
        command: CommandRequestId,
        now: Instant,
        effects: &mut Decision,
    ) -> Result<(), Error> {
        let id = command.request_id();
        let Some((entry, lifecycle)) = self.entries.get(&id).and_then(|entry| {
            if entry.request.lane() != Lane::Command {
                return None;
            }
            entry
                .lifecycle()
                .command_view()
                .map(|lifecycle| (entry, lifecycle))
        }) else {
            effects.push(Effect::Ignored(IgnoreReason::UnknownRequest));
            return Ok(());
        };
        let decision = lifecycle.cancellation_decision(
            self.targets[entry.request.context().target]
                .policy
                .is_some_and(|policy| policy.cancellation == CancellationPolicy::Supported),
            add_duration(now, entry.request.context().timeout.ambiguity.get()),
        );
        match decision {
            CancellationDecision::Local => {
                effects.push(Effect::CancellationRecorded { id });
                if entry.certainty(AttemptEvidence::Unwritten) == Certainty::Unconfirmed {
                    effects.push(Effect::CancellationObservation {
                        id,
                        observation: CancellationObservation::Concluded(
                            CancellationConclusion::Failed(Error::CancellationUnconfirmed.kind()),
                        ),
                    });
                    self.finish(id, Error::CancellationUnconfirmed, now, effects);
                } else {
                    effects.push(Effect::CancellationObservation {
                        id,
                        observation: CancellationObservation::Concluded(
                            CancellationConclusion::Cancelled,
                        ),
                    });
                    self.finish(id, CommandOutcome::Cancelled, now, effects);
                }
            }
            CancellationDecision::Refused(error) => {
                effects.push(Effect::CancellationObservation {
                    id,
                    observation: CancellationObservation::AttemptFailed(error.clone()),
                });
                return Err(error);
            }
            CancellationDecision::Duplicate => {
                effects.push(Effect::Ignored(IgnoreReason::DuplicateCancellation))
            }
            CancellationDecision::Record(next) => {
                self.transition(id, next, now, effects);
                effects.push(Effect::CancellationRecorded { id });
                effects.push(Effect::CancellationObservation {
                    id,
                    observation: CancellationObservation::Recorded,
                });
            }
        }
        Ok(())
    }

    fn refuse_pending_cancellation(
        &mut self,
        id: RequestId,
        pending: PendingCancellation,
        now: Instant,
        effects: &mut Decision,
    ) {
        self.transition(id, pending.refused(now), now, effects);
        if pending.observer_open() {
            effects.push(Effect::CancellationObservation {
                id,
                observation: CancellationObservation::AttemptFailed(Error::CancellationUnconfirmed),
            });
        }
    }

    fn emit_cancel(
        &mut self,
        id: RequestId,
        pending: PendingCancellation,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        debug_assert!(self.cancellation_send_at(entry) <= now);
        let ambiguity_deadline = pending.ambiguity_deadline().max(add_duration(
            now,
            entry.request.context().timeout.ambiguity.get(),
        ));
        let target = entry.request.context().target;
        let socket = pending.socket();
        let ambiguous_raw = self.mode().is_raw() && self.raw_execution_unassigned(target);
        let ambiguous_sony = self.is_sony_datagram()
            && self.entries.sony_cancellation_authority(target, socket)
                != SonyCancellationAuthority::Proven(id);
        if ambiguous_raw || ambiguous_sony {
            self.refuse_pending_cancellation(id, pending, now, effects);
            return;
        }
        let framing = match self.policy.wire.encoder() {
            ProtocolEncoder::Raw(encoder) => encoder.plan(),
            ProtocolEncoder::Sony(encoder) => encoder.plan(
                SonyRequestSequence::AllocateFresh,
                PayloadType::ViscaCommand,
            ),
        };
        let Some(transmission) = self.allocate_transmission_id() else {
            self.finish(id, Error::RuntimeIdentityExhausted, now, effects);
            return;
        };
        self.transition(
            id,
            pending.emitted(transmission, ambiguity_deadline),
            now,
            effects,
        );
        if let CorrelationState::RawStream(stream) = self.split().1 {
            stream.ledger.push(target, id, Owes::Cancel(socket));
        }
        effects.push(Effect::Transmit {
            transmission,
            request: id,
            kind: Transmission::Cancel {
                target,
                socket,
                framing,
            },
        });
    }

    fn schedule_retry(
        &mut self,
        id: RequestId,
        retry: RetryEligibility,
        now: Instant,
        cause: RetryCause,
        backoff: Backoff,
        effects: &mut Decision,
    ) {
        let (error, evidence) = match cause {
            RetryCause::CameraRejection(error) => (error, AttemptEvidence::Rejected),
            RetryCause::Unconfirmed(error) => (error, AttemptEvidence::Written),
        };
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        // The initial reply timeout keeps the current sequence for an exact
        // replay. If that write also times out, the camera may already have
        // processed it. Spend the next attempt on a fresh read-only inquiry.
        let retire_request_sequence = matches!(evidence, AttemptEvidence::Written)
            && entry.lifecycle().is_awaiting_reply()
            && entry.request.permits_fresh_sony_sequence()
            && entry.sequences.request_replayed();
        let certainty = entry.certainty(evidence);
        if let Some(axes) = self
            .entries
            .get(&id)
            .and_then(|entry| self.motion_superseded(&entry.request))
        {
            self.finish_observed(
                id,
                Error::MotionSuperseded {
                    axes,
                    context: superseded_context(certainty),
                },
                evidence,
                now,
                effects,
            );
            return;
        }
        let Some((cancellation, policy, submitted_at, retry_count)) =
            self.entries.get(&id).map(|entry| {
                (
                    entry.lifecycle().cancellation_ambiguity().is_some(),
                    entry.request.context().retry,
                    entry.submitted_at,
                    entry.retry_count(),
                )
            })
        else {
            return;
        };
        if cancellation {
            self.finish_terminal_error(id, error, evidence, now, effects);
            return;
        }
        // Releasing a raw inquiry for a retry could let a delayed attempt-N
        // reply bind to the requeued attempt or an overlapping successor.
        // The exact declaration's skew hold is the bounded policy; it
        // intentionally cannot make unidentifiable raw traffic safe forever.
        // A stream never reaches this path on a reply timeout: its reply is
        // owed instead (`retire_stream_answers`).
        self.quarantine_raw_inquiry_correlation(id, now);
        let next_retry_count = retry_count.saturating_add(1);
        let elapsed = now.saturating_duration_since(submitted_at);
        let within_duration = policy
            .total_budget
            .is_none_or(|budget| elapsed < budget.get());
        if next_retry_count > policy.max_retries || !within_duration {
            self.finish_terminal_error(id, error, evidence, now, effects);
            return;
        }
        let delay = retry_delay(
            policy,
            next_retry_count,
            backoff,
            self.jitter.fraction(id, next_retry_count),
        );
        let ready_at = add_duration(now, delay);
        if policy
            .total_budget
            .is_some_and(|budget| ready_at >= add_duration(submitted_at, budget.get()))
        {
            self.finish_terminal_error(id, error, evidence, now, effects);
            return;
        }
        if let Some((target, possibly_applied)) = self.entries.get(&id).map(|entry| {
            (
                entry.request.context().target,
                entry.current_attempt_may_have_effect(evidence),
            )
        }) {
            self.targets[target].drive.retire(id, possibly_applied);
            self.motion_writes.end_attempt(id, possibly_applied);
        }
        self.retire_answers(id, now, effects);
        self.release_attempt_ownership(id);
        if let Some(changed) = self.entries.transition(
            id,
            EntryChange::Retry {
                ready_at,
                previous_attempt: retry.attempt(),
                retire_request_sequence,
                prior: PriorAttempts {
                    count: NonZeroU32::MIN.saturating_add(retry_count),
                    cause: error,
                    possibly_applied: certainty == Certainty::Unconfirmed,
                },
            },
        ) {
            effects.push(Effect::Transition {
                id,
                from: changed.from,
                to: changed.to,
            });
        }
        effects.push(Effect::RetryScheduled {
            id,
            attempt: next_retry_count,
            #[cfg(test)]
            ready_at,
        });
        if self.entries.get(&id).is_some_and(|entry| {
            entry.reply_family() == SendingReply::Inquiry
                && matches!(entry.retry_cause(), Some(Error::SyntaxError))
        }) {
            let cooldown = add_duration(now, self.policy.inquiry_cooldown.max(delay));
            self.pacing.inquiry_cooldown_until = Some(
                self.pacing
                    .inquiry_cooldown_until
                    .map_or(cooldown, |existing| existing.max(cooldown)),
            );
        }
        if ready_at <= now {
            self.promote_retry(id, retry.attempt(), now, effects);
        }
    }

    fn release_attempt_ownership(&mut self, id: RequestId) {
        self.entries.transition(id, EntryChange::DisplaceSocket);
    }

    fn run_due(&mut self, now: Instant, effects: &mut Decision) {
        self.debug_assert_input_boundary();
        // A frame delivered at the exact deadline is still processed before
        // this function by an input turn, so it is conservatively ignored by
        // the tombstone. Once the turn reaches due work, release every expired
        // fixed slot before dispatching a queued successor.
        let (core, mode) = self.split();
        if let CorrelationState::RawStream(stream) = mode {
            stream.release_gate = None;
            stream.ledger.latch_due(now);
            StreamContext { core, stream }.pay_learned_completions(now, effects);
        }
        self.expire_raw_holds(now);
        #[cfg(debug_assertions)]
        let iteration_bound = self.entries.len().saturating_add(1);
        #[cfg(debug_assertions)]
        let mut iterations = 0;
        while let Some(due) = self.next_due().filter(|due| due.at <= now) {
            #[cfg(debug_assertions)]
            {
                iterations += 1;
                debug_assert!(
                    iterations <= iteration_bound,
                    "due work exceeded its entry progress bound"
                );
            }
            self.apply_due(due, now, effects);
        }
        self.fail_latched_raw_lanes(now, effects);
        // Due work (a learned completion, a request ending unwritten) may
        // have decided a dispute.
        self.apply_retro(now, effects);
        if self
            .pacing
            .inquiry_cooldown_until
            .is_some_and(|deadline| deadline <= now)
        {
            self.pacing.inquiry_cooldown_until = None;
        }
    }

    fn next_due(&self) -> Option<DueWork> {
        self.entries
            .iter()
            .filter_map(|(id, entry)| entry.due(*id))
            .min_by_key(|due| due.key())
    }

    /// Whether an unconfirmable raw command must poison the whole session
    /// rather than fail on its own.
    ///
    /// True only in the strict opt-in mode on the raw envelope (issue #671).
    /// Sony correlation never needs the quarantine, so the flag is inert there
    /// even if a caller set it.
    fn raw_unconfirmed_poison(&self) -> bool {
        self.mode().is_raw() && self.policy.strict_unconfirmed_poison
    }

    /// Poisons the whole session for the strict opt-in mode (issue #671).
    ///
    /// A poisoned session is terminal, so the error it hands to every request —
    /// and to any later operation through the owner's boundary verdict — must
    /// answer [`Error::requires_new_session`](crate::Error::requires_new_session)
    /// with `true` so a caller rebuilds it. [`Error::UnsequencedCommandUnconfirmed`]
    /// is the typed cause, while the outer [`Error::StreamPoisoned`] verdict
    /// distinguishes session death from that survivable per-request outcome.
    /// Its recovery guidance covers a raw command whose completion is uncertain.
    fn poison_strict_unconfirmed(&mut self, now: Instant, effects: &mut Decision) {
        self.terminate_session(
            EndStatus::Poisoned,
            Error::stream_poisoned(Error::UnsequencedCommandUnconfirmed),
            now,
            effects,
        );
    }

    /// Retains the attempt's raw response scope without choosing its terminal
    /// error or treating a refused current write as a transport failure.
    fn quarantine_unconfirmed_raw(&mut self, id: RequestId, now: Instant) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let target = entry.request.context().target;
        // A cancelled attempt retains its complete response window and a
        // fresh ambiguity interval, even if due work was delayed. Ordinary
        // retirement (for example, a retry budget) starts its hold at `now`.
        let hold_base = if entry.lifecycle().cancellation_ambiguity().is_some() {
            now.max(entry.lifecycle().response_window_end().unwrap_or(now))
        } else {
            now
        };
        let ambiguity_deadline =
            add_duration(hold_base, entry.request.context().timeout.ambiguity.get());
        let lifecycle = entry.lifecycle();
        match self.split().1 {
            CorrelationState::RawDatagram(holds) => {
                correlation::quarantine_datagram(holds, target, id, lifecycle, ambiguity_deadline)
            }
            CorrelationState::RawStream(stream) => {
                stream.quarantine(target, id, lifecycle, ambiguity_deadline)
            }
            CorrelationState::Sequenced => {}
        }
    }

    /// Terminates one raw command whose ACK or completion can no longer be
    /// confirmed (issue #671).
    ///
    /// Strict opt-in mode poisons the whole session (the pre-fix behavior). The
    /// default fails exactly this request with
    /// [`Error::UnsequencedCommandUnconfirmed`] while holding whatever
    /// correlation it still owns — its command socket, or its place as the sole
    /// unacknowledged raw command on the target — quarantined until the
    /// ambiguity deadline. The terminal outcome is emitted immediately; the
    /// inert keyed hold, rather than a hidden still-live request phase, prevents
    /// late input from binding to a successor. The session and every unrelated
    /// request keep running.
    fn terminate_unconfirmed_raw(
        &mut self,
        id: RequestId,
        scope: UnconfirmedScope,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let target = entry.request.context().target;
        let ambiguity = entry.request.context().timeout.ambiguity.get();
        if self.raw_unconfirmed_poison() {
            self.poison_strict_unconfirmed(now, effects);
            return;
        }
        debug_assert!(!self.raw_unconfirmed_poison());
        let keep_cancel_hold = match scope {
            UnconfirmedScope::Lifecycle => {
                self.quarantine_unconfirmed_raw(id, now);
                true
            }
            UnconfirmedScope::Displaced => {
                // The camera has superseded this socket claim. Datagrams
                // retain only an unkeyed ambiguity hold; a byte stream owes
                // unanswered frames through its ledger and needs no hold.
                debug_assert!(self.mode().is_raw());
                self.release_attempt_ownership(id);
                if let CorrelationState::RawDatagram(holds) = self.split().1 {
                    holds.extend(
                        target,
                        RawHoldScope::PreAck,
                        add_duration(now, ambiguity),
                        Some(id),
                    );
                }
                false
            }
        };
        self.finish_with_cancel_hold(
            id,
            Error::UnsequencedCommandUnconfirmed,
            keep_cancel_hold,
            now,
            effects,
        );
    }

    /// Apply the single ending-attempt decision before ordinary terminal cleanup.
    fn end_attempt(
        &mut self,
        id: RequestId,
        ending: AttemptEnd,
        cause: Option<Error>,
        evidence: AttemptEvidence,
        now: Instant,
        effects: &mut Decision,
    ) {
        let retry = match ending {
            AttemptEnd::RawCommand => {
                self.terminate_unconfirmed_raw(id, UnconfirmedScope::Lifecycle, now, effects);
                return;
            }
            AttemptEnd::RawInquiry { retry } => {
                self.retain_unanswered_inquiry(id, now);
                retry
            }
            AttemptEnd::Queued => None,
            AttemptEnd::Sequenced { retry } => retry,
        };
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let cause = cause.unwrap_or_else(|| {
            entry
                .retry_cause()
                .cloned()
                .unwrap_or_else(|| terminal_timeout(entry, evidence))
        });
        // Cancellation resolution retains its own observation-stage contract;
        // ordinary request failures use the logical request's certainty.
        let error = match cause {
            Error::CancellationUnconfirmed => cause,
            cause => entry.terminal_error(cause, evidence),
        };
        // A refusal proves only this write sent nothing. An earlier possibly
        // applied raw attempt still owns its correlation after the reply.
        if matches!(evidence, AttemptEvidence::Unwritten)
            && entry.certainty(evidence) == Certainty::Unconfirmed
            && self.mode().is_raw()
        {
            self.quarantine_unconfirmed_raw(id, now);
        }

        if let Some((eligibility, backoff)) = retry {
            self.schedule_retry(
                id,
                eligibility,
                now,
                RetryCause::Unconfirmed(error),
                backoff,
                effects,
            );
        } else {
            self.finish_observed(id, error, evidence, now, effects);
        }
    }

    fn finish_cancellation_unconfirmed(
        &mut self,
        id: RequestId,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let ending = entry.attempt_end(self.mode(), AttemptEvidence::Lifecycle, None);
        self.end_attempt(
            id,
            ending,
            Some(Error::CancellationUnconfirmed),
            AttemptEvidence::Lifecycle,
            now,
            effects,
        );
    }

    fn close_cancellation_observer(&mut self, id: RequestId, effects: &mut Decision) {
        self.entries.transition(id, EntryChange::CloseObserver);
        effects.push(Effect::CancellationObservation {
            id,
            observation: CancellationObservation::AttemptFailed(Error::timeout(
                FailureStage::CancellationAttempt,
                Certainty::StillLive,
            )),
        });
    }

    fn apply_due(&mut self, due: DueWork, now: Instant, effects: &mut Decision) {
        self.apply_due_from(due, now, DueOrigin::Scheduler, effects);
    }

    fn apply_due_from(
        &mut self,
        due: DueWork,
        now: Instant,
        origin: DueOrigin,
        effects: &mut Decision,
    ) {
        let id = due.request;
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let context = *entry.request.context();
        let ending = entry.attempt_end(self.mode(), AttemptEvidence::Lifecycle, Some(due.action));
        match due.action {
            DueAction::CancellationObservation { terminal_at } => {
                self.close_cancellation_observer(id, effects);
                if terminal_at <= now {
                    self.finish_cancellation_unconfirmed(id, now, effects);
                }
            }
            DueAction::CancellationResolution {
                observation_deadline,
            } => {
                if observation_deadline.is_some_and(|deadline| deadline <= now) {
                    self.close_cancellation_observer(id, effects);
                }
                self.finish_cancellation_unconfirmed(id, now, effects);
            }
            DueAction::RetryBudget => {
                self.end_attempt(id, ending, None, AttemptEvidence::Lifecycle, now, effects);
            }
            DueAction::Ack {
                sent_at,
                deadline,
                budget_at,
                retry,
                cancellation,
            } => {
                let mark = effects.len();
                if cancellation.is_some() {
                    self.finish_cancellation_unconfirmed(id, now, effects);
                    record_deadline_expiry(id, DeadlineKind::Ack, mark, effects);
                } else if self.mode().is_stream()
                    && self.mode().ledger().awaits_dispute(context.target, id)
                    && deadline.saturating_duration_since(sent_at) <= context.timeout.ack.get()
                    && budget_at.is_none_or(|at| at > now)
                {
                    // A tracked first answer may still be proven. Buy one
                    // ambiguity interval if the clock can represent it.
                    let extended = add_duration(now, context.timeout.ambiguity.get());
                    if extended > now {
                        let waiting = UnsocketedLifecycle::AwaitingAck {
                            sent_at,
                            deadline: extended,
                            attempt: retry.attempt(),
                            cancellation: None,
                        };
                        match origin {
                            DueOrigin::Scheduler => self.transition(id, waiting, now, effects),
                            DueOrigin::Frame => {
                                // Keep the candidate live for classification.
                                // Its timer adjustment does not attribute this
                                // frame to it or change its phase.
                                self.entries.transition(id, waiting.into());
                            }
                        }
                    } else {
                        self.end_attempt(
                            id,
                            ending,
                            None,
                            AttemptEvidence::Lifecycle,
                            now,
                            effects,
                        );
                        record_deadline_expiry(id, DeadlineKind::Ack, mark, effects);
                    }
                } else {
                    let cause = terminal_timeout(entry, AttemptEvidence::Lifecycle);
                    self.end_attempt(
                        id,
                        ending,
                        Some(cause),
                        AttemptEvidence::Lifecycle,
                        now,
                        effects,
                    );
                    record_deadline_expiry(id, DeadlineKind::Ack, mark, effects);
                }
            }
            DueAction::Completion(completion) => {
                let mark = effects.len();
                match completion {
                    CompletionDeadline::Unacknowledged { .. } | CompletionDeadline::Accepted => {
                        let cause = terminal_timeout(entry, AttemptEvidence::Lifecycle);
                        self.end_attempt(
                            id,
                            ending,
                            Some(cause),
                            AttemptEvidence::Lifecycle,
                            now,
                            effects,
                        );
                        record_deadline_expiry(id, DeadlineKind::Completion, mark, effects);
                    }
                    CompletionDeadline::Cancelling {
                        original_deadline,
                        attempt,
                        cancellation,
                    } => {
                        if cancellation.ambiguity_deadline() > now {
                            self.transition(
                                id,
                                SocketedLifecycle::AwaitingCancellationResolution {
                                    deadline: original_deadline,
                                    attempt,
                                    cancellation,
                                },
                                now,
                                effects,
                            );
                        } else {
                            self.finish_cancellation_unconfirmed(id, now, effects);
                            record_deadline_expiry(id, DeadlineKind::Completion, mark, effects);
                        }
                    }
                }
            }
            DueAction::InquiryReply { .. } => {
                let mark = effects.len();
                let cause = terminal_timeout(entry, AttemptEvidence::Lifecycle);
                self.end_attempt(
                    id,
                    ending,
                    Some(cause),
                    AttemptEvidence::Lifecycle,
                    now,
                    effects,
                );
                record_deadline_expiry(id, DeadlineKind::InquiryReply, mark, effects);
            }
            DueAction::RetryReady {
                previous_attempt,
                budget_at,
            } => {
                if budget_at.is_some_and(|at| at <= now) {
                    self.end_attempt(id, ending, None, AttemptEvidence::Lifecycle, now, effects);
                } else {
                    self.promote_retry(id, previous_attempt, now, effects);
                }
            }
        }
        debug_assert!(
            self.entries
                .get(&id)
                .and_then(|entry| entry.due(id))
                .is_none_or(|next| next.at > now),
            "due action left its request due at the sampled instant"
        );
    }

    fn promote_retry(
        &mut self,
        id: RequestId,
        previous_attempt: AttemptFacts,
        now: Instant,
        effects: &mut Decision,
    ) {
        self.transition(
            id,
            UnsocketedLifecycle::Ready {
                previous_attempt: Some(previous_attempt),
            },
            now,
            effects,
        );
    }

    /// Raw correlation scopes which can be released by advancing at `now`.
    ///
    /// Byte-stream owners use this typed projection before a due pass.  It
    /// keeps an exact socket release distinct from target-only ambiguity, so a
    /// split S1 completion survives an S2 release on the same camera.  The
    /// matching [`Self::raw_prefix_disposition`] is the sole policy authority
    /// for the owner-side retained-prefix decision.
    fn raw_correlation_releases_due(&self, now: Instant) -> RawCorrelationReleaseSet {
        let mut releases = RawCorrelationReleaseSet::default();
        for (key, hold) in self.mode().holds() {
            // An owed reply latches rather than releases at its window end,
            // and a stream's socket hold waits for evidence.
            if hold.until > now || self.raw_hold_released_by_evidence(*key) {
                continue;
            }
            let release = releases.for_target_mut(key.target);
            match key.scope {
                RawHoldScope::Socket(socket) => release.release_exact_socket(socket),
                RawHoldScope::PreAck => release.release_pre_ack_unkeyed(),
                RawHoldScope::Inquiry(_) => release.release_inquiry_unkeyed(),
                RawHoldScope::AllResponses | RawHoldScope::UnassignedExecution => {
                    release.release_terminal_all();
                }
            }
        }
        for entry in self.entries.values().filter(|_| self.mode().is_raw()) {
            // Ordinary response deadlines can either extend a live cancellation
            // phase or install a new keyed hold in the due pass. Neither case
            // releases correlation before that input-first turn, so project
            // only the deadline which can actually remove this live entry.
            let Some(cancellation) = entry.lifecycle().raw_cancellation_release() else {
                continue;
            };
            if cancellation.at > now {
                continue;
            }
            let release = releases.for_target_mut(entry.request.context().target);
            match cancellation.scope {
                ReleaseScope::ExactSocket(socket) => release.release_exact_socket(socket),
                ReleaseScope::PreAckUnkeyed => release.release_pre_ack_unkeyed(),
            }
        }
        releases
    }

    /// Classifies retained raw stream bytes before the owner advances a due
    /// turn.  This is intentionally conservative: an incomplete source, ACK,
    /// socketless completion, or socketless error cannot establish ownership,
    /// so it never permits release plus successor dispatch.
    fn raw_prefix_disposition(
        &self,
        releases: RawCorrelationReleaseSet,
        evidence: RawPrefixEvidence,
    ) -> RawPrefixDisposition {
        if releases.is_empty() {
            return RawPrefixDisposition::NoRelease;
        }
        if matches!(evidence, RawPrefixEvidence::Malformed) {
            // A source byte the framer already rejected cannot gain a valid
            // owner from a later tail. Drop it immediately, using the same
            // observable malformed-frame path as a complete invalid frame.
            return RawPrefixDisposition::Discard;
        }
        let RawPrefixEvidence::Incomplete { target, kind } = evidence else {
            // Complete frames are always input-first, even exactly at a due
            // boundary. The owner feeds this into `handle` before advancing.
            return RawPrefixDisposition::Defer;
        };
        let release = releases.for_target(target);
        if release.is_empty() {
            // A retained frame for another target cannot be claimed by this
            // target's correlation release.
            return RawPrefixDisposition::ReleasePreserving;
        }
        if release.terminal_all() {
            // The broad NoReply/CompletionOnly hold makes every response shape
            // ambiguous. Retain its established conservative behavior.
            return match kind {
                RawIncompletePrefix::Noncorrelating => RawPrefixDisposition::ReleasePreserving,
                RawIncompletePrefix::SourceOnly
                | RawIncompletePrefix::Ack
                | RawIncompletePrefix::SocketlessCompletion
                | RawIncompletePrefix::SocketlessError
                | RawIncompletePrefix::NamedCompletionOrError(_) => RawPrefixDisposition::Discard,
            };
        }
        match kind {
            RawIncompletePrefix::SourceOnly
            | RawIncompletePrefix::Ack
            | RawIncompletePrefix::SocketlessCompletion
            | RawIncompletePrefix::SocketlessError => RawPrefixDisposition::Defer,
            RawIncompletePrefix::NamedCompletionOrError(socket) => {
                if release.exact_socket(socket) {
                    RawPrefixDisposition::Discard
                } else if self.socket_owner(target, socket).is_some() {
                    // An explicit still-live socket owner is authoritative,
                    // including when a different exact or unkeyed scope is
                    // released on this target.
                    RawPrefixDisposition::ReleasePreserving
                } else {
                    // A pre-ACK/inquiry hold has no named successor that could
                    // safely receive an unowned terminal frame.
                    RawPrefixDisposition::Discard
                }
            }
            RawIncompletePrefix::Noncorrelating => RawPrefixDisposition::ReleasePreserving,
        }
    }

    /// Resolves retained stream evidence against a due raw-correlation release
    /// using one engine-owned time budget (#713).
    ///
    /// An ambiguous prefix keeps the old scope alive until the returned
    /// deadline. Both owner shells map that deadline onto their native wait.
    /// Once the grace expires the orphan is discarded and recorded rather than
    /// turning a fast poll counter into a poisoned session.
    fn resolve_raw_release_gate(
        &mut self,
        now: Instant,
        evidence: Option<RawPrefixEvidence>,
    ) -> RawReleaseGateAction {
        let action = self.resolve_raw_release_gate_inner(now, evidence);
        self.debug_assert_invariants();
        action
    }

    fn resolve_raw_release_gate_inner(
        &mut self,
        now: Instant,
        evidence: Option<RawPrefixEvidence>,
    ) -> RawReleaseGateAction {
        let (core, mode) = self.split();
        match mode {
            CorrelationState::RawStream(stream) => {
                StreamContext { core, stream }.resolve_release_gate(now, evidence)
            }
            CorrelationState::Sequenced | CorrelationState::RawDatagram(_) => {
                RawReleaseGateAction::Advance
            }
        }
    }

    /// Earliest scheduler deadline, retry eligibility, pacing release, or cooldown.
    fn next_wake(&self, now: Instant) -> Option<Instant> {
        if !matches!(self.session, EngineSession::Running) {
            return None;
        }
        let occupancy = Occupancy::build(&self.entries, now);
        let mut wake = occupancy
            .due
            .map(|due| due.at)
            .into_iter()
            .chain(self.raw_hold_wake(now))
            .chain(self.mode().ledger().wake())
            .min();
        for (id, entry) in self.entries.iter() {
            if self.draining_drives && !entry.request.is_stop() {
                continue;
            }
            let candidate = if entry.lifecycle().is_ready() {
                let target = &self.targets[entry.request.context().target];
                if target.pan_tilt_drive_restart_unconfirmed(&entry.request) {
                    Some(now)
                } else if self.pan_tilt_drive_cancel_pending(entry, &occupancy) {
                    None
                } else if self.dispatch_blocked_in(*id, entry, now, &occupancy) {
                    // A protocol-blocked STOP on a byte stream is written at its bound.
                    self.stop_wait_bound_in(entry)
                        .map(|bound| bound.max(self.candidate_send_at(entry)))
                } else {
                    Some(self.candidate_send_at(entry))
                }
            } else {
                entry
                    .lifecycle()
                    .pending_cancellation_socket()
                    .map(|_| self.cancellation_send_at(entry))
            };
            if let Some(candidate) = candidate {
                wake = Some(wake.map_or(candidate, |current| current.min(candidate)));
            }
        }
        wake
    }

    /// Earliest expiry across the keyed raw quarantine table.
    fn raw_hold_wake(&self, now: Instant) -> Option<Instant> {
        // A hold released by evidence has no deadline of its own: an owed
        // reply's window wakes the owner through the ledger, and once latched
        // only input settles it.
        // A stream's socket hold still wakes the owner at its deadline, when
        // a waiting `CompletionOnly` command may start. An unassigned
        // execution wakes at its deadline to fail the command lane.
        self.mode()
            .holds()
            .iter()
            .filter(|(key, hold)| {
                !self.raw_hold_released_by_evidence(**key)
                    || (matches!(
                        key.scope,
                        RawHoldScope::Socket(_) | RawHoldScope::UnassignedExecution
                    ) && hold.until > now)
            })
            .map(|(_, hold)| hold.until)
            .min()
    }

    /// Whether `key` never expires by time: an inquiry-shape hold whose
    /// target still owes an inquiry reply, or a byte stream's `Socket` hold,
    /// whose late answer is delayed, never lost (#795).
    fn raw_hold_released_by_evidence(&self, key: RawHoldKey) -> bool {
        self.mode().released_by_evidence(key)
    }

    /// Expiry is mode-specific: stream socket and inquiry debts await evidence.
    fn expire_raw_holds(&mut self, now: Instant) {
        match self.split().1 {
            CorrelationState::Sequenced => {}
            CorrelationState::RawDatagram(holds) => holds.expire(now),
            CorrelationState::RawStream(stream) => stream.holds.expire(now, &stream.ledger),
        }
    }

    fn finish(
        &mut self,
        id: RequestId,
        outcome: impl Into<FinishOutcome>,
        now: Instant,
        effects: &mut Decision,
    ) {
        self.finish_with_cancel_hold(id, outcome, true, now, effects);
    }

    fn finish_with_cancel_hold(
        &mut self,
        id: RequestId,
        outcome: impl Into<FinishOutcome>,
        keep_cancel_hold: bool,
        now: Instant,
        effects: &mut Decision,
    ) {
        self.finish_with_evidence(
            id,
            outcome,
            keep_cancel_hold,
            AttemptEvidence::Lifecycle,
            now,
            effects,
        );
    }

    fn finish_observed(
        &mut self,
        id: RequestId,
        outcome: impl Into<FinishOutcome>,
        evidence: AttemptEvidence,
        now: Instant,
        effects: &mut Decision,
    ) {
        self.finish_with_evidence(id, outcome, true, evidence, now, effects);
    }

    fn finish_terminal_error(
        &mut self,
        id: RequestId,
        cause: Error,
        evidence: AttemptEvidence,
        now: Instant,
        effects: &mut Decision,
    ) {
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let error = entry.terminal_error(cause, evidence);
        self.finish_observed(id, error, evidence, now, effects);
    }

    fn finish_with_evidence(
        &mut self,
        id: RequestId,
        outcome: impl Into<FinishOutcome>,
        keep_cancel_hold: bool,
        evidence: AttemptEvidence,
        now: Instant,
        effects: &mut Decision,
    ) {
        let outcome = outcome.into();
        if self.is_sony_datagram()
            && matches!(
                outcome,
                FinishOutcome::Command(CommandOutcome::Applied | CommandOutcome::Cancelled)
            )
        {
            self.entries.sony_command_resolved(id);
        }
        self.retire_answers(id, now, effects);
        if keep_cancel_hold {
            self.hold_socket_of_unanswered_cancel(id);
        }
        let Some(entry) = self.entries.remove(&id) else {
            effects.push(Effect::Ignored(IgnoreReason::UnknownRequest));
            return;
        };
        let outcome = outcome.for_request(&entry.request);
        let context = entry.request.context();
        let target = context.target;
        let possible = entry.current_attempt_may_have_effect(evidence);
        self.targets[target].drive.retire(id, possible);
        self.motion_writes.end_attempt(id, possible);
        if entry.request.wire().drive_family() == Some(DriveFamily::PushAf) {
            self.targets[target]
                .drive
                .finish_press(id, entry.may_have_effect(evidence));
        } else if entry.request.is_stop()
            && matches!(outcome, RuntimeOutcome::Command(CommandOutcome::Applied))
            && context
                .motion
                .is_some_and(|motion| motion.axes == crate::AffectedAxes::FOCUS)
        {
            if let Some(sent) = self
                .motion_writes
                .latest(id)
                .map(|write| write.transmission)
            {
                self.targets[target]
                    .drive
                    .focus_stopped(sent, entry.request.wire().is_push_af_release());
            }
        }
        if self.targets[target]
            .pan_tilt_drive_cancel_interval(context)
            .is_some()
            && entry.lifecycle().awaiting_cancellation_answer()
            && !matches!(outcome, RuntimeOutcome::Command(CommandOutcome::Cancelled))
        {
            self.targets[target].pan_tilt_drive_restart = PanTiltDriveRestart::Unconfirmed;
        }
        if let Some(projection) = entry.request.applied_state() {
            let projection = if matches!(outcome, RuntimeOutcome::Command(CommandOutcome::Applied))
            {
                Some(projection)
            } else if entry.may_have_effect(evidence) {
                Some(AppliedStateProjection::invalidate(projection.key()))
            } else {
                None
            };
            if let Some(projection) = projection {
                effects.push(Effect::AppliedState {
                    effect: AppliedStateEffect {
                        request: id,
                        target,
                        projection,
                    },
                });
            }
        }
        if entry.cancellation_observation_open() {
            let observation = match &outcome {
                RuntimeOutcome::Command(CommandOutcome::Applied) => Some(
                    CancellationObservation::Concluded(CancellationConclusion::Completed),
                ),
                RuntimeOutcome::Command(CommandOutcome::Cancelled) => Some(
                    CancellationObservation::Concluded(CancellationConclusion::Cancelled),
                ),
                RuntimeOutcome::Command(CommandOutcome::Failed(error))
                | RuntimeOutcome::Inquiry(InquiryOutcome::Failed(error)) => {
                    Some(CancellationObservation::Concluded(
                        CancellationConclusion::Failed(error.kind()),
                    ))
                }
                RuntimeOutcome::Command(CommandOutcome::Written)
                | RuntimeOutcome::Inquiry(InquiryOutcome::Reply { .. }) => None,
            };
            if let Some(observation) = observation {
                effects.push(Effect::CancellationObservation { id, observation });
            }
        }
        effects.push(Effect::Terminal { id, outcome });
    }

    fn terminate_session(
        &mut self,
        status: EndStatus,
        error: Error,
        now: Instant,
        effects: &mut Decision,
    ) {
        match &self.session {
            EngineSession::Ended(_) => return,
            EngineSession::Running => {
                let end = SessionEnd {
                    status,
                    cause: error.clone(),
                };
                self.session = EngineSession::Ended(end.clone());
                effects.push(Effect::SessionEnded(end));
            }
        }
        let active: Vec<_> = self.entries.iter().map(|(id, _)| *id).collect();
        for id in active {
            self.finish(id, error.clone(), now, effects);
        }
        self.targets = PerTarget::from_fn(|target| TargetState {
            policy: self.targets[target].policy,
            ..TargetState::default()
        });
        match self.split().1 {
            CorrelationState::Sequenced => {}
            CorrelationState::RawDatagram(holds) => holds.clear(),
            CorrelationState::RawStream(stream) => {
                *stream = correlation::StreamCorrelation::new();
            }
        }
        effects.clear_deferred();
    }

    /// The declaration cap and overlap exclusion are separate facts: Ready
    /// entries reserve exact declarations, while only staged/written entries
    /// can owe a reply. Pairwise exclusion also proves every inquiry debt is a
    /// single member and charges at most one row per reserved declaration in
    /// the stream ledger's storage bound.
    fn check_inquiry_shape_invariants(&self) -> Result<(), Box<str>> {
        for target in TargetSlot::ALL.into_iter().filter(|_| self.mode().is_raw()) {
            self.tracked_inquiry_shapes(target)?;
            let mut previous = InquiryShapes::default();
            if self.mode().is_stream() {
                for (_, row) in self
                    .mode()
                    .ledger()
                    .entries()
                    .filter(|(owner, _)| *owner == target)
                {
                    let Owes::Reply(shape) = row.owes else {
                        continue;
                    };
                    if row.members != 1 || previous.iter().any(|older| older.overlaps(shape)) {
                        return Err("overlapping staged, live or owed raw stream inquiries".into());
                    }
                    if !previous.try_insert(shape) {
                        return Err("raw stream inquiry rows exceed declaration bound".into());
                    }
                }
            } else {
                for entry in self.entries.values().filter(|entry| {
                    entry.request.context().target == target && entry.lifecycle().is_live_inquiry()
                }) {
                    let Some(shape) = entry.request.payload_shape() else {
                        continue;
                    };
                    if previous.iter().any(|older| older.overlaps(shape)) {
                        return Err("overlapping staged or live raw datagram inquiries".into());
                    }
                    if !previous.try_insert(shape) {
                        return Err("raw datagram inquiries exceed declaration bound".into());
                    }
                }
            }
        }
        Ok(())
    }

    /// Audits cross-domain safety rules that construction alone cannot prove.
    fn assert_invariants(&self) -> Result<(), Box<str>> {
        self.check_inquiry_shape_invariants()?;
        if !matches!(self.session, EngineSession::Running)
            && (!self.entries.is_empty()
                || !self.mode().holds().is_empty()
                || !self.mode().ledger().is_empty())
        {
            return Err("ended session retains lifecycle or correlation work".into());
        }
        if !matches!(self.session, EngineSession::Running)
            && self.mode().stream().is_some_and(|stream| {
                stream.learning != PerTarget::default() || stream.release_gate.is_some()
            })
        {
            return Err("ended session retains stream learning or release work".into());
        }
        // The owner pools admission permits. Audit the bounds the engine
        // relies on: per-target entries and ordinary inquiry occupancy.
        let mut target_entries = PerTarget::<usize>::default();
        let mut inquiry_occupancy = PerTarget::<(usize, bool)>::default();
        for entry in self.entries.values() {
            let target = entry.request.context().target;
            target_entries[target] += 1;
            if self.targets[target].policy.is_none() {
                return Err("entry target was never registered".into());
            }
            if entry.request.is_inquiry() {
                let (in_flight, ready) = &mut inquiry_occupancy[target];
                *in_flight += usize::from(entry.lifecycle().is_live_inquiry());
                *ready |= matches!(entry.lifecycle(), Lifecycle::Ready { .. });
            }
            if !entry.lifecycle().accepts_reply(entry.reply_family()) {
                return Err("request reply class disagrees with lifecycle phase".into());
            }
            if matches!(entry.lifecycle(), Lifecycle::ExecutingDisplaced { .. })
                && (self.mode().is_raw() || entry.current_sequence().is_none())
            {
                return Err("displaced execution requires a Sony request sequence".into());
            }
            if matches!(
                entry.lifecycle(),
                Lifecycle::Ready { .. } | Lifecycle::Backoff { .. }
            ) && entry.lifecycle().previous_attempt().is_some() != entry.prior.is_some()
            {
                return Err("queued previous attempt disagrees with retry history".into());
            }
        }
        self.mode().ledger().check_disputes()?;
        for (index, state) in self.targets.iter() {
            let policy = &state.policy;
            let Some(policy) = policy else {
                continue;
            };
            let target = index;
            let (inquiries, ready) = inquiry_occupancy[target];
            if inquiries > self.policy.capacity.get()
                || (ready && inquiries == self.policy.capacity.get())
            {
                return Err("inquiry occupancy exceeds ordinary admission capacity".into());
            }
            let admissible =
                target_admission_bound(self.policy.capacity.get(), policy.control_reserve)
                    .ok_or("target admission bound overflow")?;
            if target_entries[target] > admissible {
                return Err("target entry capacity exceeded".into());
            }
            if self.mode().ledger().len(target) > stream_ledger::max_entries_per_target(admissible)
            {
                return Err("stream correlation ledger exceeds its bound".into());
            }
        }
        for (target, outstanding) in self.mode().ledger().entries() {
            if outstanding.standing != Standing::Live {
                continue;
            }
            if outstanding.members != 1 {
                return Err("live stream ledger entry with several members".into());
            }
            let awaiting = self.entries.get(&outstanding.request).is_some_and(|entry| {
                entry.request.context().target == target
                    && match outstanding.owes {
                        Owes::Ack => {
                            entry.lifecycle().is_sending() || entry.lifecycle().is_awaiting_ack()
                        }
                        Owes::Reply(_) => {
                            entry.lifecycle().is_sending() || entry.lifecycle().is_awaiting_reply()
                        }
                        Owes::Rejection => entry.lifecycle().is_sending(),
                        Owes::Completion | Owes::AcceptedCompletion => {
                            entry.lifecycle().is_sending()
                                || entry.lifecycle().is_awaiting_completion()
                        }
                        Owes::Cancel(socket) => {
                            entry.cancel_attempted_socket() == Some(socket)
                                && entry.lifecycle().awaiting_cancellation_answer()
                        }
                    }
            });
            if !awaiting {
                return Err("live stream ledger entry no longer awaits its answer".into());
            }
        }
        if self
            .mode()
            .holds()
            .keys()
            .any(|key| self.targets[key.target].policy.is_none())
        {
            return Err("raw correlation hold has an unregistered target".into());
        }
        // Issue #671 / D8: audit the raw positional-candidate rule that
        // correlation safety depends on. Raw dispatch normally keeps one
        // command per target in the window where a reply is attributed
        // positionally rather than by an owned socket. Issue #714 admits one
        // explicit safety-lane exception: at most two candidates, with at least
        // one intrinsically Urgent. The resolver then binds an ACK/error to
        // neither. Keep this audit on the same predicate as dispatch:
        // completion-only `AwaitingCompletion` is uncorrelated for its entire
        // lifetime, while exact socket holds live in the keyed quarantine table
        // rather than masquerading as active positional candidates. See
        // GitHub issue #542,
        // “Decisions from this review”, item 7, and architecture_2_0.md,
        // “Correlation before ACK is envelope-specific” and “Operational
        // invariants”.
        if self.mode().is_raw() {
            let mut unacknowledged = PerTarget::<u8>::default();
            let mut urgent = PerTarget::<u8>::default();
            let mut uncorrelatable = PerTarget::<u8>::default();
            let mut no_reply = PerTarget::<u8>::default();
            for entry in self.entries.values() {
                if !raw_unacknowledged_command_candidate(entry) {
                    continue;
                }
                let target = entry.request.context().target;
                unacknowledged[target] = unacknowledged[target].saturating_add(1);
                if entry.request.is_stop() {
                    urgent[target] = urgent[target].saturating_add(1);
                }
                if !matches!(
                    entry.reply_family(),
                    SendingReply::Stop | SendingReply::AckThenCompletion
                ) {
                    uncorrelatable[target] = uncorrelatable[target].saturating_add(1);
                }
                if entry.reply_family() == SendingReply::NoReply {
                    no_reply[target] = no_reply[target].saturating_add(1);
                }
                // On a byte stream the ledger binds every frame by write
                // order, and a STOP that waited out its bound is written
                // whatever else waits (#795): only STOPs add candidates there.
                let excess = if self.mode().is_stream() {
                    unacknowledged[target] > urgent[target].saturating_add(1)
                } else {
                    unacknowledged[target] > 2
                        || (unacknowledged[target] > 1 && urgent[target] == 0)
                };
                if excess {
                    return Err("more than one raw command is unacknowledged on a target".into());
                }
            }
            // On a byte stream urgent STOPs may be written behind a
            // `CompletionOnly` command (one, or more once they waited out
            // their bound); the ledger keeps their answers apart.
            let stream = self.mode().is_stream();
            if TargetSlot::ALL.into_iter().any(|target| {
                let crossing = stream
                    && no_reply[target] == 0
                    && uncorrelatable[target] == 1
                    && unacknowledged[target] >= 2
                    && urgent[target] == unacknowledged[target] - 1;
                uncorrelatable[target] != 0 && unacknowledged[target] != 1 && !crossing
            }) {
                return Err(
                    "uncorrelatable raw command does not own its target exclusively".into(),
                );
            }
        }
        Ok(())
    }

    /// Seeds the deterministic retry jitter for engine tests.
    #[cfg(test)]
    fn seed_jitter(&mut self, seed: u64) {
        self.jitter = Jitter { seed };
    }

    #[cfg(test)]
    fn seed_allocators(&mut self, request: u64, transmission: u64) {
        self.next_request_id = IdAllocator::seeded(request);
        self.next_transmission_id = IdAllocator::seeded(transmission);
    }
}
impl<T: EngineAccess> EngineMethods for T {}

fn add_duration(at: Instant, duration: Duration) -> Instant {
    crate::timeout::saturating_deadline(at, duration)
}

/// A raw command which has no socket identity and therefore occupies the
/// target's positional-correlation gate.
///
/// The raw dispatch gate and its invariant audit intentionally share this
/// predicate, so extending one cannot leave the other with a divergent phase
/// list.
fn raw_unacknowledged_command_candidate(entry: &Entry) -> bool {
    entry.lifecycle().is_unacknowledged_command()
}

fn terminal_timeout(entry: &Entry, evidence: AttemptEvidence) -> Error {
    Error::timeout(FailureStage::Terminal, entry.certainty(evidence))
}

/// The failure context of an admitted request a halt superseded (D21, #795).
///
/// Supersession happens only while the request is off the wire (queued, in
/// backoff, or between a failed attempt and its retry), so the request has
/// affected the camera only if an earlier written attempt may have.
const fn superseded_context(certainty: Certainty) -> FailureContext {
    FailureContext::new(FailureStage::Terminal, certainty)
}

/// Records one expired request deadline ahead of whatever the expiry produced.
///
/// `mark` is the effect-queue length captured immediately before the expiry was
/// handled, so everything from `mark` onwards is this expiry's consequence. The
/// retry decision is read back out of those effects rather than recomputed from
/// the retry policy: a policy that permits retrying this deadline still fails
/// the request when the attempt or duration budget is spent, and only the
/// emitted [`Effect::RetryScheduled`] knows which of the two happened. Reading
/// the decision from the emitted effect also keeps this correct for retry
/// reasons the engine grows later.
///
/// The effect is inserted at `mark` rather than appended so a subscriber reads
/// the cause before its consequences.
fn record_deadline_expiry(
    id: RequestId,
    deadline: DeadlineKind,
    mark: usize,
    effects: &mut Decision,
) {
    let will_retry = effects.as_slice()[mark..].iter().any(
        |effect| matches!(effect, Effect::RetryScheduled { id: retried, .. } if *retried == id),
    );
    effects.insert(
        mark,
        Effect::DeadlineExpired {
            id,
            deadline,
            will_retry,
        },
    );
}

/// Backoff exponent ceiling for a retry triggered by a lost ACK.
///
/// The ACK backoff exponent is capped at 5 (32x the initial delay), while
/// completion, inquiry, protocol-error and transport-fault retries are
/// uncapped.
///
/// The cap bounds a lost-ACK retry at `initial_backoff << 5` regardless
/// of `maximum_backoff`, so a session configured to wait a long time for a
/// command the camera has already accepted does not inherit that same wait for
/// a frame the camera never acknowledged at all.
///
/// It therefore binds only when `maximum_backoff > initial_backoff << 5`, and
/// **no shipped profile reaches that**. Preparation derives `initial_backoff`
/// 50ms and `maximum_backoff` `max(500ms, busy_timeout)`, and the largest
/// `busy_timeout` in the profile registry is 240ms, so `maximum_backoff` is
/// 500ms and already clamps every delay from exponent 4 — one below this cap,
/// which consequently never changes a shipped delay. The cap becomes reachable
/// only through an explicit `OperationalTuning::with_retry_budget` override that
/// widens the ceiling past 32x the initial backoff; it is kept for that case
/// rather than deleted as unreachable.
const ACK_BACKOFF_EXPONENT_CAP: u32 = 5;

/// Which backoff ceiling a retry is subject to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backoff {
    /// A lost ACK: the exponent stops at [`ACK_BACKOFF_EXPONENT_CAP`].
    AckCapped,
    /// Everything else: the exponent runs up to `maximum_backoff`.
    Uncapped,
}

/// Deterministic backoff jitter.
///
/// The unjittered delay is exactly `initial << (attempt - 1)` with no entropy on the path. Jitter
/// exists because the `maximum_backoff` ceiling makes retries *converge*: every command that times
/// out together against one camera saturates the same ceiling and then retries on the same instant,
/// forever, which is precisely the collision a backoff is supposed to break up.
///
/// The spread is a pure function of the seed, the request identity and the
/// attempt number, never of wall-clock time or process entropy. The engine
/// stays what it is designed to be — a total function of its inputs — so a
/// replayed input sequence still produces byte-identical effects, and
/// `assert_invariants` and the ordered `BTreeMap` traversals are untouched. A
/// test pins the exact sequence by construction, and [`seed_jitter`] moves it
/// to prove the spread is really seed-derived.
///
/// [`seed_jitter`]: ProtocolEngine::seed_jitter
#[derive(Debug, Clone, Copy)]
struct Jitter {
    seed: u64,
}

impl Jitter {
    /// Arbitrary odd constant; only its bit spread matters.
    const DEFAULT_SEED: u64 = 0x2545_F491_4F6C_DD1D;

    const fn new() -> Self {
        Self {
            seed: Self::DEFAULT_SEED,
        }
    }

    /// Returns this attempt's spread as a 32-bit fraction of one.
    ///
    /// SplitMix64's finalizer over the seed mixed with the request identity
    /// and the attempt, so two requests retrying from the same instant land on
    /// different instants and one request's successive attempts do not repeat
    /// the same offset.
    const fn fraction(self, id: RequestId, attempt: u32) -> u64 {
        let mut z = self
            .seed
            .wrapping_add(id.get().wrapping_mul(0x9E37_79B9_7F4A_7C15))
            .wrapping_add((attempt as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) >> 32
    }
}

/// Computes one attempt's backoff.
///
/// The ceiling is the exponential `initial << (attempt - 1)`, bounded by the
/// ACK exponent cap where it applies and by `maximum_backoff` always. The wait
/// is then the equal-jitter half-open band `[ceiling / 2, ceiling)`, so no
/// request ever waits longer than the unjittered exponential, the ceiling is
/// honored exactly, and concurrent requests separate.
fn retry_delay(policy: RetryPolicy, attempt: u32, backoff: Backoff, jitter: u64) -> Duration {
    if policy.initial_backoff == Duration::ZERO {
        return Duration::ZERO;
    }
    let cap = match backoff {
        Backoff::AckCapped => ACK_BACKOFF_EXPONENT_CAP,
        Backoff::Uncapped => u32::MAX,
    };
    let exponent = attempt.saturating_sub(1).min(cap).min(31);
    let multiplier = 1_u32 << exponent;
    let ceiling = policy
        .initial_backoff
        .checked_mul(multiplier)
        .unwrap_or(policy.maximum_backoff)
        .min(policy.maximum_backoff);
    let floor = ceiling / 2;
    let spread = ceiling
        .saturating_sub(floor)
        .as_nanos()
        .saturating_mul(u128::from(jitter))
        >> 32;
    floor.saturating_add(Duration::from_nanos(
        u64::try_from(spread).unwrap_or(u64::MAX),
    ))
}

fn unique_requests(
    owners: impl Iterator<Item = CorrelationOwner>,
) -> SmallVec<[CorrelationOwner; 4]> {
    let mut unique = SmallVec::new();
    for owner in owners {
        if !unique.iter().any(|existing: &CorrelationOwner| {
            existing.request == owner.request && existing.kind == owner.kind
        }) {
            unique.push(owner);
        }
    }
    unique
}

fn correlation_phase_compatible(entry: &Entry, kind: CorrelationKind) -> bool {
    match kind {
        // Sony sequences retained for replay outlive an attempt. A queued or
        // backed-off owner therefore needs evidence of an earlier attempt;
        // the ordinary response phases must also agree with the reply shape.
        CorrelationKind::Request => {
            !entry.lifecycle().is_off_wire() || entry.previous_written_attempt().is_some()
        }
        CorrelationKind::Cancellation => entry.lifecycle().awaiting_cancellation_answer(),
    }
}

/// Whether an attributed camera error may mutate the request at its current
/// phase.
///
/// Sequence correlation intentionally outlives one attempt so a late reply
/// can be identified without falling back to an unrelated request. Errors
/// cannot use that broad routing window: retryable errors mutate retry state,
/// and all errors otherwise produce a terminal result. Keep those mutations
/// limited to phases that are actually waiting for the correlated protocol
/// response.
fn camera_error_phase_compatible(entry: &Entry) -> bool {
    matches!(
        entry.lifecycle(),
        Lifecycle::AwaitingReply { .. }
            | Lifecycle::AwaitingAck { .. }
            | Lifecycle::AwaitingCompletion { .. }
            | Lifecycle::Executing { .. }
            | Lifecycle::ExecutingUnassigned { .. }
            | Lifecycle::ExecutingDisplaced { .. }
            | Lifecycle::AwaitingCancellationResolution { .. }
    )
}

/// Whether a raw request-correlated `0x05` is the failed terminal response to
/// an emitted cancellation packet rather than a rejection of the original
/// command.
///
/// Raw VISCA does not distinguish those messages in its response correlation.
/// A cancellation is only actually in that response window after its write was
/// emitted (`Sending`) or accepted for terminal observation
/// (`AwaitingTerminal`), and both states must retain the socket the packet
/// targeted. `Requested` has only intent, while `ObservationFailed` has already
/// resolved the cancellation write failure, so neither may steal the original
/// command's retryable `0x05` classification.
fn raw_cancellation_no_socket_response(entry: &Entry) -> bool {
    entry.lifecycle().awaiting_cancellation_answer()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod cancellation_regression_tests {
    use std::{sync::Arc, time::Duration};

    use super::{tests::deadline_expiries, *};

    fn camera() -> TargetSlot {
        TargetSlot::ALL[0]
    }

    fn policy(envelope: EnvelopeKind, command_spacing: Duration) -> ProtocolPolicy {
        ProtocolPolicy {
            wire: WireProtocol::new(envelope, crate::transport::AddressingMode::Ip),
            command_spacing,
            inquiry_cooldown: Duration::ZERO,
            ..ProtocolPolicy::test_default()
        }
    }

    fn context() -> RequestContext {
        RequestContext {
            requires_extended_pan_tilt_speed: false,
            pan_tilt_drive: false,
            motion: None,
            submission_order: 0,
            dispatch_deadline: None,
            target: camera(),
            timeout: TimeoutPolicy::new(
                NonZeroDuration::new(Duration::from_secs(1)).expect("positive fixture"),
                NonZeroDuration::new(Duration::from_millis(5)).expect("positive fixture"),
                NonZeroDuration::new(Duration::from_secs(1)).expect("positive fixture"),
                NonZeroDuration::new(Duration::from_secs(1)).expect("positive fixture"),
                NonZeroDuration::new(Duration::from_millis(50)).expect("positive fixture"),
            ),
            retry: RetryPolicy::NEVER,
            control: ControlPolicy::default(),
        }
    }

    fn retry_once() -> RetryPolicy {
        RetryPolicy {
            max_retries: 1,
            initial_backoff: Duration::from_millis(1),
            maximum_backoff: Duration::from_millis(1),
            total_budget: Some(
                NonZeroDuration::new(Duration::from_secs(1)).expect("valid fixture timing"),
            ),
        }
    }

    fn command_with(reply_shape: CommandReply, retry: RetryPolicy) -> RuntimeRequest {
        let mut request_context = context();

        request_context.retry = retry;
        RuntimeRequest::Command {
            not_executable: false,
            reply_shape,
            wire: Arc::new(EncodedMessage::new(&[0x81, 0x01, 0xff]).expect("test wire")),
            context: request_context,
            applied_state: None,
        }
    }

    fn command() -> RuntimeRequest {
        command_with(CommandReply::AckThenCompletion, RetryPolicy::NEVER)
    }

    fn engine(envelope: EnvelopeKind, command_spacing: Duration) -> ProtocolEngine {
        ProtocolEngine::new(
            policy(envelope, command_spacing),
            PerTarget::from_fn(|target| {
                (target == camera()).then_some(TargetPolicy::test_default())
            }),
            Instant::now(),
        )
        .expect("engine")
    }

    fn admitted(effects: &[Effect]) -> RequestId {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Admitted { id, .. } => Some(*id),
                _ => None,
            })
            .expect("admission effect")
    }

    fn request_transmission(effects: &[Effect]) -> TransmissionId {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Transmit {
                    transmission,
                    kind: Transmission::Request { .. },
                    ..
                } => Some(*transmission),
                _ => None,
            })
            .expect("request transmission")
    }

    fn cancel_transmission(effects: &[Effect]) -> TransmissionId {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Transmit {
                    transmission,
                    kind: Transmission::Cancel { .. },
                    ..
                } => Some(*transmission),
                _ => None,
            })
            .expect("cancel transmission")
    }

    fn terminal_unconfirmed(effects: &[Effect], id: RequestId) -> bool {
        effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Terminal {
                    id: terminal,
                    outcome: RuntimeOutcome::Command(CommandOutcome::Failed(Error::UnsequencedCommandUnconfirmed)),
                } if *terminal == id
            )
        })
    }

    fn start_executing(
        envelope: EnvelopeKind,
        command_spacing: Duration,
        now: Instant,
    ) -> (ProtocolEngine, RequestId) {
        let mut engine = engine(envelope, command_spacing);
        let admitted_effects = engine.handle(
            Input::Admit {
                ticket: AdmissionTicket(1),
                request: command(),
            },
            now,
        );
        let id = admitted(&admitted_effects);
        let request_transmission = request_transmission(&admitted_effects);
        let sequence = (envelope == EnvelopeKind::Sony).then_some(0x1001);
        engine.handle(
            Input::TransmissionFinished {
                request: id,
                transmission: request_transmission,
                result: WriteOutcome::Sent(TransmissionMeta::for_sequence(sequence)),
            },
            now,
        );
        let ack = DecodedFrame {
            target: camera(),
            sequence: (envelope == EnvelopeKind::Sony)
                .then_some(FrameSequence::from_reply_header(0x1001)),
            response: DecodedResponse::Ack {
                socket: Some(ViscaSocket::S1),
            },
        };
        engine.handle(Input::Frame(ack), now);
        (engine, id)
    }

    fn quarantine() -> (ProtocolEngine, CommandRequestId, Instant) {
        let now = Instant::now();
        let (mut engine, id) = start_executing(EnvelopeKind::Raw, Duration::ZERO, now);
        let command_id = engine.command_id(id);
        let completion_deadline = now + Duration::from_millis(5);
        let expired = engine.advance(completion_deadline);
        assert!(terminal_unconfirmed(&expired, id));
        assert_eq!(
            deadline_expiries(&expired, id),
            [(DeadlineKind::Completion, false)]
        );
        assert!(engine.entry(id).is_none());
        let deadline = engine
            .raw_hold(camera(), RawHoldScope::Socket(ViscaSocket::S1))
            .expect("socket quarantine hold")
            .until;
        (engine, command_id, deadline)
    }

    #[test]
    fn pacing_delayed_cancel_extends_raw_and_sony_quarantine() {
        let start = Instant::now();
        for envelope in [EnvelopeKind::Raw, EnvelopeKind::Sony] {
            let (mut engine, id) = start_executing(envelope, Duration::from_millis(40), start);
            // Record cancellation while the command is still executing. The
            // completion deadline then extends the executing response window
            // before pacing permits the cancellation write for both envelopes.
            let cancel_at = start + Duration::from_millis(1);
            let recorded = engine.handle(engine.cancel_input(id), cancel_at);
            assert!(recorded.iter().any(
                |effect| matches!(effect, Effect::CancellationRecorded { id: recorded_id } if *recorded_id == id)
            ));
            assert!(!recorded.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::Transmit {
                        kind: Transmission::Cancel { .. },
                        ..
                    }
                )
            }));

            let send_at = start + Duration::from_millis(40);
            let sent = engine.advance(send_at);
            let cancel_transmission = cancel_transmission(&sent);
            assert!(deadline_expiries(&sent, id).is_empty());
            let expected_deadline = send_at + Duration::from_millis(50);
            assert!(matches!(
                engine.entry(id).map(Entry::phase),
                Some(Phase::AwaitingCancellationResolution { deadline, .. })
                    if deadline == expected_deadline
            ));
            assert_eq!(engine.next_wake(start), Some(expected_deadline));

            let old_deadline = cancel_at + Duration::from_millis(50);
            let before_expiry = engine.advance(old_deadline);
            assert!(deadline_expiries(&before_expiry, id).is_empty());
            assert!(!terminal_unconfirmed(&before_expiry, id));
            assert!(engine.entry(id).is_some());
            assert!(matches!(
                engine.entry(id).map(Entry::cancellation),
                Some(CancelState::Sending { transmission, .. })
                    if transmission == cancel_transmission
            ));
            engine.assert_invariants().expect("engine invariants");
        }
    }

    #[test]
    fn cancellation_resolution_has_no_completion_expiry_before_or_after_the_write() {
        let start = Instant::now();
        for envelope in [EnvelopeKind::Raw, EnvelopeKind::Sony] {
            for spacing in [Duration::ZERO, Duration::from_millis(40)] {
                for completes in [true, false] {
                    let (mut engine, id) = start_executing(envelope, spacing, start);
                    let cancel_at = start + Duration::from_millis(1);
                    let send_at = cancel_at.max(start + spacing);
                    let completion_deadline = start + Duration::from_millis(5);
                    let mut effects = engine.handle(engine.cancel_input(id), cancel_at);
                    if send_at > completion_deadline {
                        effects.extend(engine.advance(completion_deadline));
                        effects.extend(engine.advance(send_at));
                    }
                    let transmission = cancel_transmission(&effects);
                    effects.extend(engine.handle(
                        Input::TransmissionFinished {
                            request: id,
                            transmission,
                            result: WriteOutcome::Sent(TransmissionMeta::for_sequence(
                                (envelope == EnvelopeKind::Sony).then_some(0x1002),
                            )),
                        },
                        send_at,
                    ));
                    if send_at < completion_deadline {
                        effects.extend(engine.advance(completion_deadline));
                    }
                    assert!(engine.entry(id).is_some());
                    let terminal = if completes {
                        let completion = DecodedFrame {
                            target: camera(),
                            sequence: (envelope == EnvelopeKind::Sony)
                                .then_some(FrameSequence::from_reply_header(0x1001)),
                            response: DecodedResponse::Completion {
                                socket: Some(ViscaSocket::S1),
                            },
                        };
                        engine.handle(Input::Frame(completion), start + Duration::from_millis(45))
                    } else {
                        engine.advance(send_at + Duration::from_millis(50))
                    };
                    assert!(
                        terminal.iter().any(|effect| {
                            let Effect::Terminal {
                                id: terminal_id,
                                outcome: RuntimeOutcome::Command(outcome),
                            } = effect
                            else {
                                return false;
                            };
                            *terminal_id == id
                                && matches!(
                                    (completes, envelope, outcome),
                                    (true, _, CommandOutcome::Applied)
                                        | (
                                            false,
                                            EnvelopeKind::Sony,
                                            CommandOutcome::Failed(Error::CancellationUnconfirmed)
                                        )
                                        | (
                                            false,
                                            EnvelopeKind::Raw,
                                            CommandOutcome::Failed(
                                                Error::UnsequencedCommandUnconfirmed
                                            )
                                        )
                                )
                        }),
                        "{envelope:?}, spacing {spacing:?}, completes {completes}: {terminal:?}"
                    );
                    effects.extend(terminal);
                    assert!(deadline_expiries(&effects, id).is_empty());
                    assert!(engine.entry(id).is_none());
                }
            }
        }
    }

    #[test]
    fn quarantined_terminal_rejects_cancel_at_and_after_hold_boundary() {
        let (mut equal_engine, equal_id, equal_deadline) = quarantine();
        let equal = equal_engine.handle(Input::Cancel { id: equal_id }, equal_deadline);
        assert!(matches!(
            equal.as_slice(),
            [Effect::Ignored(IgnoreReason::UnknownRequest)]
        ));
        assert!(equal_engine.correlation.holds().is_empty());

        let (mut overdue_engine, overdue_id, overdue_deadline) = quarantine();
        let overdue = overdue_engine.handle(
            Input::Cancel { id: overdue_id },
            overdue_deadline + Duration::from_nanos(1),
        );
        assert!(matches!(
            overdue.as_slice(),
            [Effect::Ignored(IgnoreReason::UnknownRequest)]
        ));
        assert!(overdue_engine.entry(overdue_id.request_id()).is_none());
        assert!(overdue_engine.correlation.holds().is_empty());
        overdue_engine
            .assert_invariants()
            .expect("engine invariants");
    }

    #[test]
    fn raw_requested_socketless_no_socket_is_cancelled() {
        let now = Instant::now();
        let mut engine = engine(EnvelopeKind::Raw, Duration::ZERO);
        let admitted_effects = engine.handle(
            Input::Admit {
                ticket: AdmissionTicket(1),
                request: command_with(CommandReply::AckThenCompletion, retry_once()),
            },
            now,
        );
        let id = admitted(&admitted_effects);
        engine.handle(
            Input::TransmissionFinished {
                request: id,
                transmission: request_transmission(&admitted_effects),
                result: WriteOutcome::Sent(TransmissionMeta::for_sequence(None)),
            },
            now,
        );
        assert!(matches!(
            engine.entry(id).map(Entry::phase),
            Some(Phase::AwaitingAck { .. })
        ));

        let cancel = engine.handle(engine.cancel_input(id), now);
        assert!(cancel.iter().any(
            |effect| matches!(effect, Effect::CancellationRecorded { id: recorded } if *recorded == id)
        ));
        assert!(!cancel.iter().any(|effect| {
            matches!(
                effect,
                Effect::Transmit {
                    kind: Transmission::Cancel { .. },
                    ..
                }
            )
        }));
        assert!(matches!(
            engine.entry(id).map(Entry::cancellation),
            Some(CancelState::Requested { .. })
        ));

        let effects = engine.handle(
            Input::Frame(DecodedFrame {
                target: camera(),
                sequence: None,
                response: DecodedResponse::Error {
                    socket: None,
                    code: 0x05.into(),
                },
            }),
            now,
        );
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Terminal {
                    id: terminal,
                    outcome: RuntimeOutcome::Command(CommandOutcome::Cancelled),
                } if *terminal == id
            )
        }));
        assert!(!effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Terminal {
                    id: terminal,
                    outcome: RuntimeOutcome::Command(CommandOutcome::Failed(Error::NoSocket)),
                } if *terminal == id
            ) || matches!(effect, Effect::RetryScheduled { id: scheduled, .. } if *scheduled == id)
        }));
        engine.assert_invariants().expect("engine invariants");
    }

    #[test]
    fn raw_completion_only_refused_cancel_keeps_no_socket_retryable() {
        let now = Instant::now();
        let mut engine = engine(EnvelopeKind::Raw, Duration::ZERO);
        let admitted_effects = engine.handle(
            Input::Admit {
                ticket: AdmissionTicket(1),
                request: command_with(CommandReply::CompletionOnly, retry_once()),
            },
            now,
        );
        let id = admitted(&admitted_effects);
        engine.handle(
            Input::TransmissionFinished {
                request: id,
                transmission: request_transmission(&admitted_effects),
                result: WriteOutcome::Sent(TransmissionMeta::for_sequence(None)),
            },
            now,
        );
        assert!(matches!(
            engine.entry(id).map(Entry::phase),
            Some(Phase::AwaitingCompletion { .. })
        ));

        let cancel = engine.handle(engine.cancel_input(id), now);
        assert!(!cancel.iter().any(|effect| {
            matches!(
                effect,
                Effect::Transmit {
                    kind: Transmission::Cancel { .. },
                    ..
                }
            )
        }));
        assert!(matches!(
            engine.entry(id).map(Entry::cancellation),
            Some(CancelState::None)
        ));

        let effects = engine.handle(
            Input::Frame(DecodedFrame {
                target: camera(),
                sequence: None,
                response: DecodedResponse::Error {
                    socket: None,
                    code: 0x05.into(),
                },
            }),
            now,
        );
        assert!(cancel.iter().any(|effect| matches!(effect,
            Effect::CancellationObservation { id: observed, observation: CancellationObservation::AttemptFailed(Error::CancellationNotSupported) } if *observed == id)));
        assert!(effects.iter().any(|effect| matches!(effect,
            Effect::RetryScheduled { id: scheduled, .. } if *scheduled == id)));
        assert!(!effects.iter().any(|effect| matches!(effect,
            Effect::Terminal { id: terminal, .. } if *terminal == id)));
        engine.assert_invariants().expect("engine invariants");
    }

    #[test]
    fn raw_uncancelled_no_socket_still_retries() {
        let now = Instant::now();
        let mut engine = engine(EnvelopeKind::Raw, Duration::ZERO);
        let admitted_effects = engine.handle(
            Input::Admit {
                ticket: AdmissionTicket(1),
                request: command_with(CommandReply::AckThenCompletion, retry_once()),
            },
            now,
        );
        let id = admitted(&admitted_effects);
        engine.handle(
            Input::TransmissionFinished {
                request: id,
                transmission: request_transmission(&admitted_effects),
                result: WriteOutcome::Sent(TransmissionMeta::for_sequence(None)),
            },
            now,
        );

        let effects = engine.handle(
            Input::Frame(DecodedFrame {
                target: camera(),
                sequence: None,
                response: DecodedResponse::Error {
                    socket: None,
                    code: 0x05.into(),
                },
            }),
            now,
        );
        assert!(effects.iter().any(
            |effect| matches!(effect, Effect::RetryScheduled { id: scheduled, .. } if *scheduled == id)
        ));
        assert!(!effects.iter().any(
            |effect| matches!(effect, Effect::Terminal { id: terminal, .. } if *terminal == id)
        ));
        assert!(matches!(
            engine.entry(id).map(Entry::phase),
            Some(Phase::Backoff { .. })
        ));
        engine.assert_invariants().expect("engine invariants");
    }

    #[test]
    fn raw_awaiting_terminal_cancel_no_socket_is_a_failed_observation() {
        let now = Instant::now();
        let (mut engine, id) = start_executing(EnvelopeKind::Raw, Duration::ZERO, now);
        let cancel = engine.handle(engine.cancel_input(id), now);
        let cancel_transmission = cancel_transmission(&cancel);
        engine.handle(
            Input::TransmissionFinished {
                request: id,
                transmission: cancel_transmission,
                result: WriteOutcome::Sent(TransmissionMeta::for_sequence(None)),
            },
            now,
        );
        assert!(matches!(
            (
                engine.entry(id).map(Entry::phase),
                engine.entry(id).map(Entry::cancellation),
            ),
            (
                Some(Phase::AwaitingCancellationResolution {
                    socket: ViscaSocket::S1,
                    ..
                }),
                Some(CancelState::AwaitingTerminal { .. }),
            )
        ));
        let effects = engine.handle(
            Input::Frame(DecodedFrame {
                target: camera(),
                sequence: None,
                response: DecodedResponse::Error {
                    socket: Some(ViscaSocket::S1),
                    code: 0x05.into(),
                },
            }),
            now,
        );
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::CancellationObservation {
                    id: observed,
                    observation: CancellationObservation::Concluded(CancellationConclusion::Failed(kind)),
                } if *observed == id && *kind == Error::NoSocket.kind()
            )
        }));
        // The acknowledged command's terminal is unconfirmed and retains the
        // exact camera error (#795).
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Terminal {
                    id: terminal,
                    outcome: RuntimeOutcome::Command(CommandOutcome::Failed(Error::CommandFailedAfterAck { source, .. })),
                } if *terminal == id && matches!(**source, Error::NoSocket)
            )
        }));
        assert!(!effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Terminal {
                    id: terminal,
                    outcome: RuntimeOutcome::Command(CommandOutcome::Cancelled),
                } if *terminal == id
            )
        }));
        engine.assert_invariants().expect("engine invariants");
    }
}
