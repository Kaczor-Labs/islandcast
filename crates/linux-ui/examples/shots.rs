//! Deterministic 2x PNG snapshot harness for Islandcast Linux GTK4 surfaces (L4b + L5b + L6).
//! Builds every scene from fixed in-memory fixtures (zero user data) and renders via
//! `gtk4::WidgetPaintable` -> `gtk4::Snapshot` -> `gsk::CairoRenderer::render_texture`.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{graphene, gsk};
use islandcast_core::ai_usage::{Provider, Report, Window};
use islandcast_core::alarm::{Alarms, Clock as AlarmClock, Spec as AlarmSpec};
use islandcast_core::day::LocalClock;
use islandcast_core::day::agenda::DayEvent;
use islandcast_core::ipc::{Board, PushEvent, Tone};
use islandcast_core::island::Appearance;
use islandcast_core::system_monitor::{
    DiskReading, HotSet, MemoryPressure, MemoryReading, NetworkRate, Snapshot as SystemSnapshot,
    TopProcess, Volume, VolumeFlags,
};
use islandcast_core::timer::{Spec as TimerSpec, Timer};
use islandcast_linux::data_control::Clip;
use islandcast_linux::dbus_model::{
    Battery, BatteryState, Device as BluezDevice, PlaybackStatus, Player, Track, UdisksMount,
};
use islandcast_linux::desktop::DesktopEntry;
use islandcast_linux::omarchy::{Omarchy, Shell};
use islandcast_linux_ui::ai_usage_model::ProviderUsage;
use islandcast_linux_ui::clipboard_store::ClipboardStore;
use islandcast_linux_ui::dbus::{HardwareSnapshot, MprisState};
use islandcast_linux_ui::emoji_store::EmojiState;
use islandcast_linux_ui::ics::CalendarEntry;
use islandcast_linux_ui::island::morph::{Frame, IslandOutline};
use islandcast_linux_ui::island::region::{
    ENVELOPE_H, ENVELOPE_W, LayoutMode, PANEL_MAX_H, PANEL_MAX_W, centered_rect,
};
use islandcast_linux_ui::island::surface::SurfaceMode;
use islandcast_linux_ui::pages::ai_usage::{AiUsageCallbacks, build_ai_usage_widget};
use islandcast_linux_ui::pages::clipboard::{ClipboardCallbacks, ClipboardView};
use islandcast_linux_ui::pages::day::{DayCallbacks, build_day_widget};
use islandcast_linux_ui::pages::emoji::{EmojiCallbacks, EmojiView};
use islandcast_linux_ui::pages::launcher::{COMPACT_HEIGHT, LauncherOutcome, LauncherView};
use islandcast_linux_ui::pages::now_playing::{NowPlayingCallbacks, build_now_playing_widget};
use islandcast_linux_ui::pages::overview::{OverviewData, build_overview_with_data};
use islandcast_linux_ui::pages::pill::{
    PillActivity, build_pill_for_activity, build_pill_widget, pill_rect, pill_rect_for_activity,
};
use islandcast_linux_ui::pages::settings::{
    SETTINGS_HEIGHT, SETTINGS_WIDTH, SettingsCallbacks, SettingsSection, build_settings_content,
};
use islandcast_linux_ui::pages::system::{SystemCallbacks, build_system_widget};
use islandcast_linux_ui::pages::timer_alarm::{
    TimerAlarmCallbacks, TimerAlarmTab, build_timer_alarm_widget,
};
use islandcast_linux_ui::pages::waiting::{WaitingCallbacks, build_waiting_widget};
use islandcast_linux_ui::settings_store::AppSettings;
use islandcast_linux_ui::style::{Finish, install_styles};

const SCALE: f32 = 2.0;
const FIXED_NOW: i64 = 1_796_464_800; // 2026-12-05T10:00:00Z

#[derive(Clone, Copy)]
enum Scene {
    PillBare,
    PillActivePush,
    Overview2x2,
    LauncherEmpty,
    LauncherResults,
    LauncherTopNotch,
    PillTopNotch,
    Waiting,
    Clipboard,
    Emoji,
    AiUsage,
    NowPlaying,
    Timer,
    Alarm,
    System,
    Day,
    Settings(SettingsSection),
}

