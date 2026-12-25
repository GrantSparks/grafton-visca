//! A drive and its matching STOP cross admission together. Only a later
//! physical write with confirmed application can retire an earlier STOP.
//! Neither deadlines nor collecting STOP evidence require a live waiter.

use super::{
    boundary::{
        AdmissionExpiry, AdmissionValidity, ControlBoundary, OwnerHandleCore, QueuedAdmission,
    },
    diagnostics,
    halt::{self, HaltBoundary, HaltReceipt, HaltReply},
    normalize_command_outcome,
    receipt::observer_deadline,
    Admitted, CommandOutcome, OwnerState, ReceiptCore, RequestId, RuntimeOutcome,
};
use crate::{
    completion::AppliedOnly,
    operation::{DriveApplication, DriveReport, DriveStopReason},
    prepared::{PreparedHalt, PreparedOperation},
    runtime::engine::{EncodedMessage, MotionWrite, MotionWrites},
    AffectedAxes, Certainty, Error, FailureStage, HaltOutcome, HaltReport, Result,
};
use std::{
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// Reserve one result slot *before* enqueueing. A delivered report releases
/// the slot when consumed. Dropping it at either end of the reply channel
/// transfers the report to the session instead. This also covers a waiter
/// dropped between the owner's send and the next poll.
#[derive(Debug, Clone)]
pub(super) struct DriveReports {
    capacity: usize,
    slots: Arc<Mutex<Slots>>,
}

#[derive(Debug, Default)]
struct Slots {
    occupied: usize,
    unclaimed: Vec<DriveReport>,
}

impl DriveReports {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            slots: Arc::default(),
        }
    }

    fn reserve(&self) -> Result<Delivery> {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        if slots.occupied == self.capacity {
            return Err(Error::RuntimeQueueFull {
                capacity: self.capacity,
            });
        }
        slots.occupied += 1;
        Ok(Delivery {
            slots: self.slots.clone(),
            report: None,
        })
    }

    pub(super) fn take(&self) -> Vec<DriveReport> {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        let reports = std::mem::take(&mut slots.unclaimed);
        slots.occupied -= reports.len();
        reports
    }
}

#[derive(Debug)]
pub(super) struct Delivery {
    slots: Arc<Mutex<Slots>>,
    report: Option<DriveReport>,
}

impl Delivery {
    pub(super) fn receive(mut self) -> Result<DriveReport> {
        self.report.take().ok_or(Error::OwnerTerminated)
    }
}

impl Drop for Delivery {
    fn drop(&mut self) {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(report) = self.report.take() {
            slots.unclaimed.push(report);
        } else {
            slots.occupied -= 1;
        }
    }
}

const RUNNING: u8 = 0;
const ABANDONED: u8 = 1;
const SHUTDOWN: u8 = 2;

pub(crate) struct DriveClaim<'a> {
    owner: &'a OwnerHandleCore,
    expiry: AdmissionExpiry,
    signal: Arc<AtomicU8>,
    complete: bool,
}

impl DriveClaim<'_> {
    pub(crate) fn complete(mut self) {
        self.complete = true;
    }

    #[cfg(feature = "mcp")]
    pub(crate) fn shutdown(&self) {
        self.withdraw(SHUTDOWN);
    }

    fn withdraw(&self, reason: u8) {
        if self
            .expiry
            .withdraw(self.owner, Error::CommandCancelled)
            .is_ok()
            && self
                .signal
                .compare_exchange(RUNNING, reason, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            // A full control lane already guarantees a wake.
            let _ = self.owner.control.try_send(ControlBoundary::DriveChanged);
        }
    }
}

impl Drop for DriveClaim<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.withdraw(ABANDONED);
        }
    }
}

pub(crate) struct DriveAdmission {
    pub(super) queued: QueuedAdmission<CommandOutcome, Admitted>,
    pub(super) end: flume::Receiver<Delivery>,
}

