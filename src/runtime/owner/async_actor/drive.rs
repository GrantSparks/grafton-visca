//! Transfer a bounded drive and its matching STOP in one admission.
//! The request can withdraw before admission or shorten the owner's deadline
//! afterwards. The result observer never owns the timer or the STOP.

use super::super::{
    boundary::{AdmissionExpiry, ControlBoundary, QueuedAdmission},
    drives::{DriveEnd, DrivePlan},
    receipt::CommandReceipt,
    Admitted, CommandOutcome, ReceiptCore,
};
use super::AsyncOwnerHandle;
use crate::{
    completion::AppliedOnly,
    prepared::{PreparedHalt, PreparedOperation},
    Error, HaltReport, Result,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub(crate) struct DriveClaim<'a> {
    owner: &'a AsyncOwnerHandle,
    expiry: AdmissionExpiry,
    abandoned: Arc<AtomicBool>,
    complete: bool,
}

impl DriveClaim<'_> {
    pub(crate) fn complete(mut self) {
        self.complete = true;
    }
}

impl Drop for DriveClaim<'_> {
    fn drop(&mut self) {
        if !self.complete
            && self
                .expiry
                .withdraw(&self.owner.core, Error::CommandCancelled)
                .is_ok()
        {
            self.owner.expedite_drive(&self.abandoned);
        }
    }
}

pub(crate) enum DriveStop {
    NoEffect(Error),
    Superseded(crate::AffectedAxes),
    Halt {
        replacement_unconfirmed: bool,
        report: HaltReport,
    },
}

pub(crate) struct DriveWatch {
    owner: AsyncOwnerHandle,
    abandoned: Arc<AtomicBool>,
    end: flume::Receiver<DriveEnd>,
}

impl DriveWatch {
    pub(crate) fn stop(&self) {
        self.owner.expedite_drive(&self.abandoned);
    }

    pub(crate) async fn observe(&self) -> Result<DriveStop> {
        match self.owner.boundary_reply(&self.end).await? {
            DriveEnd::NoEffect(error) => Ok(DriveStop::NoEffect(error)),
            DriveEnd::Superseded(axes) => Ok(DriveStop::Superseded(axes)),
            DriveEnd::Stopping {
                replacement_unconfirmed,
                receipt,
            } => {
                let receipt = self.owner.boundary_reply(&receipt).await??;
                Ok(DriveStop::Halt {
                    replacement_unconfirmed,
                    report: self.owner.observe_halt(receipt).await,
                })
            }
        }
    }
}

pub(crate) struct DriveAdmission {
    watch: DriveWatch,
    queued: QueuedAdmission<CommandOutcome, Admitted>,
    timeout: Duration,
}

impl DriveAdmission {
    pub(crate) async fn wait(self) -> Result<(DriveWatch, CommandReceipt<AsyncOwnerHandle>)> {
        let (completion, reply) = self.queued;
        let admission = self.watch.owner.boundary_reply(&reply).await??;
        let core = ReceiptCore::admitted(admission, completion, self.timeout)?;
        let owner = self.watch.owner.clone();
        Ok((self.watch, CommandReceipt { core, owner }))
    }
}

impl AsyncOwnerHandle {
    fn expedite_drive(&self, flag: &AtomicBool) {
        // A full lane already guarantees a wake. The owner checks this
        // flag before every turn and immediately before each physical write.
        if !flag.swap(true, Ordering::AcqRel) {
            let _ = self.core.control.try_send(ControlBoundary::DriveChanged);
        }
    }

    pub(crate) fn begin_drive(
        &self,
        prepared: PreparedOperation<AppliedOnly>,
        halt: PreparedHalt,
        expires: Instant,
    ) -> Result<(DriveClaim<'_>, DriveAdmission)> {
        prepared.admit_with(|request, motion, _, timeouts| {
            if halt.target != request.context().target || halt.axes != Some(motion.axes) {
                return Err(Error::InvalidRequest {
                    reason: "Drive and STOP must match".into(),
                });
            }
            let deadline = self.deadline_after(timeouts.applied)?.min(expires);
            let abandoned = Arc::new(AtomicBool::new(false));
            let (end, receiver) = flume::bounded(1);
            let plan = DrivePlan::new(halt, motion.axes, expires, abandoned.clone(), end);
            let (expiry, queued) = self.core.enqueue_drive(request, Box::new(plan), deadline)?;
            Ok((
                DriveClaim {
                    owner: self,
                    expiry,
                    abandoned: abandoned.clone(),
                    complete: false,
                },
                DriveAdmission {
                    watch: DriveWatch {
                        owner: self.clone(),
                        abandoned,
                        end: receiver,
                    },
                    queued,
                    timeout: timeouts.applied,
                },
            ))
        })
    }
}
