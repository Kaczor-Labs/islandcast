use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gio::prelude::*;
use glib::VariantClass;
use islandcast_linux::dbus_model::{
    Battery, Device as BluezDevice, Interfaces, Objects, PlaybackStatus, Player, Props,
    UdisksMount, Value, is_mpris_name, udisks_mounts,
};

#[derive(Clone, Debug)]
pub struct MprisState {
    pub bus_name: String,
    pub player: Player,
    pub updated_at: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct HardwareSnapshot {
    pub battery: Option<Battery>,
    pub active_power_profile: Option<String>,
    pub power_profiles: Vec<String>,
    pub bluetooth_devices: Vec<BluezDevice>,
    pub removable_mounts: Vec<UdisksMount>,
}

pub struct DbusCallbacks {
    pub on_mpris: Rc<dyn Fn(Option<MprisState>)>,
    pub on_hardware: Rc<dyn Fn(HardwareSnapshot)>,
    pub on_resume_from_sleep: Rc<dyn Fn()>,
}

struct Inner {
    session: Option<gio::DBusConnection>,
    system: Option<gio::DBusConnection>,
    session_subs: Vec<gio::SignalSubscription>,
    system_subs: Vec<gio::SignalSubscription>,
    hardware_subs: Vec<gio::SignalSubscription>,
    hardware_watching: bool,
    mpris_players: BTreeMap<String, MprisState>,
    mpris_owners: BTreeMap<String, String>,
    unknown_mpris_senders: BTreeMap<String, Instant>,
    mpris_discovery_in_flight: bool,
    active_mpris: Option<String>,
    hardware: HardwareSnapshot,
    bluez_devices: BTreeMap<String, BluezDevice>,
    udisks_objects: Objects,
    callbacks: DbusCallbacks,
}

pub struct DbusHost {
    inner: Rc<RefCell<Inner>>,
}

impl DbusHost {
    pub fn start(callbacks: DbusCallbacks) -> Rc<Self> {
        let inner = Rc::new(RefCell::new(Inner {
            session: None,
            system: None,
            session_subs: Vec::new(),
            system_subs: Vec::new(),
            hardware_subs: Vec::new(),
            hardware_watching: false,
            mpris_players: BTreeMap::new(),
            mpris_owners: BTreeMap::new(),
            unknown_mpris_senders: BTreeMap::new(),
            mpris_discovery_in_flight: false,
            active_mpris: None,
            hardware: HardwareSnapshot::default(),
            bluez_devices: BTreeMap::new(),
            udisks_objects: Objects::new(),
            callbacks,
        }));

        let inner_sess = inner.clone();
        gio::bus_get(gio::BusType::Session, gio::Cancellable::NONE, move |res| {
            if let Ok(conn) = res {
                attach_session_bus(&inner_sess, conn);
            }
        });

        let inner_sys = inner.clone();
        gio::bus_get(gio::BusType::System, gio::Cancellable::NONE, move |res| {
            if let Ok(conn) = res {
                attach_system_bus(&inner_sys, conn);
            }
        });

        Rc::new(Self { inner })
    }

    pub fn current_mpris(&self) -> Option<MprisState> {
        let st = self.inner.borrow();
        let active = st.active_mpris.as_deref()?;
        st.mpris_players.get(active).cloned()
    }

    pub fn current_hardware(&self) -> HardwareSnapshot {
        self.inner.borrow().hardware.clone()
    }

    /// Subscribes to UPower, PowerProfiles, BlueZ, and UDisks2 ONLY while the System page is
    /// visible so periodic UPower battery updates never wake the idle island.
    pub fn start_hardware_watch(&self) {
        let conn = {
            let mut st = self.inner.borrow_mut();
            if st.hardware_watching {
                return;
            }
            st.hardware_watching = true;
            st.system.clone()
        };
        if let Some(conn) = conn {
            attach_hardware_signals(&self.inner, &conn);
        }
    }

    pub fn stop_hardware_watch(&self) {
        let mut st = self.inner.borrow_mut();
        st.hardware_watching = false;
        st.hardware_subs.clear();
    }