impl OwnerHandleCore {
    pub(super) fn begin_drive(
        &self,
        prepared: PreparedOperation<AppliedOnly>,
        halt: PreparedHalt,
        duration: Duration,
        now: Instant,
    ) -> Result<(DriveClaim<'_>, DriveAdmission)> {
        if !(DriveReport::MIN_DURATION..=DriveReport::MAX_DURATION).contains(&duration) {
            return Err(Error::InvalidRequest {
                reason: "Drive duration must be between 1 ms and 10 s".into(),
            });
        }
        let expires = observer_deadline(now, duration)?;
        prepared.admit_with(|request, motion, _, timeouts| {
            if halt.target != request.context().target || halt.axes != Some(motion.axes) {
                return Err(Error::InvalidRequest {
                    reason: "Drive and STOP must match".into(),
                });
            }
            let deadline = observer_deadline(now, timeouts.applied)?.min(expires);
            let signal = Arc::new(AtomicU8::new(RUNNING));
            let (end, receiver) = flume::bounded(1);
            let plan = DrivePlan {
                halt,
                evidence: Evidence {
                    end,
                    delivery: self.drive_reports.reserve()?,
                    axis: motion.axes,
                    duration,
                    application: DriveApplication::Unconfirmed,
                    replacement_unconfirmed: false,
                },
                expires,
                signal: signal.clone(),
                written: None,
            };
            let (expiry, queued) = self.enqueue_drive(request, Box::new(plan), deadline)?;
            Ok((
                DriveClaim {
                    owner: self,
                    expiry,
                    signal,
                    complete: false,
                },
                DriveAdmission {
                    queued,
                    end: receiver,
                },
            ))
        })
    }
}

#[derive(Debug)]
struct Evidence {
    end: flume::Sender<Delivery>,
    delivery: Delivery,
    axis: AffectedAxes,
    duration: Duration,
    application: DriveApplication,
    replacement_unconfirmed: bool,
}

impl Evidence {
    fn finish(
        mut self,
        id: RequestId,
        target: crate::target::TargetSlot,
        stop_reason: DriveStopReason,
        halt: Option<HaltOutcome>,
    ) {
        let halt = halt.map(|outcome| {
            let mut report = HaltReport::new(
                HaltOutcome::NotRequested,
                HaltOutcome::NotRequested,
                HaltOutcome::NotRequested,
            );
            if self.axis == AffectedAxes::PAN_TILT {
                report.pan_tilt = outcome;
            } else if self.axis == AffectedAxes::ZOOM {
                report.zoom = outcome;
            } else {
                report.focus = outcome;
            }
            report
        });
        self.delivery.report = Some(DriveReport {
            id: diagnostics::id(id),
            target: target.individual_camera(),
            axes: self.axis,
            duration: self.duration,
            application: self.application,
            stop_reason,
            replacement_unconfirmed: self.replacement_unconfirmed,
            halt,
        });
        let _ = self.end.try_send(self.delivery);
    }
}

#[derive(Debug)]
pub(crate) struct DrivePlan {
    halt: PreparedHalt,
    evidence: Evidence,
    expires: Instant,
    signal: Arc<AtomicU8>,
    // Once the drive itself retires the engine drops its attempt history.
    written: Option<MotionWrite>,
}

impl DrivePlan {
    fn reason(&self) -> DriveStopReason {
        match self.signal.load(Ordering::Acquire) {
            ABANDONED => DriveStopReason::Abandoned,
            SHUTDOWN => DriveStopReason::Shutdown,
            _ if matches!(self.evidence.application, DriveApplication::Failed(_)) => {
                DriveStopReason::DriveFailed
            }
            _ => DriveStopReason::Expired,
        }
    }

    pub(super) fn deadline(&self, now: Instant) -> Instant {
        if self.signal.load(Ordering::Acquire) != RUNNING {
            now
        } else {
            self.expires
        }
    }

    fn latest<'a>(&'a self, id: RequestId, writes: &'a MotionWrites) -> Option<&'a MotionWrite> {
        self.written.as_ref().or_else(|| writes.latest(id))
    }

