use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use islandcast_core::launcher::index::{Entry, Index, Kind};
use islandcast_core::script_commands::{self, ScriptCommand};
use islandcast_linux::desktop::{self, DesktopEntry};
use islandcast_linux::hyprland::{Direction, Hyprland, Region, WindowCommand, window_plan};

pub const CMD_OMARCHY_MENU: &str = "command:omarchy-menu";
pub const CMD_WAITING: &str = "command:waiting";
pub const CMD_CLIPBOARD: &str = "command:clipboard";
pub const CMD_EMOJI: &str = "command:emoji";
pub const CMD_AI_USAGE: &str = "command:ai-usage";
pub const CMD_NOW_PLAYING: &str = "command:now-playing";
pub const CMD_TIMER: &str = "command:timer";
pub const CMD_ALARM: &str = "command:alarm";
pub const CMD_SYSTEM: &str = "command:system";
pub const CMD_DAY: &str = "command:day";
pub const CMD_SETTINGS: &str = "command:settings";
pub const CMD_CAPTURE_TEXT: &str = "command:capture-text";
pub const CMD_CAPTURE_SCREENSHOT: &str = "command:capture-screenshot";
pub const CMD_PICK_COLOR: &str = "command:pick-color";
pub const CMD_VOLUME_UP: &str = "command:volume-up";
pub const CMD_VOLUME_DOWN: &str = "command:volume-down";
pub const CMD_VOLUME_MUTE: &str = "command:volume-mute";
pub const CMD_BRIGHTNESS_UP: &str = "command:brightness-up";
pub const CMD_BRIGHTNESS_DOWN: &str = "command:brightness-down";
pub const CMD_POWER_SAVER: &str = "command:power-saver";
pub const CMD_POWER_BALANCED: &str = "command:power-balanced";
pub const CMD_POWER_PERFORMANCE: &str = "command:power-performance";
pub const CMD_QUIT: &str = "command:quit";

pub const WIN_LEFT_HALF: &str = "window:left-half";
pub const WIN_RIGHT_HALF: &str = "window:right-half";
pub const WIN_TOP_HALF: &str = "window:top-half";
pub const WIN_BOTTOM_HALF: &str = "window:bottom-half";
pub const WIN_FIRST_THIRD: &str = "window:first-third";
pub const WIN_CENTER_THIRD: &str = "window:center-third";
pub const WIN_LAST_THIRD: &str = "window:last-third";
pub const WIN_CENTER: &str = "window:center";
pub const WIN_FULLSCREEN: &str = "window:fullscreen";
pub const WIN_TOGGLE_FLOATING: &str = "window:toggle-floating";
pub const WIN_MOVE_LEFT: &str = "window:move-left";
pub const WIN_MOVE_RIGHT: &str = "window:move-right";
pub const WIN_CLOSE: &str = "window:close";

pub fn window_command_for_id(id: &str) -> Option<WindowCommand> {
    match id {
        WIN_LEFT_HALF => Some(WindowCommand::Region(Region::LeftHalf)),
        WIN_RIGHT_HALF => Some(WindowCommand::Region(Region::RightHalf)),
        WIN_TOP_HALF => Some(WindowCommand::Region(Region::TopHalf)),
        WIN_BOTTOM_HALF => Some(WindowCommand::Region(Region::BottomHalf)),
        WIN_FIRST_THIRD => Some(WindowCommand::Region(Region::Third(0))),
        WIN_CENTER_THIRD => Some(WindowCommand::Region(Region::Third(1))),
        WIN_LAST_THIRD => Some(WindowCommand::Region(Region::Third(2))),
        WIN_CENTER => Some(WindowCommand::Center),
        WIN_FULLSCREEN => Some(WindowCommand::Fullscreen),
        WIN_TOGGLE_FLOATING => Some(WindowCommand::ToggleFloating),
        WIN_MOVE_LEFT => Some(WindowCommand::Move(Direction::Left)),
        WIN_MOVE_RIGHT => Some(WindowCommand::Move(Direction::Right)),
        WIN_CLOSE => Some(WindowCommand::Close),
        _ => None,
    }
}