impl Scene {
    const ISLAND_ALL: [Self; 16] = [
        Self::PillBare,
        Self::PillActivePush,
        Self::Overview2x2,
        Self::LauncherEmpty,
        Self::LauncherResults,
        Self::LauncherTopNotch,
        Self::PillTopNotch,
        Self::Waiting,
        Self::Clipboard,
        Self::Emoji,
        Self::AiUsage,
        Self::NowPlaying,
        Self::Timer,
        Self::Alarm,
        Self::System,
        Self::Day,
    ];

    fn slug(self) -> &'static str {
        match self {
            Self::PillBare => "pill-bare",
            Self::PillActivePush => "pill-active-push",
            Self::Overview2x2 => "overview-2x2",
            Self::LauncherEmpty => "launcher-empty",
            Self::LauncherResults => "launcher-results",
            Self::LauncherTopNotch => "launcher-top-notch",
            Self::PillTopNotch => "pill-top-notch",
            Self::Waiting => "waiting",
            Self::Clipboard => "clipboard",
            Self::Emoji => "emoji",
            Self::AiUsage => "ai-usage",
            Self::NowPlaying => "now-playing",
            Self::Timer => "timer",
            Self::Alarm => "alarm",
            Self::System => "system",
            Self::Day => "day",
            Self::Settings(SettingsSection::General) => "settings",
            Self::Settings(SettingsSection::Appearance) => "settings-appearance",
            Self::Settings(SettingsSection::Display) => "settings-display",
            Self::Settings(SettingsSection::Clipboard) => "settings-clipboard",
            Self::Settings(SettingsSection::Day) => "settings-day",
            Self::Settings(SettingsSection::Shortcuts) => "settings-shortcuts",
        }
    }
}

struct FixedClock;
impl AlarmClock for FixedClock {
    fn now(&self) -> i64 {
        FIXED_NOW
    }
    fn offset(&self, _unix: i64) -> i32 {
        0
    }
}

fn fixture_board() -> Board {
    let mut board = Board::default();
    let now = Duration::from_secs(10);
    board.apply(
        PushEvent::Notice {
            id: "build".into(),
            title: "Release build green".into(),
            detail: Some("All 48 unit checks passed".into()),
            tone: Tone::Success,
            ttl_secs: None,
        },
        now,
    );
    board.apply(
        PushEvent::Progress {
            id: "sync".into(),
            title: "Uploading snapshot bundle".into(),
            fraction: 0.68,
            detail: Some("14.2 / 20.8 MB".into()),
        },
        now,
    );
    board.apply(
        PushEvent::Alert {
            id: "pr-295".into(),
            source: "ci".into(),
            title: "Review requested on Linux GTK4 UI".into(),
            detail: Some("Cross-family QA ready for inspection".into()),
            target_url: Some("https://example.com/pull/295".into()),
            tone: Tone::Warning,
            ttl_secs: None,
        },
        now,
    );
    board
}

fn fixture_desktop_entries() -> Vec<DesktopEntry> {
    let make = |id: &str, name: &str, generic: &str, exec: &str| DesktopEntry {
        id: id.into(),
        file: PathBuf::from(format!("/usr/share/applications/{id}")),
        name: name.into(),
        generic_name: Some(generic.into()),
        comment: None,
        keywords: vec![generic.to_lowercase()],
        exec: exec.into(),
        icon: None,
        no_display: false,
        only_show_in: Vec::new(),
        not_show_in: Vec::new(),
        try_exec: None,
        terminal: false,
        path: None,
    };
    vec![
        make("alacritty.desktop", "Alacritty", "Terminal", "alacritty"),
        make("chromium.desktop", "Chromium", "Web Browser", "chromium"),
        make("firefox.desktop", "Firefox", "Web Browser", "firefox"),
        make("ghostty.desktop", "Ghostty", "Terminal", "ghostty"),
        make("neovim.desktop", "Neovim", "Text Editor", "nvim"),
    ]
}

