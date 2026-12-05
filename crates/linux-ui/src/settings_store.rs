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
    Floating,
    TopNotch,
}

impl IslandMode {
    pub const ALL: [Self; 2] = [Self::Floating, Self::TopNotch];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::TopNotch => "top-notch",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Floating => "Floating",
            Self::TopNotch => "Top Notch",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s {
            "top-notch" => Self::TopNotch,
            _ => Self::Floating,
        }
    }

    pub fn layout_mode(self, notch_width: i32) -> LayoutMode {
        match self {
            Self::Floating => LayoutMode::Floating,
            Self::TopNotch => LayoutMode::TopNotch {
                notch_width: notch_width.clamp(80, 360),
            },
        }
    }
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
            island_mode: IslandMode::Floating,
            notch_width: 180,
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
    pub fn layout_mode(&self) -> LayoutMode {
        self.island_mode.layout_mode(self.notch_width)
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "version": 1,
            "finish": self.finish.slug(),
            "surface": self.surface.slug(),
            "island_mode": self.island_mode.slug(),
            "notch_width": self.notch_width.clamp(80, 360),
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
}
