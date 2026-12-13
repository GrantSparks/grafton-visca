//! Conditional expiry of an admitted continuous drive. The request owns the
//! right to withdraw before admission. Its cleanup task owns the reply even
//! if the request disappears immediately after the owner claims the drive.

use super::super::{
    boundary::{AdmissionExpiry, QueuedAdmission},
    motion::{AdmittedOperation, MotionStamp},
    receipt::CommandReceipt,
    CommandOutcome, ReceiptCore,
};
use super::AsyncOwnerHandle;
use crate::{completion::AppliedOnly, prepared::PreparedOperation, OperationId, Result};
use std::time::{Duration, Instant};

pub(crate) struct DriveClaim<'a> {
    owner: &'a AsyncOwnerHandle,
    expiry: AdmissionExpiry,
}

impl Drop for DriveClaim<'_> {
    fn drop(&mut self) {
        let _ = self
            .expiry
            .withdraw(&self.owner.core, crate::Error::CommandCancelled);
    }
}

#[derive(Debug)]
pub(crate) struct DriveGuard {
    stamp: MotionStamp,
    id: OperationId,
}

impl DriveGuard {
    pub(in crate::runtime::owner) fn check(&self) -> Result<()> {
        self.stamp.check(self.id)
    }
}

pub(crate) struct DriveAdmission {
    owner: AsyncOwnerHandle,
    queued: QueuedAdmission<CommandOutcome, AdmittedOperation>,
    timeout: Duration,
}

impl DriveAdmission {
    pub(crate) async fn wait(self) -> Result<(DriveGuard, CommandReceipt<AsyncOwnerHandle>)> {
        let (completion, reply) = self.queued;
        let admission = self.owner.boundary_reply(&reply).await??;
        let core = ReceiptCore::admitted(admission.admitted, completion, self.timeout)?;
        let guard = DriveGuard {
            stamp: admission.motion,
            id: OperationId::from_nonzero(core.id().as_nonzero()),
        };
        Ok((
            guard,
            CommandReceipt {
                core,
                owner: self.owner,
            },
        ))
    }
}

impl AsyncOwnerHandle {
    pub(crate) fn begin_drive(
        &self,
        prepared: PreparedOperation<AppliedOnly>,
        expires: Instant,
    ) -> Result<(DriveClaim<'_>, DriveAdmission)> {
        prepared.admit_with(|request, motion, _, timeouts| {
            // A delayed owner must not admit a drive whose STOP is already due.
            let deadline = self.deadline_after(timeouts.applied)?.min(expires);
            let (expiry, queued) = self.core.enqueue_drive(request, motion, deadline)?;
            Ok((
                DriveClaim {
                    owner: self,
                    expiry,
                },
                DriveAdmission {
                    owner: self.clone(),
                    queued,
                    timeout: timeouts.applied,
                },
            ))
        })
    }
}
