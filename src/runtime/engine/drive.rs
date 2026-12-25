//! Wire evidence used to select the matching STOP for continuous zoom and focus drives.

use super::{EncodedMessage, RequestId, TransmissionId};
use crate::{
    command::semantics::{BuiltinCommand, StopCommand},
    AffectedAxes,
};

impl BuiltinCommand {
    /// Select the exact matching STOP using the same reviewed families as
    /// stop_all, including menu navigation and Push AF release.
    pub(crate) fn drive_stop(self) -> Option<StopCommand> {
        if self.is_pan_tilt_drive() && !self.classification().is_stop() {
            Some(StopCommand::PanTiltStop)
        } else {
            DriveFamily::for_command(self).map(DriveFamily::stop)
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct DriveHistory {
    // An unacknowledged ordinary command uses one of the target's two command
    // slots. Its evidence retires on ACK, backoff or terminal completion.
    active: [Option<(RequestId, DriveWrite)>; crate::CommandSocketCount::MAX.value() as usize],
    retired: [Option<DriveWrite>; 2],
    // The button is independent of both lens motors. Reserve it before
    // the first write and retain it through an unconfirmed release.
    push_af: Option<Press>,
}

#[derive(Debug)]
struct Press {
    id: RequestId,
    written: Option<TransmissionId>,
}

impl EncodedMessage {
    pub(crate) fn is_push_af_release(&self) -> bool {
        self.as_bytes().get(1..).is_some_and(|body| {
            BuiltinCommand::PushAfRelease
                .packet()
                .is_some_and(|pattern| pattern.matches_bytes(body))
        })
    }
}

impl DriveHistory {
    pub(super) fn reserve_press(&mut self, id: RequestId) -> crate::Result<()> {
        if self.push_af.is_some() {
            return Err(crate::Error::InvalidRequest {
                reason: "Push AF is already reserved or its release is unconfirmed".into(),
            });
        }
        self.push_af = Some(Press { id, written: None });
        Ok(())
    }

    pub(super) fn finish_press(&mut self, id: RequestId, possible: bool) {
        if !possible && self.push_af.as_ref().is_some_and(|press| press.id == id) {
            self.push_af = None;
        }
    }

    pub(super) fn focus_stopped(&mut self, stop: TransmissionId, release: bool) {
        if !release {
            // A late completion must never erase a newer drive. Remove older
            // pre-ACK writes too, so a late ACK cannot resurrect the motor.
            let stopped =
                |write: DriveWrite| write.family == DriveFamily::Focus && write.transmission < stop;
            for slot in &mut self.active {
                if slot.is_some_and(|(_, write)| stopped(write)) {
                    *slot = None;
                }
            }
            let manual = &mut self.retired[DriveFamily::Focus.index()];
            if manual.is_some_and(stopped) {
                *manual = None;
            }
            return;
        }
        if self
            .push_af
            .as_ref()
            .and_then(|press| press.written)
            .is_some_and(|down| down < stop)
        {
            self.push_af = None;
        }
    }

    pub(super) fn record(&mut self, id: RequestId, write: DriveWrite) {
        if let Some(press) = self.push_af.as_mut().filter(|press| press.id == id) {
            press.written = Some(write.transmission);
            return;
        }
        let slot = self.active.iter_mut().find(|slot| slot.is_none());
        debug_assert!(slot.is_some(), "a drive uses an available command socket");
        if let Some(slot) = slot {
            *slot = Some((id, write));
        }
    }

    pub(super) fn retire(&mut self, id: RequestId, possibly_applied: bool) {
        let retired = self
            .active
            .iter_mut()
            .find(|slot| slot.is_some_and(|(request, _)| request == id))
            .and_then(Option::take);
        if let Some((_, write)) = retired.filter(|_| possibly_applied) {
            let last = &mut self.retired[write.family.index()];
            if last.is_none_or(|last| last.transmission < write.transmission) {
                *last = Some(write);
            }
        }
    }

    fn latest(&self, axis: AffectedAxes) -> Option<DriveWrite> {
        self.active
            .iter()
            .flatten()
            .map(|&(_, write)| write)
            .chain(self.retired.into_iter().flatten())
            .filter(|write| write.family.axis() == axis)
            .max_by_key(|write| write.transmission)
    }

    pub(super) fn high_resolution_zoom(&self) -> bool {
        self.latest(AffectedAxes::ZOOM)
            .is_some_and(|write| write.family == DriveFamily::HighResolution)
    }

    /// Keep the normal lens STOP on an idle camera. A lone button press
    /// only needs release, while concurrent lens movement needs both.
    pub(super) fn focus_halt(&self) -> (bool, bool) {
        let release = self
            .push_af
            .as_ref()
            .is_some_and(|press| press.written.is_some());
        let manual = !release || self.latest(AffectedAxes::FOCUS).is_some();
        (manual, release)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DriveWrite {
    transmission: TransmissionId,
    family: DriveFamily,
}

impl DriveWrite {
    pub(super) const fn new(transmission: TransmissionId, family: DriveFamily) -> Self {
        Self {
            transmission,
            family,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DriveFamily {
    Zoom,
    HighResolution,
    Focus,
    PushAf,
}

impl DriveFamily {
    pub(crate) fn axis(self) -> AffectedAxes {
        match self {
            Self::Zoom | Self::HighResolution => AffectedAxes::ZOOM,
            Self::Focus | Self::PushAf => AffectedAxes::FOCUS,
        }
    }

    fn index(self) -> usize {
        usize::from(self.axis() == AffectedAxes::FOCUS)
    }

    fn stop(self) -> StopCommand {
        match self {
            Self::Zoom => StopCommand::ZoomStop,
            Self::Focus => StopCommand::FocusStop,
            Self::HighResolution => StopCommand::Fr7ZoomHighResolutionStop,
            Self::PushAf => StopCommand::PushAfRelease,
        }
    }

    /// Only profiles with this additional STOP need wire-family tracking.
    pub(crate) fn tracking_path(self) -> StopCommand {
        match self {
            Self::Zoom | Self::HighResolution => StopCommand::Fr7ZoomHighResolutionStop,
            Self::Focus | Self::PushAf => StopCommand::PushAfRelease,
        }
    }

    fn commands(self) -> &'static [BuiltinCommand] {
        use BuiltinCommand::*;
        match self {
            Self::Zoom => &[ZoomTele, ZoomWide, ZoomTeleVariable, ZoomWideVariable],
            Self::HighResolution => &[Fr7ZoomHighResolutionTele, Fr7ZoomHighResolutionWide],
            Self::Focus => &[FocusFar, FocusNear, FocusFarVariable, FocusNearVariable],
            Self::PushAf => &[PushAfPress],
        }
    }

    fn for_command(command: BuiltinCommand) -> Option<Self> {
        [Self::Zoom, Self::HighResolution, Self::Focus, Self::PushAf]
            .into_iter()
            .find(|family| family.commands().contains(&command))
    }

    /// Recognize complete addressed drives using reviewed packet patterns
    /// and operand bounds. An unrelated raw command cannot change STOP type.
    pub(crate) fn classify(bytes: &[u8], target_address: u8) -> Option<Self> {
        let (&address, body) = bytes.split_first()?;
        if address != target_address {
            return None;
        }
        let candidates: &[Self] = match body {
            [_, _, _, speed, 0xff] if speed & 0xf <= 7 => &[Self::Zoom, Self::Focus],
            [_, _, _, _, 1, 0xff] => &[Self::PushAf],
            [_, _, _, _, _, high @ 0..=7, mid_high @ 0..=15, mid_low @ 0..=15, low @ 0..=15, 0xff]
                if [*high, *mid_high, *mid_low, *low] != [7, 15, 15, 15] =>
            {
                &[Self::HighResolution]
            }
            _ => return None,
        };
        candidates.iter().copied().find(|family| {
            family.commands().iter().any(|row| {
                row.packet()
                    .is_some_and(|packet| packet.matches_bytes(body))
            })
        })
    }
}
