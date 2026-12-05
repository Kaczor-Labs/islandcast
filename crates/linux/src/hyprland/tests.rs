use super::*;
use std::os::unix::net::UnixListener;
use std::thread;

/// A one-shot `.socket.sock` that checks the request and writes `answer`.
fn fake(answer: &'static str, expect: &'static str) -> (tempfile::TempDir, thread::JoinHandle<()>) {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join(".socket.sock")).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 256];
        let read = stream.read(&mut request).unwrap();
        assert_eq!(&request[..read], expect.as_bytes());
        stream.write_all(answer.as_bytes()).unwrap();
    });
    (dir, server)
}

#[test]
fn monitors_parse_hyprland_json_and_ignore_unknown_fields() {
    let (dir, server) = fake(
        r#"[{"id":1,"name":"DP-1","description":"Dell U2723QE","make":"Dell","model":"U2723QE",
"width":3840,"height":2160,"refreshRate":59.99,"x":0,"y":0,"activeWorkspace":{"id":2,"name":"2"},
"reserved":[0,30,0,0],"scale":1.5,"transform":0,"focused":true,"dpmsStatus":true,"vrr":false,
"disabled":false,"availableModes":["3840x2160@60.00Hz"]}]"#,
        "j/monitors",
    );
    let monitors = Hyprland::new(dir.path()).monitors().unwrap();
    server.join().unwrap();
    assert_eq!(monitors.len(), 1);
    let monitor = &monitors[0];
    assert_eq!(
        (monitor.name.as_str(), monitor.width, monitor.scale),
        ("DP-1", 3840, 1.5)
    );
    assert_eq!(monitor.reserved, [0, 30, 0, 0]);
    assert_eq!(
        monitor.active_workspace,
        WorkspaceRef {
            id: 2,
            name: "2".into()
        }
    );
}

#[test]
fn active_window_is_none_for_hyprlands_empty_object() {
    let (dir, server) = fake("{}", "j/activewindow");
    assert_eq!(Hyprland::new(dir.path()).active_window().unwrap(), None);
    server.join().unwrap();
    let (dir, server) = fake(
        r#"{"address":"0x5a1","mapped":true,"at":[10,20],"size":[800,600],
"workspace":{"id":1,"name":"1"},"class":"kitty","title":"shell, 1","pid":42,"fullscreen":0}"#,
        "j/activewindow",
    );
    let window = Hyprland::new(dir.path()).active_window().unwrap().unwrap();
    server.join().unwrap();
    assert_eq!(
        (window.address.as_str(), window.title.as_str()),
        ("0x5a1", "shell, 1")
    );
    assert_eq!(
        (window.at, window.size, window.pid),
        ([10, 20], [800, 600], 42)
    );
}