    pub fn mpris_command(&self, method: &str) {
        let (conn, dest) = {
            let st = self.inner.borrow();
            let Some(conn) = st.session.clone() else {
                return;
            };
            let Some(dest) = st.active_mpris.clone() else {
                return;
            };
            (conn, dest)
        };
        conn.call(
            Some(&dest),
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
            method,
            None,
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    pub fn set_power_profile(&self, profile: &str) {
        let conn = self.inner.borrow().system.clone();
        if let Some(conn) = conn {
            let params = glib::Variant::tuple_from_iter([
                "org.freedesktop.UPower.PowerProfiles".to_variant(),
                "ActiveProfile".to_variant(),
                glib::Variant::from_variant(&profile.to_variant()),
            ]);
            conn.call(
                Some("org.freedesktop.UPower.PowerProfiles"),
                "/org/freedesktop/UPower/PowerProfiles",
                "org.freedesktop.DBus.Properties",
                "Set",
                Some(&params),
                None,
                gio::DBusCallFlags::NONE,
                2000,
                gio::Cancellable::NONE,
                |_| {},
            );
        }
    }

    pub fn set_bluetooth_connected(&self, path: &str, connect: bool) {
        let Some(conn) = self.inner.borrow().system.clone() else {
            return;
        };
        let method = if connect { "Connect" } else { "Disconnect" };
        conn.call(
            Some("org.bluez"),
            path,
            "org.bluez.Device1",
            method,
            None,
            None,
            gio::DBusCallFlags::NONE,
            10_000,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    pub fn eject_mount(&self, mount: &UdisksMount) {
        let Some(conn) = self.inner.borrow().system.clone() else {
            return;
        };
        let opts: BTreeMap<String, glib::Variant> = BTreeMap::new();
        let params = (opts,).to_variant();
        let drive = mount.drive.clone();
        let can_power_off = mount.can_power_off;
        let conn_after = conn.clone();
        conn.call(
            Some("org.freedesktop.UDisks2"),
            &mount.block,
            "org.freedesktop.UDisks2.Filesystem",
            "Unmount",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            10_000,
            gio::Cancellable::NONE,
            move |res| {
                if res.is_ok()
                    && can_power_off
                    && let Some(drive_path) = drive
                {
                    let opts2: BTreeMap<String, glib::Variant> = BTreeMap::new();
                    let p2 = (opts2,).to_variant();
                    conn_after.call(
                        Some("org.freedesktop.UDisks2"),
                        &drive_path,
                        "org.freedesktop.UDisks2.Drive",
                        "PowerOff",
                        Some(&p2),
                        None,
                        gio::DBusCallFlags::NONE,
                        10_000,
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }
            },
        );
    }
}

impl Drop for DbusHost {
    fn drop(&mut self) {
        let mut st = self.inner.borrow_mut();
        st.session_subs.clear();
        st.system_subs.clear();
        st.hardware_subs.clear();
        st.session.take();
        st.system.take();
    }
}

fn attach_session_bus(inner: &Rc<RefCell<Inner>>, conn: gio::DBusConnection) {
    let inner_names = inner.clone();
    let conn_names = conn.clone();
    let sub_owner = conn.subscribe_to_signal(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        Some("org.mpris.MediaPlayer2"),
        gio::DBusSignalFlags::MATCH_ARG0_NAMESPACE,
        move |sig| {
            let params = sig.parameters;
            let (Some(name_v), Some(old_v), Some(new_v)) = (
                variant_child(params, 0),
                variant_child(params, 1),
                variant_child(params, 2),
            ) else {
                return;
            };
            let name = name_v.str().unwrap_or_default().to_owned();
            let old_owner = old_v.str().unwrap_or_default().to_owned();
            let new_owner = new_v.str().unwrap_or_default().to_owned();
            if !is_mpris_name(&name) {
                return;
            }
            if new_owner.is_empty() {
                let mut st = inner_names.borrow_mut();
                if !old_owner.is_empty() {
                    st.mpris_owners.remove(&old_owner);
                }
                st.mpris_owners.retain(|_, v| v != &name);
                st.mpris_players.remove(&name);
                reselect_mpris(&mut st);
                let current = current_mpris_locked(&st);
                let cb = st.callbacks.on_mpris.clone();
                drop(st);
                cb(current);
            } else {
                {
                    let mut st = inner_names.borrow_mut();
                    if !old_owner.is_empty() {
                        st.mpris_owners.remove(&old_owner);
                    }
                    st.mpris_owners.retain(|_, v| v != &name);
                    st.unknown_mpris_senders.remove(&new_owner);
                    st.mpris_owners.insert(new_owner, name.clone());
                }
                fetch_mpris_props(&inner_names, &conn_names, name);
            }
        },
    );

    let inner_props = inner.clone();
    let conn_props = conn.clone();
    let sub_props = conn.subscribe_to_signal(
        None,
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        Some("/org/mpris/MediaPlayer2"),
        Some("org.mpris.MediaPlayer2.Player"),
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let params = sig.parameters;
            let (Some(changed_v), Some(inv_v)) =
                (variant_child(params, 1), variant_child(params, 2))
            else {
                return;
            };
            let sender = sig.sender_name;
            let changed = variant_to_props(&changed_v);
            let invalidated = variant_to_strings(&inv_v);
            let now = Instant::now();
            let mut st = inner_props.borrow_mut();
            let key = resolve_mpris_sender(&st.mpris_owners, &st.mpris_players, sender);
            if let Some(bus_name) = key {
                let mut need_pos_fetch = false;
                if let Some(entry) = st.mpris_players.get_mut(&bus_name) {
                    need_pos_fetch =
                        apply_mpris_properties_changed(entry, &changed, &invalidated, now);
                }
                reselect_mpris(&mut st);
                let current = current_mpris_locked(&st);
                let cb = st.callbacks.on_mpris.clone();
                drop(st);
                cb(current);
                if need_pos_fetch {
                    fetch_mpris_position(&inner_props, &conn_props, bus_name);
                }
            } else {
                let in_flight = st.mpris_discovery_in_flight;
                let trigger = should_discover_unknown_sender(
                    &mut st.unknown_mpris_senders,
                    in_flight,
                    sender,
                    now,
                );
                if trigger {
                    st.mpris_discovery_in_flight = true;
                }
                drop(st);
                if trigger {
                    discover_mpris_players(&inner_props, &conn_props);
                }
            }
        },
    );

    let inner_seek = inner.clone();
    let sub_seek = conn.subscribe_to_signal(
        None,
        Some("org.mpris.MediaPlayer2.Player"),
        Some("Seeked"),
        Some("/org/mpris/MediaPlayer2"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let Some(pos_v) = variant_child(sig.parameters, 0) else {
                return;
            };
            let Some(pos_us) = pos_v.get::<i64>() else {
                return;
            };
            let mut st = inner_seek.borrow_mut();
            let Some(bus_name) =
                resolve_mpris_sender(&st.mpris_owners, &st.mpris_players, sig.sender_name)
            else {
                return;
            };
            if let Some(entry) = st.mpris_players.get_mut(&bus_name) {
                entry.player.position = Some(Duration::from_micros(pos_us.max(0) as u64));
                entry.updated_at = Instant::now();
            }
            let current = current_mpris_locked(&st);
            let cb = st.callbacks.on_mpris.clone();
            drop(st);
            cb(current);
        },
    );

    {
        let mut st = inner.borrow_mut();
        st.session = Some(conn.clone());
        st.session_subs.push(sub_owner);
        st.session_subs.push(sub_props);
        st.session_subs.push(sub_seek);
    }

    discover_mpris_players(inner, &conn);
}

fn discover_mpris_players(inner: &Rc<RefCell<Inner>>, conn: &gio::DBusConnection) {
    inner.borrow_mut().mpris_discovery_in_flight = true;
    let inner_cb = inner.clone();
    let conn_cb = conn.clone();
    conn.call(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
        None,
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |res| {
            inner_cb.borrow_mut().mpris_discovery_in_flight = false;
            let Ok(reply) = res else {
                return;
            };
            let Some(names_v) = variant_child(&reply, 0) else {
                return;
            };
            for name in variant_to_strings(&names_v) {
                if is_mpris_name(&name) {
                    fetch_mpris_owner(&inner_cb, &conn_cb, name.clone());
                    fetch_mpris_props(&inner_cb, &conn_cb, name);
                }
            }
        },
    );
}

fn fetch_mpris_owner(inner: &Rc<RefCell<Inner>>, conn: &gio::DBusConnection, bus_name: String) {
    let inner_cb = inner.clone();
    let params = (bus_name.as_str(),).to_variant();
    conn.call(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |res| {
            let Ok(reply) = res else {
                return;
            };
            let Some(owner_v) = variant_child(&reply, 0) else {
                return;
            };
            if let Some(owner) = owner_v.str().filter(|s| !s.is_empty()) {
                let mut st = inner_cb.borrow_mut();
                st.mpris_owners.retain(|_, v| v != &bus_name);
                st.mpris_owners.insert(owner.to_owned(), bus_name);
            }
        },
    );
}

fn fetch_mpris_position(inner: &Rc<RefCell<Inner>>, conn: &gio::DBusConnection, bus_name: String) {
    let inner_cb = inner.clone();
    let dest = bus_name.clone();
    let params = ("org.mpris.MediaPlayer2.Player", "Position").to_variant();
    conn.call(
        Some(&dest),
        "/org/mpris/MediaPlayer2",
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |res| {
            let Ok(reply) = res else {
                return;
            };
            let Some(outer) = variant_child(&reply, 0) else {
                return;
            };
            let val = variant_to_value(&outer);
            let pos_us = match unwrap_variant(&val) {
                Value::I64(us) => Some(*us),
                Value::U64(us) => Some(*us as i64),
                _ => None,
            };
            let Some(us) = pos_us else {
                return;
            };
            let mut st = inner_cb.borrow_mut();
            if let Some(entry) = st.mpris_players.get_mut(&bus_name) {
                entry.player.position = Some(Duration::from_micros(us.max(0) as u64));
                entry.updated_at = Instant::now();
            }
            let current = current_mpris_locked(&st);
            let cb = st.callbacks.on_mpris.clone();
            drop(st);
            cb(current);
        },
    );
}

const UNKNOWN_SENDER_CACHE_TTL: Duration = Duration::from_secs(30);
const UNKNOWN_SENDER_CACHE_CAP: usize = 64;

pub(crate) fn should_discover_unknown_sender(
    cache: &mut BTreeMap<String, Instant>,
    in_flight: bool,
    sender: &str,
    now: Instant,
) -> bool {
    if in_flight || sender.is_empty() {
        return false;
    }
    if let Some(&last) = cache.get(sender)
        && now.saturating_duration_since(last) < UNKNOWN_SENDER_CACHE_TTL
    {
        return false;
    }
    if cache.len() >= UNKNOWN_SENDER_CACHE_CAP {
        cache.retain(|_, &mut ts| now.saturating_duration_since(ts) < UNKNOWN_SENDER_CACHE_TTL);
        if cache.len() >= UNKNOWN_SENDER_CACHE_CAP
            && let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, ts)| **ts)
                .map(|(k, _)| k.clone())
        {
            cache.remove(&oldest_key);
        }
    }
    cache.insert(sender.to_owned(), now);
    true
}

pub(crate) fn resolve_mpris_sender(
    owners: &BTreeMap<String, String>,
    players: &BTreeMap<String, MprisState>,
    sender: &str,
) -> Option<String> {
    if let Some(bus_name) = owners.get(sender) {
        return Some(bus_name.clone());
    }
    players.contains_key(sender).then(|| sender.to_owned())
}

pub(crate) fn apply_mpris_properties_changed(
    entry: &mut MprisState,
    changed: &Props,
    invalidated: &[String],
    now: Instant,
) -> bool {
    let prev_track_id = entry.player.track.id.clone();
    let has_explicit_pos = changed.contains_key("Position");
    if !has_explicit_pos
        && let Some(pos) = entry
            .player
            .position_after(now.saturating_duration_since(entry.updated_at))
    {
        entry.player.position = Some(pos);
    }
    entry.player.apply(changed, invalidated);
    let track_changed = entry.player.track.id != prev_track_id;
    let need_pos_fetch = track_changed && !has_explicit_pos;
    if need_pos_fetch {
        entry.player.position = Some(Duration::ZERO);
    }
    entry.updated_at = now;
    need_pos_fetch
}

fn fetch_mpris_props(inner: &Rc<RefCell<Inner>>, conn: &gio::DBusConnection, bus_name: String) {
    let inner_cb = inner.clone();
    let dest = bus_name.clone();
    let name_cb = bus_name.clone();
    let params = ("org.mpris.MediaPlayer2.Player",).to_variant();
    conn.call(
        Some(&dest),
        "/org/mpris/MediaPlayer2",
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |res| {
            let Ok(reply) = res else {
                return;
            };
            let Some(props_v) = variant_child(&reply, 0) else {
                return;
            };
            let props = variant_to_props(&props_v);
            let player = Player::from_props(&props);
            let mut st = inner_cb.borrow_mut();
            st.mpris_players.insert(
                name_cb,
                MprisState {
                    bus_name,
                    player,
                    updated_at: Instant::now(),
                },
            );
            reselect_mpris(&mut st);
            let current = current_mpris_locked(&st);
            let cb = st.callbacks.on_mpris.clone();
            drop(st);
            cb(current);
        },
    );
}

fn reselect_mpris(st: &mut Inner) {
    if let Some((name, _)) = st
        .mpris_players
        .iter()
        .find(|(_, m)| m.player.status == PlaybackStatus::Playing)
    {
        st.active_mpris = Some(name.clone());
        return;
    }
    if let Some(active) = st.active_mpris.as_ref()
        && st.mpris_players.contains_key(active)
    {
        return;
    }
    st.active_mpris = st.mpris_players.keys().next().cloned();
}

fn current_mpris_locked(st: &Inner) -> Option<MprisState> {
    st.active_mpris
        .as_deref()
        .and_then(|k| st.mpris_players.get(k))
        .cloned()
}

fn attach_system_bus(inner: &Rc<RefCell<Inner>>, conn: gio::DBusConnection) {
    // Only login1 PrepareForSleep stays subscribed at rest (0 wakes while idle).
    let inner_sleep = inner.clone();
    let sub_sleep = conn.subscribe_to_signal(
        Some("org.freedesktop.login1"),
        Some("org.freedesktop.login1.Manager"),
        Some("PrepareForSleep"),
        Some("/org/freedesktop/login1"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            if let Some(flag) = variant_child(sig.parameters, 0)
                && let Some(false) = flag.get::<bool>()
            {
                let cb = inner_sleep.borrow().callbacks.on_resume_from_sleep.clone();
                cb();
            }
        },
    );

    let need_hw = {
        let mut st = inner.borrow_mut();
        st.system = Some(conn.clone());
        st.system_subs.push(sub_sleep);
        st.hardware_watching
    };
    if need_hw {
        attach_hardware_signals(inner, &conn);
    }
}

fn attach_hardware_signals(inner: &Rc<RefCell<Inner>>, conn: &gio::DBusConnection) {
    // 1. UPower DisplayDevice PropertiesChanged
    let inner_bat = inner.clone();
    let sub_bat = conn.subscribe_to_signal(
        Some("org.freedesktop.UPower"),
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        Some("/org/freedesktop/UPower/devices/DisplayDevice"),
        Some("org.freedesktop.UPower.Device"),
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let (Some(changed_v), Some(inv_v)) = (
                variant_child(sig.parameters, 1),
                variant_child(sig.parameters, 2),
            ) else {
                return;
            };
            let changed = variant_to_props(&changed_v);
            let invalidated = variant_to_strings(&inv_v);
            let mut st = inner_bat.borrow_mut();
            let bat = st.hardware.battery.get_or_insert_with(Battery::default);
            bat.apply(&changed, &invalidated);
            emit_hardware(&mut st);
        },
    );

    // 2. UPower PowerProfiles PropertiesChanged
    let inner_pp = inner.clone();
    let sub_pp = conn.subscribe_to_signal(
        Some("org.freedesktop.UPower.PowerProfiles"),
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        Some("/org/freedesktop/UPower/PowerProfiles"),
        Some("org.freedesktop.UPower.PowerProfiles"),
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let Some(changed_v) = variant_child(sig.parameters, 1) else {
                return;
            };
            let changed = variant_to_props(&changed_v);
            let mut st = inner_pp.borrow_mut();
            apply_power_profile_props(&mut st.hardware, &changed);
            emit_hardware(&mut st);
        },
    );

