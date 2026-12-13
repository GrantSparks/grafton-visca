//! STOP obligations for bounded camera drives. Settlement attribution can
//! change on admission. Only a *later wire write* with confirmed application
//! can safely discharge an earlier STOP on the same target and axis.

use super::{
    boundary::{AdmissionValidity, BoundaryClaim},
    halt::{HaltBoundary, HaltReceipt},
    normalize_command_outcome,
    receipt::observer_deadline,
    CommandOutcome, OwnerState, RequestId, RuntimeOutcome,
};
use crate::{
    prepared::PreparedHalt,
    runtime::engine::{MotionWrite, MotionWrites},
    AffectedAxes, Certainty, Error, FailureStage, Result,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

#[derive(Debug)]
pub(super) enum DriveEnd {
    NoEffect(Error),
    Superseded(AffectedAxes),
    Stopping {
        replacement_unconfirmed: bool,
        receipt: flume::Receiver<Result<HaltReceipt>>,
    },
}

#[derive(Debug)]
pub(crate) struct DrivePlan {
    halt: PreparedHalt,
    axis: AffectedAxes,
    expires: Instant,
    abandoned: Arc<AtomicBool>,
    end: flume::Sender<DriveEnd>,
    // Once the drive itself retires the engine drops its attempt history.
    written: Option<MotionWrite>,
    replacement_unconfirmed: bool,
}

impl DrivePlan {
    pub(super) fn new(
        halt: PreparedHalt,
        axis: AffectedAxes,
        expires: Instant,
        abandoned: Arc<AtomicBool>,
        end: flume::Sender<DriveEnd>,
    ) -> Self {
        Self {
            halt,
            axis,
            expires,
            abandoned,
            end,
            written: None,
            replacement_unconfirmed: false,
        }
    }

    pub(super) fn deadline(&self, now: Instant) -> Instant {
        if self.abandoned.load(Ordering::Acquire) {
            now
        } else {
            self.expires
        }
    }

    fn latest<'a>(&'a self, id: RequestId, writes: &'a MotionWrites) -> Option<&'a MotionWrite> {
        self.written.as_ref().or_else(|| writes.latest(id))
    }

    fn can_replace(&self, write: &MotionWrite) -> bool {
        if self.halt.target != write.target || !write.axes.contains(self.axis) {
            return false;
        }
        // An ordinary focus STOP cannot release a held Push AF button.
        // Likewise a release cannot stop a manual drive. Compare the
        // actual dispatched STOP, including stop_all's selected encoding.
        write.stop.as_ref().is_none_or(|sent| {
            self.halt.requests.iter().flatten().any(|prepared| {
                prepared
                    .as_ref()
                    .is_ok_and(|s| s.request.wire().as_bytes() == sent.as_bytes())
            })
        })
    }
}

impl OwnerState {
    pub(super) fn arm_drive(&mut self, id: RequestId, plan: Box<DrivePlan>) {
        if let Some(active) = self.active.get_mut(&id) {
            active.timed_drive = true;
        }
        self.drives.insert(id, plan);
    }

    pub(super) fn drive_disarmed(&self, id: RequestId, now: Instant) -> bool {
        self.active.get(&id).is_some_and(|a| a.timed_drive)
            && self.drives.get(&id).is_none_or(|d| d.deadline(now) <= now)
    }

    pub(super) fn finish_motion(&mut self, id: RequestId, outcome: &RuntimeOutcome, now: Instant) {
        let RuntimeOutcome::Command(outcome) = outcome else {
            return;
        };
        let write = self.engine.motion_writes.take(id);
        let applied = matches!(outcome, CommandOutcome::Applied);
        if let Some(plan) = self.drives.get_mut(&id) {
            if write.is_none() {
                // No physical attempt survived rejection, including retries.
                // This drive cannot stop a different, previously active one.
                let error = normalize_command_outcome(outcome.clone())
                    .err()
                    .unwrap_or(Error::CommandCancelled);
                let _ = plan.end.try_send(DriveEnd::NoEffect(error));
                self.drives.remove(&id);
                return;
            }
            plan.written = write.clone();
            if !applied {
                plan.expires = now;
            }
        }
        let Some(write) = write else {
            return;
        };
        self.drives.retain(|other, plan| {
            if *other == id || !plan.can_replace(&write) {
                return true;
            }
            let older = plan
                .latest(*other, &self.engine.motion_writes)
                .map_or(*other < id, |prior| prior.transmission < write.transmission);
            if !older {
                return true;
            }
            if !applied {
                plan.replacement_unconfirmed = true;
                return true;
            }
            let _ = plan.end.try_send(DriveEnd::Superseded(plan.axis));
            false
        });
    }

    /// Selected before the next ordinary turn. Transfer one obligation to
    /// the same ordered halt path as an explicit STOP. No observer, channel
    /// capacity or caller task is needed to dispatch it.
    pub(super) fn due_drive(&mut self, now: Instant) -> Option<HaltBoundary> {
        while let Some(id) = self
            .drives
            .iter()
            .find_map(|(id, plan)| (plan.deadline(now) <= now).then_some(*id))
        {
            let plan = self.drives.remove(&id)?;
            let Some(write) = plan.latest(id, &self.engine.motion_writes) else {
                // The final write boundary also checks for a retired plan.
                let error = Error::timeout(FailureStage::Terminal, Certainty::FailedConclusively);
                let _ = plan.end.try_send(DriveEnd::NoEffect(error));
                continue;
            };
            let (reply, receipt) = flume::bounded(1);
            let _ = plan.end.try_send(DriveEnd::Stopping {
                replacement_unconfirmed: plan.replacement_unconfirmed
                    || self.engine.motion_writes.active().any(|other| {
                        other.transmission > write.transmission && plan.can_replace(other)
                    }),
                receipt,
            });
            let deadline = match observer_deadline(now, plan.halt.budget) {
                Ok(deadline) => deadline,
                Err(error) => {
                    let _ = reply.try_send(Err(error));
                    continue;
                }
            };
            return Some(HaltBoundary {
                prepared: plan.halt,
                claim: BoundaryClaim::owned(AdmissionValidity::until(deadline)),
                reply,
            });
        }
        None
    }
}