#[test]
fn dispatch_sends_one_line_and_reports_hyprlands_refusal() {
    let (dir, server) = fake("ok", "dispatch workspace 2");
    Hyprland::new(dir.path())
        .dispatch("workspace", "2")
        .unwrap();
    server.join().unwrap();
    let (dir, server) = fake("Invalid dispatcher", "dispatch nope");
    let error = Hyprland::new(dir.path()).dispatch("nope", "").unwrap_err();
    server.join().unwrap();
    assert_eq!(error.to_string(), "Invalid dispatcher");
    let hyprland = Hyprland::new(dir.path());
    assert_eq!(
        hyprland.dispatch("exec", "a\nb").unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        hyprland.dispatch("two words", "").unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn blur_enabled_reads_the_option_and_refuses_an_unknown_one() {
    let (dir, server) = fake(
        r#"{"option":"decoration:blur:enabled","int":1,"set":true}"#,
        "j/getoption decoration:blur:enabled",
    );
    assert!(Hyprland::new(dir.path()).blur_enabled().unwrap());
    server.join().unwrap();
    let (dir, server) = fake(
        r#"{"option":"decoration:blur:enabled","bool":false}"#,
        "j/getoption decoration:blur:enabled",
    );
    assert!(!Hyprland::new(dir.path()).blur_enabled().unwrap());
    server.join().unwrap();
    let (dir, server) = fake(
        r#"{"option":"decoration:blur:enabled","bool":true,"set":true}"#,
        "j/getoption decoration:blur:enabled",
    );
    assert!(Hyprland::new(dir.path()).blur_enabled().unwrap());
    server.join().unwrap();
    let (dir, server) = fake("no such option", "j/getoption a:b");
    let error = Hyprland::new(dir.path()).get_option_int("a:b").unwrap_err();
    server.join().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    let error = Hyprland::new(dir.path()).get_option_int("a b").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

#[test]
fn instance_dir_refuses_signatures_that_leave_hypr() {
    let runtime = Path::new("/run/user/1000");
    assert_eq!(
        instance_dir(runtime, OsStr::new("abc_123")),
        Some(PathBuf::from("/run/user/1000/hypr/abc_123"))
    );
    for bad in ["", ".", "..", "../x", "a/b"] {
        assert_eq!(instance_dir(runtime, OsStr::new(bad)), None, "{bad}");
    }
}

#[test]
fn parse_event_reads_known_events_and_keeps_commas_in_titles() {
    let cases = [
        (
            "monitoradded>>DP-1",
            Event::MonitorAdded {
                name: "DP-1".into(),
            },
        ),
        (
            "monitorremoved>>HDMI-A-1",
            Event::MonitorRemoved {
                name: "HDMI-A-1".into(),
            },
        ),
        (
            "monitoraddedv2>>3,DP-2,Dell Inc. U2723QE, rev 2",
            Event::MonitorAddedV2 {
                id: 3,
                name: "DP-2".into(),
                description: "Dell Inc. U2723QE, rev 2".into(),
            },
        ),
        (
            "activewindow>>firefox,Docs, notes - Firefox",
            Event::ActiveWindow {
                class: "firefox".into(),
                title: "Docs, notes - Firefox".into(),
            },
        ),
        (
            "activewindowv2>>5a1b2c",
            Event::ActiveWindowV2 {
                address: Some("0x5a1b2c".into()),
            },
        ),
        ("activewindowv2>>", Event::ActiveWindowV2 { address: None }),
        (
            "workspacev2>>4,web",
            Event::WorkspaceV2 {
                id: 4,
                name: "web".into(),
            },
        ),
        (
            "openwindow>>5a1,2,kitty,a,b",
            Event::OpenWindow {
                address: "0x5a1".into(),
                workspace: "2".into(),
                class: "kitty".into(),
                title: "a,b".into(),
            },
        ),
        ("fullscreen>>1", Event::Fullscreen { on: true }),
        ("configreloaded>>", Event::ConfigReloaded),
        (
            "urgent>>5a1",
            Event::Other {
                name: "urgent".into(),
                data: "5a1".into(),
            },
        ),
    ];
    for (line, event) in cases {
        assert_eq!(parse_event(line), Some(event), "{line}");
    }
    assert_eq!(parse_event("no separator"), None);
    assert_eq!(parse_event("monitoraddedv2>>x,DP-2,desc"), None);
    assert_eq!(parse_event("focusedmon>>DP-1"), None);
}

#[test]
fn events_drain_whole_lines_and_keep_a_partial_one() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join(".socket2.sock")).unwrap();
    let mut events = Events::connect(dir.path()).unwrap();
    let (mut hyprland, _) = listener.accept().unwrap();
    assert_eq!(events.drain().unwrap(), []);
    hyprland
        .write_all(b"workspace>>1\ngarbage\nmonitorad")
        .unwrap();
    assert_eq!(
        events.drain().unwrap(),
        [Event::Workspace { name: "1".into() }]
    );
    hyprland.write_all(b"ded>>DP-1\n").unwrap();
    assert_eq!(
        events.drain().unwrap(),
        [Event::MonitorAdded {
            name: "DP-1".into()
        }]
    );
    hyprland.write_all(b"workspace>>2\n").unwrap();
    drop(hyprland);
    assert_eq!(
        events.drain().unwrap(),
        [Event::Workspace { name: "2".into() }]
    );
    assert_eq!(events.drain().unwrap_err().kind(), ErrorKind::UnexpectedEof);
}

#[test]
fn events_refuse_a_line_without_end() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join(".socket2.sock")).unwrap();
    let mut events = Events::connect(dir.path()).unwrap();
    let (mut hyprland, _) = listener.accept().unwrap();
    // A thread writes, since the line can exceed the socket buffer.
    let writer = thread::spawn(move || hyprland.write_all(&vec![b'x'; MAX_EVENT_LINE + 1]));
    let error = loop {
        crate::tests::wait_readable(&events);
        if let Err(error) = events.drain() {
            break error;
        }
    };
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    writer.join().unwrap().unwrap();
}