pub fn run_window_command_with(
    hypr: &Hyprland,
    target_address: Option<&str>,
    command: WindowCommand,
) -> io::Result<bool> {
    let clients = hypr.clients()?;
    let client = target_address
        .and_then(|addr| clients.iter().find(|c| c.address == addr))
        .cloned()
        .or_else(|| hypr.active_window().ok().flatten());
    let Some(client) = client else {
        return Ok(false);
    };
    let monitors = hypr.monitors()?;
    let monitor = monitors
        .iter()
        .find(|m| m.id == client.monitor)
        .or_else(|| monitors.iter().find(|m| m.focused))
        .or_else(|| monitors.first());
    let Some(monitor) = monitor else {
        return Ok(false);
    };
    let Some(plan) = window_plan(command, &client, monitor) else {
        return Ok(false);
    };
    hypr.run_plan(&plan)?;
    Ok(true)
}

pub fn script_commands_dir() -> Option<PathBuf> {
    crate::settings_store::config_dir().map(|d| d.join("commands"))
}

pub fn scan_script_commands() -> Vec<ScriptCommand> {
    let Some(dir) = script_commands_dir() else {
        return Vec::new();
    };
    script_commands::scan(&dir).commands
}

pub fn launcher_watch_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME");
    let data_dirs = std::env::var_os("XDG_DATA_DIRS");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs =
        desktop::application_dirs(data_home.as_deref(), data_dirs.as_deref(), home.as_deref());
    if let Some(cmd_dir) = script_commands_dir() {
        dirs.push(cmd_dir);
    }
    dirs
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub argv: Vec<OsString>,
    pub working_dir: Option<PathBuf>,
}

pub fn scan_visible_desktop_entries() -> Vec<DesktopEntry> {
    let data_home = std::env::var_os("XDG_DATA_HOME");
    let data_dirs = std::env::var_os("XDG_DATA_DIRS");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dirs =
        desktop::application_dirs(data_home.as_deref(), data_dirs.as_deref(), home.as_deref());
    let desktops = desktop::current_desktops(std::env::var_os("XDG_CURRENT_DESKTOP").as_deref());
    let path = std::env::var_os("PATH");
    desktop::scan(&dirs)
        .into_iter()
        .filter(|entry| entry.visible(&desktops, path.as_deref()))
        .collect()
}

pub fn build_index(entries: &[DesktopEntry]) -> Index {
    build_index_with_scripts(entries, &[])
}

