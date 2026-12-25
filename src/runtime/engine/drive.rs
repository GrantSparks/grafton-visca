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
    // A button remains down even if a later manual drive changes the
    // encoding selected by stop_all. Reserve it before the first write.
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

    pub(super) fn released(&mut self, release: TransmissionId) {
        if self
            .push_af
            .as_ref()
            .and_then(|press| press.written)
            .is_some_and(|down| down < release)
        {
            self.push_af = None;
        }
    }

    pub(super) fn record(&mut self, id: RequestId, write: DriveWrite) {
        if let Some(press) = self.push_af.as_mut().filter(|press| press.id == id) {
            press.written = Some(write.transmission);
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

    pub(super) fn use_alternate(&self, axis: AffectedAxes) -> bool {
        self.active
            .iter()
            .flatten()
            .map(|&(_, write)| write)
            .chain(self.retired.into_iter().flatten())
            .filter(|write| write.family.axis() == axis)
            .max_by_key(|write| write.transmission)
            .is_some_and(|write| match write.family {
                DriveFamily::HighResolution => true,
                DriveFamily::PushAf => {
                    self.push_af.as_ref().and_then(|press| press.written)
                        == Some(write.transmission)
                }
                DriveFamily::Focus | DriveFamily::Zoom => false,
            })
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
            Self::HighResolution | Self::PushAf => self.alternate_stop(),
        }
    }

    pub(crate) fn alternate_stop(self) -> StopCommand {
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
