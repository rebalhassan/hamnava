//! Platform capability traits and tier detection. A missing capability is
//! always a value (`CapabilityStatus::Unavailable`), never a panic and
//! never a `todo!()`. See `DESIGN_Core.md` §6.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod accelerator;
mod capability;
mod capture_gate;
mod controls;
mod hold;
pub use hold::{HotkeyEdge, HotkeyHold};
mod system;
mod tier;
pub mod worker;

pub use accelerator::{canonical_shortcuts, Accelerator, AcceleratorError, Key, Modifiers};
pub use capability::{
    valid_app_id, AppLauncher, BackendProbe, Capability, CapabilityStatus, CaptureFrame,
    CaptureRequest, CaptureSession, ForegroundWindowInfo, HotkeyCallback, HotkeyEdgeCallback,
    HotkeyError, HotkeyRegistrar, InputInjector, InputSafetySnapshot, InputSensitivity,
    MonitorBounds, MonitorIdRef, MouseButton, PlatformBackend, PlatformError, PointerSample,
    PointerTracker, ScreenCapturer, WindowManager, WindowSummary,
};
pub use capture_gate::{capture_turn, watch_captures, CapturePhase, CaptureTurn};
pub use controls::{
    ActOutcome, ControlKey, ControlNode, ControlOrigin, ControlRole, ControlSource, ControlTarget,
    ControlVerb, WindowControls,
};
pub use system::{SettingsPage, SystemCommand, SystemControl};
pub use tier::{NullBackend, Tier, TierDetector, TierReport};