pub fn build_index_with_scripts(entries: &[DesktopEntry], scripts: &[ScriptCommand]) -> Index {
    let mut apps: Vec<Entry> = entries
        .iter()
        .map(|desktop| {
            let mut entry = Entry::new(&desktop.id, &desktop.name, Kind::Application);
            entry.bundle_id = Some(desktop.id.clone());
            entry.subtitle = desktop
                .generic_name
                .clone()
                .or_else(|| desktop.comment.clone());
            entry.keywords = desktop.keywords.clone();
            entry.build_search_profile();
            entry
        })
        .collect();
    apps.sort_by_key(|a| a.name.to_lowercase());

    let cmd = |id: &str, name: &str, sub: &str, kind: Kind, kw: &[&str]| {
        let mut e = Entry::new(id, name, kind);
        e.subtitle = Some(sub.into());
        e.keywords = kw.iter().map(|s| (*s).to_owned()).collect();
        e.build_search_profile();
        e
    };

    let mut commands = vec![
        cmd(
            CMD_CLIPBOARD,
            "Clipboard History",
            "Search and paste recent clips",
            Kind::Command,
            &["clip", "paste", "history"],
        ),
        cmd(
            CMD_EMOJI,
            "Emoji Picker",
            "Search and insert emoji & symbols",
            Kind::Command,
            &["emoji", "symbol", "smiley"],
        ),
        cmd(
            CMD_AI_USAGE,
            "AI Usage",
            "Inspect Claude, Gemini, Codex & Grok quotas",
            Kind::Command,
            &["ai", "quota", "usage", "claude", "agy"],
        ),
        cmd(
            CMD_NOW_PLAYING,
            "Now Playing",
            "Control MPRIS media playback",
            Kind::Command,
            &["music", "media", "spotify", "mpris", "player"],
        ),
        cmd(
            CMD_TIMER,
            "Timer",
            "Start or manage countdown timer",
            Kind::Command,
            &["countdown", "pomodoro", "timer"],
        ),
        cmd(
            CMD_ALARM,
            "Alarms",
            "Schedule and manage alarms",
            Kind::Command,
            &["alarm", "wake", "clock"],
        ),
        cmd(
            CMD_SYSTEM,
            "System Monitor",
            "CPU, RAM, Bluetooth, power profiles & drives",
            Kind::Command,
            &["system", "cpu", "ram", "bluetooth", "battery", "monitor"],
        ),
        cmd(
            CMD_DAY,
            "Day",
            "Today's calendar schedule and join links",
            Kind::Command,
            &["calendar", "agenda", "ics", "day", "events"],
        ),
        cmd(
            CMD_WAITING,
            "Waiting",
            "Open pushed alerts, progress and notices",
            Kind::Command,
            &["alerts", "push", "notifications"],
        ),
        cmd(
            CMD_SETTINGS,
            "Settings",
            "Configure appearance, monitor, clipboard and day",
            Kind::Command,
            &["settings", "preferences", "config", "theme"],
        ),
        cmd(
            CMD_CAPTURE_TEXT,
            "Capture Text (OCR)",
            "Select screen region and copy recognized text",
            Kind::Command,
            &["ocr", "text", "capture", "tesseract"],
        ),
        cmd(
            CMD_CAPTURE_SCREENSHOT,
            "Capture Screenshot",
            "Select region and copy screenshot",
            Kind::Command,
            &["screenshot", "capture", "omasnap", "grim"],
        ),
        cmd(
            CMD_PICK_COLOR,
            "Pick Color",
            "Sample screen color hex to clipboard",
            Kind::Command,
            &["color", "eyedropper", "hyprpicker", "hex"],
        ),
        cmd(
            CMD_VOLUME_UP,
            "Volume Up",
            "Increase output volume by 5%",
            Kind::SystemAction,
            &["audio", "sound", "volume", "louder"],
        ),
        cmd(
            CMD_VOLUME_DOWN,
            "Volume Down",
            "Decrease output volume by 5%",
            Kind::SystemAction,
            &["audio", "sound", "volume", "quieter"],
        ),
        cmd(
            CMD_VOLUME_MUTE,
            "Toggle Mute",
            "Mute or unmute output audio",
            Kind::SystemAction,
            &["audio", "sound", "mute"],
        ),
        cmd(
            CMD_BRIGHTNESS_UP,
            "Brightness Up",
            "Increase display brightness by 5%",
            Kind::SystemAction,
            &["screen", "display", "brightness"],
        ),
        cmd(
            CMD_BRIGHTNESS_DOWN,
            "Brightness Down",
            "Decrease display brightness by 5%",
            Kind::SystemAction,
            &["screen", "display", "brightness"],
        ),
        cmd(
            CMD_POWER_SAVER,
            "Power Profile: Power Saver",
            "Switch UPower profile to power-saver",
            Kind::SystemAction,
            &["power", "battery", "saver", "profile"],
        ),
        cmd(
            CMD_POWER_BALANCED,
            "Power Profile: Balanced",
            "Switch UPower profile to balanced",
            Kind::SystemAction,
            &["power", "balanced", "profile"],
        ),
        cmd(
            CMD_POWER_PERFORMANCE,
            "Power Profile: Performance",
            "Switch UPower profile to performance",
            Kind::SystemAction,
            &["power", "performance", "profile"],
        ),
        cmd(
            WIN_LEFT_HALF,
            "Window: Left Half",
            "Move floating window to left half",
            Kind::WindowCommand,
            &["window", "left", "half", "tile"],
        ),
        cmd(
            WIN_RIGHT_HALF,
            "Window: Right Half",
            "Move floating window to right half",
            Kind::WindowCommand,
            &["window", "right", "half", "tile"],
        ),
        cmd(
            WIN_TOP_HALF,
            "Window: Top Half",
            "Move floating window to top half",
            Kind::WindowCommand,
            &["window", "top", "half"],
        ),
        cmd(
            WIN_BOTTOM_HALF,
            "Window: Bottom Half",
            "Move floating window to bottom half",
            Kind::WindowCommand,
            &["window", "bottom", "half"],
        ),
        cmd(
            WIN_FIRST_THIRD,
            "Window: First Third",
            "Move floating window to left third",
            Kind::WindowCommand,
            &["window", "third", "left"],
        ),
        cmd(
            WIN_CENTER_THIRD,
            "Window: Center Third",
            "Move floating window to middle third",
            Kind::WindowCommand,
            &["window", "third", "middle"],
        ),
        cmd(
            WIN_LAST_THIRD,
            "Window: Last Third",
            "Move floating window to right third",
            Kind::WindowCommand,
            &["window", "third", "right"],
        ),
        cmd(
            WIN_CENTER,
            "Window: Center",
            "Center floating window on monitor",
            Kind::WindowCommand,
            &["window", "center"],
        ),
        cmd(
            WIN_FULLSCREEN,
            "Window: Toggle Fullscreen",
            "Toggle fullscreen on active window",
            Kind::WindowCommand,
            &["window", "fullscreen"],
        ),
        cmd(
            WIN_TOGGLE_FLOATING,
            "Window: Toggle Floating",
            "Toggle floating state on active window",
            Kind::WindowCommand,
            &["window", "float", "floating"],
        ),
        cmd(
            WIN_MOVE_LEFT,
            "Window: Swap Left",
            "Swap tiled window with left neighbor",
            Kind::WindowCommand,
            &["window", "swap", "left"],
        ),
        cmd(
            WIN_MOVE_RIGHT,
            "Window: Swap Right",
            "Swap tiled window with right neighbor",
            Kind::WindowCommand,
            &["window", "swap", "right"],
        ),
        cmd(
            WIN_CLOSE,
            "Window: Close",
            "Close active window",
            Kind::WindowCommand,
            &["window", "close"],
        ),
        cmd(
            CMD_OMARCHY_MENU,
            "Omarchy Menu",
            "Open Omarchy root menu",
            Kind::Command,
            &["omarchy", "menu", "root"],
        ),
        cmd(
            CMD_QUIT,
            "Quit Islandcast",
            "Stop the island",
            Kind::Command,
            &["exit", "stop"],
        ),
    ];

    for script in scripts {
        let id = script.entry_id();
        let mut entry = Entry::new(&id, &script.header.title, Kind::Command);
        entry.subtitle = script
            .header
            .description
            .clone()
            .or_else(|| script.header.package_name.clone());
        entry.build_search_profile();
        commands.push(entry);
    }

    Index::new(apps, commands)
}

