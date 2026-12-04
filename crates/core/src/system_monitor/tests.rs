use std::time::{Duration, Instant};

use super::*;

const GIB: u64 = 1 << 30;

fn ticks(user: u32, system: u32, idle: u32, nice: u32) -> CpuTicks {
    CpuTicks {
        user,
        system,
        idle,
        nice,
    }
}

fn process(pid: i32, name: &str, cpu_ms: u64, footprint: u64) -> ProcessReading {
    ProcessReading {
        pid,
        name: name.to_owned(),
        cpu_time: Duration::from_millis(cpu_ms),
        footprint,
    }
}

fn flags(
    ejectable: Option<bool>,
    internal: Option<bool>,
    local: Option<bool>,
    root: Option<bool>,
) -> VolumeFlags {
    VolumeFlags {
        ejectable,
        internal,
        local,
        root,
    }
}

fn volume(path: &str, name: &str, flags: VolumeFlags) -> Volume {
    Volume {
        path: path.to_owned(),
        name: name.to_owned(),
        flags,
    }
}

fn memory(pressure: MemoryPressure) -> MemoryReading {
    MemoryReading {
        used: 6 * GIB,
        total: 16 * GIB,
        pressure,
    }
}

fn sample(at: Instant, cpu: CpuTicks, network: NetworkCounters) -> Sample {
    Sample {
        at,
        cpu: Some(cpu),
        memory: memory(MemoryPressure::Normal),
        disk: Some(DiskReading {
            total: 500 * GB,
            free: 200 * GB,
        }),
        network: Some(network),
        processes: vec![process(1, "launchd", 0, 10)],
        volumes: Vec::new(),
    }
}

#[test]
fn cpu_load_is_the_busy_share_of_the_ticks_between_readings() {
    let load = cpu_load(ticks(100, 50, 800, 50), ticks(160, 70, 900, 70)).unwrap();
    assert!((load - 0.5).abs() < 1e-9, "load {load}");
    assert_eq!(cpu_load(ticks(1, 1, 1, 1), ticks(1, 1, 1, 1)), None);
}

#[test]
fn cpu_ticks_that_wrap_past_u32_still_count_forward() {
    let before = ticks(u32::MAX - 9, 0, u32::MAX - 29, 0);
    let after = ticks(10, 0, 10, 0);
    let load = cpu_load(before, after).unwrap();
    assert!((load - 0.333_333).abs() < 1e-3, "load {load}");
}

#[test]
fn cpu_turns_hot_only_after_twelve_seconds_at_ninety_percent() {
    let start = Instant::now();
    let mut warnings = Warnings::default();
    for second in 0..12 {
        warnings.update_cpu(0.95, start + Duration::from_secs(second));
        assert!(!warnings.hot().cpu, "hot too early at {second}s");
    }
    warnings.update_cpu(0.90, start + Duration::from_secs(12));
    assert!(warnings.hot().cpu);
}

#[test]
fn a_dip_below_ninety_restarts_the_hold() {
    let start = Instant::now();
    let mut warnings = Warnings::default();
    warnings.update_cpu(0.95, start);
    warnings.update_cpu(0.80, start + Duration::from_secs(6));
    warnings.update_cpu(0.95, start + Duration::from_secs(8));
    warnings.update_cpu(0.95, start + Duration::from_secs(14));
    assert!(!warnings.hot().cpu);
    warnings.update_cpu(0.95, start + Duration::from_secs(20));
    assert!(warnings.hot().cpu);
}

#[test]
fn hot_cpu_cools_only_below_seventy_five_percent() {
    let start = Instant::now();
    let mut warnings = Warnings::default();
    warnings.update_cpu(0.99, start);
    warnings.update_cpu(0.99, start + Duration::from_secs(12));
    warnings.update_cpu(0.80, start + Duration::from_secs(14));
    warnings.update_cpu(0.75, start + Duration::from_secs(16));
    assert!(warnings.hot().cpu, "75% is not cool yet");
    warnings.update_cpu(0.74, start + Duration::from_secs(18));
    assert!(!warnings.hot().cpu);
}

#[test]
fn memory_is_hot_at_critical_pressure_and_cools_back_at_normal() {
    let mut warnings = Warnings::default();
    warnings.update_memory(MemoryPressure::Warning);
    assert!(!warnings.hot().memory);
    warnings.update_memory(MemoryPressure::Critical);
    assert!(warnings.hot().memory);
    warnings.update_memory(MemoryPressure::Warning);
    assert!(warnings.hot().memory, "warning keeps a critical state");
    warnings.update_memory(MemoryPressure::Normal);
    assert!(!warnings.hot().memory);
}