    fn stop_wire(&self) -> Option<&Arc<EncodedMessage>> {
        self.halt
            .requests
            .iter()
            .flatten()
            .find_map(|request| request.as_ref().ok().map(|stop| stop.request.wire()))
    }

    fn can_replace(&self, write: &MotionWrite) -> bool {
        self.halt.target == write.target
            && write.axes.contains(self.evidence.axis)
            && matching_stop(write, self.stop_wire())
    }
}

// An ordinary focus STOP cannot release a held Push AF button, and vice
// versa. Compare the STOP actually dispatched, including stop_all's encoding.
fn matching_stop(write: &MotionWrite, expected: Option<&Arc<EncodedMessage>>) -> bool {
    write
        .stop
        .as_ref()
        .is_none_or(|sent| expected.is_some_and(|stop| stop.as_bytes() == sent.as_bytes()))
}

/// The halt boundary carries the original reporter through STOP admission.
#[derive(Debug)]
pub(super) struct Cleanup {
    id: RequestId,
    write: MotionWrite,
    stop: Option<Arc<EncodedMessage>>,
    evidence: Evidence,
    reason: DriveStopReason,
}

impl Cleanup {
    pub(super) fn finish(self, outcome: HaltOutcome) {
        self.evidence
            .finish(self.id, self.write.target, self.reason, Some(outcome));
    }

    pub(super) fn admitted(self: Box<Self>, owner: &mut OwnerState, receipt: HaltReceipt) {
        match receipt.slots.into_iter().flatten().next() {
            Some(Ok(stop)) => {
                owner.stopping.insert(
                    self.id,
                    Stopping {
                        cleanup: self,
                        stop,
                        deadline: receipt.deadline,
                    },
                );
            }
            Some(Err(error)) => self.finish(HaltOutcome::Failed(error)),
            None => self.finish(HaltOutcome::Failed(Error::FeatureNotSupported {
                feature: "matching drive STOP",
            })),
        }
    }
}

