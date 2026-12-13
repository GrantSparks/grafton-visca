//! The public vocabulary is independent of camera count and Rust overloads.
//! Only the operator-facing differences live here. The noun registry supplies
//! the argument types, profile gates, command semantics and actual dispatch.

use super::catalog::Row;

macro_rules! tools {
    ($($id:ident: $name:literal, $title:literal, $description:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub(super) enum ToolId { $($id,)* }

        impl ToolId {
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$id),)* _ => None }
            }
            pub const fn name(self) -> &'static str {
                match self { $(Self::$id => $name,)* }
            }
            pub const fn title(self) -> &'static str {
                match self { $(Self::$id => $title,)* }
            }
            pub const fn description(self) -> &'static str {
                match self { $(Self::$id => $description,)* }
            }
        }
    }
}

tools! {
    Cameras: "visca_cameras", "List cameras", "Find camera names, profiles, access and connection status without opening a connection.";
    Capabilities: "visca_capabilities", "Inspect camera capabilities", "List available groups, properties and tools. Choose a group and optionally one action or property for exact inputs, limits, examples and verification.";
    Read: "visca_read", "Read a camera property", "Request a fresh inquiry or retrieve a write-only setting from the session cache. Check source, status and unit.";
    Motion: "visca_motion", "Check camera motion", "Sample positions or wait for stable readings. Stability during a window cannot prove arrival.";
    StopAll: "visca_stop_all", "Stop all motion", "Urgently stop supported pan/tilt, zoom and focus on one camera. Bypasses confirmation. Check each axis and verify rest separately.";
    Wait: "visca_wait", "Continue observing a move", "Resume the same operation on the same camera without sending the command again. Only targeted moves support settled.";
    Cancel: "visca_cancel", "Cancel a move", "Request cancellation of the original operation. Cancellation cannot establish rest. Use visca_stop_all for urgent stopping.";

    SetZoom: "visca_set_zoom", "Set zoom position", "Move the lens to an absolute zoom position code. Check the camera's range first. Verify by reading zoom position.";
    SetZoomNormalized: "visca_set_zoom_normalized", "Set normalized zoom", "Set zoom from 0 (wide) to 1 (telephoto) within the selected domain. Read back normalized zoom with the same domain.";
    DriveZoom: "visca_drive_zoom", "Drive zoom", "Zoom in or out for a bounded duration in milliseconds, then issue zoom STOP. Omit speed for standard speed. Check the STOP result.";
    DriveZoomHighResolution: "visca_drive_zoom_high_resolution", "Drive zoom with fine speed control", "Zoom in or out for a bounded duration using the high-resolution speed code. Zero selects the slowest speed. Check the matching STOP result.";
    SetFocus: "visca_set_focus", "Set focus position", "Move focus to an absolute position code. Check the lens range and focus mode before moving.";
    DriveFocus: "visca_drive_focus", "Drive focus", "Drive focus nearer or farther for a bounded duration in milliseconds, then issue focus STOP. Omit speed for standard speed.";
    HoldAutoFocus: "visca_hold_auto_focus", "Hold push autofocus", "Press push autofocus for the specified milliseconds. Check the release result and focus separately.";
    SetPanTilt: "visca_set_pan_tilt", "Aim the camera", "Move to absolute pan and tilt angles in degrees. Positive angles point right and up. Check the allowed ranges first.";
    OffsetPanTilt: "visca_offset_pan_tilt", "Offset the camera aim", "Move by a relative pan and tilt offset in degrees. Positive offsets move right and up. Repeating adds the offset again.";
    DrivePanTilt: "visca_drive_pan_tilt", "Drive pan and tilt", "Move in the selected direction for a bounded duration in milliseconds. Check the pan/tilt STOP result.";
    RecallPreset: "visca_recall_preset", "Recall a preset", "Move to the saved shot in a zero-based preset slot. Check the affected axes and the available settlement evidence.";
    StorePreset: "visca_store_preset", "Store a preset", "Store the current shot in a zero-based slot. This can overwrite the saved shot. An inquiry cannot verify the stored contents.";
    ClearPreset: "visca_clear_preset", "Clear a preset", "Delete the saved shot in a zero-based slot. An inquiry cannot verify the deleted contents.";
    SaveSettings: "visca_save_settings", "Save camera settings", "Save current settings in camera memory. Application can be confirmed. An inquiry cannot verify persistence.";
    NavigateMenu: "visca_navigate_menu", "Navigate the camera menu", "Hold a menu direction for the specified milliseconds. The camera can move if the menu is closed. Check the pan/tilt STOP result.";

    Power: "visca_power", "Change camera power", "Turn the camera on or request standby. Standby may interrupt further inquiries.";
    Zoom: "visca_zoom", "Zoom options and stop", "Choose a supported zoom setting or an explicit lens stop. Use visca_stop_all for urgent stopping.";
    PanTilt: "visca_pan_tilt", "Pan and tilt options", "Control home, reset, movement limits, speed mode or an individual pan/tilt stop. Home and reset can move the camera.";
    Focus: "visca_focus", "Focus options", "Adjust focus behavior, trigger a focus action or stop focus. Some actions can change lens position.";
    Presets: "visca_presets", "Preset transitions", "Adjust how future preset recalls move. Preset slots start at zero. Durations use milliseconds.";
    Exposure: "visca_exposure", "Adjust exposure", "Change exposure mode, shutter, iris, gain or compensation. Check the chosen camera's supported values and mode first.";
    WhiteBalance: "visca_white_balance", "Adjust white balance", "Change white balance mode, gains, tuning or color temperature. Temperatures use kelvin.";
    Image: "visca_image", "Adjust the image", "Change image processing, orientation or picture settings. Check the selected action's values and verification source.";
    Tally: "visca_tally", "Control tally lights", "Change supported tally lights and indicators on the selected camera.";
    NdFilter: "visca_nd_filter", "Adjust the ND filter", "Change the neutral-density filter mode or density. This can change exposure.";
    MotionSync: "visca_motion_sync", "Configure synchronized motion", "Set synchronized movement behavior for subsequent camera moves.";
    Menu: "visca_menu", "Control the camera menu", "Show, hide or operate the on-screen menu. Menu selections can change camera settings.";
    Streaming: "visca_streaming", "Configure streaming", "Change camera streaming or audio settings. Changes can disrupt an active stream.";
}

