//! Only built-in continuous movements can transfer a matching STOP. A custom
//! operation can declare axes but cannot establish the required wire contract.

use crate::{
    capabilities::{permit_gate, Permits},
    command::{focus, menu, pan_tilt, zoom},
    operation::AppliedOnly,
    profiles::CameraProfile,
    OperationCommand,
};

mod private {
    #[allow(private_bounds)]
    pub trait Sealed<P>: crate::command::semantics::BuiltinRequestContract {}
}

/// A continuous movement with a known, profile-checked STOP or release.
///
/// Use a directional pan/tilt drive, menu navigation, a standard, variable or
/// high-resolution zoom drive, a near/far focus drive or a Push Auto Focus
/// press with `Camera::drive_for`. The camera checks the selected profile and
/// speed before admitting either command. Raw requests cannot implement this
/// sealed trait.
pub trait DriveCommand<P: CameraProfile>:
    OperationCommand<AppliedOnly> + private::Sealed<P>
{
}

macro_rules! drives {
    ($($request:ty => $gate:ident $(+ $extra:ident)*;)+) => {$(
        impl<P> private::Sealed<P> for $request
        where
            P: CameraProfile + Permits<permit_gate!($gate)> $(+ Permits<permit_gate!($extra)>)*,
        {}
        impl<P: CameraProfile> DriveCommand<P> for $request where Self: private::Sealed<P> {}
    )+};
}

drives! {
    pan_tilt::Drive => HasPanTilt;
    menu::Navigate => HasMenu + HasPanTilt;
    zoom::Tele => HasZoom;
    zoom::Wide => HasZoom;
    zoom::TeleVariable => HasZoom;
    zoom::WideVariable => HasZoom;
    zoom::TeleHighResolution => HasZoom + HasHighResolutionZoom;
    zoom::WideHighResolution => HasZoom + HasHighResolutionZoom;
    focus::Far => HasFocus;
    focus::Near => HasFocus;
    focus::FarVariable => HasFocus;
    focus::NearVariable => HasFocus;
    focus::PushAutoFocusPress => HasFocus + HasPushAutoFocus;
}
