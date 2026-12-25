//! Evidence needed while a timed drive is armed. A camera rejection can
//! erase one attempt, but cannot erase an earlier ambiguous transmission.

use super::{DriveFamily, EncodedMessage, RequestId, TransmissionId};
use crate::{target::TargetSlot, AffectedAxes};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone)]
pub(crate) struct MotionWrite {
    pub(crate) target: TargetSlot,
    pub(crate) axes: AffectedAxes,
    pub(crate) transmission: TransmissionId,
    action: Action,
}

#[derive(Debug, Clone)]
enum Action {
    Move,
    Press,
    // Dispatch selects the concrete STOP for stop_all. Keep its existing
    // allocation until the outcome is known.
    Stop(Arc<EncodedMessage>),
}

impl MotionWrite {
    /// Button and lens can be active together. Only the matching release
    /// retires a press. The press cannot retire a manual focus STOP either.
    pub(crate) fn replaces(
        &self,
        target: TargetSlot,
        axis: AffectedAxes,
        expected: Option<&Arc<EncodedMessage>>,
    ) -> bool {
        self.target == target
            && self.axes.contains(axis)
            && expected.is_some_and(|stop| match &self.action {
                Action::Move => !stop.is_push_af_release(),
                Action::Press => false,
                Action::Stop(sent) => stop.as_bytes() == sent.as_bytes(),
            })
    }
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
    pub(crate) fn record(
        &mut self,
        id: RequestId,
        target: TargetSlot,
        axes: AffectedAxes,
        transmission: TransmissionId,
        wire: &Arc<EncodedMessage>,
        is_stop: bool,
    ) {
        let action = if is_stop {
            Action::Stop(Arc::clone(wire))
        } else if wire.drive_family() == Some(DriveFamily::PushAf) {
            Action::Press
        } else {
            Action::Move
        };
        self.0.entry(id).or_default().current = Some(MotionWrite {
            target,
            axes,
            transmission,
            action,
        });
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