pub fn launch_spec_for_entry(entry: &DesktopEntry, path: Option<&OsStr>) -> Option<LaunchSpec> {
    let launch = entry.launch(path).ok()?;
    let has_uwsm = islandcast_linux::which(OsStr::new("uwsm-app"), path).is_some();
    let argv = if has_uwsm || entry.terminal {
        launch.argv
    } else if let Some(systemd_run) = islandcast_linux::which(OsStr::new("systemd-run"), path) {
        let mut wrapped = vec![
            systemd_run.into_os_string(),
            OsString::from("--user"),
            OsString::from("--scope"),
            OsString::from("--"),
        ];
        wrapped.extend(launch.argv);
        wrapped
    } else {
        launch.argv
    };
    Some(LaunchSpec {
        argv,
        working_dir: launch.working_dir,
    })
}

pub fn omarchy_menu_launch() -> LaunchSpec {
    LaunchSpec {
        argv: vec![
            OsString::from("omarchy-menu"),
            OsString::from("toggle"),
            OsString::from("root"),
        ],
        working_dir: None,
    }
}

pub fn spawn_detached(spec: &LaunchSpec) -> io::Result<u32> {
    let Some((program, args)) = spec.argv.split_first() else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty argv"));
    };
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = &spec.working_dir {
        cmd.current_dir(dir);
    }
    let child = cmd.spawn()?;
    let pid = child.id();
    #[cfg(all(target_os = "linux", feature = "gtk"))]
    glib::child_watch_add_local(glib::Pid(pid as i32), |_, _| {});
    Ok(pid)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconSource {
    File(PathBuf),
    ThemeName(String),
}

pub fn icon_search_dirs() -> Vec<PathBuf> {
    let absolute = |v: std::ffi::OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    let data_home = std::env::var_os("XDG_DATA_HOME").and_then(absolute);
    let home = std::env::var_os("HOME").and_then(absolute);
    let mut dirs = Vec::new();
    if let Some(d) = &data_home {
        dirs.push(d.join("icons"));
    }
    if let Some(h) = &home {
        dirs.push(h.join(".local/share/icons"));
    }
    if let Some(d) = &data_home {
        dirs.push(d.join("pixmaps"));
    }
    dirs.push(PathBuf::from("/usr/share/pixmaps"));
    dirs.dedup();
    dirs
}

const ICON_EXTENSIONS: [&str; 3] = ["png", "svg", "xpm"];

