//! Folds `BackendProbe` results into a `Tier`, per the classification rule
//! in `PRD_Hamnava_v1.0.md` §6's tier table: Tier 1 (Full) requires every
//! capability `Available`; Tier 3 (Minimal) is C1 (`OverlayWindow`) *and*
//! C2 (`PointerTracking`) both `Unavailable`; everything else is Tier 2
//! (Reduced). This reproduces the KDE Plasma 6 Wayland worked example in
//! `DESIGN_Core.md` §6.1 exactly.
use serde::{Deserialize, Serialize};

use crate::capability::{
    AppLauncher, BackendProbe, Capability, CapabilityStatus, HotkeyRegistrar, InputInjector,
    PlatformBackend, PointerTracker, ScreenCapturer,
};

/// The platform capability tier, coarsest-first for `Ord` (`Full < Reduced
/// < Minimal` by declaration order is intentionally not relied upon
/// anywhere; comparisons should match on the enum, not order it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// All six capabilities are `Available`.
    Full,
    /// Some capabilities are unavailable, but not both C1 and C2.
    Reduced,
    /// Both C1 (`OverlayWindow`) and C2 (`PointerTracking`) are unavailable.
    Minimal,
}

/// A tier classification bundled with the probes that produced it, so the
/// UI can render per-capability reasons verbatim (FR-15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierReport {
    /// The classified tier.
    pub tier: Tier,
    /// The individual capability probes the classification was derived from.
    pub probes: Vec<BackendProbe>,
}

/// Stateless — `detect`/`classify` are associated functions, not methods,
/// since there is no detector state to hold in M1.
pub struct TierDetector;

impl TierDetector {
    /// Probes `backend` and classifies the result into a `TierReport`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform::{NullBackend, TierDetector, Tier};
    ///
    /// let backend = NullBackend::new("no display server detected");
    /// let report = TierDetector::detect(&backend);
    /// assert_eq!(report.tier, Tier::Minimal);
    /// ```
    #[must_use]
    pub fn detect(backend: &dyn PlatformBackend) -> TierReport {
        let probes = backend.probe();
        let tier = Self::classify(&probes);
        TierReport { tier, probes }
    }

    /// Applies the PRD §6 tier rule to an already-probed capability list.
    /// Exposed separately from `detect` so the rule can be unit-tested
    /// against hand-built probe lists without a `PlatformBackend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform::{BackendProbe, Capability, CapabilityStatus, Tier, TierDetector};
    ///
    /// // C1 unavailable but C2 available: not both C1 and C2 are
    /// // unavailable, so this classifies as Reduced rather than Minimal.
    /// let probes = vec![
    ///     BackendProbe {
    ///         capability: Capability::OverlayWindow,
    ///         status: CapabilityStatus::Unavailable {
    ///             reason: "no compositor support".to_string(),
    ///         },
    ///     },
    ///     BackendProbe {
    ///         capability: Capability::PointerTracking,
    ///         status: CapabilityStatus::Available,
    ///     },
    /// ];
    /// let tier = TierDetector::classify(&probes);
    /// assert_eq!(tier, Tier::Reduced);
    /// ```
    #[must_use]
    pub fn classify(probes: &[BackendProbe]) -> Tier {
        let is_available = |capability: Capability| {
            probes
                .iter()
                .any(|p| p.capability == capability && p.status == CapabilityStatus::Available)
        };
        let all_available = probes
            .iter()
            .all(|p| p.status == CapabilityStatus::Available);
        if all_available {
            return Tier::Full;
        }
        let overlay_and_pointer_unavailable =
            !is_available(Capability::OverlayWindow) && !is_available(Capability::PointerTracking);
        if overlay_and_pointer_unavailable {
            Tier::Minimal
        } else {
            Tier::Reduced
        }
    }
}

/// Reports every capability `Unavailable` with the same reason.
///
/// Used per `DESIGN_Core.md` §6.2 when neither `WAYLAND_DISPLAY` nor
/// `DISPLAY` is set — "no display server". Also the smallest useful
/// `PlatformBackend` for tests that don't care about a specific
/// compositor.
pub struct NullBackend {
    reason: String,
}

impl NullBackend {
    /// Creates a `NullBackend` that reports every capability `Unavailable`
    /// with `reason`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform::NullBackend;
    ///
    /// let backend = NullBackend::new("no display server detected");
    /// ```
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl PlatformBackend for NullBackend {
    fn probe(&self) -> Vec<BackendProbe> {
        [
            Capability::OverlayWindow,
            Capability::PointerTracking,
            Capability::GlobalHotkey,
            Capability::ScreenCapture,
            Capability::SyntheticInput,
            Capability::AppLaunchInfo,
        ]
        .into_iter()
        .map(|capability| BackendProbe {
            capability,
            status: CapabilityStatus::Unavailable {
                reason: self.reason.clone(),
            },
        })
        .collect()
    }

    fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
        None
    }

    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        None
    }

    fn injector(&self) -> Option<Box<dyn InputInjector>> {
        None
    }

    fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
        None
    }

    fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(capability: Capability, status: CapabilityStatus) -> BackendProbe {
        BackendProbe { capability, status }
    }

    fn available(capability: Capability) -> BackendProbe {
        probe(capability, CapabilityStatus::Available)
    }

    fn unavailable(capability: Capability) -> BackendProbe {
        probe(
            capability,
            CapabilityStatus::Unavailable {
                reason: "test".to_string(),
            },
        )
    }

    #[test]
    fn all_available_is_tier_full() {
        let probes = vec![
            available(Capability::OverlayWindow),
            available(Capability::PointerTracking),
            available(Capability::GlobalHotkey),
            available(Capability::ScreenCapture),
            available(Capability::SyntheticInput),
            available(Capability::AppLaunchInfo),
        ];
        assert_eq!(TierDetector::classify(&probes), Tier::Full);
    }

    #[test]
    fn kde_plasma_6_wayland_worked_example_is_tier_minimal() {
        // DESIGN_Core.md §6.1's worked example: C1/C2/C6 unavailable,
        // C3/C4/C5 available -> Tier 3 Minimal, because C1 *and* C2 are
        // both unavailable (PRD §6 tier table).
        let probes = vec![
            unavailable(Capability::OverlayWindow),
            unavailable(Capability::PointerTracking),
            available(Capability::GlobalHotkey),
            available(Capability::ScreenCapture),
            available(Capability::SyntheticInput),
            unavailable(Capability::AppLaunchInfo),
        ];
        assert_eq!(TierDetector::classify(&probes), Tier::Minimal);
    }

    #[test]
    fn only_c1_unavailable_is_tier_reduced() {
        let probes = vec![
            unavailable(Capability::OverlayWindow),
            available(Capability::PointerTracking),
            available(Capability::GlobalHotkey),
            available(Capability::ScreenCapture),
            available(Capability::SyntheticInput),
            available(Capability::AppLaunchInfo),
        ];
        assert_eq!(TierDetector::classify(&probes), Tier::Reduced);
    }

    #[test]
    fn null_backend_reports_every_capability_unavailable_with_its_reason() {
        let backend = NullBackend::new("no display server detected");
        let report = TierDetector::detect(&backend);
        assert_eq!(report.tier, Tier::Minimal);
        assert_eq!(report.probes.len(), 6);
        for probe in &report.probes {
            assert_eq!(
                probe.status,
                CapabilityStatus::Unavailable {
                    reason: "no display server detected".to_string()
                }
            );
        }
        assert!(backend.hotkeys().is_none());
    }
}
