use super::*;

const OWN: u32 = 500;

fn process(pid: i32, name: &str, is_app: bool) -> Process {
    Process {
        pid,
        name: name.to_owned(),
        path: None,
        bundle_id: None,
        is_app,
        memory: None,
        identity: None,
    }
}

fn names(rows: &[&Process]) -> Vec<String> {
    rows.iter().map(|row| row.name.clone()).collect()
}

#[test]
fn applications_come_first_and_each_group_sorts_by_name() {
    let apps = vec![process(30, "Safari", true), process(20, "mail", true)];
    let others = vec![
        process(40, "zsh", false),
        process(20, "Mail", false),
        process(50, "Bluetoothd", false),
        process(1, "launchd", false),
        process(OWN as i32, "Islandcast", false),
    ];
    let rows = list(apps, others, OWN);
    let all: Vec<&Process> = rows.iter().collect();
    assert_eq!(names(&all), ["mail", "Safari", "Bluetoothd", "zsh"]);
    assert_eq!(
        rows.iter().map(|row| row.is_app).collect::<Vec<_>>(),
        [true, true, false, false]
    );
}

#[test]
fn a_query_filters_by_name_or_pid_and_keeps_applications_first() {
    let rows = list(
        vec![process(812, "Notes", true)],
        vec![
            process(90, "notifyd", false),
            process(8123, "node", false),
            process(77, "cfprefsd", false),
        ],
        OWN,
    );
    assert_eq!(names(&filter(&rows, "no")), ["Notes", "node", "notifyd"]);
    assert_eq!(names(&filter(&rows, "nfd")), ["notifyd"]);
    assert_eq!(names(&filter(&rows, "812")), ["Notes", "node"]);
    assert_eq!(filter(&rows, "  ").len(), rows.len());
    assert!(filter(&rows, "xyzzy").is_empty());
}

#[test]
fn the_system_and_islandcast_itself_are_never_targets() {
    assert_eq!(Target::new(0, OWN), Err(KillError::System(0)));
    assert_eq!(Target::new(-42, OWN), Err(KillError::System(-42)));
    assert_eq!(Target::new(1, OWN), Err(KillError::System(1)));
    assert_eq!(Target::new(OWN as i32, OWN), Err(KillError::Itself));
    assert_eq!(Target::new(812, OWN).map(Target::pid), Ok(812));
}

#[test]
fn return_terminates_and_command_return_kills() {
    let command = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    assert_eq!(Signal::for_return(Modifiers::default()), Signal::Terminate);
    assert_eq!(Signal::for_return(command), Signal::Kill);
    assert_eq!(Signal::Terminate.number(), 15);
    assert_eq!(Signal::Kill.number(), 9);
}

#[test]
fn memory_reads_like_activity_monitor() {
    assert_eq!(memory_label(512 * 1024), "512 KB");
    assert_eq!(memory_label(48 * 1024 * 1024 + 300 * 1024), "48.3 MB");
    assert_eq!(memory_label(1288 * 1024 * 1024), "1.3 GB");
}