#[test]
fn a_disk_is_almost_full_under_ten_percent_and_twenty_gigabytes_free() {
    let mut warnings = Warnings::default();
    // 9% free, but 45 GB of it: not full.
    warnings.update_disk(DiskReading {
        total: 500 * GB,
        free: 45 * GB,
    });
    assert!(!warnings.hot().disk);
    // 15 GB free of 500 GB: 3%.
    warnings.update_disk(DiskReading {
        total: 500 * GB,
        free: 15 * GB,
    });
    assert!(warnings.hot().disk);
}

#[test]
fn a_full_disk_cools_at_twelve_percent_or_twenty_four_gigabytes() {
    let full = || {
        let mut warnings = Warnings::default();
        warnings.update_disk(DiskReading {
            total: 128 * GB,
            free: 10 * GB,
        });
        assert!(warnings.hot().disk);
        warnings
    };
    let mut warnings = full();
    // 11% and 14 GB: still between the lines.
    warnings.update_disk(DiskReading {
        total: 128 * GB,
        free: 14 * GB,
    });
    assert!(warnings.hot().disk);
    // 12.5%.
    warnings.update_disk(DiskReading {
        total: 128 * GB,
        free: 16 * GB,
    });
    assert!(!warnings.hot().disk);

    let mut warnings = full();
    // A larger disk at 4.8% with 24 GB free cools on the bytes alone.
    warnings.update_disk(DiskReading {
        total: 500 * GB,
        free: 24 * GB,
    });
    assert!(!warnings.hot().disk);
}

#[test]
fn a_disk_under_ten_gigabytes_never_warns() {
    let mut warnings = Warnings::default();
    warnings.update_disk(DiskReading {
        total: 8 * GB,
        free: GB / 10,
    });
    assert!(!warnings.hot().disk);
}

#[test]
fn the_most_urgent_warning_takes_the_closed_pill() {
    let start = Instant::now();
    let mut warnings = Warnings::default();
    assert_eq!(warnings.hot().badge(), None);
    warnings.update_disk(DiskReading {
        total: 100 * GB,
        free: GB,
    });
    assert_eq!(warnings.hot().badge(), Some(Hot::Disk));
    warnings.update_cpu(1.0, start);
    warnings.update_cpu(1.0, start + CPU_HOLD);
    assert_eq!(warnings.hot().badge(), Some(Hot::Cpu));
    warnings.update_memory(MemoryPressure::Critical);
    assert_eq!(warnings.hot().badge(), Some(Hot::Memory));
}

#[test]
fn every_warning_is_spelled_out_in_words() {
    assert_eq!(Hot::Cpu.label(), "Running hot");
    assert_eq!(Hot::Memory.label(), "Pressure critical");
    assert_eq!(Hot::Disk.label(), "Almost full");
    for hot in [Hot::Cpu, Hot::Memory, Hot::Disk] {
        assert!(!hot.word().contains(' '), "{hot:?} needs one word");
        assert!(!hot.symbol().is_empty());
    }
}

#[test]
fn network_rate_is_bytes_per_second_between_readings() {
    let rate = network_rate(
        NetworkCounters {
            received: 1_000,
            sent: 500,
        },
        NetworkCounters {
            received: 3_000,
            sent: 1_500,
        },
        Duration::from_millis(500),
    );
    assert_eq!(
        rate,
        Some(NetworkRate {
            down: 4_000,
            up: 2_000
        })
    );
    assert_eq!(
        network_rate(
            NetworkCounters::default(),
            NetworkCounters::default(),
            Duration::ZERO
        ),
        None
    );
}

#[test]
fn a_counter_that_goes_back_reads_as_a_reset_not_a_burst() {
    let rate = network_rate(
        NetworkCounters {
            received: u64::MAX - 10,
            sent: 9_000,
        },
        NetworkCounters {
            received: 20,
            sent: 11_000,
        },
        Duration::from_secs(2),
    );
    assert_eq!(rate, Some(NetworkRate { down: 0, up: 1_000 }));
}

#[test]
fn top_processes_rank_by_cpu_then_footprint_then_name() {
    let previous = [
        process(10, "idle", 0, 900),
        process(11, "busy", 0, 100),
        process(12, "beta", 100, 50),
        process(13, "alpha", 100, 50),
        process(14, "small", 0, 1),
        process(15, "tiny", 0, 2),
    ];
    let current = [
        process(10, "idle", 0, 900),
        process(11, "busy", 1_000, 100),
        process(12, "beta", 600, 50),
        process(13, "alpha", 600, 50),
        process(14, "small", 0, 1),
        process(15, "tiny", 0, 2),
        process(16, "new", 5_000, 3),
    ];
    let top = top_processes(&previous, &current, Duration::from_secs(1));
    let names: Vec<&str> = top.iter().map(|process| process.name.as_str()).collect();
    assert_eq!(names, ["busy", "alpha", "beta", "idle", "new"]);
    assert!((top[0].cpu - 1.0).abs() < 1e-9);
    assert!((top[1].cpu - 0.5).abs() < 1e-9);
    assert_eq!(top[3].footprint, 900);
    // A process with no earlier reading has no measured CPU yet.
    assert_eq!(top[4].cpu, 0.0);
}

