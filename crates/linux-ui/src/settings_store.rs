use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(all(target_os = "linux", feature = "gtk"))]
const O_NOFOLLOW_FLAG: i32 = libc::O_NOFOLLOW;

#[cfg(not(all(target_os = "linux", feature = "gtk")))]
const O_NOFOLLOW_FLAG: i32 = non_gtk_o_nofollow();

#[allow(dead_code)]
const fn non_gtk_o_nofollow() -> i32 {
    #[cfg(target_os = "macos")]
    {
        0x0100
    }
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64",
        )
    ))]
    {
        0o100_000
    }
    #[cfg(all(
        target_os = "linux",
        not(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64",
        ))
    ))]
    {
        0o400_000
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        0
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

use serde_json::{Value, json};

use crate::island::region::LayoutMode;
use crate::island::surface::SurfaceMode;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Finish {
    #[default]
    Graphite,
    Liquid,
    Noir,
}

impl Finish {
    pub const ALL: [Self; 3] = [Self::Graphite, Self::Liquid, Self::Noir];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Graphite => "graphite",
            Self::Liquid => "liquid",
            Self::Noir => "noir",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Graphite => "Graphite",
            Self::Liquid => "Liquid",
            Self::Noir => "Noir",
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Graphite => "obsidian-graphite",
            Self::Liquid => "obsidian-liquid",
            Self::Noir => "obsidian-noir",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s {
            "liquid" => Self::Liquid,
            "noir" => Self::Noir,
            _ => Self::Graphite,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfacePreference {
    #[default]
    Auto,
    Tint,
    Solid,
}

impl SurfacePreference {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Tint, Self::Solid];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Tint => "tint",
            Self::Solid => "solid",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Tint => "Tint",
            Self::Solid => "Solid",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s {
            "tint" => Self::Tint,
            "solid" => Self::Solid,
            _ => Self::Auto,
        }
    }

    pub fn resolve(self, probed: SurfaceMode) -> SurfaceMode {
        match self {
            Self::Auto => probed,
            Self::Tint => SurfaceMode::Glass,
            Self::Solid => SurfaceMode::Solid,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IslandMode {
    #[default]
    Auto,
    TopNotch,
    Floating,
}

impl IslandMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::TopNotch, Self::Floating];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::TopNotch => "top-notch",
            Self::Floating => "floating",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::TopNotch => "Top Notch",
            Self::Floating => "Floating",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s {
            "top-notch" => Self::TopNotch,
            "floating" => Self::Floating,
            _ => Self::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShortcutStyle {
    #[default]
    Auto,
    Mac,
    Linux,
}

impl ShortcutStyle {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Mac, Self::Linux];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Mac => "mac",
            Self::Linux => "linux",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Mac => "⌘ (macOS)",
            Self::Linux => "Ctrl (Linux)",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s {
            "mac" => Self::Mac,
            "linux" => Self::Linux,
            _ => Self::Auto,
        }
    }

    pub fn use_mac(self, detected: bool) -> bool {
        match self {
            Self::Auto => detected,
            Self::Mac => true,
            Self::Linux => false,
        }
    }
}

fn identifier_generation(model: &str, prefix: &str) -> Option<u32> {
    let rest = &model[model.find(prefix)? + prefix.len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    rest[digits.len()..]
        .starts_with(',')
        .then(|| digits.parse().ok())
        .flatten()
}

/// Whether a device-tree model or DMI product name names an Apple laptop with a camera notch.
pub fn model_has_notch(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|t| !t.is_empty())
        .collect();
    let year = |from: u32| {
        tokens
            .iter()
            .filter_map(|t| t.parse::<u32>().ok())
            .any(|y| (from..=2030).contains(&y))
    };
    if lower.contains("macbook air") {
        return tokens
            .iter()
            .any(|t| matches!(*t, "m2" | "m3" | "m4" | "m5"))
            || year(2022);
    }
    if lower.contains("macbook pro") {
        return (lower.contains("14-inch") || lower.contains("16-inch")) && year(2021);
    }
    identifier_generation(&lower, "macbookair").is_some_and(|n| n >= 11)
        || identifier_generation(&lower, "macbookpro").is_some_and(|n| n >= 18)
}

pub fn detect_hardware_notch() -> bool {
    [
        "/sys/firmware/devicetree/base/model",
        "/sys/class/dmi/id/product_name",
    ]
    .iter()
    .filter_map(|path| fs::read_to_string(path).ok())
    .any(|text| model_has_notch(text.trim_matches(|c: char| c == '\0' || c.is_whitespace())))
}

/// Whether Hyprland bindings remap Super chords to Ctrl for apps, as a macOS-style keyboard does.
pub fn bindings_use_macos_style(bindings_lua: &str) -> bool {
    bindings_lua.lines().any(|line| {
        let code = line.split("--").next().unwrap_or_default();
        let code = code
            .split('#')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        code.contains("mac_app_key")
            || ((code.contains("sendshortcut") || code.contains("send_key_state"))
                && code.contains("ctrl"))
    })
}

pub fn detect_macos_shortcuts() -> bool {
    let absolute = |v: std::ffi::OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    let candidates = [
        std::env::var_os("XDG_CONFIG_HOME")
            .and_then(absolute)
            .map(|d| d.join("hypr/bindings.lua")),
        std::env::var_os("HOME")
            .and_then(absolute)
            .map(|h| h.join(".config/hypr/bindings.lua")),
    ];
    candidates
        .iter()
        .flatten()
        .filter_map(|path| fs::read_to_string(path).ok())
        .any(|text| bindings_use_macos_style(&text))
        || detect_hardware_notch()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RendererChoice {
    #[default]
    Cairo,
    Ngl,
}

impl RendererChoice {
    pub const ALL: [Self; 2] = [Self::Cairo, Self::Ngl];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Cairo => "cairo",
            Self::Ngl => "ngl",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Cairo => "Cairo (CPU)",
            Self::Ngl => "NGL (GPU)",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s {
            "ngl" => Self::Ngl,
            _ => Self::Cairo,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub finish: Finish,
    pub surface: SurfacePreference,
    pub island_mode: IslandMode,
    pub notch_width: i32,
    pub shortcut_style: ShortcutStyle,
    pub renderer: RendererChoice,
    pub dim_resting_pill: bool,
    pub preferred_monitor: Option<String>,
    pub clipboard_max_items: usize,
    pub clipboard_retention_days: u32,
    pub day_ics_paths: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            finish: Finish::Graphite,
            surface: SurfacePreference::Auto,
            island_mode: IslandMode::Auto,
            notch_width: 180,
            shortcut_style: ShortcutStyle::Auto,
            renderer: RendererChoice::Cairo,
            dim_resting_pill: false,
            preferred_monitor: None,
            clipboard_max_items: 200,
            clipboard_retention_days: 30,
            day_ics_paths: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn resolved_layout_mode(&self, built_in_monitor: bool, hardware_notch: bool) -> LayoutMode {
        let notch = LayoutMode::TopNotch {
            notch_width: self.notch_width.clamp(80, 360),
        };
        match self.island_mode {
            IslandMode::Auto if built_in_monitor && hardware_notch => notch,
            IslandMode::Auto | IslandMode::Floating => LayoutMode::Floating,
            IslandMode::TopNotch => notch,
        }
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "version": 1,
            "finish": self.finish.slug(),
            "surface": self.surface.slug(),
            "island_mode": self.island_mode.slug(),
            "notch_width": self.notch_width.clamp(80, 360),
            "shortcut_style": self.shortcut_style.slug(),
            "renderer": self.renderer.slug(),
            "dim_resting_pill": self.dim_resting_pill,
            "preferred_monitor": self.preferred_monitor,
            "clipboard_max_items": self.clipboard_max_items.clamp(20, 2000),
            "clipboard_retention_days": self.clipboard_retention_days,
            "day_ics_paths": self.day_ics_paths,
        })
    }

    pub fn from_json_str(text: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Self::default();
        };
        let Some(obj) = value.as_object() else {
            return Self::default();
        };
        let mut settings = Self::default();
        if let Some(s) = obj.get("finish").and_then(Value::as_str) {
            settings.finish = Finish::from_slug(s);
        }
        if let Some(s) = obj.get("surface").and_then(Value::as_str) {
            settings.surface = SurfacePreference::from_slug(s);
        }
        if let Some(s) = obj.get("island_mode").and_then(Value::as_str) {
            settings.island_mode = IslandMode::from_slug(s);
        }
        if let Some(n) = obj.get("notch_width").and_then(Value::as_i64) {
            settings.notch_width = (n as i32).clamp(80, 360);
        }
        if let Some(s) = obj.get("shortcut_style").and_then(Value::as_str) {
            settings.shortcut_style = ShortcutStyle::from_slug(s);
        }
        if let Some(s) = obj.get("renderer").and_then(Value::as_str) {
            settings.renderer = RendererChoice::from_slug(s);
        }
        if let Some(b) = obj.get("dim_resting_pill").and_then(Value::as_bool) {
            settings.dim_resting_pill = b;
        }
        if let Some(m) = obj.get("preferred_monitor").and_then(Value::as_str) {
            let trimmed = m.trim();
            if !trimmed.is_empty() {
                settings.preferred_monitor = Some(trimmed.to_owned());
            }
        }
        if let Some(n) = obj.get("clipboard_max_items").and_then(Value::as_u64) {
            settings.clipboard_max_items = (n as usize).clamp(20, 2000);
        }
        if let Some(n) = obj.get("clipboard_retention_days").and_then(Value::as_u64) {
            settings.clipboard_retention_days = (n as u32).min(3650);
        }
        if let Some(arr) = obj.get("day_ics_paths").and_then(Value::as_array) {
            settings.day_ics_paths = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .take(32)
                .collect();
        }
        settings
    }
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Some(p.join("islandcast"));
        }
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    let p = PathBuf::from(home);
    p.is_absolute()
        .then(|| p.join(".config").join("islandcast"))
}

