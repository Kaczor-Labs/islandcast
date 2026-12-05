use std::ffi::{OsStr, OsString};
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use islandcast_core::launcher::index::{Entry, Index, Kind};
use islandcast_linux::desktop::{self, DesktopEntry};

pub const CMD_OMARCHY_MENU: &str = "command:omarchy-menu";
pub const CMD_WAITING: &str = "command:waiting";
pub const CMD_QUIT: &str = "command:quit";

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

    let mut omarchy = Entry::new(CMD_OMARCHY_MENU, "Omarchy Menu", Kind::Command);
    omarchy.subtitle = Some("Open Omarchy root menu".into());
    omarchy.keywords = vec!["omarchy".into(), "menu".into(), "root".into()];

    let mut waiting = Entry::new(CMD_WAITING, "Waiting", Kind::Command);
    waiting.subtitle = Some("Open pushed alerts, progress and notices".into());
    waiting.keywords = vec!["alerts".into(), "push".into(), "notifications".into()];

    let mut quit = Entry::new(CMD_QUIT, "Quit Islandcast", Kind::Command);
    quit.subtitle = Some("Stop the island".into());
    quit.keywords = vec!["exit".into(), "stop".into()];

    Index::new(apps, vec![omarchy, waiting, quit])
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
        assert!(index.entry(CMD_QUIT).is_some());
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
}