#[test]
fn events_refuse_a_complete_line_over_the_limit_and_recover() {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join(".socket2.sock")).unwrap();
    let mut events = Events::connect(dir.path()).unwrap();
    let (mut hyprland, _) = listener.accept().unwrap();
    let mut long = b"activewindow>>kitty,".to_vec();
    long.resize(MAX_EVENT_LINE + 1, b'x');
    long.extend_from_slice(b"\nworkspace>>3\n");
    let writer = thread::spawn(move || hyprland.write_all(&long));
    let mut seen = Vec::new();
    let error = loop {
        crate::tests::wait_readable(&events);
        match events.drain() {
            Ok(batch) => seen.extend(batch),
            Err(error) => break error,
        }
    };
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(seen, []);
    while seen.is_empty() {
        crate::tests::wait_readable(&events);
        seen.extend(events.drain().unwrap());
    }
    assert_eq!(seen, [Event::Workspace { name: "3".into() }]);
    writer.join().unwrap().unwrap();
}

fn window(floating: bool) -> Client {
    Client {
        address: "0xabc".into(),
        floating,
        at: [100, 100],
        size: [800, 600],
        monitor: 1,
        ..Client::default()
    }
}

fn screen() -> Monitor {
    Monitor {
        id: 1,
        width: 2560,
        height: 1600,
        x: 1920,
        y: 0,
        scale: 2.0,
        reserved: [0, 30, 0, 0],
        ..Monitor::default()
    }
}

fn plan_in(mode: DispatchMode, command: WindowCommand, floating: bool) -> Option<Vec<String>> {
    window_plan(command, &window(floating), &screen()).map(|plan| plan.commands(mode).unwrap())
}

fn plan(command: WindowCommand, floating: bool) -> Option<Vec<String>> {
    plan_in(DispatchMode::Legacy, command, floating)
}

fn steps(list: &[&str]) -> Option<Vec<String>> {
    Some(list.iter().map(|step| format!("dispatch {step}")).collect())
}

#[test]
fn floating_windows_get_exact_geometry_inside_the_reserved_area() {
    assert_eq!(
        plan(WindowCommand::Region(Region::LeftHalf), true),
        steps(&[
            "resizewindowpixel exact 640 770,address:0xabc",
            "movewindowpixel exact 1920 30,address:0xabc",
        ])
    );
    assert_eq!(
        plan(WindowCommand::Region(Region::BottomHalf), true),
        steps(&[
            "resizewindowpixel exact 1280 385,address:0xabc",
            "movewindowpixel exact 1920 415,address:0xabc",
        ])
    );
    assert_eq!(
        plan(WindowCommand::Region(Region::Third(1)), true),
        steps(&[
            "resizewindowpixel exact 427 770,address:0xabc",
            "movewindowpixel exact 2346 30,address:0xabc",
        ])
    );
    assert_eq!(
        plan(WindowCommand::Center, true),
        steps(&["movewindowpixel exact 2160 115,address:0xabc"])
    );
    assert_eq!(
        plan(WindowCommand::MoveTo { x: 5, y: -6 }, true),
        steps(&["movewindowpixel exact 5 -6,address:0xabc"])
    );
    assert_eq!(
        plan(
            WindowCommand::ResizeTo {
                width: 300,
                height: 200
            },
            true
        ),
        steps(&["resizewindowpixel exact 300 200,address:0xabc"])
    );
    assert_eq!(plan(WindowCommand::Region(Region::Third(3)), true), None);
    for (width, height) in [(0, 10), (10, -1)] {
        assert_eq!(plan(WindowCommand::ResizeTo { width, height }, true), None);
    }
}

