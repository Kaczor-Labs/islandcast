use super::*;

const NOW: u64 = 1_000_000;

fn on_battery(monitor: &mut Monitor, percent: u8) {
    monitor.set_power(Power::Battery { percent });
}

#[test]
fn battery_at_or_below_the_threshold_raises_a_notice() {
    let mut monitor = Monitor::new(Settings::default());
    on_battery(&mut monitor, 16);
    assert_eq!(monitor.notice(NOW), None);
    on_battery(&mut monitor, 15);
    assert_eq!(
        monitor.notice(NOW),
        Some(Notice::LowBattery { percent: 15 })
    );
}

#[test]
fn external_power_suppresses_and_clears_the_battery_notice() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_power(Power::External { percent: 5 });
    assert_eq!(monitor.notice(NOW), None);
    on_battery(&mut monitor, 10);
    assert!(monitor.notice(NOW).is_some());
    monitor.dismiss(Kind::LowBattery, NOW);
    monitor.set_power(Power::External { percent: 10 });
    assert_eq!(monitor.notice(NOW), None);
    // Unplugged again: the earlier dismissal no longer applies.
    on_battery(&mut monitor, 10);
    assert_eq!(
        monitor.notice(NOW),
        Some(Notice::LowBattery { percent: 10 })
    );
}

#[test]
fn a_mac_with_no_battery_never_raises_a_battery_notice() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_power(Power::NoBattery);
    assert_eq!(monitor.notice(NOW), None);
}

#[test]
fn battery_notice_stays_until_the_charge_passes_the_clear_margin() {
    let mut monitor = Monitor::new(Settings::default());
    on_battery(&mut monitor, 15);
    on_battery(&mut monitor, 19);
    assert_eq!(
        monitor.notice(NOW),
        Some(Notice::LowBattery { percent: 19 }),
        "inside the margin the notice holds"
    );
    on_battery(&mut monitor, 20);
    assert_eq!(monitor.notice(NOW), None);
    on_battery(&mut monitor, 17);
    assert_eq!(
        monitor.notice(NOW),
        None,
        "rising into the margin does not raise it"
    );
}

#[test]
fn free_space_under_the_floor_raises_a_disk_notice_with_hysteresis() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_free_bytes(25 * GB);
    assert_eq!(monitor.notice(NOW), None);
    monitor.set_free_bytes(19 * GB);
    assert_eq!(
        monitor.notice(NOW),
        Some(Notice::LowDisk {
            free_bytes: 19 * GB
        })
    );
    monitor.set_free_bytes(21 * GB);
    assert!(
        monitor.notice(NOW).is_some(),
        "inside the margin the notice holds"
    );
    monitor.set_free_bytes(22 * GB);
    assert_eq!(monitor.notice(NOW), None);
    monitor.set_free_bytes(20 * GB);
    assert_eq!(monitor.notice(NOW), None);
}

#[test]
fn a_dismissed_notice_returns_after_the_snooze_while_the_condition_holds() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_free_bytes(5 * GB);
    monitor.dismiss(Kind::LowDisk, NOW);
    assert_eq!(monitor.notice(NOW), None);
    monitor.set_free_bytes(4 * GB);
    assert_eq!(monitor.notice(NOW + SNOOZE_SECONDS - 1), None);
    assert_eq!(
        monitor.notice(NOW + SNOOZE_SECONDS),
        Some(Notice::LowDisk { free_bytes: 4 * GB })
    );
}

#[test]
fn a_dismissed_notice_that_clears_comes_back_on_the_next_drop() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_free_bytes(5 * GB);
    monitor.dismiss(Kind::LowDisk, NOW);
    monitor.set_free_bytes(30 * GB);
    monitor.set_free_bytes(5 * GB);
    assert!(monitor.notice(NOW).is_some());
}

#[test]
fn battery_shows_before_disk_and_dismissing_one_reveals_the_other() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_free_bytes(GB);
    on_battery(&mut monitor, 5);
    assert_eq!(
        monitor.notice(NOW).map(Notice::kind),
        Some(Kind::LowBattery)
    );
    monitor.dismiss(Kind::LowBattery, NOW);
    assert_eq!(monitor.notice(NOW).map(Notice::kind), Some(Kind::LowDisk));
}

#[test]
fn turning_a_notice_off_or_moving_its_threshold_reapplies_the_last_reading() {
    let mut monitor = Monitor::new(Settings::default());
    monitor.set_free_bytes(15 * GB);
    assert!(monitor.notice(NOW).is_some());
    monitor.set_settings(Settings {
        disk_enabled: false,
        ..Settings::default()
    });
    assert_eq!(monitor.notice(NOW), None);
    monitor.set_settings(Settings {
        disk_floor_gb: 10,
        ..Settings::default()
    });
    assert_eq!(monitor.notice(NOW), None);
    monitor.set_settings(Settings {
        disk_floor_gb: 50,
        ..Settings::default()
    });
    assert!(monitor.notice(NOW).is_some());
}

#[test]
fn stored_settings_fill_gaps_with_defaults_and_clamp_thresholds() {
    let stored: Settings = serde_json::from_str(r#"{"batteryPercent":90}"#).unwrap();
    assert_eq!(stored.disk_floor_gb, 20);
    assert_eq!(Monitor::new(stored).settings().battery_percent, 30);
}

#[test]
fn notice_text_reads_the_reading() {
    assert_eq!(
        Notice::LowDisk {
            free_bytes: 4_560_000_000
        }
        .text(),
        "Low disk space: 4.6 GB free"
    );
    assert_eq!(Notice::LowBattery { percent: 9 }.text(), "Low battery: 9%");
}