    // 3. BlueZ signals
    let inner_bz_add = inner.clone();
    let sub_bz_add = conn.subscribe_to_signal(
        Some("org.bluez"),
        Some("org.freedesktop.DBus.ObjectManager"),
        Some("InterfacesAdded"),
        Some("/"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let (Some(path_v), Some(ifaces_v)) = (
                variant_child(sig.parameters, 0),
                variant_child(sig.parameters, 1),
            ) else {
                return;
            };
            let obj_path = path_v.str().unwrap_or_default().to_owned();
            let ifaces = variant_to_interfaces(&ifaces_v);
            let mut st = inner_bz_add.borrow_mut();
            if let Some(dev) = BluezDevice::from_interfaces(&obj_path, &ifaces) {
                st.bluez_devices.insert(obj_path, dev);
                sync_bluez(&mut st);
            }
        },
    );

    let inner_bz_rem = inner.clone();
    let sub_bz_rem = conn.subscribe_to_signal(
        Some("org.bluez"),
        Some("org.freedesktop.DBus.ObjectManager"),
        Some("InterfacesRemoved"),
        Some("/"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let (Some(path_v), Some(rem_v)) = (
                variant_child(sig.parameters, 0),
                variant_child(sig.parameters, 1),
            ) else {
                return;
            };
            let obj_path = path_v.str().unwrap_or_default().to_owned();
            let removed = variant_to_strings(&rem_v);
            let mut st = inner_bz_rem.borrow_mut();
            if removed.iter().any(|i| i == "org.bluez.Device1") {
                st.bluez_devices.remove(&obj_path);
            } else if let Some(dev) = st.bluez_devices.get_mut(&obj_path) {
                dev.remove_interfaces(&removed);
            }
            sync_bluez(&mut st);
        },
    );