#[test]
fn tiled_windows_get_the_nearest_dispatcher_and_no_exact_geometry() {
    for command in [
        WindowCommand::Region(Region::RightHalf),
        WindowCommand::Center,
        WindowCommand::MoveTo { x: 0, y: 0 },
        WindowCommand::ResizeTo {
            width: 1,
            height: 1,
        },
    ] {
        assert_eq!(plan(command, false), None);
    }
    assert_eq!(
        plan(WindowCommand::Focus, false),
        steps(&["focuswindow address:0xabc"])
    );
    assert_eq!(
        plan(WindowCommand::Move(Direction::Left), false),
        steps(&["focuswindow address:0xabc", "movewindow l"])
    );
    assert_eq!(
        plan(WindowCommand::Fullscreen, false),
        steps(&["focuswindow address:0xabc", "fullscreen 0"])
    );
    assert_eq!(
        plan(WindowCommand::Close, true),
        steps(&["closewindow address:0xabc"])
    );
    assert_eq!(
        plan(WindowCommand::ToggleFloating, false),
        steps(&["togglefloating address:0xabc"])
    );
}

#[test]
fn lua_mode_sends_hl_dsp_calls_with_the_window_in_a_table() {
    let lua = |command, floating| plan_in(DispatchMode::Lua, command, floating);
    assert_eq!(
        lua(WindowCommand::Region(Region::LeftHalf), true),
        steps(&[
            r#"hl.dsp.window.resize({ window = "address:0xabc", x = 640, y = 770 })"#,
            r#"hl.dsp.window.move({ window = "address:0xabc", x = 1920, y = 30 })"#,
        ])
    );
    assert_eq!(
        lua(WindowCommand::MoveTo { x: -5, y: 6 }, true),
        steps(&[r#"hl.dsp.window.move({ window = "address:0xabc", x = -5, y = 6 })"#])
    );
    assert_eq!(
        lua(WindowCommand::Center, true),
        steps(&[r#"hl.dsp.window.move({ window = "address:0xabc", x = 2160, y = 115 })"#])
    );
    assert_eq!(
        lua(WindowCommand::Focus, false),
        steps(&[r#"hl.dsp.focus({ window = "address:0xabc" })"#])
    );
    assert_eq!(
        lua(WindowCommand::Move(Direction::Down), false),
        steps(&[
            r#"hl.dsp.focus({ window = "address:0xabc" })"#,
            r#"hl.dsp.window.move({ window = "address:0xabc", direction = "down" })"#,
        ])
    );
    assert_eq!(
        lua(WindowCommand::Fullscreen, false),
        steps(&[
            r#"hl.dsp.focus({ window = "address:0xabc" })"#,
            r#"hl.dsp.window.fullscreen({ window = "address:0xabc", mode = "fullscreen", action = "toggle" })"#,
        ])
    );
    assert_eq!(
        lua(WindowCommand::Close, true),
        steps(&[r#"hl.dsp.window.close({ window = "address:0xabc" })"#])
    );
    assert_eq!(
        lua(WindowCommand::ToggleFloating, false),
        steps(&[r#"hl.dsp.window.float({ window = "address:0xabc", action = "toggle" })"#])
    );
}

#[test]
fn window_addresses_are_checked_before_they_reach_either_dispatcher() {
    let longest = format!("0x{}", "a".repeat(64));
    let too_long = format!("0x{}", "a".repeat(65));
    let missing = tempfile::tempdir().unwrap();
    for bad in [
        "0x",
        "abc",
        "0Xabc",
        " 0xabc",
        "0xabg",
        "0xabc\"",
        "0xabc\" })",
        "0xabc;",
        "0xabc,",
        "0xabc\n",
        "0xabc]",
        too_long.as_str(),
    ] {
        let target = Client {
            address: bad.into(),
            ..window(true)
        };
        let plan = window_plan(WindowCommand::Close, &target, &screen()).unwrap();
        for mode in [DispatchMode::Legacy, DispatchMode::Lua] {
            assert_eq!(
                plan.commands(mode).unwrap_err().kind(),
                ErrorKind::InvalidInput,
                "{bad:?}"
            );
        }
        // No socket exists: refusing before connecting proves the check comes first.
        let hyprland = Hyprland::new(missing.path());
        assert_eq!(
            hyprland.focus_window(bad).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            hyprland.run_plan(&plan).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
    let target = Client {
        address: longest.clone(),
        ..window(true)
    };
    assert_eq!(
        window_plan(WindowCommand::Close, &target, &screen())
            .unwrap()
            .commands(DispatchMode::Lua)
            .unwrap(),
        [format!(
            r#"dispatch hl.dsp.window.close({{ window = "address:{longest}" }})"#
        )]
    );
}

#[test]
fn a_rotated_monitor_swaps_its_logical_size() {
    let rotated = Monitor {
        width: 1600,
        height: 2560,
        transform: 1,
        ..screen()
    };
    assert_eq!(usable_area(&rotated), (1920, 30, 1280, 770));
    assert_eq!(usable_area(&screen()), (1920, 30, 1280, 770));
    let odd_scale = Monitor {
        scale: f64::INFINITY,
        ..screen()
    };
    assert_eq!(usable_area(&odd_scale), (1920, 30, 2560, 1570));
    let far = Monitor {
        x: i32::MAX,
        width: i32::MAX,
        scale: 1.0,
        reserved: [10, 0, 0, 0],
        ..screen()
    };
    assert_eq!(usable_area(&far), (i32::MAX, 0, i32::MAX - 10, 1600));
    let wide = Client {
        floating: true,
        ..window(true)
    };
    assert!(window_plan(WindowCommand::Region(Region::Third(2)), &wide, &far).is_some());
    assert_eq!(
        window_plan(WindowCommand::Focus, &Client::default(), &screen()),
        None
    );
}

/// A `.socket.sock` that takes one connection per exchange, checks each request and answers.
fn serve(
    exchanges: Vec<(&'static str, &'static str)>,
) -> (tempfile::TempDir, thread::JoinHandle<()>) {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join(".socket.sock")).unwrap();
    let server = thread::spawn(move || {
        for (expect, answer) in exchanges {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 512];
            let read = stream.read(&mut request).unwrap();
            assert_eq!(String::from_utf8_lossy(&request[..read]), expect);
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    (dir, server)
}

const NO_OP: &str = "dispatch hl.dsp.no_op()";

#[test]
fn dispatch_mode_is_lua_only_when_the_no_op_probe_answers_ok() {
    let (dir, server) = serve(vec![
        (NO_OP, "ok"),
        (NO_OP, "Invalid dispatcher"),
        (
            NO_OP,
            r#"error: 3 [string "return hl.dispatch(...)"]:1: ')' expected near '...'"#,
        ),
    ]);
    let hyprland = Hyprland::new(dir.path());
    assert_eq!(hyprland.dispatch_mode().unwrap(), DispatchMode::Lua);
    assert_eq!(hyprland.dispatch_mode().unwrap(), DispatchMode::Legacy);
    assert_eq!(hyprland.dispatch_mode().unwrap(), DispatchMode::Legacy);
    server.join().unwrap();
    let error = Hyprland::new(tempfile::tempdir().unwrap().path())
        .dispatch_mode()
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[test]
fn focus_window_speaks_the_mode_hyprland_answers_in() {
    let (dir, server) = serve(vec![
        (NO_OP, "ok"),
        (
            r#"dispatch hl.dsp.focus({ window = "address:0x5a1" })"#,
            "ok",
        ),
        (NO_OP, "Invalid dispatcher"),
        ("dispatch focuswindow address:0x5a1", "ok"),
    ]);
    let hyprland = Hyprland::new(dir.path());
    hyprland.focus_window("0x5a1").unwrap();
    hyprland.focus_window("0x5a1").unwrap();
    server.join().unwrap();
}

#[test]
fn run_plan_dispatches_in_order_and_stops_at_the_first_refusal() {
    let mut longer = window_plan(
        WindowCommand::Move(Direction::Up),
        &window(false),
        &screen(),
    )
    .unwrap();
    longer.steps.push(WindowStep::Close);
    let (dir, server) = serve(vec![
        (NO_OP, "Invalid dispatcher"),
        ("dispatch focuswindow address:0xabc", "ok"),
        ("dispatch movewindow u", "Invalid dispatcher"),
    ]);
    let error = Hyprland::new(dir.path()).run_plan(&longer).unwrap_err();
    assert_eq!(error.to_string(), "Invalid dispatcher");
    server.join().unwrap();
    let fullscreen = window_plan(WindowCommand::Fullscreen, &window(false), &screen()).unwrap();
    let (dir, server) = serve(vec![
        (NO_OP, "ok"),
        (
            r#"dispatch hl.dsp.focus({ window = "address:0xabc" })"#,
            "ok",
        ),
        (
            r#"dispatch hl.dsp.window.fullscreen({ window = "address:0xabc", mode = "fullscreen", action = "toggle" })"#,
            "ok",
        ),
    ]);
    Hyprland::new(dir.path()).run_plan(&fullscreen).unwrap();
    server.join().unwrap();
}