fn fixture_ai_usage() -> Vec<ProviderUsage> {
    vec![
        ProviderUsage {
            provider: Provider::Claude,
            label: "Claude".into(),
            plan: Some("Max".into()),
            status_text: None,
            auth_help: None,
            stale: false,
            report: Some(Report {
                binary_path: "omarchy-agent-usage-claude".into(),
                observed_at: FIXED_NOW,
                plan: Some("Max".into()),
                windows: vec![
                    Window {
                        period_type: "session".into(),
                        label: "Session (5-hour)".into(),
                        used_percent: 38.0,
                        remaining_percent: 62.0,
                        starts_at: Some(FIXED_NOW - 7_200),
                        resets_at: Some(FIXED_NOW + 10_800),
                        minutes: Some(300),
                    },
                    Window {
                        period_type: "weekly".into(),
                        label: "Weekly (7-day)".into(),
                        used_percent: 21.0,
                        remaining_percent: 79.0,
                        starts_at: None,
                        resets_at: Some(FIXED_NOW + 345_600),
                        minutes: Some(10_080),
                    },
                ],
            }),
        },
        ProviderUsage {
            provider: Provider::Antigravity,
            label: "Gemini".into(),
            plan: Some("Ultra".into()),
            status_text: None,
            auth_help: None,
            stale: false,
            report: Some(Report {
                binary_path: "omarchy-agent-usage-agy".into(),
                observed_at: FIXED_NOW,
                plan: Some("Ultra".into()),
                windows: vec![Window {
                    period_type: "daily".into(),
                    label: "Daily Quota".into(),
                    used_percent: 78.0,
                    remaining_percent: 22.0,
                    starts_at: Some(FIXED_NOW - 43_200),
                    resets_at: Some(FIXED_NOW + 43_200),
                    minutes: Some(1_440),
                }],
            }),
        },
    ]
}

fn fixture_mpris() -> MprisState {
    MprisState {
        bus_name: "org.mpris.MediaPlayer2.spotify".into(),
        player: Player {
            status: PlaybackStatus::Playing,
            track: Track {
                id: "/track/1".into(),
                title: "Midnight City".into(),
                artists: vec!["M83".into()],
                album: "Hurry Up, We're Dreaming".into(),
                art_url: String::new(),
                length: Some(Duration::from_secs(243)),
            },
            position: Some(Duration::from_secs(102)),
            rate: 1.0,
            can_go_next: true,
            can_go_previous: true,
            can_play: true,
            can_pause: true,
            can_seek: true,
            can_control: true,
        },
        updated_at: Instant::now(),
    }
}

fn fixture_system_snapshot() -> SystemSnapshot {
    SystemSnapshot {
        cpu: Some(0.24),
        memory: MemoryReading {
            used: 9 * 1024 * 1024 * 1024,
            total: 16 * 1024 * 1024 * 1024,
            pressure: MemoryPressure::Normal,
        },
        disk: Some(DiskReading {
            total: 250 * 1_000_000_000,
            free: 112 * 1_000_000_000,
        }),
        network: Some(NetworkRate {
            down: 1_450_000,
            up: 182_000,
        }),
        top: vec![
            TopProcess {
                pid: 412,
                name: "Hyprland".into(),
                cpu: 0.082,
                footprint: 340 * 1024 * 1024,
            },
            TopProcess {
                pid: 1204,
                name: "islandcast-ui".into(),
                cpu: 0.004,
                footprint: 44 * 1024 * 1024,
            },
            TopProcess {
                pid: 1850,
                name: "ghostty".into(),
                cpu: 0.031,
                footprint: 210 * 1024 * 1024,
            },
        ],
        volumes: Vec::new(),
        hot: HotSet::default(),
    }
}