    let inner_bz_props = inner.clone();
    let sub_bz_props = conn.subscribe_to_signal(
        Some("org.bluez"),
        Some("org.freedesktop.DBus.Properties"),
        Some("PropertiesChanged"),
        None,
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let (Some(iface_v), Some(changed_v), Some(inv_v)) = (
                variant_child(sig.parameters, 0),
                variant_child(sig.parameters, 1),
                variant_child(sig.parameters, 2),
            ) else {
                return;
            };
            let path = sig.object_path;
            let iface = iface_v.str().unwrap_or_default().to_owned();
            if iface != "org.bluez.Device1" && iface != "org.bluez.Battery1" {
                return;
            }
            let changed = variant_to_props(&changed_v);
            let invalidated = variant_to_strings(&inv_v);
            let mut st = inner_bz_props.borrow_mut();
            if let Some(dev) = st.bluez_devices.get_mut(path) {
                dev.apply(&iface, &changed, &invalidated);
                sync_bluez(&mut st);
            }
        },
    );

    // 4. UDisks2 signals
    let inner_ud_add = inner.clone();
    let sub_ud_add = conn.subscribe_to_signal(
        Some("org.freedesktop.UDisks2"),
        Some("org.freedesktop.DBus.ObjectManager"),
        Some("InterfacesAdded"),
        Some("/org/freedesktop/UDisks2"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let (Some(path_v), Some(ifaces_v)) = (
                variant_child(sig.parameters, 0),
                variant_child(sig.parameters, 1),
            ) else {
                return;
            };
            let obj_path = path_v.str().unwrap_or_default().to_owned();
            let ifaces = variant_to_interfaces(&ifaces_v);
            let mut st = inner_ud_add.borrow_mut();
            st.udisks_objects
                .entry(obj_path)
                .or_default()
                .extend(ifaces);
            sync_udisks(&mut st);
        },
    );

