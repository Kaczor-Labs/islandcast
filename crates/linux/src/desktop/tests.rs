use super::*;
use std::os::unix::fs::PermissionsExt;

fn entry(exec: &str) -> DesktopEntry {
    DesktopEntry {
        id: "app.desktop".into(),
        file: "/apps/app.desktop".into(),
        name: "My App".into(),
        exec: exec.into(),
        icon: Some("app-icon".into()),
        ..DesktopEntry::default()
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn executable(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    write(&path, "");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn parse_reads_only_the_main_group_and_its_unlocalised_keys() {
    let text = "# comment\n[Desktop Entry]\nType=Application\nName=Files\nName[pl]=Pliki\n\
GenericName = File Manager\nComment=Browse\\sfiles\\\\here\nKeywords=folder;dir\\;s;;\n\
Exec=nautilus %U\nIcon=org.gnome.Nautilus\nOnlyShowIn=GNOME;Hyprland;\nTerminal=true\n\
Name=Second\n[Desktop Action new]\nName=New Window\nExec=other\n";
    let parsed = parse(text, "files.desktop".into(), "/a/files.desktop".into()).unwrap();
    assert_eq!(parsed.name, "Files");
    assert_eq!(parsed.generic_name.as_deref(), Some("File Manager"));
    assert_eq!(parsed.comment.as_deref(), Some("Browse files\\here"));
    assert_eq!(parsed.keywords, ["folder", "dir;s"]);
    assert_eq!(parsed.exec, "nautilus %U");
    assert_eq!(parsed.only_show_in, ["GNOME", "Hyprland"]);
    assert!(parsed.terminal);
}

#[test]
fn parse_refuses_other_types_hidden_entries_and_missing_keys() {
    let parse = |text: &str| parse(text, "x.desktop".into(), "/x.desktop".into());
    assert!(parse("[Desktop Entry]\nType=Link\nName=A\nExec=a\n").is_none());
    assert!(parse("[Desktop Entry]\nType=Application\nName=A\nExec=a\nHidden=true\n").is_none());
    assert!(parse("[Desktop Entry]\nType=Application\nExec=a\n").is_none());
    assert!(parse("[Desktop Entry]\nType=Application\nName=A\n").is_none());
    assert!(parse("[Other]\nType=Application\nName=A\nExec=a\n").is_none());
}

#[test]
fn argv_expands_field_codes_and_drops_file_arguments() {
    let argv = entry(r#""/opt/My App/run" --file=%f %U %i --title=%c %k 100%%"#).argv();
    assert_eq!(
        argv.unwrap(),
        [
            "/opt/My App/run",
            "--file=",
            "--icon",
            "app-icon",
            "--title=My App",
            "/apps/app.desktop",
            "100%"
        ]
    );
    let mut no_icon = entry("run %i");
    no_icon.icon = None;
    assert_eq!(no_icon.argv().unwrap(), ["run"]);
}

#[test]
fn argv_follows_exec_quoting_after_string_escapes() {
    // The file's `\\\\` is `\\` after string escapes and one backslash inside quotes.
    let text = r#"[Desktop Entry]
Type=Application
Name=Q
Exec=sh-free "a \"b\" \\\\ \$HOME \`x\`" "" plain\\ space
"#;
    let parsed = parse(text, "q.desktop".into(), "/q.desktop".into()).unwrap();
    assert_eq!(
        parsed.argv().unwrap(),
        ["sh-free", r#"a "b" \ $HOME `x`"#, "", "plain space"]
    );
}

#[test]
fn argv_refuses_unterminated_quotes_unknown_codes_and_empty_programs() {
    assert_eq!(entry(r#"run "open"#).argv(), Err(ExecError::Unterminated));
    assert_eq!(entry(r#"run "esc\"#).argv(), Err(ExecError::Unterminated));
    assert_eq!(entry("run %x").argv(), Err(ExecError::FieldCode('x')));
    assert_eq!(entry("run 50%").argv(), Err(ExecError::FieldCode(' ')));
    assert_eq!(entry("%U").argv(), Err(ExecError::Empty));
    assert_eq!(entry(r#""" run"#).argv(), Err(ExecError::Empty));
}

#[test]
fn scan_gives_the_first_folder_precedence_and_lets_it_hide_an_id() {
    let root = tempfile::tempdir().unwrap();
    let (home, system) = (root.path().join("home"), root.path().join("system"));
    let app = |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=run\n");
    write(&home.join("editor.desktop"), &app("Home Editor"));
    write(&system.join("editor.desktop"), &app("System Editor"));
    write(
        &home.join("player.desktop"),
        "[Desktop Entry]\nType=Application\nName=P\nExec=p\nHidden=true\n",
    );
    write(&system.join("player.desktop"), &app("System Player"));
    write(&system.join("kde/viewer.desktop"), &app("Viewer"));
    write(&system.join("notes.txt"), &app("Not an entry"));
    let found = scan(&[home, system.clone(), root.path().join("missing")]);
    let ids: Vec<_> = found
        .iter()
        .map(|e| (e.id.as_str(), e.name.as_str()))
        .collect();
    assert_eq!(
        ids,
        [
            ("editor.desktop", "Home Editor"),
            ("kde-viewer.desktop", "Viewer")
        ]
    );
    assert_eq!(found[1].file, system.join("kde/viewer.desktop"));
}

#[test]
fn application_dirs_default_and_ignore_relative_entries() {
    let home = Path::new("/users-home/sam");
    assert_eq!(
        application_dirs(None, None, Some(home)),
        [
            PathBuf::from("/users-home/sam/.local/share/applications"),
            "/usr/local/share/applications".into(),
            "/usr/share/applications".into(),
        ]
    );
    assert_eq!(
        application_dirs(
            Some(OsStr::new("relative")),
            Some(OsStr::new("/a:rel:/b:/a")),
            Some(home)
        ),
        [
            PathBuf::from("/users-home/sam/.local/share/applications"),
            "/a/applications".into(),
            "/b/applications".into(),
        ]
    );
}

#[test]
fn visible_checks_no_display_desktops_and_try_exec() {
    let bin = tempfile::tempdir().unwrap();
    executable(bin.path(), "present");
    let path = Some(bin.path().as_os_str());
    let hyprland = current_desktops(Some(OsStr::new("Hyprland:wlroots")));
    let shown = |change: fn(&mut DesktopEntry)| {
        let mut entry = entry("run");
        change(&mut entry);
        entry.visible(&hyprland, path)
    };
    assert!(shown(|_| {}));
    assert!(!shown(|e| e.no_display = true));
    assert!(!shown(|e| e.only_show_in = vec!["GNOME".into()]));
    assert!(shown(|e| e.only_show_in = vec!["wlroots".into()]));
    assert!(!shown(|e| e.not_show_in = vec!["Hyprland".into()]));
    assert!(!shown(|e| e.try_exec = Some("absent".into())));
    assert!(shown(|e| e.try_exec = Some("present".into())));
}

#[test]
fn launch_wraps_in_uwsm_app_or_a_terminal_without_a_shell() {
    let bin = tempfile::tempdir().unwrap();
    let path = Some(bin.path().as_os_str());
    let mut app = entry("run --flag");
    app.path = Some("/work".into());
    let plain = app.launch(path).unwrap();
    assert_eq!(plain.argv, ["run", "--flag"]);
    assert_eq!(plain.working_dir, Some("/work".into()));
    app.terminal = true;
    assert_eq!(app.launch(path), Err(ExecError::NoTerminal));
    let terminal = executable(bin.path(), "xdg-terminal-exec");
    assert_eq!(
        app.launch(path).unwrap().argv,
        [terminal.as_os_str(), "run".as_ref(), "--flag".as_ref()]
    );
    let uwsm = executable(bin.path(), "uwsm-app");
    assert_eq!(
        app.launch(path).unwrap().argv,
        [
            uwsm.as_os_str(),
            "-T".as_ref(),
            "--".as_ref(),
            "run".as_ref(),
            "--flag".as_ref()
        ]
    );
    app.terminal = false;
    assert_eq!(
        app.launch(path).unwrap().argv,
        [
            uwsm.as_os_str(),
            "--".as_ref(),
            "run".as_ref(),
            "--flag".as_ref()
        ]
    );
}