fn fixture_hardware() -> HardwareSnapshot {
    HardwareSnapshot {
        battery: Some(Battery {
            kind: 2,
            present: true,
            percentage: 82.0,
            state: BatteryState::Discharging,
            time_to_empty: Some(Duration::from_secs(21_600)),
            time_to_full: None,
            warning: Default::default(),
            icon_name: "battery-good-symbolic".into(),
        }),
        active_power_profile: Some("balanced".into()),
        power_profiles: vec![
            "power-saver".into(),
            "balanced".into(),
            "performance".into(),
        ],
        bluetooth_devices: {
            let mut d1 = BluezDevice::default();
            d1.path = "/org/bluez/hci0/dev_AA_BB".into();
            d1.address = "AA:BB:CC:DD:EE:FF".into();
            d1.name = "AirPods Pro".into();
            d1.connected = true;
            d1.paired = true;
            d1.icon = "audio-headset".into();
            d1.battery = Some(88);

            let mut d2 = BluezDevice::default();
            d2.path = "/org/bluez/hci0/dev_11_22".into();
            d2.address = "11:22:33:44:55:66".into();
            d2.name = "MX Master 3S".into();
            d2.connected = false;
            d2.paired = true;
            d2.icon = "input-mouse".into();
            d2.battery = Some(64);
            vec![d1, d2]
        },
        removable_mounts: vec![UdisksMount {
            block: "/org/freedesktop/UDisks2/block_devices/sda1".into(),
            drive: Some("/org/freedesktop/UDisks2/drives/usb0".into()),
            device: "/dev/sda1".into(),
            can_power_off: true,
            volume: Volume {
                flags: VolumeFlags {
                    ejectable: Some(true),
                    internal: Some(false),
                    local: Some(true),
                    root: Some(false),
                },
                path: "/run/media/backup".into(),
                name: "Backup SSD".into(),
            },
        }],
    }
}

fn fixture_calendar() -> Vec<CalendarEntry> {
    vec![
        CalendarEntry {
            event: DayEvent {
                id: "ev-1".into(),
                title: "Design Sync".into(),
                start_unix: FIXED_NOW + 1_200,
                end_unix: FIXED_NOW + 3_000,
                is_all_day: false,
            },
            join_url: Some("https://meet.example.com/design-sync".into()),
            location: Some("Video Room".into()),
        },
        CalendarEntry {
            event: DayEvent {
                id: "ev-2".into(),
                title: "Linux Release Check".into(),
                start_unix: FIXED_NOW + 7_200,
                end_unix: FIXED_NOW + 10_800,
                is_all_day: false,
            },
            join_url: None,
            location: Some("Terminal".into()),
        },
    ]
}

/// Focuses `entry` once `root` maps so a focus-ring regression shows in the capture.
fn focus_on_map(root: &gtk4::Box, entry: &gtk4::Entry) {
    let entry = entry.clone();
    root.connect_map(move |_| {
        entry.grab_focus();
    });
}

