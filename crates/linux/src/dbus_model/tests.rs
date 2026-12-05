use super::*;
use islandcast_core::system_monitor::{Volume, VolumeFlags};
use std::time::Duration;

fn props(pairs: Vec<(&str, Value)>) -> Props {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn s(text: &str) -> Value {
    Value::Str(text.into())
}

fn path(text: &str) -> Value {
    Value::ObjectPath(text.into())
}

fn playing() -> Props {
    props(vec![
        ("PlaybackStatus", s("Playing")),
        (
            "Metadata",
            Value::Dict(props(vec![
                ("mpris:trackid", path("/org/mpris/MediaPlayer2/Track/7")),
                ("mpris:length", Value::I64(215_000_000)),
                ("mpris:artUrl", s("file:///tmp/cover.png")),
                ("xesam:title", s("Song")),
                ("xesam:album", s("Album")),
                ("xesam:artist", Value::Array(vec![s("One"), s("Two")])),
            ])),
        ),
        ("Position", Value::I64(30_000_000)),
        ("Rate", Value::F64(1.0)),
        ("CanGoNext", Value::Bool(true)),
        ("CanGoPrevious", Value::Bool(false)),
        ("CanPlay", Value::Bool(true)),
        ("CanPause", Value::Bool(true)),
        ("CanSeek", Value::Bool(true)),
        ("CanControl", Value::Bool(true)),
    ])
}

#[test]
fn mpris_names_need_a_player_suffix() {
    assert!(is_mpris_name("org.mpris.MediaPlayer2.spotify"));
    assert!(is_mpris_name(
        "org.mpris.MediaPlayer2.firefox.instance_1_42"
    ));
    assert!(!is_mpris_name("org.mpris.MediaPlayer2."));
    assert!(!is_mpris_name("org.mpris.MediaPlayer2"));
    assert!(!is_mpris_name("org.freedesktop.Notifications"));
}

#[test]
fn a_player_decodes_its_properties_and_metadata() {
    let player = Player::from_props(&playing());
    assert_eq!(player.status, PlaybackStatus::Playing);
    assert_eq!(player.track.title, "Song");
    assert_eq!(player.track.artists, vec!["One", "Two"]);
    assert_eq!(player.track.album, "Album");
    assert_eq!(player.track.art_url, "file:///tmp/cover.png");
    assert_eq!(player.track.id, "/org/mpris/MediaPlayer2/Track/7");
    assert_eq!(player.track.length, Some(Duration::from_secs(215)));
    assert_eq!(player.position, Some(Duration::from_secs(30)));
    assert!(player.can_go_next && !player.can_go_previous && player.can_seek);
}

#[test]
fn a_player_takes_changes_and_invalidations() {
    let mut player = Player::from_props(&playing());
    player.apply(
        &props(vec![
            ("PlaybackStatus", s("Paused")),
            (
                "Metadata",
                Value::Dict(props(vec![
                    ("xesam:title", s("Other")),
                    ("xesam:artist", s("Solo")),
                    ("mpris:length", Value::U64(1_000_000)),
                ])),
            ),
        ]),
        &[],
    );
    assert_eq!(player.status, PlaybackStatus::Paused);
    assert_eq!(player.track.title, "Other");
    assert_eq!(player.track.artists, vec!["Solo"]);
    assert_eq!(player.track.length, Some(Duration::from_secs(1)));
    assert!(player.can_go_next);
    player.apply(&Props::new(), &["Metadata".into(), "CanGoNext".into()]);
    assert_eq!(player.track, Track::default());
    assert!(!player.can_go_next);
    player.apply(&props(vec![("PlaybackStatus", s("Bogus"))]), &[]);
    assert_eq!(player.status, PlaybackStatus::Stopped);
}

#[test]
fn position_advances_only_while_playing_and_stops_at_the_length() {
    let mut player = Player::from_props(&playing());
    assert_eq!(
        player.position_after(Duration::from_secs(10)),
        Some(Duration::from_secs(40))
    );
    assert_eq!(
        player.position_after(Duration::from_secs(1000)),
        Some(Duration::from_secs(215))
    );
    player.rate = 2.0;
    assert_eq!(
        player.position_after(Duration::from_secs(10)),
        Some(Duration::from_secs(50))
    );
    player.rate = 1e300;
    assert_eq!(
        player.position_after(Duration::from_secs(10)),
        Some(Duration::from_secs(215))
    );
    player.rate = 2.0;
    player.status = PlaybackStatus::Paused;
    assert_eq!(
        player.position_after(Duration::from_secs(10)),
        Some(Duration::from_secs(30))
    );
    player.position = None;
    assert_eq!(player.position_after(Duration::from_secs(10)), None);
}

#[test]
fn the_upower_display_device_decodes_and_updates() {
    let mut battery = Battery::from_props(&props(vec![
        ("Type", Value::U32(2)),
        ("IsPresent", Value::Bool(true)),
        ("Percentage", Value::F64(42.0)),
        ("State", Value::U32(2)),
        ("TimeToEmpty", Value::I64(3600)),
        ("TimeToFull", Value::I64(0)),
        ("WarningLevel", Value::U32(3)),
        ("IconName", s("battery-low-symbolic")),
    ]));
    assert!(battery.present && battery.is_battery());
    assert_eq!(battery.percentage, 42.0);
    assert_eq!(battery.state, BatteryState::Discharging);
    assert_eq!(battery.time_to_empty, Some(Duration::from_secs(3600)));
    assert_eq!(battery.time_to_full, None);
    assert_eq!(battery.warning, WarningLevel::Low);
    battery.apply(
        &props(vec![
            ("State", Value::U32(1)),
            ("WarningLevel", Value::U32(1)),
        ]),
        &[],
    );
    assert_eq!(battery.state, BatteryState::Charging);
    assert_eq!(battery.warning, WarningLevel::None);
    battery.apply(&props(vec![("State", Value::U32(99))]), &[]);
    assert_eq!(battery.state, BatteryState::Unknown);
    assert!(!Battery::from_props(&props(vec![("Type", Value::U32(1))])).is_battery());
}

fn headphones() -> Interfaces {
    [
        (
            "org.bluez.Device1".to_owned(),
            props(vec![
                ("Address", s("AA:BB:CC:DD:EE:FF")),
                ("Name", s("WH-1000XM5")),
                ("Alias", s("Headphones")),
                ("Connected", Value::Bool(true)),
                ("Paired", Value::Bool(true)),
                ("Icon", s("audio-headset")),
            ]),
        ),
        (
            "org.bluez.Battery1".to_owned(),
            props(vec![("Percentage", Value::Byte(15))]),
        ),
    ]
    .into_iter()
    .collect()
}

#[test]
fn a_bluez_device_comes_from_its_interfaces() {
    let device = Device::from_interfaces("/org/bluez/hci0/dev_AA", &headphones()).unwrap();
    assert_eq!(device.path, "/org/bluez/hci0/dev_AA");
    assert_eq!(device.address, "AA:BB:CC:DD:EE:FF");
    assert_eq!(device.name, "Headphones");
    assert!(device.connected && device.paired);
    assert_eq!(device.icon, "audio-headset");
    assert_eq!(device.battery, Some(15));
    let mut only_battery = headphones();
    only_battery.remove("org.bluez.Device1");
    assert_eq!(Device::from_interfaces("/x", &only_battery), None);
}

#[test]
fn a_bluez_device_follows_changes_and_removed_interfaces() {
    let mut device = Device::from_interfaces("/d", &headphones()).unwrap();
    device.apply(
        "org.bluez.Battery1",
        &props(vec![("Percentage", Value::Byte(10))]),
        &[],
    );
    assert_eq!(device.battery, Some(10));
    device.apply(
        "org.bluez.Device1",
        &props(vec![("Connected", Value::Bool(false))]),
        &["Alias".into()],
    );
    assert!(!device.connected);
    assert_eq!(device.name, "WH-1000XM5");
    device.remove_interfaces(&["org.bluez.Battery1".into()]);
    assert_eq!(device.battery, None);
    let mut nameless = headphones();
    nameless
        .get_mut("org.bluez.Device1")
        .unwrap()
        .remove("Alias");
    nameless
        .get_mut("org.bluez.Device1")
        .unwrap()
        .remove("Name");
    let device = Device::from_interfaces("/d", &nameless).unwrap();
    assert_eq!(device.name, "AA:BB:CC:DD:EE:FF");
}

fn bytes(text: &str) -> Value {
    let mut raw = text.as_bytes().to_vec();
    raw.push(0);
    Value::Bytes(raw)
}

fn block(drive: &str, system: bool, ignore: bool, label: &str, mounts: &[&str]) -> Interfaces {
    let mut interfaces: Interfaces = [(
        "org.freedesktop.UDisks2.Block".to_owned(),
        props(vec![
            ("Drive", path(drive)),
            ("HintSystem", Value::Bool(system)),
            ("HintIgnore", Value::Bool(ignore)),
            ("IdLabel", s(label)),
            ("Device", bytes("/dev/sdx1")),
        ]),
    )]
    .into_iter()
    .collect();
    interfaces.insert(
        "org.freedesktop.UDisks2.Filesystem".to_owned(),
        props(vec![(
            "MountPoints",
            Value::Array(mounts.iter().map(|m| bytes(m)).collect()),
        )]),
    );
    interfaces
}

#[test]
fn udisks_lists_mounted_removable_filesystems_only() {
    const DRIVES: &str = "/org/freedesktop/UDisks2/drives/";
    const BLOCKS: &str = "/org/freedesktop/UDisks2/block_devices/";
    let drive = |removable: bool| -> Interfaces {
        [(
            "org.freedesktop.UDisks2.Drive".to_owned(),
            props(vec![
                ("Removable", Value::Bool(removable)),
                ("Ejectable", Value::Bool(removable)),
                ("CanPowerOff", Value::Bool(removable)),
            ]),
        )]
        .into_iter()
        .collect()
    };
    let objects: Objects = [
        (format!("{DRIVES}Stick"), drive(true)),
        (format!("{DRIVES}Nvme"), drive(false)),
        (
            format!("{BLOCKS}sdb1"),
            block(
                &format!("{DRIVES}Stick"),
                false,
                false,
                "",
                &["/run/media/u/Untitled"],
            ),
        ),
        (
            format!("{BLOCKS}sda1"),
            block(
                &format!("{DRIVES}Stick"),
                false,
                false,
                "STICK",
                &["/run/media/u/STICK"],
            ),
        ),
        (
            format!("{BLOCKS}nvme0n1p2"),
            block(&format!("{DRIVES}Nvme"), true, false, "root", &["/"]),
        ),
        (
            format!("{BLOCKS}sdc1"),
            block(&format!("{DRIVES}Stick"), false, false, "IDLE", &[]),
        ),
        (
            format!("{BLOCKS}loop0"),
            block("/", false, true, "snap", &["/snap/x"]),
        ),
    ]
    .into_iter()
    .collect();
    let mounts = udisks_mounts(&objects);
    assert_eq!(
        mounts
            .iter()
            .map(|m| m.volume.name.as_str())
            .collect::<Vec<_>>(),
        vec!["STICK", "Untitled"]
    );
    assert_eq!(
        mounts[0],
        UdisksMount {
            block: format!("{BLOCKS}sda1"),
            drive: Some(format!("{DRIVES}Stick")),
            device: "/dev/sdx1".into(),
            can_power_off: true,
            volume: Volume {
                path: "/run/media/u/STICK".into(),
                name: "STICK".into(),
                flags: VolumeFlags {
                    ejectable: Some(true),
                    internal: Some(false),
                    local: Some(true),
                    root: Some(false),
                },
            },
        }
    );
}

#[test]
fn udisks_needs_a_system_hint_or_a_removable_drive_and_skips_empty_mount_points() {
    const DRIVES: &str = "/org/freedesktop/UDisks2/drives/";
    let fixed: Interfaces = [(
        "org.freedesktop.UDisks2.Drive".to_owned(),
        props(vec![("Removable", Value::Bool(false))]),
    )]
    .into_iter()
    .collect();
    let mut unhinted = block(
        &format!("{DRIVES}Fixed"),
        false,
        false,
        "DATA",
        &["/mnt/data"],
    );
    unhinted
        .get_mut("org.freedesktop.UDisks2.Block")
        .unwrap()
        .remove("HintSystem");
    let mut leading_empty = block(&format!("{DRIVES}Fixed"), false, false, "USB", &[]);
    leading_empty.insert(
        "org.freedesktop.UDisks2.Filesystem".to_owned(),
        props(vec![(
            "MountPoints",
            Value::Array(vec![bytes(""), bytes("/run/media/u/USB")]),
        )]),
    );
    let objects: Objects = [
        (format!("{DRIVES}Fixed"), fixed),
        ("/b/unhinted".to_owned(), unhinted),
        ("/b/leading".to_owned(), leading_empty),
    ]
    .into_iter()
    .collect();
    let mounts = udisks_mounts(&objects);
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].block, "/b/leading");
    assert_eq!(mounts[0].volume.path, "/run/media/u/USB");
}

#[test]
fn values_convert_between_numeric_types() {
    assert_eq!(Value::U32(7).as_i64(), Some(7));
    assert_eq!(Value::Byte(7).as_i64(), Some(7));
    assert_eq!(Value::U64(u64::MAX).as_i64(), None);
    assert_eq!(Value::I32(-2).as_f64(), Some(-2.0));
    assert_eq!(Value::Variant(Box::new(s("x"))).as_str(), Some("x"));
    assert_eq!(bytes("/a").as_bytestring(), Some("/a".into()));
    assert_eq!(
        Value::Array(vec![Value::Byte(b'/'), Value::Byte(0)]).as_bytestring(),
        Some("/".into())
    );
}