pub fn data_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            return Some(p.join("islandcast"));
        }
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    let p = PathBuf::from(home);
    p.is_absolute()
        .then(|| p.join(".local").join("share").join("islandcast"))
}

pub fn settings_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.json"))
}

pub fn load_settings(path: &Path) -> AppSettings {
    fs::read_to_string(path)
        .map(|text| AppSettings::from_json_str(&text))
        .unwrap_or_default()
}

pub fn save_settings(path: &Path, settings: &AppSettings) -> io::Result<()> {
    let body = serde_json::to_vec_pretty(&settings.to_json_value())
        .map_err(|err| io::Error::other(err.to_string()))?;
    atomic_write_private(path, &body)
}

pub fn atomic_write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to overwrite symlink target",
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        if !parent.exists() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        } else if fs::symlink_metadata(parent)?.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to write inside symlink directory",
            ));
        } else {
            let mode = fs::metadata(parent)?.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
            }
        }
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW_FLAG)
        .open(&tmp)?;
    let write_res = (|| -> io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Ok(dir) = fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_clamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = AppSettings {
            finish: Finish::Noir,
            surface: SurfacePreference::Solid,
            island_mode: IslandMode::TopNotch,
            notch_width: 210,
            shortcut_style: ShortcutStyle::Mac,
            renderer: RendererChoice::Ngl,
            dim_resting_pill: true,
            preferred_monitor: Some("eDP-1".into()),
            clipboard_max_items: 500,
            clipboard_retention_days: 90,
            day_ics_paths: vec!["/tmp/work.ics".into()],
        };
        save_settings(&path, &original).unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded, original);

        fs::write(&path, "not valid json").unwrap();
        assert_eq!(load_settings(&path), AppSettings::default());

        let clamped = AppSettings::from_json_str(
            r#"{"notch_width": 9999, "clipboard_max_items": 2, "finish": "liquid"}"#,
        );
        assert_eq!(clamped.notch_width, 360);
        assert_eq!(clamped.clipboard_max_items, 20);
        assert_eq!(clamped.finish, Finish::Liquid);
    }

    #[test]
    fn atomic_write_private_sets_0600_and_refuses_symlink_target() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("secret.json");
        atomic_write_private(&target, b"{}").unwrap();
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let victim = dir.path().join("victim.txt");
        fs::write(&victim, "keep").unwrap();
        let link = dir.path().join("link.json");
        symlink(&victim, &link).unwrap();
        assert!(
            atomic_write_private(&link, b"overwrite").is_err(),
            "atomic_write_private must refuse symlink target"
        );
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
        #[cfg(all(target_os = "linux", feature = "gtk"))]
        assert_eq!(non_gtk_o_nofollow(), libc::O_NOFOLLOW);
    }

    #[test]
    fn island_mode_auto_resolves_notch_only_on_notched_built_in_panel() {
        let mut s = AppSettings::default();
        assert_eq!(s.island_mode, IslandMode::Auto);
        let notch = LayoutMode::TopNotch { notch_width: 180 };
        assert_eq!(s.resolved_layout_mode(true, true), notch);
        assert_eq!(s.resolved_layout_mode(false, true), LayoutMode::Floating);
        assert_eq!(s.resolved_layout_mode(true, false), LayoutMode::Floating);
        s.island_mode = IslandMode::TopNotch;
        s.notch_width = 9999;
        assert_eq!(
            s.resolved_layout_mode(false, false),
            LayoutMode::TopNotch { notch_width: 360 }
        );
        s.island_mode = IslandMode::Floating;
        assert_eq!(s.resolved_layout_mode(true, true), LayoutMode::Floating);
        for mode in IslandMode::ALL {
            assert_eq!(IslandMode::from_slug(mode.slug()), mode);
        }
        assert_eq!(
            AppSettings::from_json_str(r#"{"island_mode":"floating"}"#).island_mode,
            IslandMode::Floating
        );
        assert_eq!(
            AppSettings::from_json_str(r#"{"island_mode":"bogus"}"#).island_mode,
            IslandMode::Auto
        );
    }

    #[test]
    fn notched_apple_models_are_detected() {
        for model in [
            "Apple MacBook Air (13-inch, M4, 2025)",
            "Apple MacBook Air (15-inch, M3, 2024)",
            "Apple MacBook Air (13-inch, M2, 2022)",
            "MacBookAir11,1",
            "Apple MacBook Pro (14-inch, M1 Pro, 2021)",
            "Apple MacBook Pro (16-inch, M3 Max, 2023)",
            "MacBookPro18,3",
        ] {
            assert!(model_has_notch(model), "{model}");
        }
        for model in [
            "ThinkPad X1 Carbon Gen 11",
            "Apple MacBook Pro (13-inch, M1, 2020)",
            "Apple MacBook Air (M1, 2020)",
            "MacBookAir10,1",
            "MacBookPro17,1",
            "Apple MacBook Pro (16-inch, 2019)",
            "",
        ] {
            assert!(!model_has_notch(model), "{model}");
        }
    }

    #[test]
    fn shortcut_style_round_trips_and_detects_mac_bindings() {
        assert_eq!(AppSettings::default().shortcut_style, ShortcutStyle::Auto);
        for style in ShortcutStyle::ALL {
            assert_eq!(ShortcutStyle::from_slug(style.slug()), style);
        }
        assert_eq!(
            AppSettings::from_json_str(r#"{"shortcut_style":"linux"}"#).shortcut_style,
            ShortcutStyle::Linux
        );
        assert_eq!(
            AppSettings::from_json_str("{}").shortcut_style,
            ShortcutStyle::Auto
        );
        assert!(ShortcutStyle::Auto.use_mac(true));
        assert!(!ShortcutStyle::Auto.use_mac(false));
        assert!(ShortcutStyle::Mac.use_mac(false));
        assert!(!ShortcutStyle::Linux.use_mac(true));

        assert!(bindings_use_macos_style(
            "local mac = require(\"omarchy.mac_app_key\")\nmac.bind(\"C\")\n"
        ));
        assert!(bindings_use_macos_style(
            "hl.bind(\"SUPER + C\", hl.dsp.sendshortcut(\"CTRL\", \"C\"))\n"
        ));
        assert!(!bindings_use_macos_style(
            "-- mac_app_key disabled\nhl.bind(\"SUPER + RETURN\", hl.dsp.exec(\"alacritty\"))\n"
        ));
        assert!(!bindings_use_macos_style(""));
    }
}
