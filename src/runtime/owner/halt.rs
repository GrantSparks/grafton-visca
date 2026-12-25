//! One owner halt transaction; STOP slots live only in its bounded report.
use super::boundary::{AdmissionRejection, BoundaryClaim, BoundaryReply};
use super::drives::Cleanup;
use super::{
    AdmissionPermit, Effect, EngineTurn, OwnerInputTurn, OwnerState, ReceiptCore, TerminalObserver,
};
use crate::{
    prepared::{PreparedDriveStop, PreparedHalt, PreparedStop},
    target::TargetSlot,
    AffectedAxes, Error, HaltOutcome,
};
use std::{collections::VecDeque, time::Instant};

#[derive(Debug)]
pub(super) struct HaltBoundary {
    pub(super) target: TargetSlot,
    pub(super) axes: Option<AffectedAxes>,
    pub(super) claim: BoundaryClaim,
    action: HaltAction,
}

// Keep prepared requests inline. A timed cleanup always has exactly one
// validated request, its own reserved permit and its original reporter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
enum HaltAction {
    All {
        requests: [Option<Result<PreparedStop, Error>>; 4],
        reply: flume::Sender<Result<HaltReceipt, Error>>,
    },
    Drive {
        stop: PreparedStop,
        permit: AdmissionPermit,
        cleanup: Box<Cleanup>,
    },
}

impl BoundaryReply for HaltBoundary {
    fn is_disconnected(&self) -> bool {
        matches!(&self.action, HaltAction::All { reply, .. } if reply.is_disconnected())
    }
}

impl HaltBoundary {
    pub(super) fn caller(
        prepared: PreparedHalt,
        claim: BoundaryClaim,
        reply: flume::Sender<Result<HaltReceipt, Error>>,
    ) -> Self {
        Self {
            target: prepared.target,
            axes: prepared.axes,
            claim,
            action: HaltAction::All {
                requests: prepared.requests,
                reply,
            },
        }
    }

    pub(super) fn drive(
        prepared: PreparedDriveStop,
        claim: BoundaryClaim,
        permit: AdmissionPermit,
        cleanup: Box<Cleanup>,
    ) -> Self {
        Self {
            target: prepared.request.context().target,
            axes: Some(prepared.command.axes()),
            claim,
            action: HaltAction::Drive {
                stop: PreparedStop {
                    request: prepared.request,
                    alternate: None,
                },
                permit,
                cleanup,
            },
        }
    }

    pub(super) fn is_owned(&self) -> bool {
        matches!(self.action, HaltAction::Drive { .. })
    }

    pub(super) fn reject(self, state: &mut OwnerState, rejection: AdmissionRejection) {
        if rejection.record {
            let count = match &self.action {
                HaltAction::All { requests, .. } => requests.iter().flatten().count(),
                HaltAction::Drive { .. } => 1,
            };
            for _ in 0..count {
                state.record_admission_rejection(
                    self.target,
                    super::Lane::Command,
                    &rejection.error,
                );
            }
        }
        self.fail(rejection.error);
    }

    pub(super) fn fail(self, error: Error) {
        match self.action {
            HaltAction::All { reply, .. } => {
                let _ = reply.try_send(Err(error));
            }
            HaltAction::Drive {
                cleanup, permit, ..
            } => {
                drop(permit);
                cleanup.finish(HaltOutcome::Failed(error));
            }
        }
    }
}

#[derive(Debug)]
pub(super) enum HaltSlot {
    Unsupported,
    NotRequested,
    Requested(Result<ReceiptCore, Error>),
}

#[derive(Debug)]
pub(super) struct HaltReceipt {
    pub(super) slots: [HaltSlot; 4],
    pub(super) deadline: Instant,
}

/// One supported axis's outcome: whether its STOP applied before the halt's
/// deadline.
pub(super) fn outcome(applied: Result<(), Error>) -> HaltOutcome {
    match applied {
        Ok(()) => HaltOutcome::Applied,
        Err(error) => HaltOutcome::Failed(error),
    }
}

impl OwnerState {
    /// Supersede prior motion in one input turn. Its effects are driven by the
    /// shell before admitting STOPs, so released permits are available and any
    /// transmission or session end follows the ordinary ordered effect path.
    pub(super) fn begin_halt(
        &mut self,
        halt: &HaltBoundary,
        cutoff: u64,
        now: Instant,
    ) -> (OwnerInputTurn, VecDeque<Effect>) {
        let turn = self.begin_input_turn(now);
        if let Some(axes) = halt.axes {
            self.engine.halt_in_turn_into(
                &turn.0,
                halt.target,
                axes,
                cutoff,
                &mut self.buffers.effect_scratch,
            );
        }
        (turn, self.buffers.take_effects())
    }

    pub(super) fn accept_halt(
        &mut self,
        turn: OwnerInputTurn,
        halt: HaltBoundary,
        cutoff: u64,
        remaining: crate::runtime::engine::NonZeroDuration,
        engine_turn: EngineTurn,
    ) -> VecDeque<Effect> {
        let deadline = halt.claim.deadline();
        let target = halt.target;
        let (manual, release) = self.engine.focus_halt(target);
        // No axis's write or observation can delay admission of another STOP.
        // All sibling actions use the same fence and the same absolute deadline.
        let mut admit = |stop: Result<PreparedStop, Error>, reserved: Option<AdmissionPermit>| {
            let PreparedStop {
                mut request,
                alternate,
            } = stop.inspect_err(|error| {
                self.record_admission_rejection(target, super::Lane::Command, error);
            })?;
            request.context_mut().submission_order = cutoff;
            request.context_mut().dispatch_deadline = Some(deadline);
            request.context_mut().retry.total_budget = Some(remaining);
            let permit = match reserved {
                Some(permit) => permit,
                None => self.permits.try_acquire(&request).inspect_err(|error| {
                    self.record_admission_rejection(target, request.lane(), error);
                })?,
            };
            let (completion, observer) = TerminalObserver::pair();
            let admitted = self.admit_in_turn(&turn, request.into_inner(), permit, observer)?;
            if let Some(alternate) = alternate {
                self.engine
                    .offer_alternate_stop(admitted.identity.request_id(), alternate);
            }
            ReceiptCore::admitted(admitted, completion, remaining.get())
        };
        match halt.action {
            HaltAction::All {
                requests: [pan, zoom, focus, button],
                reply,
            } => {
                let slots = [
                    (pan, true),
                    (zoom, true),
                    (focus, manual),
                    (button, release),
                ]
                .map(|(request, needed)| match request {
                    None => HaltSlot::Unsupported,
                    Some(_) if !needed => HaltSlot::NotRequested,
                    Some(stop) => HaltSlot::Requested(admit(stop, None)),
                });
                let _ = reply.try_send(Ok(HaltReceipt { slots, deadline }));
            }
            HaltAction::Drive {
                cleanup,
                permit,
                stop,
            } => {
                let receipt = admit(Ok(stop), Some(permit));
                cleanup.admitted(self, receipt, deadline);
            }
        }
        self.finish_input_turn(turn, engine_turn)
    }
}