#[derive(Debug)]
pub(super) struct Stopping {
    cleanup: Box<Cleanup>,
    stop: ReceiptCore,
    pub(super) deadline: Instant,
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
        let application = || match normalize_command_outcome(outcome.clone()) {
            Ok(()) if applied => DriveApplication::Applied,
            Ok(()) => DriveApplication::Unconfirmed,
            Err(error) => DriveApplication::Failed(error),
        };
        if let Some(plan) = self.drives.get_mut(&id) {
            plan.evidence.application = application();
            if write.is_none() {
                // No attempt survived rejection, including retries. This
                // drive must not stop a previously active one.
                if let Some(plan) = self.drives.remove(&id) {
                    plan.evidence
                        .finish(id, plan.halt.target, DriveStopReason::NotStarted, None);
                }
                return;
            }
            plan.written = write.clone();
            if !applied {
                plan.expires = now;
            }
        } else if let Some(pending) = self.stopping.get_mut(&id) {
            pending.cleanup.evidence.application = application();
        }
        let Some(write) = write else {
            return;
        };
        for (other, plan) in self.drives.extract_if(.., |other, plan| {
            if *other == id || !plan.can_replace(&write) {
                return false;
            }
            let older = plan
                .latest(*other, &self.engine.motion_writes)
                .map_or(*other < id, |prior| prior.transmission < write.transmission);
            if older && !applied {
                plan.evidence.replacement_unconfirmed = true;
            }
            older && applied
        }) {
            plan.evidence
                .finish(other, plan.halt.target, DriveStopReason::Superseded, None);
        }
        // A replacement may complete while an expired drive's STOP is
        // queued behind another command. Disarm it before the final write
        // check. A STOP already on the wire still owes its own outcome.
        if applied {
            for (other, pending) in self.stopping.extract_if(.., |_, pending| {
                let cleanup = &pending.cleanup;
                let stop = pending.stop.id();
                let Some(active) = self.active.get_mut(&stop) else {
                    // A terminal STOP already has a result awaiting collection.
                    return false;
                };
                if stop == id
                    || cleanup.write.target != write.target
                    || cleanup.write.transmission >= write.transmission
                    || !write.axes.contains(cleanup.evidence.axis)
                    || !matching_stop(&write, cleanup.stop.as_ref())
                {
                    return false;
                }
                // Block a queued write or retry. Preserve evidence for a
                // possibly-applied STOP even if a retry would now be unsafe.
                active.timed_drive = true;
                self.engine.motion_writes.latest(stop).is_none()
            }) {
                let cleanup = pending.cleanup;
                cleanup.evidence.finish(
                    other,
                    cleanup.write.target,
                    DriveStopReason::Superseded,
                    None,
                );
            }
        }
    }

    pub(super) fn begin_drive_shutdown(&mut self) -> bool {
        if self.drives.is_empty() && self.stopping.is_empty() {
            return false;
        }
        self.engine.draining_drives = true;
        for plan in self.drives.values() {
            let _ = plan.signal.compare_exchange(
                RUNNING,
                SHUTDOWN,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        true
    }

    /// The owner is the sole producer of these terminal slots. Read the
    /// already-delivered outcome before timing out or reporting owner loss.
    pub(super) fn collect_drive_stops(&mut self, progress: Result<Instant, &Error>) {
        for (_, pending) in self.stopping.extract_if(.., |_, pending| {
            !progress.is_ok_and(|now| now < pending.deadline)
                || !pending.stop.completion.receiver.is_empty()
        }) {
            let applied = pending
                .stop
                .try_conclude(pending.deadline)
                .unwrap_or_else(|| {
                    Err(progress
                        .err()
                        .cloned()
                        .unwrap_or_else(|| super::observation_timeout(pending.stop.id())))
                })
                .and_then(normalize_command_outcome);
            pending.cleanup.finish(halt::outcome(applied));
        }
        if let Err(error) = progress {
            for (id, plan) in std::mem::take(&mut self.drives) {
                let mut evidence = plan.evidence;
                let written =
                    plan.written.is_some() || self.engine.motion_writes.latest(id).is_some();
                if matches!(evidence.application, DriveApplication::Unconfirmed) {
                    evidence.application = DriveApplication::Failed(error.clone());
                }
                if written {
                    evidence.finish(
                        id,
                        plan.halt.target,
                        DriveStopReason::DriveFailed,
                        Some(HaltOutcome::Failed(error.clone())),
                    );
                } else {
                    evidence.finish(id, plan.halt.target, DriveStopReason::NotStarted, None);
                }
            }
        }
    }

    /// Owner-originated STOPs use the ordinary ordered halt path. Their
    /// receipts never leave this owner and cannot be lost on caller drop.
    pub(super) fn due_drive(&mut self, now: Instant) -> Option<HaltBoundary> {
        while let Some(id) = self
            .drives
            .iter()
            .find_map(|(id, plan)| (plan.deadline(now) <= now).then_some(*id))
        {
            let mut plan = self.drives.remove(&id)?;
            let Some(write) = plan.latest(id, &self.engine.motion_writes).cloned() else {
                let error = Error::timeout(FailureStage::Terminal, Certainty::FailedConclusively);
                plan.evidence.application = DriveApplication::Failed(error);
                plan.evidence
                    .finish(id, plan.halt.target, DriveStopReason::NotStarted, None);
                continue;
            };
            plan.evidence.replacement_unconfirmed |=
                self.engine.motion_writes.active().any(|other| {
                    other.transmission > write.transmission && plan.can_replace(other)
                });
            let cleanup = Box::new(Cleanup {
                id,
                write,
                stop: plan.stop_wire().cloned(),
                reason: plan.reason(),
                evidence: plan.evidence,
            });
            let deadline = match observer_deadline(now, plan.halt.budget) {
                Ok(deadline) => deadline,
                Err(error) => {
                    cleanup.finish(HaltOutcome::Failed(error));
                    continue;
                }
            };
            return Some(HaltBoundary {
                prepared: plan.halt,
                claim: AdmissionValidity::until(deadline).into(),
                reply: HaltReply::Drive(cleanup),
            });
        }
        None
    }
}
