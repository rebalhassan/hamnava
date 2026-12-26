//! Capability probing: asks the session's desktop portal which interfaces it
//! actually serves, instead of assuming. Capture, input and hotkeys all go
//! through portals, so a present portal is what makes them usable.
use ashpd::zbus;
use hamnava_platform::{BackendProbe, Capability, CapabilityStatus};

use crate::shell::{self, has_owner};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const DESKTOP_PATH: &str = "/org/freedesktop/portal/desktop";

/// What the session bus says about this desktop.
// Independent yes/no answers from the bus, not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// `org.freedesktop.portal.ScreenCast` is served.
    pub screencast: bool,
    /// `org.freedesktop.portal.RemoteDesktop` is served.
    pub remote_desktop: bool,
    /// `org.freedesktop.portal.GlobalShortcuts` is served.
    pub global_shortcuts: bool,
    /// GNOME Shell (Mutter) is the compositor: no `wlr-layer-shell`.
    pub gnome_shell: bool,
    /// The Hamnava GNOME extension is running.
    pub hamnava_shell: bool,
    /// The Hamnava GNOME extension is on disk, running or not.
    pub extension_installed: bool,
}

/// Queries the session bus. Every failure reads as "not there".
pub fn gather() -> Facts {
    let installed = shell::extension_dir().is_some_and(|dir| dir.join("metadata.json").exists());
    Facts {
        extension_installed: installed,
        ..shell::block_on(query()).unwrap_or_default()
    }
}

async fn query() -> Facts {
    let Ok(bus) = zbus::Connection::session().await else {
        return Facts::default();
    };
    Facts {
        screencast: has_portal(&bus, "ScreenCast").await,
        remote_desktop: has_portal(&bus, "RemoteDesktop").await,
        global_shortcuts: has_portal(&bus, "GlobalShortcuts").await,
        gnome_shell: has_owner(&bus, "org.gnome.Shell").await,
        hamnava_shell: has_owner(&bus, "com.rebal.hamnava.Shell").await,
        extension_installed: false,
    }
}

async fn has_portal(bus: &zbus::Connection, name: &str) -> bool {
    let interface = format!("org.freedesktop.portal.{name}");
    let Ok(proxy) = zbus::Proxy::new(bus, DESKTOP, DESKTOP_PATH, interface).await else {
        return false;
    };
    proxy
        .get_property::<u32>("version")
        .await
        .is_ok_and(|version| version > 0)
}

/// Maps bus facts to the six capability statuses.
pub fn statuses(facts: Facts, capture_built: bool) -> Vec<BackendProbe> {
    let portal = |present: bool, name: &str| {
        if present {
            CapabilityStatus::Available
        } else {
            CapabilityStatus::Unavailable {
                reason: format!("the desktop portal does not provide {name}"),
            }
        }
    };
    let overlay = if facts.hamnava_shell || !facts.gnome_shell {
        CapabilityStatus::Available
    } else if facts.extension_installed {
        CapabilityStatus::Degraded {
            reason: "log out and back in to finish installing GNOME integration".to_string(),
        }
    } else {
        CapabilityStatus::Degraded {
            reason: "GNOME has no wlr-layer-shell: the pet is a normal window that \
                     cannot place itself or stay above other windows"
                .to_string(),
        }
    };
    let pointer = if facts.hamnava_shell {
        CapabilityStatus::Available
    } else {
        CapabilityStatus::Unavailable {
            reason: "Wayland exposes no global cursor position".to_string(),
        }
    };
    let capture = if capture_built {
        portal(facts.screencast, "ScreenCast")
    } else {
        CapabilityStatus::Unavailable {
            reason: "built without the capture feature".to_string(),
        }
    };
    vec![
        BackendProbe {
            capability: Capability::OverlayWindow,
            status: overlay,
        },
        BackendProbe {
            capability: Capability::PointerTracking,
            status: pointer,
        },
        BackendProbe {
            capability: Capability::GlobalHotkey,
            status: portal(facts.global_shortcuts, "GlobalShortcuts"),
        },
        BackendProbe {
            capability: Capability::ScreenCapture,
            status: capture,
        },
        BackendProbe {
            capability: Capability::SyntheticInput,
            status: portal(
                facts.remote_desktop && facts.screencast,
                "RemoteDesktop and ScreenCast",
            ),
        },
        BackendProbe {
            capability: Capability::AppLaunchInfo,
            status: CapabilityStatus::Available,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(probes: &[BackendProbe], capability: Capability) -> &CapabilityStatus {
        &probes
            .iter()
            .find(|p| p.capability == capability)
            .expect("all six capabilities are reported")
            .status
    }

    const ALL_PORTALS: Facts = Facts {
        screencast: true,
        remote_desktop: true,
        global_shortcuts: true,
        gnome_shell: false,
        hamnava_shell: false,
        extension_installed: false,
    };

    #[test]
    fn overlay_available_with_shell() {
        let probes = statuses(
            Facts {
                hamnava_shell: true,
                gnome_shell: true,
                ..ALL_PORTALS
            },
            true,
        );
        assert_eq!(
            status(&probes, Capability::OverlayWindow),
            &CapabilityStatus::Available
        );
        assert_eq!(
            status(&probes, Capability::PointerTracking),
            &CapabilityStatus::Available
        );
    }

    #[test]
    fn installed_but_not_loaded_says_log_out() {
        let probes = statuses(
            Facts {
                extension_installed: true,
                gnome_shell: true,
                ..ALL_PORTALS
            },
            true,
        );
        assert!(matches!(
            status(&probes, Capability::OverlayWindow),
            CapabilityStatus::Degraded { reason } if reason.contains("log out and back in")
        ));
    }

    #[test]
    fn portals_present_make_portal_capabilities_available() {
        let probes = statuses(ALL_PORTALS, true);
        assert_eq!(probes.len(), 6);
        for capability in [
            Capability::OverlayWindow,
            Capability::GlobalHotkey,
            Capability::ScreenCapture,
            Capability::SyntheticInput,
            Capability::AppLaunchInfo,
        ] {
            assert_eq!(status(&probes, capability), &CapabilityStatus::Available);
        }
        assert!(matches!(
            status(&probes, Capability::PointerTracking),
            CapabilityStatus::Unavailable { .. }
        ));
    }

    #[test]
    fn gnome_degrades_overlay_only() {
        let probes = statuses(
            Facts {
                gnome_shell: true,
                ..ALL_PORTALS
            },
            true,
        );
        assert!(matches!(
            status(&probes, Capability::OverlayWindow),
            CapabilityStatus::Degraded { .. }
        ));
        assert_eq!(
            status(&probes, Capability::ScreenCapture),
            &CapabilityStatus::Available
        );
    }

    #[test]
    fn missing_portals_are_unavailable() {
        let probes = statuses(Facts::default(), true);
        for capability in [
            Capability::GlobalHotkey,
            Capability::ScreenCapture,
            Capability::SyntheticInput,
        ] {
            assert!(matches!(
                status(&probes, capability),
                CapabilityStatus::Unavailable { .. }
            ));
        }
    }

    #[test]
    fn input_needs_screencast_for_coordinates() {
        let probes = statuses(
            Facts {
                screencast: false,
                ..ALL_PORTALS
            },
            true,
        );
        assert!(matches!(
            status(&probes, Capability::SyntheticInput),
            CapabilityStatus::Unavailable { .. }
        ));
    }

    #[test]
    fn capture_off_without_the_feature() {
        let probes = statuses(ALL_PORTALS, false);
        assert!(matches!(
            status(&probes, Capability::ScreenCapture),
            CapabilityStatus::Unavailable { .. }
        ));
    }
}