fn build_scene_widget(
    scene: Scene,
    finish: Finish,
    surface: SurfaceMode,
    scratch: &std::path::Path,
) -> (gtk4::Widget, PathBuf, i32, i32) {
    if let Scene::Settings(section) = scene {
        let s = AppSettings {
            finish,
            day_ics_paths: vec!["/tmp/work.ics".into(), "/tmp/personal.ics".into()],
            ..Default::default()
        };
        let omarchy = Omarchy {
            colors: None,
            shell: Some(Shell {
                disabled_plugins: vec!["omarchy.clipboard".into(), "omarchy.emojis".into()],
                bar_widgets: Some(vec!["omarchy.audio".into(), "omarchy.clock".into()]),
            }),
        };
        let content = build_settings_content(
            Rc::new(RefCell::new(s)),
            vec!["eDP-1".into(), "DP-1".into()],
            omarchy,
            section,
            SettingsCallbacks {
                on_change: Rc::new(|_| {}),
                on_clear_clipboard: Rc::new(|| {}),
            },
        );
        content.set_size_request(SETTINGS_WIDTH, SETTINGS_HEIGHT);
        let name = PathBuf::from(format!("{}-{}-solid.png", scene.slug(), finish.slug()));
        return (content.upcast(), name, SETTINGS_WIDTH, SETTINGS_HEIGHT);
    }

    let overlay = gtk4::Overlay::new();
    overlay.set_size_request(ENVELOPE_W, ENVELOPE_H);

    let backdrop = gtk4::DrawingArea::new();
    backdrop.set_content_width(ENVELOPE_W);
    backdrop.set_content_height(ENVELOPE_H);
    let is_glass = surface == SurfaceMode::Glass;
    backdrop.set_draw_func(move |_, cr, w, h| {
        if is_glass {
            let pat = cairo::LinearGradient::new(0.0, 0.0, f64::from(w), f64::from(h));
            pat.add_color_stop_rgb(0.0, 0.14, 0.19, 0.28);
            pat.add_color_stop_rgb(0.5, 0.24, 0.28, 0.36);
            pat.add_color_stop_rgb(1.0, 0.10, 0.13, 0.18);
            let _ = cr.set_source(&pat);
        } else {
            cr.set_source_rgb(0.04, 0.045, 0.055);
        }
        let _ = cr.paint();
    });
    overlay.set_child(Some(&backdrop));

    let outline = IslandOutline::new();
    let mode = LayoutMode::Floating;
    let appearance = Appearance::linux_default();
    let board = fixture_board();
    let ai = fixture_ai_usage();
    let mpris = fixture_mpris();
    let noop_tile: Rc<dyn Fn(u8)> = Rc::new(|_| {});
    let noop_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(|_| {});

    match scene {
        Scene::PillBare => {
            let rect = pill_rect(appearance, mode, None);
            let w = build_pill_widget(None, finish, surface, None);
            outline.set_child(Some(&w));
            outline.snap(Frame::pill(rect));
        }
        Scene::PillActivePush => {
            let badge = board.badge();
            let rect = pill_rect(appearance, mode, badge.as_ref());
            let w = build_pill_widget(badge.as_ref(), finish, surface, None);
            outline.set_child(Some(&w));
            outline.snap(Frame::pill(rect));
        }
        Scene::Overview2x2 => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let data = OverviewData {
                board: &board,
                ai_usage: &ai,
                mpris: Some(&mpris),
                timer_summary: Some("14:32".into()),
                alarm_count: 2,
                clipboard_count: 18,
            };
            let w = build_overview_with_data(&data, finish, surface, noop_tile, Rc::new(|_| {}));
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::LauncherEmpty => {
            let rect = centered_rect(PANEL_MAX_W, COMPACT_HEIGHT, mode);
            let launcher =
                LauncherView::new(fixture_desktop_entries(), finish, surface, noop_outcome);
            focus_on_map(&launcher.root, &launcher.entry);
            outline.set_child(Some(&launcher.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::LauncherResults => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let launcher = LauncherView::new(
                fixture_desktop_entries(),
                finish,
                surface,
                noop_outcome.clone(),
            );
            launcher.set_query_text("o", &noop_outcome);
            focus_on_map(&launcher.root, &launcher.entry);
            outline.set_child(Some(&launcher.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::LauncherTopNotch => {
            let notch = LayoutMode::TopNotch { notch_width: 180 };
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, notch);
            let launcher = LauncherView::new(
                fixture_desktop_entries(),
                finish,
                surface,
                noop_outcome.clone(),
            );
            launcher.set_query_text("o", &noop_outcome);
            focus_on_map(&launcher.root, &launcher.entry);
            outline.set_flat_top(true);
            outline.set_child(Some(&launcher.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::PillTopNotch => {
            let notch = LayoutMode::TopNotch { notch_width: 180 };
            let activity = PillActivity::Timer("04:59".into());
            let rect = pill_rect_for_activity(appearance, notch, Some(&activity));
            let w =
                build_pill_for_activity(Some(&activity), finish, surface, false, Some(180), None);
            outline.set_flat_top(true);
            outline.set_child(Some(&w));
            outline.snap(Frame::pill(rect));
        }
        Scene::Waiting => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let w = build_waiting_widget(
                &board,
                finish,
                surface,
                WaitingCallbacks {
                    on_back: Rc::new(|| {}),
                    on_dismiss: Rc::new(|_| {}),
                    on_clear_all: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::Clipboard => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let mut store = ClipboardStore::open_at(scratch.join("clip"), 50, 30, FIXED_NOW);
            store.clear_all();
            store.push_clip(
                Clip::Text("cargo test --workspace --locked".into()),
                FIXED_NOW - 120,
            );
            store.push_clip(
                Clip::Text("https://github.com/Kaczor-Labs/islandcast".into()),
                FIXED_NOW - 60,
            );
            store.push_clip(Clip::Text("#86d39b".into()), FIXED_NOW - 30);
            if let Some(first_id) = store.items().first().map(|i| i.id) {
                store.toggle_pin(first_id);
            }
            let view = ClipboardView::new(
                Rc::new(RefCell::new(store)),
                finish,
                surface,
                ClipboardCallbacks {
                    on_back: Rc::new(|| {}),
                    on_paste_item: Rc::new(|_| {}),
                    on_mutated: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&view.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::Emoji => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let mut st = EmojiState::open(scratch.join("emoji.json"));
            st.record_use("🔥", FIXED_NOW * 1_000);
            st.record_use("🚀", FIXED_NOW * 1_000 + 1);
            let view = EmojiView::new(
                Rc::new(RefCell::new(st)),
                finish,
                surface,
                EmojiCallbacks {
                    on_back: Rc::new(|| {}),
                    on_pick: Rc::new(|_, _| {}),
                },
            );
            outline.set_child(Some(&view.root));
            outline.snap(Frame::panel(rect));
        }
        Scene::AiUsage => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let w = build_ai_usage_widget(
                &ai,
                false,
                FIXED_NOW,
                finish,
                surface,
                false,
                AiUsageCallbacks {
                    on_back: Rc::new(|| {}),
                    on_refresh: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::NowPlaying => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let w = build_now_playing_widget(
                Some(&mpris),
                finish,
                surface,
                NowPlayingCallbacks {
                    on_back: Rc::new(|| {}),
                    on_prev: Rc::new(|| {}),
                    on_play_pause: Rc::new(|| {}),
                    on_next: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::Timer | Scene::Alarm => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let mut timer = Timer::default();
            if let Ok(spec) = "15m Deep Focus".parse::<TimerSpec>() {
                timer.start(spec, Duration::from_secs(0));
            }
            let mut alarms = Alarms::new(Vec::new(), &FixedClock);
            if let Ok(spec) = "07:30 Standup weekdays".parse::<AlarmSpec>() {
                let _ = alarms.add(spec, &FixedClock);
            }
            if let Ok(spec) = "18:00 Stretch".parse::<AlarmSpec>() {
                let _ = alarms.add(spec, &FixedClock);
            }
            let tab = if matches!(scene, Scene::Timer) {
                TimerAlarmTab::Timer
            } else {
                TimerAlarmTab::Alarms
            };
            let w = build_timer_alarm_widget(
                tab,
                &timer,
                Duration::from_secs(28),
                alarms.list(),
                None,
                finish,
                surface,
                TimerAlarmCallbacks {
                    on_back: Rc::new(|| {}),
                    on_select_tab: Rc::new(|_| {}),
                    on_start_timer: Rc::new(|_| {}),
                    on_toggle_timer: Rc::new(|| {}),
                    on_add_minute: Rc::new(|| {}),
                    on_reset_timer: Rc::new(|| {}),
                    on_stop_timer: Rc::new(|| {}),
                    on_add_alarm: Rc::new(|_| {}),
                    on_toggle_alarm: Rc::new(|_, _| {}),
                    on_delete_alarm: Rc::new(|_| {}),
                    on_snooze_alarm: Rc::new(|| {}),
                    on_dismiss_alarm: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::System => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let snap = fixture_system_snapshot();
            let hw = fixture_hardware();
            let w = build_system_widget(
                Some(&snap),
                &hw,
                finish,
                surface,
                SystemCallbacks {
                    on_back: Rc::new(|| {}),
                    on_volume: Rc::new(|_| {}),
                    on_brightness: Rc::new(|_| {}),
                    on_power_profile: Rc::new(|_| {}),
                    on_bluetooth_toggle: Rc::new(|_, _| {}),
                    on_eject: Rc::new(|_| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::Day => {
            let rect = centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode);
            let entries = fixture_calendar();
            let clock = LocalClock::new("UTC", false);
            let w = build_day_widget(
                &entries,
                FIXED_NOW,
                &clock,
                finish,
                surface,
                DayCallbacks {
                    on_back: Rc::new(|| {}),
                    on_open_settings: Rc::new(|| {}),
                },
            );
            outline.set_child(Some(&w));
            outline.snap(Frame::panel(rect));
        }
        Scene::Settings(_) => unreachable!(),
    }

    overlay.add_overlay(&outline);
    let surface_slug = match surface {
        SurfaceMode::Glass => "tint",
        SurfaceMode::Solid => "solid",
    };
    let name = PathBuf::from(format!(
        "{}-{}-{}.png",
        scene.slug(),
        finish.slug(),
        surface_slug
    ));
    (overlay.upcast(), name, ENVELOPE_W, ENVELOPE_H)
}

fn render_widget_2x(
    renderer: &gsk::CairoRenderer,
    widget: &impl IsA<gtk4::Widget>,
    dest: &PathBuf,
    width: i32,
    height: i32,
) -> Result<(), String> {
    if widget.width() != width || widget.height() != height {
        return Err(format!(
            "allocation mismatch for {}: expected {}x{}, got {}x{}",
            dest.display(),
            width,
            height,
            widget.width(),
            widget.height()
        ));
    }
    let paintable = gtk4::WidgetPaintable::new(Some(widget));
    let snapshot = gtk4::Snapshot::new();
    snapshot.scale(SCALE, SCALE);
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot
        .to_node()
        .ok_or_else(|| format!("empty render node for {}", dest.display()))?;
    let viewport = graphene::Rect::new(0.0, 0.0, width as f32 * SCALE, height as f32 * SCALE);
    let texture = renderer.render_texture(&node, Some(&viewport));
    texture
        .save_to_png(dest)
        .map_err(|err| format!("save_to_png({}): {err}", dest.display()))
}

fn run_window_queue(
    renderer_rc: &Rc<gsk::CairoRenderer>,
    width: i32,
    height: i32,
    css_classes: &[&str],
    mut queue: Vec<(Scene, Finish, SurfaceMode)>,
    out_dir: &std::path::Path,
    scratch_path: &std::path::Path,
) -> Result<(), String> {
    if queue.is_empty() {
        return Ok(());
    }
    let window = gtk4::Window::builder()
        .decorated(false)
        .resizable(false)
        .default_width(width)
        .default_height(height)
        .build();
    for cls in css_classes {
        window.add_css_class(cls);
    }
    window.set_focusable(false);

    let main_loop = glib::MainLoop::new(None, false);
    queue.reverse();
    let queue_cell = Rc::new(RefCell::new(queue));
    let current_job: Rc<RefCell<Option<(PathBuf, i32, i32)>>> = Rc::new(RefCell::new(None));
    let error_cell: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let ready_to_capture = Rc::new(RefCell::new(false));
    let out_dir_owned = out_dir.to_path_buf();
    let scratch_owned = scratch_path.to_path_buf();

    let load_next = {
        let window = window.clone();
        let queue_cell = queue_cell.clone();
        let current_job = current_job.clone();
        let ready = ready_to_capture.clone();
        Rc::new(move || -> bool {
            let next = queue_cell.borrow_mut().pop();
            let Some((scene, finish, surface)) = next else {
                return false;
            };
            let (widget, filename, w, h) =
                build_scene_widget(scene, finish, surface, &scratch_owned);
            widget.set_can_target(false);
            *current_job.borrow_mut() = Some((out_dir_owned.join(filename), w, h));
            *ready.borrow_mut() = false;
            window.set_child(Some(&widget));
            window.queue_draw();
            true
        })
    };

    let _ = load_next();
    window.present();

    let attach_paint_handler = {
        let win_ref = window.clone();
        let loop_ref = main_loop.clone();
        let err_ref = error_cell.clone();
        let job_ref = current_job.clone();
        let ready_ref = ready_to_capture.clone();
        let load_ref = load_next.clone();
        let renderer_rc = renderer_rc.clone();
        move |clock: &gdk::FrameClock| {
            let win_ref = win_ref.clone();
            let loop_ref = loop_ref.clone();
            let err_ref = err_ref.clone();
            let job_ref = job_ref.clone();
            let ready_ref = ready_ref.clone();
            let load_ref = load_ref.clone();
            let renderer_cb = renderer_rc.clone();
            clock.connect_after_paint(move |_| {
                let Some(child) = win_ref.child() else {
                    return;
                };
                if child.width() != width || child.height() != height {
                    win_ref.queue_draw();
                    return;
                }
                if !*ready_ref.borrow() {
                    *ready_ref.borrow_mut() = true;
                    win_ref.queue_draw();
                    return;
                }
                let Some((dest, w, h)) = job_ref.borrow_mut().take() else {
                    return;
                };
                if let Err(err) = render_widget_2x(&renderer_cb, &child, &dest, w, h) {
                    *err_ref.borrow_mut() = Some(err);
                    win_ref.close();
                    loop_ref.quit();
                    return;
                }
                let load_idle = load_ref.clone();
                let win_idle = win_ref.clone();
                let loop_idle = loop_ref.clone();
                glib::idle_add_local_once(move || {
                    if !load_idle() {
                        win_idle.close();
                        loop_idle.quit();
                    }
                });
            });
        }
    };

    if let Some(clock) = window.frame_clock() {
        attach_paint_handler(&clock);
    } else {
        window.connect_map(move |w| {
            if let Some(clock) = w.frame_clock() {
                attach_paint_handler(&clock);
            }
        });
    }

    main_loop.run();
    if let Some(err) = error_cell.borrow().as_ref() {
        return Err(err.clone());
    }
    Ok(())
}

fn main() -> ExitCode {
    let Some(out_arg) = std::env::args_os().nth(1) else {
        eprintln!("usage: shots <output-dir>");
        return ExitCode::from(2);
    };
    let out_dir = PathBuf::from(out_arg);
    if let Err(err) = fs::create_dir_all(&out_dir) {
        eprintln!("shots: cannot create {}: {err}", out_dir.display());
        return ExitCode::FAILURE;
    }

    let scratch = tempfile::tempdir().expect("shots temp dir");

    // SAFETY: single-threaded, before GTK reads the environment.
    unsafe {
        std::env::set_var("GSK_RENDERER", "cairo");
        std::env::set_var("GTK_THEME", "Default:dark");
    }

    if let Err(err) = gtk4::init() {
        eprintln!("shots: gtk::init failed: {err}");
        return ExitCode::FAILURE;
    }
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_cursor_blink(false);
        settings.set_gtk_enable_animations(false);
    }
    let Some(display) = gdk::Display::default() else {
        eprintln!("shots: no GDK display");
        return ExitCode::FAILURE;
    };
    if let Err(errors) = install_styles(&display) {
        eprintln!("shots: CSS errors: {}", errors.join("; "));
        return ExitCode::FAILURE;
    }

    let renderer = gsk::CairoRenderer::new();
    if let Err(err) = renderer.realize(gdk::Surface::NONE) {
        eprintln!("shots: CairoRenderer::realize failed: {err}");
        return ExitCode::FAILURE;
    }
    let renderer_rc = Rc::new(renderer);

    let mut island_queue = Vec::new();
    for scene in Scene::ISLAND_ALL {
        for finish in Finish::ALL {
            for surface in [SurfaceMode::Glass, SurfaceMode::Solid] {
                island_queue.push((scene, finish, surface));
            }
        }
    }

    let mut settings_queue = Vec::new();
    for finish in Finish::ALL {
        settings_queue.push((
            Scene::Settings(SettingsSection::General),
            finish,
            SurfaceMode::Solid,
        ));
    }
    for section in [
        SettingsSection::Appearance,
        SettingsSection::Display,
        SettingsSection::Clipboard,
        SettingsSection::Day,
        SettingsSection::Shortcuts,
    ] {
        settings_queue.push((
            Scene::Settings(section),
            Finish::Graphite,
            SurfaceMode::Solid,
        ));
    }

    let res = run_window_queue(
        &renderer_rc,
        ENVELOPE_W,
        ENVELOPE_H,
        &["ic-envelope", "cairo-renderer"],
        island_queue,
        &out_dir,
        scratch.path(),
    )
    .and_then(|()| {
        run_window_queue(
            &renderer_rc,
            SETTINGS_WIDTH,
            SETTINGS_HEIGHT,
            &["ic-settings", "cairo-renderer"],
            settings_queue,
            &out_dir,
            scratch.path(),
        )
    });

    renderer_rc.unrealize();

    if let Err(err) = res {
        eprintln!("shots: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