    let inner_ud_rem = inner.clone();
    let sub_ud_rem = conn.subscribe_to_signal(
        Some("org.freedesktop.UDisks2"),
        Some("org.freedesktop.DBus.ObjectManager"),
        Some("InterfacesRemoved"),
        Some("/org/freedesktop/UDisks2"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let (Some(path_v), Some(rem_v)) = (
                variant_child(sig.parameters, 0),
                variant_child(sig.parameters, 1),
            ) else {
                return;
            };
            let obj_path = path_v.str().unwrap_or_default().to_owned();
            let removed = variant_to_strings(&rem_v);
            let mut st = inner_ud_rem.borrow_mut();
            if let Some(ifaces) = st.udisks_objects.get_mut(&obj_path) {
                for r in &removed {
                    ifaces.remove(r);
                }
                if ifaces.is_empty() {
                    st.udisks_objects.remove(&obj_path);
                }
            }
            sync_udisks(&mut st);
        },
    );

    {
        let mut st = inner.borrow_mut();
        st.hardware_subs.clear();
        st.hardware_subs.extend([
            sub_bat,
            sub_pp,
            sub_bz_add,
            sub_bz_rem,
            sub_bz_props,
            sub_ud_add,
            sub_ud_rem,
        ]);
    }

    // Initial async reads on System Bus (0 polling!)
    let inner_init_bat = inner.clone();
    conn.call(
        Some("org.freedesktop.UPower"),
        "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&("org.freedesktop.UPower.Device",).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |res| {
            if let Ok(reply) = res
                && let Some(v0) = variant_child(&reply, 0)
            {
                let props = variant_to_props(&v0);
                let mut st = inner_init_bat.borrow_mut();
                st.hardware.battery = Some(Battery::from_props(&props));
                emit_hardware(&mut st);
            }
        },
    );

    let inner_init_pp = inner.clone();
    conn.call(
        Some("org.freedesktop.UPower.PowerProfiles"),
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&("org.freedesktop.UPower.PowerProfiles",).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |res| {
            if let Ok(reply) = res
                && let Some(v0) = variant_child(&reply, 0)
            {
                let props = variant_to_props(&v0);
                let mut st = inner_init_pp.borrow_mut();
                apply_power_profile_props(&mut st.hardware, &props);
                emit_hardware(&mut st);
            }
        },
    );

    let inner_init_bz = inner.clone();
    conn.call(
        Some("org.bluez"),
        "/",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        None,
        None,
        gio::DBusCallFlags::NONE,
        3000,
        gio::Cancellable::NONE,
        move |res| {
            if let Ok(reply) = res
                && let Some(v0) = variant_child(&reply, 0)
            {
                let objects = variant_to_objects(&v0);
                let mut st = inner_init_bz.borrow_mut();
                st.bluez_devices.clear();
                for (path, ifaces) in objects {
                    if let Some(dev) = BluezDevice::from_interfaces(&path, &ifaces) {
                        st.bluez_devices.insert(path, dev);
                    }
                }
                sync_bluez(&mut st);
            }
        },
    );

    let inner_init_ud = inner.clone();
    conn.call(
        Some("org.freedesktop.UDisks2"),
        "/org/freedesktop/UDisks2",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        None,
        None,
        gio::DBusCallFlags::NONE,
        3000,
        gio::Cancellable::NONE,
        move |res| {
            if let Ok(reply) = res
                && let Some(v0) = variant_child(&reply, 0)
            {
                let objects = variant_to_objects(&v0);
                let mut st = inner_init_ud.borrow_mut();
                st.udisks_objects = objects;
                sync_udisks(&mut st);
            }
        },
    );
}