impl ToolId {
    pub const fn read_only(self) -> bool {
        matches!(
            self,
            Self::Cameras | Self::Capabilities | Self::Read | Self::Motion | Self::Wait
        )
    }

    pub const fn local(self) -> bool {
        matches!(self, Self::Cameras | Self::Capabilities)
    }

    pub const fn persistent(self) -> bool {
        matches!(
            self,
            Self::StorePreset | Self::ClearPreset | Self::SaveSettings
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Selector {
    Direct,
    Action,
    Direction(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Intent {
    pub tool: ToolId,
    pub name: &'static str,
    pub selector: Selector,
}

impl Intent {
    pub const fn new(tool: ToolId, name: &'static str, selector: Selector) -> Self {
        Self {
            tool,
            name,
            selector,
        }
    }
}

impl Row {
    pub fn variable_drive(&self) -> bool {
        matches!(self.intent.tool, ToolId::DriveFocus | ToolId::DriveZoom) && self.has_parameters()
    }
}

// Keep new settings grouped by default. A new noun requires a public title,
// effect description and tool name above before its rows can be projected.
macro_rules! intent {
    (@direct $tool:ident, $method:ident) => {
        Intent::new(ToolId::$tool, stringify!($method), Selector::Direct)
    };
    (@direction $tool:ident, $name:literal, $direction:literal) => {
        Intent::new(ToolId::$tool, $name, Selector::Direction($direction))
    };
    (inquiry, $noun:ident, $method:ident) => { intent!(@direct Read, $method) };
    ($kind:ident, Zoom, set_position) => { intent!(@direct SetZoom, set_position) };
    ($kind:ident, Zoom, set_normalized) => { intent!(@direct SetZoomNormalized, set_normalized) };
    ($kind:ident, Zoom, tele) => { intent!(@direction DriveZoom, "drive", "in") };
    ($kind:ident, Zoom, wide) => { intent!(@direction DriveZoom, "drive", "out") };
    ($kind:ident, Zoom, tele_variable) => { intent!($kind, Zoom, tele) };
    ($kind:ident, Zoom, wide_variable) => { intent!($kind, Zoom, wide) };
    ($kind:ident, Zoom, tele_high_resolution) => { intent!(@direction DriveZoomHighResolution, "drive_high_resolution", "in") };
    ($kind:ident, Zoom, wide_high_resolution) => { intent!(@direction DriveZoomHighResolution, "drive_high_resolution", "out") };
    ($kind:ident, Focus, set_position) => { intent!(@direct SetFocus, set_position) };
    ($kind:ident, Focus, near) => { intent!(@direction DriveFocus, "drive", "near") };
    ($kind:ident, Focus, far) => { intent!(@direction DriveFocus, "drive", "far") };
    ($kind:ident, Focus, near_variable) => { intent!($kind, Focus, near) };
    ($kind:ident, Focus, far_variable) => { intent!($kind, Focus, far) };
    ($kind:ident, Focus, push_auto_focus_press) => { intent!(@direct HoldAutoFocus, hold_auto_focus) };
    ($kind:ident, PanTilt, absolute) => { intent!(@direct SetPanTilt, set_position) };
    ($kind:ident, PanTilt, relative) => { intent!(@direct OffsetPanTilt, offset) };
    ($kind:ident, PanTilt, drive) => { intent!(@direct DrivePanTilt, drive) };
    ($kind:ident, Menu, navigate) => { intent!(@direct NavigateMenu, navigate) };
    ($kind:ident, Presets, recall) => { intent!(@direct RecallPreset, recall) };
    ($kind:ident, Presets, store) => { intent!(@direct StorePreset, store) };
    ($kind:ident, Presets, clear) => { intent!(@direct ClearPreset, clear) };
    ($kind:ident, System, save_settings) => { intent!(@direct SaveSettings, save_settings) };
    ($kind:ident, $noun:ident, $method:ident) => {
        Intent::new(ToolId::$noun, stringify!($method), Selector::Action)
    };
}
pub(super) use intent;
