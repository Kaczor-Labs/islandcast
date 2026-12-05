use std::path::Path;

use islandcast_linux::{hyprland, omarchy};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceMode {
    Glass,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceSignals {
    pub hyprland_signature: bool,
    pub blur_enabled: Option<bool>,
    pub software_rendering: bool,
    pub omarchy_tiny: bool,
    pub reduce_transparency: bool,
}

pub fn resolve_surface_mode(signals: &SurfaceSignals) -> SurfaceMode {
    if signals.hyprland_signature
        && signals.blur_enabled == Some(true)
        && !signals.software_rendering
        && !signals.omarchy_tiny
        && !signals.reduce_transparency
    {
        SurfaceMode::Glass
    } else {
        SurfaceMode::Solid
    }
}

/// Probes the live session once (at start and on `Event::ConfigReloaded`). Never polls and never
/// applies `PillOpacity`.
pub fn probe_surface_mode(reduce_transparency: bool) -> SurfaceMode {
    let omarchy_tiny = std::env::var_os("OMARCHY_TINY").is_some_and(|v| v == "1");
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE");
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    let instance_dir = sig
        .as_deref()
        .zip(runtime.as_deref())
        .and_then(|(s, r)| hyprland::instance_dir(Path::new(r), s));
    let signals = match instance_dir {
        Some(dir) => SurfaceSignals {
            hyprland_signature: true,
            blur_enabled: hyprland::Hyprland::new(&dir).blur_enabled().ok(),
            software_rendering: omarchy::software_rendering(&dir),
            omarchy_tiny,
            reduce_transparency,
        },
        None => SurfaceSignals {
            hyprland_signature: false,
            blur_enabled: None,
            software_rendering: false,
            omarchy_tiny,
            reduce_transparency,
        },
    };
    resolve_surface_mode(&signals)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_only_when_all_signals_allow_blur() {
        let glass = SurfaceSignals {
            hyprland_signature: true,
            blur_enabled: Some(true),
            software_rendering: false,
            omarchy_tiny: false,
            reduce_transparency: false,
        };
        assert_eq!(resolve_surface_mode(&glass), SurfaceMode::Glass);

        assert_eq!(
            resolve_surface_mode(&SurfaceSignals {
                hyprland_signature: false,
                ..glass
            }),
            SurfaceMode::Solid
        );
        assert_eq!(
            resolve_surface_mode(&SurfaceSignals {
                blur_enabled: Some(false),
                ..glass
            }),
            SurfaceMode::Solid
        );
        assert_eq!(
            resolve_surface_mode(&SurfaceSignals {
                blur_enabled: None,
                ..glass
            }),
            SurfaceMode::Solid
        );
        assert_eq!(
            resolve_surface_mode(&SurfaceSignals {
                software_rendering: true,
                ..glass
            }),
            SurfaceMode::Solid
        );
        assert_eq!(
            resolve_surface_mode(&SurfaceSignals {
                omarchy_tiny: true,
                ..glass
            }),
            SurfaceMode::Solid
        );
        assert_eq!(
            resolve_surface_mode(&SurfaceSignals {
                reduce_transparency: true,
                ..glass
            }),
            SurfaceMode::Solid
        );
    }
}