fn unwrap_variant(mut v: &Value) -> &Value {
    while let Value::Variant(inner) = v {
        v = inner;
    }
    v
}

fn apply_power_profile_props(hw: &mut HardwareSnapshot, props: &Props) {
    if let Some(active) = props.get("ActiveProfile").and_then(Value::as_str) {
        hw.active_power_profile = Some(active.to_owned());
    }
    if let Some(Value::Array(items)) = props.get("Profiles").map(unwrap_variant) {
        let mut names = Vec::new();
        for item in items {
            if let Value::Dict(dict) = unwrap_variant(item)
                && let Some(p) = dict.get("Profile").and_then(Value::as_str)
            {
                names.push(p.to_owned());
            }
        }
        if !names.is_empty() {
            hw.power_profiles = names;
        }
    }
}

fn sync_bluez(st: &mut Inner) {
    let mut devs: Vec<BluezDevice> = st
        .bluez_devices
        .values()
        .filter(|d| d.paired || d.connected)
        .cloned()
        .collect();
    devs.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
    });
    st.hardware.bluetooth_devices = devs;
    emit_hardware(st);
}

fn sync_udisks(st: &mut Inner) {
    st.hardware.removable_mounts = udisks_mounts(&st.udisks_objects);
    emit_hardware(st);
}