#[test]
fn a_reused_pid_whose_cpu_time_went_back_has_no_cpu_yet() {
    let top = top_processes(
        &[process(7, "old", 9_000, 1)],
        &[process(7, "fresh", 100, 1)],
        Duration::from_secs(2),
    );
    assert_eq!(top[0].cpu, 0.0);
}

#[test]
fn equal_processes_fall_back_to_pid_order() {
    let current = [process(9, "same", 0, 1), process(3, "same", 0, 1)];
    let top = top_processes(&current, &current, Duration::from_secs(2));
    let pids: Vec<i32> = top.iter().map(|process| process.pid).collect();
    assert_eq!(pids, [3, 9]);
}

#[test]
fn only_external_non_root_volumes_are_ejectable() {
    let volumes = vec![
        volume(
            "/",
            "Macintosh HD",
            flags(Some(false), Some(true), Some(true), Some(true)),
        ),
        volume(
            "/Volumes/Server",
            "Server",
            flags(Some(true), None, Some(false), Some(false)),
        ),
        volume(
            "/Volumes/Stick",
            "Stick",
            flags(Some(true), Some(false), Some(true), Some(false)),
        ),
        volume(
            "/Volumes/Dock",
            "Dock Drive",
            flags(Some(false), Some(false), Some(true), Some(false)),
        ),
        volume(
            "/Volumes/Image",
            "archive",
            flags(Some(true), None, Some(true), Some(false)),
        ),
        volume(
            "/Volumes/Data",
            "Internal Data",
            flags(Some(false), Some(true), Some(true), Some(false)),
        ),
        volume("/Volumes/Odd", "Unknown", flags(None, None, None, None)),
    ];
    let names: Vec<String> = ejectable(volumes)
        .into_iter()
        .map(|volume| volume.name)
        .collect();
    assert_eq!(names, ["archive", "Dock Drive", "Stick"]);
}

#[test]
fn an_eject_runs_once_and_reports_who_holds_a_busy_disk() {
    let mut ejections = Ejections::default();
    assert_eq!(ejections.state("/Volumes/Stick"), EjectState::Idle);
    assert!(ejections.begin("/Volumes/Stick"));
    assert!(!ejections.begin("/Volumes/Stick"), "a second click waits");
    assert_eq!(ejections.state("/Volumes/Stick"), EjectState::Ejecting);
    ejections.finish(
        "/Volumes/Stick",
        EjectOutcome::Busy(Some("Preview".to_owned())),
    );
    assert_eq!(
        ejections.state("/Volumes/Stick"),
        EjectState::Busy(Some("Preview".to_owned()))
    );
    assert_eq!(
        ejections.state("/Volumes/Stick").label().as_deref(),
        Some("In use by Preview")
    );
    assert!(
        ejections.begin("/Volumes/Stick"),
        "a busy disk can be tried again"
    );
    ejections.finish("/Volumes/Stick", EjectOutcome::Ejected);
    assert_eq!(ejections.state("/Volumes/Stick"), EjectState::Ejected);
    assert!(!ejections.begin("/Volumes/Stick"));
}

#[test]
fn a_result_that_arrives_after_the_page_stopped_is_dropped() {
    let mut ejections = Ejections::default();
    assert!(ejections.begin("/Volumes/Stick"));
    ejections.clear();
    ejections.finish("/Volumes/Stick", EjectOutcome::Ejected);
    assert_eq!(ejections.state("/Volumes/Stick"), EjectState::Idle);
}

#[test]
fn a_volume_that_left_forgets_its_state() {
    let mut ejections = Ejections::default();
    assert!(ejections.begin("/Volumes/Stick"));
    ejections.finish("/Volumes/Stick", EjectOutcome::Busy(None));
    assert_eq!(
        ejections.state("/Volumes/Stick").label().as_deref(),
        Some("In use")
    );
    ejections.retain_mounted(&[]);
    assert_eq!(ejections.state("/Volumes/Stick"), EjectState::Idle);
}