fn strip_icon_extension(name: &str) -> &str {
    ICON_EXTENSIONS
        .iter()
        .find_map(|ext| {
            name.strip_suffix(ext)
                .and_then(|rest| rest.strip_suffix('.'))
        })
        .unwrap_or(name)
}

fn find_icon_file(stem: &str, exact: Option<&str>, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    // A bare file name only: an Icon= value with a separator must not walk out of the icon dirs.
    if stem.is_empty() || stem.contains('/') || stem == "." || stem == ".." {
        return None;
    }
    search_dirs.iter().find_map(|dir| {
        exact
            .into_iter()
            .map(|name| dir.join(name))
            .chain(
                ICON_EXTENSIONS
                    .iter()
                    .map(|ext| dir.join(format!("{stem}.{ext}"))),
            )
            .find(|path| path.is_file())
    })
}

pub fn resolve_desktop_icon(
    icon: Option<&str>,
    desktop_id: &str,
    search_dirs: &[PathBuf],
) -> Option<IconSource> {
    if let Some(name) = icon.map(str::trim).filter(|s| !s.is_empty()) {
        let path = Path::new(name);
        if path.is_absolute() {
            if path.is_file() {
                return Some(IconSource::File(path.to_path_buf()));
            }
            let file = path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or_default();
            let stem = strip_icon_extension(file);
            return (!stem.is_empty()).then(|| IconSource::ThemeName(stem.to_owned()));
        }
        let stem = strip_icon_extension(name);
        if let Some(found) =
            find_icon_file(stem, Some(name).filter(|n| !n.contains('/')), search_dirs)
        {
            return Some(IconSource::File(found));
        }
        if !stem.is_empty() {
            return Some(IconSource::ThemeName(stem.to_owned()));
        }
    }
    let id = desktop_id.trim();
    let bare = id.strip_suffix(".desktop").unwrap_or(id);
    find_icon_file(id, None, search_dirs)
        .or_else(|| find_icon_file(bare, None, search_dirs))
        .map(IconSource::File)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn sample_desktop(id: &str, name: &str, exec: &str) -> DesktopEntry {
        DesktopEntry {
            id: id.into(),
            file: PathBuf::from(format!("/usr/share/applications/{id}")),
            name: name.into(),
            generic_name: Some("Browser".into()),
            comment: Some("Browse the web".into()),
            keywords: vec!["web".into()],
            exec: exec.into(),
            icon: Some("firefox".into()),
            no_display: false,
            only_show_in: Vec::new(),
            not_show_in: Vec::new(),
            try_exec: None,
            terminal: false,
            path: None,
        }
    }

    #[test]
    fn index_includes_apps_and_omarchy_menu_row() {
        let entries = vec![sample_desktop("firefox.desktop", "Firefox", "firefox %u")];
        let index = build_index(&entries);
        assert!(index.entry("firefox.desktop").is_some());
        let omarchy = index
            .entry(CMD_OMARCHY_MENU)
            .expect("Omarchy Menu command present");
        assert_eq!(omarchy.name, "Omarchy Menu");
        assert!(index.entry(CMD_WAITING).is_some());
        assert!(index.entry(CMD_CLIPBOARD).is_some());
        assert!(index.entry(CMD_EMOJI).is_some());
        assert!(index.entry(CMD_SETTINGS).is_some());
        assert!(index.entry(WIN_LEFT_HALF).is_some());
        assert!(index.entry(CMD_QUIT).is_some());
        assert_eq!(
            window_command_for_id(WIN_LEFT_HALF),
            Some(WindowCommand::Region(Region::LeftHalf))
        );
        assert_eq!(
            omarchy_menu_launch().argv,
            vec![
                OsString::from("omarchy-menu"),
                OsString::from("toggle"),
                OsString::from("root")
            ]
        );
    }

    #[test]
    fn launch_prefers_uwsm_then_systemd_run_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let entry = sample_desktop("app.desktop", "App", "my-app --flag");

        let uwsm = dir.path().join("uwsm-app");
        fs::write(&uwsm, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&uwsm, fs::Permissions::from_mode(0o755)).unwrap();
        let path_uwsm = dir.path().as_os_str();
        let spec = launch_spec_for_entry(&entry, Some(path_uwsm)).unwrap();
        assert_eq!(spec.argv[0], uwsm.as_os_str());
        assert_eq!(spec.argv[1], "--");
        assert_eq!(spec.argv[2], "my-app");

        fs::remove_file(&uwsm).unwrap();
        let sd = dir.path().join("systemd-run");
        fs::write(&sd, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&sd, fs::Permissions::from_mode(0o755)).unwrap();
        let spec = launch_spec_for_entry(&entry, Some(path_uwsm)).unwrap();
        assert_eq!(spec.argv[0], sd.as_os_str());
        assert_eq!(spec.argv[1], "--user");
        assert_eq!(spec.argv[2], "--scope");
        assert_eq!(spec.argv[3], "--");
        assert_eq!(spec.argv[4], "my-app");
    }

    #[cfg(all(target_os = "linux", feature = "gtk"))]
    #[gtk4::test]
    fn spawn_detached_reaps_exited_child_via_glib() {
        use std::cell::Cell;
        use std::rc::Rc;
        use std::time::Duration;

        let spec = LaunchSpec {
            argv: vec![OsString::from("/bin/true")],
            working_dir: None,
        };
        let pid = spawn_detached(&spec).expect("spawn /bin/true") as libc::pid_t;

        let timed_out = Rc::new(Cell::new(false));
        let timed_out_cb = timed_out.clone();
        let guard = glib::timeout_add_local_once(Duration::from_millis(500), move || {
            timed_out_cb.set(true);
        });

        let ctx = glib::MainContext::default();
        let mut reaped = false;
        while !timed_out.get() {
            // SAFETY: kill(pid, 0) checks process existence without sending a signal or reaping.
            let alive = unsafe { libc::kill(pid, 0) };
            if alive == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                reaped = true;
                break;
            }
            ctx.iteration(true);
        }
        if !timed_out.get() {
            guard.remove();
        }
        if !reaped {
            // Clean up zombie before failing so the test runner stays clean.
            let mut status: libc::c_int = 0;
            // SAFETY: pid is a child spawned by this test and not yet reaped.
            unsafe {
                libc::waitpid(pid, &mut status, 0);
            }
        }
        assert!(
            reaped,
            "exited child {pid} was not reaped by GLib child watch"
        );
    }

    #[test]
    fn resolve_desktop_icon_prefers_files_then_theme_names() {
        let dir = tempfile::tempdir().unwrap();
        let abs = dir.path().join("abs.png");
        fs::write(&abs, b"png").unwrap();
        let user_icons = dir.path().join("share-icons");
        fs::create_dir_all(&user_icons).unwrap();
        fs::write(user_icons.join("antigravity.png"), b"png").unwrap();
        fs::write(user_icons.join("com.example.App.desktop.png"), b"png").unwrap();
        fs::write(user_icons.join("tool.svg"), b"svg").unwrap();
        let dirs = vec![dir.path().join("missing"), user_icons.clone()];

        assert_eq!(
            resolve_desktop_icon(Some(abs.to_str().unwrap()), "x.desktop", &dirs),
            Some(IconSource::File(abs.clone()))
        );
        assert_eq!(
            resolve_desktop_icon(Some(" firefox.png "), "firefox.desktop", &dirs),
            Some(IconSource::ThemeName("firefox".into()))
        );
        assert_eq!(
            resolve_desktop_icon(Some("org.gnome.Nautilus"), "n.desktop", &dirs),
            Some(IconSource::ThemeName("org.gnome.Nautilus".into()))
        );
        assert_eq!(
            resolve_desktop_icon(Some("antigravity"), "antigravity.desktop", &dirs),
            Some(IconSource::File(user_icons.join("antigravity.png")))
        );
        assert_eq!(
            resolve_desktop_icon(Some("tool.svg"), "tool.desktop", &dirs),
            Some(IconSource::File(user_icons.join("tool.svg")))
        );
        assert_eq!(
            resolve_desktop_icon(None, "com.example.App.desktop", &dirs),
            Some(IconSource::File(
                user_icons.join("com.example.App.desktop.png")
            ))
        );
        assert_eq!(
            resolve_desktop_icon(Some("  "), "antigravity.desktop", &dirs),
            Some(IconSource::File(user_icons.join("antigravity.png")))
        );
        assert_eq!(resolve_desktop_icon(None, "none.desktop", &dirs), None);
        assert_eq!(
            resolve_desktop_icon(Some("/nope/missing.png"), "none.desktop", &dirs),
            Some(IconSource::ThemeName("missing".into()))
        );
    }
}