fn emit_hardware(st: &mut Inner) {
    let snap = st.hardware.clone();
    let cb = st.callbacks.on_hardware.clone();
    cb(snap);
}

fn variant_len(v: &glib::Variant) -> usize {
    if v.is_container() { v.n_children() } else { 0 }
}

fn variant_child(v: &glib::Variant, idx: usize) -> Option<glib::Variant> {
    if !v.is_container() {
        return None;
    }
    v.try_child_value(idx)
}

pub fn variant_to_value(v: &glib::Variant) -> Value {
    match v.classify() {
        VariantClass::Boolean => Value::Bool(v.get::<bool>().unwrap_or(false)),
        VariantClass::Byte => Value::Byte(v.get::<u8>().unwrap_or(0)),
        VariantClass::Int16 => Value::I16(v.get::<i16>().unwrap_or(0)),
        VariantClass::Uint16 => Value::U16(v.get::<u16>().unwrap_or(0)),
        VariantClass::Int32 => Value::I32(v.get::<i32>().unwrap_or(0)),
        VariantClass::Uint32 => Value::U32(v.get::<u32>().unwrap_or(0)),
        VariantClass::Int64 => Value::I64(v.get::<i64>().unwrap_or(0)),
        VariantClass::Uint64 => Value::U64(v.get::<u64>().unwrap_or(0)),
        VariantClass::Double => Value::F64(v.get::<f64>().unwrap_or(0.0)),
        VariantClass::String | VariantClass::Signature => {
            Value::Str(v.str().unwrap_or_default().to_owned())
        }
        VariantClass::ObjectPath => Value::ObjectPath(v.str().unwrap_or_default().to_owned()),
        VariantClass::Variant => variant_child(v, 0)
            .map(|inner| Value::Variant(Box::new(variant_to_value(&inner))))
            .unwrap_or_else(|| Value::Str(String::new())),
        VariantClass::Array => {
            let ty = v.type_().as_str();
            let len = variant_len(v);
            if ty == "ay" {
                let mut bytes = Vec::with_capacity(len);
                for idx in 0..len {
                    if let Some(c) = variant_child(v, idx) {
                        bytes.push(c.get::<u8>().unwrap_or(0));
                    }
                }
                return Value::Bytes(bytes);
            }
            if ty.starts_with("a{") {
                return Value::Dict(variant_to_props(v));
            }
            let mut items = Vec::with_capacity(len);
            for idx in 0..len {
                if let Some(c) = variant_child(v, idx) {
                    items.push(variant_to_value(&c));
                }
            }
            Value::Array(items)
        }
        VariantClass::Tuple | VariantClass::DictEntry => {
            let len = variant_len(v);
            let mut items = Vec::with_capacity(len);
            for idx in 0..len {
                if let Some(c) = variant_child(v, idx) {
                    items.push(variant_to_value(&c));
                }
            }
            Value::Array(items)
        }
        _ => Value::Str(String::new()),
    }
}

pub fn variant_to_props(v: &glib::Variant) -> Props {
    let mut props = Props::new();
    for idx in 0..variant_len(v) {
        if let Some(entry) = variant_child(v, idx)
            && let (Some(k), Some(val_v)) = (variant_child(&entry, 0), variant_child(&entry, 1))
            && let Some(key) = k.str()
        {
            props.insert(key.to_owned(), variant_to_value(&val_v));
        }
    }
    props
}

fn variant_to_interfaces(v: &glib::Variant) -> Interfaces {
    let mut ifaces = Interfaces::new();
    for idx in 0..variant_len(v) {
        if let Some(entry) = variant_child(v, idx)
            && let (Some(k), Some(p)) = (variant_child(&entry, 0), variant_child(&entry, 1))
            && let Some(iface_name) = k.str()
        {
            ifaces.insert(iface_name.to_owned(), variant_to_props(&p));
        }
    }
    ifaces
}

fn variant_to_objects(v: &glib::Variant) -> Objects {
    let mut objects = Objects::new();
    for idx in 0..variant_len(v) {
        if let Some(entry) = variant_child(v, idx)
            && let (Some(k), Some(i)) = (variant_child(&entry, 0), variant_child(&entry, 1))
            && let Some(obj_path) = k.str()
        {
            objects.insert(obj_path.to_owned(), variant_to_interfaces(&i));
        }
    }
    objects
}

