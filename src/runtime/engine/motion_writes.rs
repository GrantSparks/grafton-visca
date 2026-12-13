//! Evidence needed while a timed drive is armed. A camera rejection can
//! erase one attempt, but cannot erase an earlier ambiguous transmission.

use super::{EncodedMessage, RequestId, TransmissionId};
use crate::{target::TargetSlot, AffectedAxes};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone)]
pub(crate) struct MotionWrite {
    pub(crate) target: TargetSlot,
    pub(crate) axes: AffectedAxes,
    pub(crate) transmission: TransmissionId,
    // The concrete STOP is known only after dispatch selects a wire
    // variant. Keep the existing allocation until the outcome is known.
    pub(crate) stop: Option<Arc<EncodedMessage>>,
}

#[derive(Debug, Default)]
struct Attempts {
    current: Option<MotionWrite>,
    prior: Option<MotionWrite>,
}

/// At most one entry per active owner request. The owner takes the final
/// evidence with the terminal effect, in the same turn.
#[derive(Debug, Default)]
pub(crate) struct MotionWrites(BTreeMap<RequestId, Attempts>);

impl MotionWrites {
    pub(crate) fn record(&mut self, id: RequestId, write: MotionWrite) {
        self.0.entry(id).or_default().current = Some(write);
    }

    pub(super) fn end_attempt(&mut self, id: RequestId, possible: bool) {
        if let Some(attempts) = self.0.get_mut(&id) {
            if let Some(write) = attempts.current.take().filter(|_| possible) {
                attempts.prior = Some(write);
            }
        }
    }

    pub(crate) fn take(&mut self, id: RequestId) -> Option<MotionWrite> {
        let attempts = self.0.remove(&id)?;
        attempts.current.or(attempts.prior)
    }

    pub(crate) fn latest(&self, id: RequestId) -> Option<&MotionWrite> {
        let attempts = self.0.get(&id)?;
        attempts.current.as_ref().or(attempts.prior.as_ref())
    }

    pub(crate) fn active(&self) -> impl Iterator<Item = &MotionWrite> {
        self.0
            .values()
            .filter_map(|a| a.current.as_ref().or(a.prior.as_ref()))
    }
}