#[test]
fn the_first_reading_is_a_baseline_and_the_second_has_rates() {
    let start = Instant::now();
    let mut monitor = Monitor::default();
    let first = monitor.record(sample(
        start,
        ticks(0, 0, 0, 0),
        NetworkCounters {
            received: 0,
            sent: 0,
        },
    ));
    assert_eq!(first.cpu, None);
    assert_eq!(first.network, None);
    let second = monitor.record(sample(
        start + FOLLOW_UP,
        ticks(10, 0, 30, 0),
        NetworkCounters {
            received: 1_000,
            sent: 500,
        },
    ));
    assert_eq!(second.cpu, Some(0.25));
    assert_eq!(
        second.network,
        Some(NetworkRate {
            down: 2_000,
            up: 1_000
        })
    );
}

#[test]
fn stopping_drops_the_baseline_and_in_flight_ejects_but_keeps_the_last_warning() {
    let start = Instant::now();
    let mut monitor = Monitor::default();
    let mut busy = sample(start, ticks(0, 0, 0, 0), NetworkCounters::default());
    busy.memory = memory(MemoryPressure::Critical);
    monitor.record(busy);
    assert!(monitor.ejections_mut().begin("/Volumes/Stick"));
    monitor.stop();
    assert_eq!(monitor.badge(), Some(Hot::Memory));
    assert_eq!(
        monitor.ejections_mut().state("/Volumes/Stick"),
        EjectState::Idle
    );
    let again = monitor.record(sample(
        start + Duration::from_secs(60),
        ticks(5, 5, 5, 5),
        NetworkCounters::default(),
    ));
    assert_eq!(again.cpu, None, "no delta across a stop");
    assert_eq!(monitor.badge(), None);
}

#[test]
fn the_cpu_hold_does_not_span_a_stop() {
    let start = Instant::now();
    let mut monitor = Monitor::default();
    let mut at = start;
    let mut cpu = ticks(0, 0, 0, 0);
    for _ in 0..4 {
        monitor.record(sample(at, cpu, NetworkCounters::default()));
        at += SAMPLE_INTERVAL;
        cpu.user += 100;
    }
    monitor.stop();
    for _ in 0..4 {
        monitor.record(sample(at, cpu, NetworkCounters::default()));
        at += SAMPLE_INTERVAL;
        cpu.user += 100;
    }
    assert_eq!(monitor.badge(), None, "two short runs are not one long one");
}

#[test]
fn units_follow_the_finder_and_activity_monitor() {
    assert_eq!(memory_size(16 * GIB), "16.0 GB");
    assert_eq!(memory_size(GIB / 2), "512 MB");
    assert_eq!(disk_size(245_100_000_000), "245 GB");
    assert_eq!(disk_size(1_500_000_000_000), "1.50 TB");
    assert_eq!(disk_size(9_870_000_000), "9.87 GB");
    assert_eq!(rate(0), "0 KB/s");
    assert_eq!(rate(1_234_000), "1.2 MB/s");
    assert_eq!(rate(950), "1 KB/s");
    assert_eq!(percent(0.256), "26%");
}

#[test]
fn the_home_line_sums_up_and_names_warnings_in_words() {
    let start = Instant::now();
    let mut monitor = Monitor::default();
    monitor.record(sample(start, ticks(0, 0, 0, 0), NetworkCounters::default()));
    let mut critical = sample(
        start + FOLLOW_UP,
        ticks(10, 0, 30, 0),
        NetworkCounters::default(),
    );
    critical.memory = memory(MemoryPressure::Critical);
    let snapshot = monitor.record(critical);
    assert_eq!(
        snapshot.home_line(),
        "CPU 25% · Memory 6.0 of 16.0 GB, pressure critical · 200 GB free"
    );
    let baseline =
        Monitor::default().record(sample(start, ticks(0, 0, 0, 0), NetworkCounters::default()));
    assert_eq!(
        baseline.home_line(),
        "CPU — · Memory 6.0 of 16.0 GB · 200 GB free"
    );
}

#[test]
fn a_failed_read_keeps_the_earlier_baseline() {
    let start = Instant::now();
    let mut monitor = Monitor::default();
    monitor.record(sample(
        start,
        ticks(0, 0, 0, 0),
        NetworkCounters {
            received: 1_000,
            sent: 1_000,
        },
    ));
    let mut failed = sample(
        start + SAMPLE_INTERVAL,
        ticks(0, 0, 0, 0),
        NetworkCounters::default(),
    );
    failed.cpu = None;
    failed.network = None;
    let blank = monitor.record(failed);
    assert_eq!((blank.cpu, blank.network), (None, None));
    let next = monitor.record(sample(
        start + SAMPLE_INTERVAL * 2,
        ticks(10, 0, 30, 0),
        NetworkCounters {
            received: 5_000,
            sent: 3_000,
        },
    ));
    assert_eq!(next.cpu, Some(0.25));
    assert_eq!(
        next.network,
        Some(NetworkRate {
            down: 1_000,
            up: 500
        }),
        "the rate spans back to the last good read"
    );
}