fn variant_to_strings(v: &glib::Variant) -> Vec<String> {
    (0..variant_len(v))
        .filter_map(|i| variant_child(v, i)?.str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_decodes_props_and_mpris_player() {
        let mut map: BTreeMap<String, glib::Variant> = BTreeMap::new();
        map.insert("PlaybackStatus".into(), "Playing".to_variant());
        map.insert("Rate".into(), 1.0_f64.to_variant());
        map.insert("CanGoNext".into(), true.to_variant());
        let dict_variant = map.to_variant();
        let props = variant_to_props(&dict_variant);
        let player = Player::from_props(&props);
        assert_eq!(player.status, PlaybackStatus::Playing);
        assert!(player.can_go_next);
    }

    #[test]
    fn malformed_scalar_variants_return_empty_without_abort() {
        let scalar = 42_i32.to_variant();
        assert!(variant_to_props(&scalar).is_empty());
        assert!(variant_to_strings(&scalar).is_empty());
        assert!(variant_to_interfaces(&scalar).is_empty());
        assert!(variant_to_objects(&scalar).is_empty());
        assert_eq!(variant_to_value(&scalar), Value::I32(42));
    }

    #[test]
    fn mpris_sender_routes_by_unique_owner_across_multiple_players() {
        let mut owners = BTreeMap::new();
        owners.insert(
            ":1.42".to_owned(),
            "org.mpris.MediaPlayer2.spotify".to_owned(),
        );
        owners.insert(":1.99".to_owned(), "org.mpris.MediaPlayer2.mpv".to_owned());
        let players = BTreeMap::new();
        assert_eq!(
            resolve_mpris_sender(&owners, &players, ":1.42").as_deref(),
            Some("org.mpris.MediaPlayer2.spotify")
        );
        assert_eq!(
            resolve_mpris_sender(&owners, &players, ":1.99").as_deref(),
            Some("org.mpris.MediaPlayer2.mpv")
        );
        assert_eq!(resolve_mpris_sender(&owners, &players, ":1.unknown"), None);
    }

    #[test]
    fn mpris_properties_changed_folds_position_before_pause_and_resets_on_track_change() {
        let t0 = Instant::now();
        let mut init_props = Props::new();
        init_props.insert("PlaybackStatus".into(), Value::Str("Playing".into()));
        init_props.insert("Position".into(), Value::I64(10_000_000)); // 10s
        let mut meta = Props::new();
        meta.insert("mpris:trackid".into(), Value::ObjectPath("/track/1".into()));
        init_props.insert("Metadata".into(), Value::Dict(meta));

        let mut entry = MprisState {
            bus_name: "org.mpris.MediaPlayer2.spotify".into(),
            player: Player::from_props(&init_props),
            updated_at: t0,
        };

        // 5 seconds later, player pauses without sending Position: must fold 10s + 5s = 15s.
        let mut pause_props = Props::new();
        pause_props.insert("PlaybackStatus".into(), Value::Str("Paused".into()));
        let need_fetch = apply_mpris_properties_changed(
            &mut entry,
            &pause_props,
            &[],
            t0 + Duration::from_secs(5),
        );
        assert!(!need_fetch);
        assert_eq!(entry.player.status, PlaybackStatus::Paused);
        assert_eq!(entry.player.position, Some(Duration::from_secs(15)));

        // Track changes without Position: must reset to 0 and request async Position fetch.
        let mut next_meta = Props::new();
        next_meta.insert("mpris:trackid".into(), Value::ObjectPath("/track/2".into()));
        let mut track_props = Props::new();
        track_props.insert("Metadata".into(), Value::Dict(next_meta));
        let need_fetch = apply_mpris_properties_changed(
            &mut entry,
            &track_props,
            &[],
            t0 + Duration::from_secs(6),
        );
        assert!(need_fetch);
        assert_eq!(entry.player.position, Some(Duration::ZERO));
    }

    #[test]
    fn unknown_sender_rediscovery_coalesces_and_caches_negatively() {
        let mut cache = BTreeMap::new();
        let t0 = Instant::now();
        // First unknown sender triggers one discovery.
        assert!(should_discover_unknown_sender(
            &mut cache, false, ":1.77", t0
        ));
        // Repeated signals while in-flight or inside TTL are suppressed (no rediscovery storm).
        assert!(!should_discover_unknown_sender(
            &mut cache,
            true,
            ":1.88",
            t0 + Duration::from_millis(50)
        ));
        assert!(!should_discover_unknown_sender(
            &mut cache,
            false,
            ":1.77",
            t0 + Duration::from_secs(5)
        ));
        // After TTL expires, discovery may run again.
        assert!(should_discover_unknown_sender(
            &mut cache,
            false,
            ":1.77",
            t0 + UNKNOWN_SENDER_CACHE_TTL
        ));
    }
}
