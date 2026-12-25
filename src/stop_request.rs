//! Profile-aware selection and construction of typed STOP requests.
//!
//! The pan/tilt `stop()` noun and halt preparation share this profile-aware
//! speed selection.

use crate::{
    command::semantics::StopCommand,
    profiles::ProfileSpec,
    request::builtin::PanTiltStop,
    types::{PanSpeed, TiltSpeed},
    Result,
};

impl StopCommand {
    /// All STOPs are installation independent. Their value checks use the
    /// same `BuiltinValidation` implementation as target preparation.
    pub(crate) fn validate(self, profile: &ProfileSpec) -> Result<()> {
        use crate::request::builtin::{BuiltinValidation, FocusStop, ZoomStop};
        crate::request::builtin::validate_row(self.row(), profile)?;
        match self {
            Self::PanTiltStop => pan_tilt_stop_request(profile).map(|_| ()),
            Self::ZoomStop => ZoomStop.validate(profile),
            Self::FocusStop => FocusStop.validate(profile),
            Self::PushAfRelease => crate::request::builtin::PushAfRelease.validate(profile),
            Self::Fr7ZoomHighResolutionStop => {
                crate::command::Fr7ZoomHighResolutionStop.validate(profile)
            }
        }
    }
}

#[cfg(any(feature = "blocking", feature = "async"))]
impl StopCommand {
    pub(crate) const fn cleanup(self) -> crate::operation::DriveCleanup {
        use crate::operation::DriveCleanup;
        match self {
            Self::PanTiltStop => DriveCleanup::PanTiltStop,
            Self::ZoomStop => DriveCleanup::ZoomStop,
            Self::Fr7ZoomHighResolutionStop => DriveCleanup::ZoomHighResolutionStop,
            Self::FocusStop => DriveCleanup::FocusStop,
            Self::PushAfRelease => DriveCleanup::PushAutoFocusRelease,
        }
    }
}

#[cfg(any(feature = "blocking", feature = "async"))]
impl crate::operation::DriveCleanup {
    /// Corresponds to `StopPaths::rows` and `HaltReport::from_stops`.
    pub(crate) const fn slot(self) -> usize {
        match self {
            Self::PanTiltStop => 0,
            Self::ZoomStop | Self::ZoomHighResolutionStop => 1,
            Self::FocusStop => 2,
            Self::PushAutoFocusRelease => 3,
        }
    }
}

/// A primary STOP and, where supported, an alternate encoding for the
/// same physical axis. Both use a single control-reserve slot.
#[cfg(any(feature = "blocking", feature = "async"))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct StopPath {
    pub(crate) primary: StopCommand,
    pub(crate) alternate: Option<StopCommand>,
}

/// Independently admissible cleanups. Zoom has two mutually exclusive
/// encodings. The focus motor and a held button can both need attention.
#[derive(Debug, Clone, Copy, Default)]
#[cfg(any(feature = "blocking", feature = "async"))]
pub(crate) struct StopPaths {
    pub(crate) pan_tilt: Option<StopPath>,
    pub(crate) zoom: Option<StopPath>,
    pub(crate) focus: Option<StopPath>,
    pub(crate) release: Option<StopPath>,
}

#[cfg(any(feature = "blocking", feature = "async"))]
impl StopPaths {
    pub(crate) fn for_profile(profile: &ProfileSpec) -> Self {
        use StopCommand::*;
        let path = |primary: StopCommand, alternate: Option<StopCommand>| {
            let alternate = alternate.filter(|s| s.validate(profile).is_ok());
            if primary.validate(profile).is_ok() {
                Some(StopPath { primary, alternate })
            } else {
                alternate.map(|primary| StopPath {
                    primary,
                    alternate: None,
                })
            }
        };
        Self {
            pan_tilt: path(PanTiltStop, None),
            zoom: path(ZoomStop, Some(Fr7ZoomHighResolutionStop)),
            focus: path(FocusStop, None),
            release: path(PushAfRelease, None),
        }
    }

    pub(crate) const fn rows(self) -> [Option<StopPath>; 4] {
        [self.pan_tilt, self.zoom, self.focus, self.release]
    }

    pub(crate) fn count(self) -> u8 {
        self.rows()
            .into_iter()
            .map(|path| u8::from(path.is_some()))
            .sum()
    }
}

/// The medium pan speed used for a stop frame when the profile allows it.
const PREFERRED_PAN_STOP_SPEED: u8 = 12;
/// The medium tilt speed used for a stop frame when the profile allows it.
const PREFERRED_TILT_STOP_SPEED: u8 = 10;

/// Builds the typed pan/tilt STOP request valid for this exact profile.
///
/// The stop direction carries protocol speed fields even though it does not
/// move. The established medium encoding is kept when the profile permits it
/// and narrower runtime ranges fall back to their first valid speed.
///
/// # Errors
///
/// Returns an error when the profile's declared speed range cannot produce a
/// valid speed field.
pub(crate) fn pan_tilt_stop_request(profile: &ProfileSpec) -> Result<PanTiltStop> {
    let capabilities =
        profile
            .capabilities()
            .pan_tilt
            .as_ref()
            .ok_or(crate::Error::FeatureNotSupported {
                feature: "pan/tilt",
            })?;
    let pan_value = if capabilities.pan_speed.contains(PREFERRED_PAN_STOP_SPEED) {
        PREFERRED_PAN_STOP_SPEED
    } else {
        capabilities.pan_speed.min()
    };
    let tilt_value = if capabilities.tilt_speed.contains(PREFERRED_TILT_STOP_SPEED) {
        PREFERRED_TILT_STOP_SPEED
    } else {
        capabilities.tilt_speed.min()
    };
    Ok(PanTiltStop::new(
        PanSpeed::new(pan_value)?,
        TiltSpeed::new(tilt_value)?,
    ))
}
