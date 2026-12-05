use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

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
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let params = sig.parameters;
            if params.n_children() < 3 {
                return;
            }
            let name = params.child_value(0).str().unwrap_or_default().to_owned();
            let new_owner = params.child_value(2).str().unwrap_or_default().to_owned();
            if !is_mpris_name(&name) {
                return;
            }
            if new_owner.is_empty() {
                let mut st = inner_names.borrow_mut();
                st.mpris_players.remove(&name);
                reselect_mpris(&mut st);
                let current = current_mpris_locked(&st);
                let cb = st.callbacks.on_mpris.clone();
                drop(st);
                cb(current);
            } else {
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
            if params.n_children() < 3 {
                return;
            }
            let sender = sig.sender_name;
            let changed = variant_to_props(&params.child_value(1));
            let invalidated = variant_to_strings(&params.child_value(2));
            let mut st = inner_props.borrow_mut();
            let key = st
                .mpris_players
                .keys()
                .find(|k| k.as_str() == sender)
                .cloned()
                .or_else(|| st.active_mpris.clone());
            if let Some(bus_name) = key {
                if let Some(entry) = st.mpris_players.get_mut(&bus_name) {
                    entry.player.apply(&changed, &invalidated);
                    entry.updated_at = Instant::now();
                }
                reselect_mpris(&mut st);
                let current = current_mpris_locked(&st);
                let cb = st.callbacks.on_mpris.clone();
                drop(st);
                cb(current);
            } else {
                drop(st);
                discover_mpris_players(&inner_props, &conn_props);
            }
        },
    );

    {
        let mut st = inner.borrow_mut();
        st.session = Some(conn.clone());
        st.session_subs.push(sub_owner);
        st.session_subs.push(sub_props);
    }

    discover_mpris_players(inner, &conn);
}

fn discover_mpris_players(inner: &Rc<RefCell<Inner>>, conn: &gio::DBusConnection) {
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
            let Ok(reply) = res else {
                return;
            };
            if reply.n_children() < 1 {
                return;
            }
            for name in variant_to_strings(&reply.child_value(0)) {
                if is_mpris_name(&name) {
                    fetch_mpris_props(&inner_cb, &conn_cb, name);
                }
            }
        },
    );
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
            if reply.n_children() < 1 {
                return;
            }
            let props = variant_to_props(&reply.child_value(0));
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
            let params = sig.parameters;
            if params.n_children() >= 1
                && let Some(false) = params.child_value(0).get::<bool>()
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
            let params = sig.parameters;
            if params.n_children() < 3 {
                return;
            }
            let changed = variant_to_props(&params.child_value(1));
            let invalidated = variant_to_strings(&params.child_value(2));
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
            let params = sig.parameters;
            if params.n_children() < 2 {
                return;
            }
            let changed = variant_to_props(&params.child_value(1));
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
            let params = sig.parameters;
            if params.n_children() < 2 {
                return;
            }
            let obj_path = params.child_value(0).str().unwrap_or_default().to_owned();
            let ifaces = variant_to_interfaces(&params.child_value(1));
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
            let params = sig.parameters;
            if params.n_children() < 2 {
                return;
            }
            let obj_path = params.child_value(0).str().unwrap_or_default().to_owned();
            let removed = variant_to_strings(&params.child_value(1));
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
            let params = sig.parameters;
            if params.n_children() < 3 {
                return;
            }
            let path = sig.object_path;
            let iface = params.child_value(0).str().unwrap_or_default().to_owned();
            if iface != "org.bluez.Device1" && iface != "org.bluez.Battery1" {
                return;
            }
            let changed = variant_to_props(&params.child_value(1));
            let invalidated = variant_to_strings(&params.child_value(2));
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
            let params = sig.parameters;
            if params.n_children() < 2 {
                return;
            }
            let obj_path = params.child_value(0).str().unwrap_or_default().to_owned();
            let ifaces = variant_to_interfaces(&params.child_value(1));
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
            let params = sig.parameters;
            if params.n_children() < 2 {
                return;
            }
            let obj_path = params.child_value(0).str().unwrap_or_default().to_owned();
            let removed = variant_to_strings(&params.child_value(1));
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
                && reply.n_children() >= 1
            {
                let props = variant_to_props(&reply.child_value(0));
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
                && reply.n_children() >= 1
            {
                let props = variant_to_props(&reply.child_value(0));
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
                && reply.n_children() >= 1
            {
                let objects = variant_to_objects(&reply.child_value(0));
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
                && reply.n_children() >= 1
            {
                let objects = variant_to_objects(&reply.child_value(0));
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
        VariantClass::Variant => Value::Variant(Box::new(variant_to_value(&v.child_value(0)))),
        VariantClass::Array => {
            let ty = v.type_().as_str();
            if ty == "ay" {
                let mut bytes = Vec::with_capacity(v.n_children());
                for idx in 0..v.n_children() {
                    bytes.push(v.child_value(idx).get::<u8>().unwrap_or(0));
                }
                return Value::Bytes(bytes);
            }
            if ty.starts_with("a{") {
                return Value::Dict(variant_to_props(v));
            }
            let mut items = Vec::with_capacity(v.n_children());
            for idx in 0..v.n_children() {
                items.push(variant_to_value(&v.child_value(idx)));
            }
            Value::Array(items)
        }
        VariantClass::Tuple | VariantClass::DictEntry => {
            let mut items = Vec::with_capacity(v.n_children());
            for idx in 0..v.n_children() {
                items.push(variant_to_value(&v.child_value(idx)));
            }
            Value::Array(items)
        }
        _ => Value::Str(String::new()),
    }
}

pub fn variant_to_props(v: &glib::Variant) -> Props {
    let mut props = Props::new();
    for idx in 0..v.n_children() {
        let entry = v.child_value(idx);
        if entry.n_children() >= 2 {
            let key = entry.child_value(0).str().unwrap_or_default().to_owned();
            let val = variant_to_value(&entry.child_value(1));
            props.insert(key, val);
        }
    }
    props
}

fn variant_to_interfaces(v: &glib::Variant) -> Interfaces {
    let mut ifaces = Interfaces::new();
    for idx in 0..v.n_children() {
        let entry = v.child_value(idx);
        if entry.n_children() >= 2 {
            let iface_name = entry.child_value(0).str().unwrap_or_default().to_owned();
            let props = variant_to_props(&entry.child_value(1));
            ifaces.insert(iface_name, props);
        }
    }
    ifaces
}

fn variant_to_objects(v: &glib::Variant) -> Objects {
    let mut objects = Objects::new();
    for idx in 0..v.n_children() {
        let entry = v.child_value(idx);
        if entry.n_children() >= 2 {
            let obj_path = entry.child_value(0).str().unwrap_or_default().to_owned();
            let ifaces = variant_to_interfaces(&entry.child_value(1));
            objects.insert(obj_path, ifaces);
        }
    }
    objects
}

fn variant_to_strings(v: &glib::Variant) -> Vec<String> {
    (0..v.n_children())
        .filter_map(|i| v.child_value(i).str().map(str::to_owned))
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
}
