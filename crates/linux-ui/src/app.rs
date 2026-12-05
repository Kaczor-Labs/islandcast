use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk4::gdk;
use gtk4::prelude::*;
use islandcast_core::ai_usage::Provider;
use islandcast_core::day::LocalClock;
use islandcast_core::emoji::Direction as EmojiDirection;
use islandcast_core::ipc::{Board, PushEvent, Tone};
use islandcast_core::island::activity::Role;
use islandcast_core::island::spring::Morph;
use islandcast_core::island::{Appearance, Esc, Nav, Root, View as NavView};
use islandcast_core::launcher::palette::Key as LauncherKey;
use islandcast_core::launcher::shortcut::Modifiers as LauncherModifiers;
use islandcast_core::script_commands::ScriptCommand;
use islandcast_core::system_monitor::{Monitor as SystemMonitor, Snapshot as SystemSnapshot};
use islandcast_linux::data_control::{Clip, Watcher as DataControlWatcher};
use islandcast_linux::dbus_model::PlaybackStatus;
use islandcast_linux::desktop::DesktopEntry;
use islandcast_linux::hyprland::{self, Event as HyprEvent};
use islandcast_linux::ipc::{Control, Request, Server, View as IpcView};
use islandcast_linux::process::{Job, Limits};
use islandcast_linux::watch::Watch;
use islandcast_linux::wayland_tools::{ScreenshotArea, ShotOutput, Step, Tools};

use crate::ai_usage_model::{
    ProviderUsage, load_cached_omarchy_usage, omarchy_usage_dir, parse_omarchy_usage_json,
    refresh_command,
};
use crate::clipboard_store::{ClipItem, ClipKind, ClipboardStore};
use crate::dbus::{DbusCallbacks, DbusHost, HardwareSnapshot, MprisState};
use crate::emoji_store::EmojiState;
use crate::ics::{
    CalendarEntry, detect_local_timezone_name, ics_file_fingerprint, load_calendar_entries,
};
use crate::island::focus::{
    CloseReason, PanelAction, capture_active_window, gdk_to_panel_key, hyprland_client,
    restore_active_window, route_key, should_restore_focus,
};
use crate::island::focus_grab::{FocusGrab, FocusGrabManager};
use crate::island::morph::{Frame, IslandOutline};
use crate::island::region::{
    IslandState, LayoutMode, NOTCH_CLEARANCE, PANEL_MAX_H, PANEL_MAX_W, RectInt, centered_rect,
    input_region, keyboard_exclusive,
};
use crate::island::surface::{SurfaceMode, probe_surface_mode};
use crate::island::window::IslandWindow;
use crate::launcher_model::{
    launcher_watch_dirs, run_window_command_with, scan_script_commands,
    scan_visible_desktop_entries,
};
use crate::pages::ai_usage::{AiUsageCallbacks, build_ai_usage_widget};
use crate::pages::clipboard::{ClipboardCallbacks, ClipboardView, copy_bytes_with_self_marker};
use crate::pages::day::{DayCallbacks, build_day_widget};
use crate::pages::emoji::{EmojiCallbacks, EmojiView};
use crate::pages::launcher::{COMPACT_HEIGHT, LauncherOutcome, LauncherView};
use crate::pages::now_playing::{NowPlayingCallbacks, NowPlayingView, build_now_playing_view};
use crate::pages::overview::{OverviewData, build_overview_with_data};
use crate::pages::pill::{
    PillActivity, PillCallbacks, build_pill_for_activity, pill_rect_for_activity,
};
use crate::pages::settings::{SettingsCallbacks, create_settings_window};
use crate::pages::system::{SystemCallbacks, SystemView, build_system_view, sample_system_monitor};
use crate::pages::timer_alarm::{
    TimerAlarmCallbacks, TimerAlarmTab, TimerAlarmView, build_timer_alarm_view,
};
use crate::pages::waiting::{WaitingCallbacks, build_waiting_widget};
use crate::settings_store::{
    AppSettings, data_dir, detect_hardware_notch, detect_macos_shortcuts, load_settings,
    save_settings, settings_path,
};
use crate::sources::glib_sources::{
    ClipboardWatcher, DirWatcher, ExpiryTimer, HyprlandWatcher, IpcWatcher, JobHandle,
    PillTickTimer, VisibleTicker,
};
use crate::style::{Finish, install_styles};
use crate::timer_alarm::{SystemAlarmClock, TimerAlarmState, local_utc_offset};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePage {
    Closed,
    Overview,
    Launcher,
    Waiting,
    Clipboard,
    Emoji,
    AiUsage,
    NowPlaying,
    TimerAlarm(TimerAlarmTab),
    System,
    Day,
}

impl ActivePage {
    fn slug(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Overview => "overview",
            Self::Launcher => "launcher",
            Self::Waiting => "waiting",
            Self::Clipboard => "clipboard",
            Self::Emoji => "emoji",
            Self::AiUsage => "ai-usage",
            Self::NowPlaying => "now-playing",
            Self::TimerAlarm(TimerAlarmTab::Timer) => "timer",
            Self::TimerAlarm(TimerAlarmTab::Alarms) => "alarm",
            Self::System => "system",
            Self::Day => "day",
        }
    }
}

pub struct IslandApp {
    gtk_app: gtk4::Application,
    display: gdk::Display,
    window: IslandWindow,
    outline: IslandOutline,
    grab_manager: Option<FocusGrabManager>,
    active_grab: Rc<RefCell<Option<FocusGrab>>>,
    nav: RefCell<Nav>,
    state: Cell<IslandState>,
    page: Cell<ActivePage>,
    probed_surface: Cell<SurfaceMode>,
    surface: Cell<SurfaceMode>,
    finish: Cell<Finish>,
    settings: Rc<RefCell<AppSettings>>,
    hardware_notch: bool,
    detected_mac_shortcuts: bool,
    settings_window: RefCell<Option<gtk4::Window>>,
    board: RefCell<Board>,
    started_at: Instant,
    expiry_timer: ExpiryTimer,
    timer_alarm_timer: ExpiryTimer,
    pill_tick_timer: PillTickTimer,
    visible_ticker: VisibleTicker,
    pending_paste: Cell<bool>,
    captured_window: RefCell<Option<String>>,
    current_panel_rect: Cell<RectInt>,
    launcher_view: RefCell<Option<Rc<LauncherView>>>,
    clipboard_view: RefCell<Option<Rc<ClipboardView>>>,
    emoji_view: RefCell<Option<Rc<EmojiView>>>,
    now_playing_view: RefCell<Option<NowPlayingView>>,
    timer_alarm_view: RefCell<Option<TimerAlarmView>>,
    system_view: RefCell<Option<SystemView>>,
    desktop_entries: RefCell<Vec<DesktopEntry>>,
    script_commands: RefCell<Vec<ScriptCommand>>,
    clipboard_store: Rc<RefCell<ClipboardStore>>,
    emoji_state: Rc<RefCell<EmojiState>>,
    ai_usage: RefCell<Vec<ProviderUsage>>,
    ai_refreshing: Cell<usize>,
    timer_alarm: RefCell<TimerAlarmState>,
    sys_monitor: RefCell<SystemMonitor>,
    sys_snapshot: RefCell<Option<SystemSnapshot>>,
    calendar_entries: RefCell<Vec<CalendarEntry>>,
    day_fingerprint: RefCell<BTreeMap<PathBuf, (Option<SystemTime>, u64)>>,
    mpris: RefCell<Option<MprisState>>,
    hardware: RefCell<HardwareSnapshot>,
    dbus: RefCell<Option<Rc<DbusHost>>>,
    active_jobs: RefCell<Vec<JobHandle>>,
    _ipc: RefCell<Option<IpcWatcher>>,
    _hypr: RefCell<Option<HyprlandWatcher>>,
    _clipboard_watcher: RefCell<Option<ClipboardWatcher>>,
    _launcher_watcher: RefCell<Option<DirWatcher>>,
    day_watcher: RefCell<Option<DirWatcher>>,
}

impl IslandApp {
    pub fn start(
        gtk_app: &gtk4::Application,
        ipc_server: Server,
        is_cairo: bool,
    ) -> Result<Rc<Self>, String> {
        let display = gdk::Display::default().ok_or_else(|| "no GDK display".to_owned())?;
        if let Err(errors) = install_styles(&display) {
            return Err(format!("CSS parse error: {}", errors.join("; ")));
        }
        if let Some(gtk_settings) = gtk4::Settings::default() {
            gtk_settings.set_gtk_cursor_blink(false);
        }

        let loaded_settings = settings_path()
            .map(|p| load_settings(&p))
            .unwrap_or_default();
        let appearance = Appearance::linux_default();
        let probed = probe_surface_mode(false);
        let surface = loaded_settings.surface.resolve(probed);
        let window = IslandWindow::new(gtk_app, appearance, is_cairo);
        window.set_preferred_monitor(loaded_settings.preferred_monitor.clone());
        let hardware_notch = detect_hardware_notch();
        let detected_mac_shortcuts = detect_macos_shortcuts();
        let outline = IslandOutline::new();
        let mode = loaded_settings
            .resolved_layout_mode(window.bound_monitor_is_built_in(), hardware_notch);
        window.set_layout_mode(mode);
        outline.set_flat_top(matches!(mode, LayoutMode::TopNotch { .. }));
        window.window.set_child(Some(&outline));

        let grab_manager = FocusGrabManager::from_display(&display);
        let initial_pill = pill_rect_for_activity(appearance, window.layout_mode(), None);

        let data_root = data_dir();
        if data_root.is_none() {
            eprintln!(
                "islandcast-ui: XDG_DATA_HOME/HOME unavailable; running clipboard, emoji, and alarms in memory only"
            );
        }
        let clipboard_store = Rc::new(RefCell::new(ClipboardStore::open_optional(
            data_root.as_ref().map(|r| r.join("clipboard")),
            loaded_settings.clipboard_max_items,
            loaded_settings.clipboard_retention_days,
        )));
        let emoji_state = Rc::new(RefCell::new(EmojiState::open_optional(
            data_root.as_ref().map(|r| r.join("emoji.json")),
        )));
        let timer_alarm = RefCell::new(TimerAlarmState::open_optional(
            data_root.as_ref().map(|r| r.join("alarms.json")),
            &SystemAlarmClock,
        ));
        let cached_ai = omarchy_usage_dir()
            .map(|d| load_cached_omarchy_usage(&d))
            .unwrap_or_default();
        let desktop_entries = scan_visible_desktop_entries();
        let script_commands = scan_script_commands();
        let day_fp = ics_file_fingerprint(&loaded_settings.day_ics_paths);
        let cal_entries =
            load_calendar_entries(&loaded_settings.day_ics_paths, local_utc_offset(unix_now()));

        let app = Rc::new(Self {
            gtk_app: gtk_app.clone(),
            display,
            window,
            outline,
            grab_manager,
            active_grab: Rc::new(RefCell::new(None)),
            nav: RefCell::new(Nav::default()),
            state: Cell::new(IslandState::Bare),
            page: Cell::new(ActivePage::Closed),
            probed_surface: Cell::new(probed),
            surface: Cell::new(surface),
            finish: Cell::new(loaded_settings.finish),
            settings: Rc::new(RefCell::new(loaded_settings)),
            hardware_notch,
            detected_mac_shortcuts,
            settings_window: RefCell::new(None),
            board: RefCell::new(Board::default()),
            started_at: Instant::now(),
            expiry_timer: ExpiryTimer::default(),
            timer_alarm_timer: ExpiryTimer::default(),
            pill_tick_timer: PillTickTimer::default(),
            visible_ticker: VisibleTicker::default(),
            pending_paste: Cell::new(false),
            captured_window: RefCell::new(None),
            current_panel_rect: Cell::new(initial_pill),
            launcher_view: RefCell::new(None),
            clipboard_view: RefCell::new(None),
            emoji_view: RefCell::new(None),
            now_playing_view: RefCell::new(None),
            timer_alarm_view: RefCell::new(None),
            system_view: RefCell::new(None),
            desktop_entries: RefCell::new(desktop_entries),
            script_commands: RefCell::new(script_commands),
            clipboard_store,
            emoji_state,
            ai_usage: RefCell::new(cached_ai),
            ai_refreshing: Cell::new(0),
            timer_alarm,
            sys_monitor: RefCell::new(SystemMonitor::default()),
            sys_snapshot: RefCell::new(None),
            calendar_entries: RefCell::new(cal_entries),
            day_fingerprint: RefCell::new(day_fp),
            mpris: RefCell::new(None),
            hardware: RefCell::new(HardwareSnapshot::default()),
            dbus: RefCell::new(None),
            active_jobs: RefCell::new(Vec::new()),
            _ipc: RefCell::new(None),
            _hypr: RefCell::new(None),
            _clipboard_watcher: RefCell::new(None),
            _launcher_watcher: RefCell::new(None),
            day_watcher: RefCell::new(None),
        });

        app.install_key_controller();
        app.install_monitor_watcher();
        app.install_ipc_watcher(ipc_server);
        app.install_hyprland_watcher();
        app.install_clipboard_watcher();
        app.install_launcher_watcher();
        app.rearm_day_watcher();
        app.install_dbus();
        app.rearm_timer_alarm_deadline();

        app.mount_collapsed_pill(false);
        app.window.window.present();
        Ok(app)
    }

    fn use_mac(&self) -> bool {
        self.settings
            .borrow()
            .shortcut_style
            .use_mac(self.detected_mac_shortcuts)
    }

    fn apply_layout_mode(&self, settings: &AppSettings) {
        let mode = settings
            .resolved_layout_mode(self.window.bound_monitor_is_built_in(), self.hardware_notch);
        self.window.set_layout_mode(mode);
        self.outline
            .set_flat_top(matches!(mode, LayoutMode::TopNotch { .. }));
    }

    fn monotonic_now(&self) -> Duration {
        self.started_at.elapsed()
    }

    fn current_pill_activity(&self) -> Option<PillActivity> {
        if let Some(badge) = self.board.borrow().badge() {
            return Some(PillActivity::Push(badge));
        }
        if let Some(summary) = self
            .timer_alarm
            .borrow_mut()
            .pill_summary(&SystemAlarmClock)
        {
            return Some(PillActivity::Timer(summary));
        }
        if let Some(m) = self.mpris.borrow().as_ref()
            && m.player.status == PlaybackStatus::Playing
            && !m.player.track.title.is_empty()
        {
            return Some(PillActivity::Media(m.player.track.title.clone()));
        }
        None
    }

    fn current_pill_rect(&self) -> RectInt {
        let activity = self.current_pill_activity();
        pill_rect_for_activity(
            self.window.appearance(),
            self.window.layout_mode(),
            activity.as_ref(),
        )
    }

    fn panel_rect_for(&self, page: ActivePage, launcher_compact: bool) -> RectInt {
        let mode = self.window.layout_mode();
        match page {
            ActivePage::Closed => self.current_pill_rect(),
            ActivePage::Launcher if launcher_compact => {
                let clearance = match mode {
                    LayoutMode::TopNotch { .. } => NOTCH_CLEARANCE,
                    LayoutMode::Floating => 0,
                };
                centered_rect(PANEL_MAX_W, COMPACT_HEIGHT + clearance, mode)
            }
            _ => centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode),
        }
    }

    fn clear_active_views(&self) {
        self.visible_ticker.stop();
        self.pill_tick_timer.arm(None, || {});
        if self.page.get() == ActivePage::System {
            self.sys_monitor.borrow_mut().stop();
            if let Some(d) = self.dbus.borrow().as_ref() {
                d.stop_hardware_watch();
            }
        }
        self.launcher_view.borrow_mut().take();
        self.clipboard_view.borrow_mut().take();
        self.emoji_view.borrow_mut().take();
        self.now_playing_view.borrow_mut().take();
        self.timer_alarm_view.borrow_mut().take();
        self.system_view.borrow_mut().take();
    }

    fn apply_region_for_state(
        &self,
        state: IslandState,
        panel: RectInt,
        from_panel: Option<RectInt>,
    ) {
        self.state.set(state);
        self.window
            .set_keyboard_exclusive(keyboard_exclusive(state));
        let pill = self.current_pill_rect();
        let rects = input_region(state, self.window.layout_mode(), pill, panel, from_panel);
        self.window.set_input_region(rects);
    }

    fn mount_collapsed_pill(self: &Rc<Self>, force_region: bool) {
        self.clear_active_views();
        let activity = self.current_pill_activity();
        let pill_r = pill_rect_for_activity(
            self.window.appearance(),
            self.window.layout_mode(),
            activity.as_ref(),
        );
        let state = match &activity {
            Some(PillActivity::Push(_)) => IslandState::Active(Role::Push),
            Some(PillActivity::Timer(_)) => IslandState::Active(Role::Countdown),
            Some(PillActivity::Media(_)) => IslandState::Active(Role::Music),
            None => IslandState::Bare,
        };

        let callbacks = if let Some(act) = &activity {
            let app_click = Rc::downgrade(self);
            let app_settings = Rc::downgrade(self);
            let app_quit = Rc::downgrade(self);
            let target_act = act.clone();
            Some(PillCallbacks {
                on_click: Rc::new(move || {
                    if let Some(app) = app_click.upgrade() {
                        match target_act {
                            PillActivity::Push(_) => app.open_waiting(false),
                            PillActivity::Timer(_) => {
                                app.open_timer_alarm(TimerAlarmTab::Timer, false)
                            }
                            PillActivity::Media(_) => app.open_now_playing(false),
                        }
                    }
                }),
                on_settings: Rc::new(move || {
                    if let Some(app) = app_settings.upgrade() {
                        app.open_settings_window();
                    }
                }),
                on_quit: Rc::new(move || {
                    if let Some(app) = app_quit.upgrade() {
                        app.gtk_app.quit();
                    }
                }),
                grab: self.active_grab.clone(),
            })
        } else {
            None
        };

        let dim = self.settings.borrow().dim_resting_pill;
        let notch_width = match self.window.layout_mode() {
            LayoutMode::TopNotch { notch_width } => Some(notch_width),
            LayoutMode::Floating => None,
        };
        let widget = build_pill_for_activity(
            activity.as_ref(),
            self.finish.get(),
            self.surface.get(),
            dim,
            notch_width,
            callbacks,
        );
        self.outline.set_child(Some(&widget));
        self.outline.snap(Frame::pill(pill_r));
        self.current_panel_rect.set(pill_r);
        self.page.set(ActivePage::Closed);
        self.state.set(state);
        self.window.set_keyboard_exclusive(false);
        let rects = input_region(state, self.window.layout_mode(), pill_r, pill_r, None);
        if force_region {
            self.window.force_input_region(rects);
        } else {
            self.window.set_input_region(rects);
        }
        if matches!(activity, Some(PillActivity::Timer(_))) {
            let next_tick = guard_pill_tick_delay(
                self.timer_alarm
                    .borrow_mut()
                    .next_timer_tick(&SystemAlarmClock),
            );
            let app_weak = Rc::downgrade(self);
            self.pill_tick_timer.arm(next_tick, move || {
                if let Some(app) = app_weak.upgrade()
                    && app.page.get() == ActivePage::Closed
                {
                    app.mount_collapsed_pill(false);
                }
            });
        } else {
            self.pill_tick_timer.arm(None, || {});
        }
    }

    fn arm_focus_grab(self: &Rc<Self>) {
        self.active_grab.borrow_mut().take();
        let Some(mgr) = self.grab_manager.as_ref() else {
            return;
        };
        let Some(surface) = self.window.window.surface() else {
            return;
        };
        let app_weak = Rc::downgrade(self);
        if let Ok(grab) = mgr.create_grab(move || {
            if let Some(app) = app_weak.upgrade()
                && app.page.get() != ActivePage::Closed
            {
                app.close_panel(CloseReason::OutsideClick);
            }
        }) && grab.add_surface_from_gdk(&surface).is_ok()
            && grab.commit().is_ok()
        {
            *self.active_grab.borrow_mut() = Some(grab);
        }
    }

    fn drop_focus_grab(&self) {
        self.active_grab.borrow_mut().take();
    }

    fn begin_open_if_closed(self: &Rc<Self>) -> bool {
        self.pending_paste.set(false);
        let was_closed = self.page.get() == ActivePage::Closed;
        if was_closed {
            *self.captured_window.borrow_mut() = capture_active_window();
        }
        was_closed
    }

    fn morph_to_page(
        self: &Rc<Self>,
        page: ActivePage,
        was_closed: bool,
        target: RectInt,
        on_settled: impl Fn(&Rc<Self>) + 'static,
    ) {
        let from = self.current_panel_rect.get();
        self.page.set(page);
        self.current_panel_rect.set(target);
        let edge_state = if was_closed {
            IslandState::Growing
        } else {
            IslandState::Resizing
        };
        self.apply_region_for_state(edge_state, target, Some(from));
        let app_settled = Rc::downgrade(self);
        self.outline.start(
            Frame::panel(target),
            Some(Frame::panel(target)),
            Morph::Grow,
            true,
            move || {
                if let Some(app) = app_settled.upgrade()
                    && app.page.get() == page
                {
                    app.apply_region_for_state(IslandState::Open, target, None);
                    if app.active_grab.borrow().is_none() {
                        app.arm_focus_grab();
                    }
                    on_settled(&app);
                }
            },
        );
    }

    fn open_overview(self: &Rc<Self>) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        self.reload_cached_ai_if_empty();
        self.nav.borrow_mut().open_overview();
        let target = self.panel_rect_for(ActivePage::Overview, false);
        let widget = self.build_overview();
        self.outline.set_child(Some(&widget));
        widget.grab_focus();
        self.morph_to_page(ActivePage::Overview, was_closed, target, |_| {});
    }

    fn build_overview(self: &Rc<Self>) -> gtk4::Box {
        let app_tile = Rc::downgrade(self);
        let app_view = Rc::downgrade(self);
        let timer_summary = self
            .timer_alarm
            .borrow_mut()
            .pill_summary(&SystemAlarmClock);
        let alarm_count = self.timer_alarm.borrow().alarms.list().len();
        let clip_count = self.clipboard_store.borrow().items().len();
        let board = self.board.borrow();
        let ai = self.ai_usage.borrow();
        let mpris = self.mpris.borrow();
        let data = OverviewData {
            board: &board,
            ai_usage: &ai,
            mpris: mpris.as_ref(),
            timer_summary,
            alarm_count,
            clipboard_count: clip_count,
        };
        build_overview_with_data(
            &data,
            self.finish.get(),
            self.surface.get(),
            Rc::new(move |tile| {
                if let Some(app) = app_tile.upgrade() {
                    app.open_tile(tile);
                }
            }),
            Rc::new(move |view| {
                if let Some(app) = app_view.upgrade() {
                    let _ = app.open_ipc_view(view);
                }
            }),
        )
    }

    fn open_tile(self: &Rc<Self>, tile: u8) {
        match tile {
            1 => self.open_waiting(true),
            2 => self.open_ai_usage(true),
            3 => self.open_now_playing(true),
            4 => self.open_timer_alarm(TimerAlarmTab::Timer, true),
            _ => {}
        }
    }

    fn open_launcher(self: &Rc<Self>, initial_char: Option<char>) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        {
            let mut nav = self.nav.borrow_mut();
            nav.open_launcher();
            if initial_char.is_some() {
                nav.set_query(true);
            }
        }
        let entries = self.desktop_entries.borrow().clone();
        let scripts = self.script_commands.borrow().clone();
        let app_outcome = Rc::downgrade(self);
        let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |outcome| {
            if let Some(app) = app_outcome.upgrade() {
                app.handle_launcher_outcome(outcome);
            }
        });
        let launcher = LauncherView::with_scripts(
            entries,
            scripts,
            self.finish.get(),
            self.surface.get(),
            on_outcome.clone(),
        );
        if let Some(ch) = initial_char {
            launcher.set_query_text(&ch.to_string(), &on_outcome);
        }
        let compact = launcher.is_compact();
        let target = self.panel_rect_for(ActivePage::Launcher, compact);
        self.outline.set_child(Some(&launcher.root));
        launcher.set_use_mac(self.use_mac(), &on_outcome);
        launcher.entry.grab_focus();
        *self.launcher_view.borrow_mut() = Some(launcher);
        self.morph_to_page(ActivePage::Launcher, was_closed, target, |app| {
            if let Some(l) = app.launcher_view.borrow().as_ref() {
                l.entry.grab_focus();
            }
        });
    }

    fn open_waiting(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        let target = self.panel_rect_for(ActivePage::Waiting, false);
        self.mount_waiting_widget();
        self.morph_to_page(ActivePage::Waiting, was_closed, target, |_| {});
    }

    fn mount_waiting_widget(self: &Rc<Self>) {
        let app_back = Rc::downgrade(self);
        let app_dismiss = Rc::downgrade(self);
        let app_clear = Rc::downgrade(self);
        let widget = build_waiting_widget(
            &self.board.borrow(),
            self.finish.get(),
            self.surface.get(),
            WaitingCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_dismiss: Rc::new(move |id| {
                    if let Some(app) = app_dismiss.upgrade() {
                        app.apply_push(PushEvent::Clear { id });
                    }
                }),
                on_clear_all: Rc::new(move || {
                    if let Some(app) = app_clear.upgrade() {
                        app.apply_push(PushEvent::ClearAll);
                    }
                }),
            },
        );
        self.outline.set_child(Some(&widget));
    }

    fn open_clipboard(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        let target = self.panel_rect_for(ActivePage::Clipboard, false);
        let app_back = Rc::downgrade(self);
        let app_paste = Rc::downgrade(self);
        let view = ClipboardView::new(
            self.clipboard_store.clone(),
            self.finish.get(),
            self.surface.get(),
            ClipboardCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_paste_item: Rc::new(move |item| {
                    if let Some(app) = app_paste.upgrade() {
                        app.paste_clipboard_item(&item);
                    }
                }),
                on_mutated: Rc::new(|| {}),
            },
        );
        self.outline.set_child(Some(&view.root));
        view.entry.grab_focus();
        *self.clipboard_view.borrow_mut() = Some(view);
        self.morph_to_page(ActivePage::Clipboard, was_closed, target, |app| {
            if let Some(v) = app.clipboard_view.borrow().as_ref() {
                v.entry.grab_focus();
            }
        });
    }

    fn paste_clipboard_item(self: &Rc<Self>, item: &ClipItem) {
        let copied = match &item.kind {
            ClipKind::Text(text) => copy_bytes_with_self_marker(
                &self.display,
                "text/plain;charset=utf-8",
                text.as_bytes().to_vec(),
            ),
            ClipKind::Image { mime, .. } => {
                if let Some(bytes) = self.clipboard_store.borrow().load_blob(item) {
                    copy_bytes_with_self_marker(&self.display, mime, bytes)
                } else {
                    false
                }
            }
        };
        if copied {
            self.close_and_universal_paste();
        } else {
            self.close_panel(CloseReason::User);
        }
    }

    fn open_emoji(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        let target = self.panel_rect_for(ActivePage::Emoji, false);
        let app_back = Rc::downgrade(self);
        let app_pick = Rc::downgrade(self);
        let view = EmojiView::new(
            self.emoji_state.clone(),
            self.finish.get(),
            self.surface.get(),
            EmojiCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_pick: Rc::new(move |base_glyph, display_glyph| {
                    if let Some(app) = app_pick.upgrade() {
                        app.emoji_state
                            .borrow_mut()
                            .record_use(&base_glyph, unix_now_ms());
                        let copied = copy_bytes_with_self_marker(
                            &app.display,
                            "text/plain;charset=utf-8",
                            display_glyph.into_bytes(),
                        );
                        if copied {
                            app.close_and_universal_paste();
                        } else {
                            app.close_panel(CloseReason::User);
                        }
                    }
                }),
            },
        );
        self.outline.set_child(Some(&view.root));
        view.entry.grab_focus();
        *self.emoji_view.borrow_mut() = Some(view);
        self.morph_to_page(ActivePage::Emoji, was_closed, target, |app| {
            if let Some(v) = app.emoji_view.borrow().as_ref() {
                v.entry.grab_focus();
            }
        });
    }

    fn close_and_universal_paste(self: &Rc<Self>) {
        self.pending_paste.set(true);
        self.close_panel(CloseReason::User);
    }

    fn reload_cached_ai_if_empty(&self) {
        if self.ai_usage.borrow().is_empty()
            && let Some(dir) = omarchy_usage_dir()
        {
            let loaded = load_cached_omarchy_usage(&dir);
            if !loaded.is_empty() {
                *self.ai_usage.borrow_mut() = loaded;
            }
        }
    }

    fn open_ai_usage(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        if let Some(dir) = omarchy_usage_dir() {
            let loaded = load_cached_omarchy_usage(&dir);
            if !loaded.is_empty() {
                *self.ai_usage.borrow_mut() = loaded;
            }
        }
        let target = self.panel_rect_for(ActivePage::AiUsage, false);
        self.mount_ai_usage_widget();
        self.morph_to_page(ActivePage::AiUsage, was_closed, target, |_| {});
    }

    fn mount_ai_usage_widget(self: &Rc<Self>) {
        let app_back = Rc::downgrade(self);
        let app_refresh = Rc::downgrade(self);
        let widget = build_ai_usage_widget(
            &self.ai_usage.borrow(),
            self.ai_refreshing.get() > 0,
            unix_now(),
            self.finish.get(),
            self.surface.get(),
            self.use_mac(),
            AiUsageCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_refresh: Rc::new(move || {
                    if let Some(app) = app_refresh.upgrade() {
                        app.trigger_ai_usage_refresh();
                    }
                }),
            },
        );
        self.outline.set_child(Some(&widget));
    }

    fn trigger_ai_usage_refresh(self: &Rc<Self>) {
        if self.ai_refreshing.get() > 0 {
            return;
        }
        let mut launched = 0_usize;
        for provider in Provider::ALL {
            let Some(cmd) = refresh_command(provider) else {
                continue;
            };
            let limits = Limits {
                timeout: Duration::from_secs(25),
                max_output: 256 * 1024,
            };
            let Ok(job) = Job::spawn(cmd, limits) else {
                continue;
            };
            launched += 1;
            let app_weak = Rc::downgrade(self);
            let handle = JobHandle::start(job, move |res| {
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                if let Ok(finished) = res
                    && finished.status.success()
                {
                    let text = String::from_utf8_lossy(&finished.stdout);
                    if let Some(parsed) = parse_omarchy_usage_json(provider, &text) {
                        let mut list = app.ai_usage.borrow_mut();
                        if let Some(slot) = list.iter_mut().find(|p| p.provider == provider) {
                            *slot = parsed;
                        } else {
                            list.push(parsed);
                        }
                    }
                }
                let rem = app.ai_refreshing.get().saturating_sub(1);
                app.ai_refreshing.set(rem);
                app.refresh_visible_surface();
            });
            self.active_jobs.borrow_mut().push(handle);
        }
        self.ai_refreshing.set(launched);
        self.refresh_visible_surface();
    }

    fn open_now_playing(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        let target = self.panel_rect_for(ActivePage::NowPlaying, false);
        self.mount_now_playing_widget();
        self.page.set(ActivePage::NowPlaying);
        self.sync_now_playing_ticker();
        self.morph_to_page(ActivePage::NowPlaying, was_closed, target, |_| {});
    }

    fn mount_now_playing_widget(self: &Rc<Self>) {
        let app_back = Rc::downgrade(self);
        let app_prev = Rc::downgrade(self);
        let app_pp = Rc::downgrade(self);
        let app_next = Rc::downgrade(self);
        let view = build_now_playing_view(
            self.mpris.borrow().as_ref(),
            self.finish.get(),
            self.surface.get(),
            NowPlayingCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_prev: Rc::new(move || {
                    if let Some(app) = app_prev.upgrade()
                        && let Some(d) = app.dbus.borrow().as_ref()
                    {
                        d.mpris_command("Previous");
                    }
                }),
                on_play_pause: Rc::new(move || {
                    if let Some(app) = app_pp.upgrade()
                        && let Some(d) = app.dbus.borrow().as_ref()
                    {
                        d.mpris_command("PlayPause");
                    }
                }),
                on_next: Rc::new(move || {
                    if let Some(app) = app_next.upgrade()
                        && let Some(d) = app.dbus.borrow().as_ref()
                    {
                        d.mpris_command("Next");
                    }
                }),
            },
        );
        self.outline.set_child(Some(&view.root));
        *self.now_playing_view.borrow_mut() = Some(view);
    }

    fn sync_now_playing_ticker(self: &Rc<Self>) {
        let is_playing = self
            .mpris
            .borrow()
            .as_ref()
            .is_some_and(|m| m.player.status == PlaybackStatus::Playing);
        if self.page.get() == ActivePage::NowPlaying && is_playing {
            let app_weak = Rc::downgrade(self);
            self.visible_ticker.start(Duration::from_secs(1), move || {
                if let Some(app) = app_weak.upgrade()
                    && app.page.get() == ActivePage::NowPlaying
                    && let (Some(view), Some(mpris)) = (
                        app.now_playing_view.borrow().as_ref(),
                        app.mpris.borrow().as_ref(),
                    )
                {
                    view.update_progress(mpris);
                }
            });
        } else if self.page.get() == ActivePage::NowPlaying {
            self.visible_ticker.stop();
        }
    }

    fn open_timer_alarm(self: &Rc<Self>, tab: TimerAlarmTab, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        let target = self.panel_rect_for(ActivePage::TimerAlarm(tab), false);
        self.mount_timer_alarm_widget(tab);
        self.page.set(ActivePage::TimerAlarm(tab));
        self.sync_timer_ticker();
        self.morph_to_page(ActivePage::TimerAlarm(tab), was_closed, target, |_| {});
    }

    fn mount_timer_alarm_widget(self: &Rc<Self>, tab: TimerAlarmTab) {
        let app_back = Rc::downgrade(self);
        let app_tab = Rc::downgrade(self);
        let app_start = Rc::downgrade(self);
        let app_tog = Rc::downgrade(self);
        let app_add1 = Rc::downgrade(self);
        let app_rst = Rc::downgrade(self);
        let app_stop = Rc::downgrade(self);
        let app_add_a = Rc::downgrade(self);
        let app_tog_a = Rc::downgrade(self);
        let app_del_a = Rc::downgrade(self);
        let app_snz = Rc::downgrade(self);
        let app_dis = Rc::downgrade(self);

        let view = {
            let mut st = self.timer_alarm.borrow_mut();
            let tnow = st.timer_now(&SystemAlarmClock);
            let ringing = st.alarms.ringing();
            build_timer_alarm_view(
                tab,
                &st.timer,
                tnow,
                st.alarms.list(),
                ringing.as_ref(),
                self.finish.get(),
                self.surface.get(),
                TimerAlarmCallbacks {
                    on_back: Rc::new(move || {
                        if let Some(app) = app_back.upgrade() {
                            app.step_esc();
                        }
                    }),
                    on_select_tab: Rc::new(move |next_tab| {
                        if let Some(app) = app_tab.upgrade() {
                            app.page.set(ActivePage::TimerAlarm(next_tab));
                            app.mount_timer_alarm_widget(next_tab);
                            app.sync_timer_ticker();
                        }
                    }),
                    on_start_timer: Rc::new(move |spec| {
                        if let Some(app) = app_start.upgrade() {
                            app.timer_alarm
                                .borrow_mut()
                                .start_timer(spec, &SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Timer);
                            app.sync_timer_ticker();
                        }
                    }),
                    on_toggle_timer: Rc::new(move || {
                        if let Some(app) = app_tog.upgrade() {
                            app.timer_alarm.borrow_mut().toggle_timer(&SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Timer);
                            app.sync_timer_ticker();
                        }
                    }),
                    on_add_minute: Rc::new(move || {
                        if let Some(app) = app_add1.upgrade() {
                            app.timer_alarm.borrow_mut().add_minute(&SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Timer);
                            app.sync_timer_ticker();
                        }
                    }),
                    on_reset_timer: Rc::new(move || {
                        if let Some(app) = app_rst.upgrade() {
                            app.timer_alarm.borrow_mut().reset_timer(&SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Timer);
                            app.sync_timer_ticker();
                        }
                    }),
                    on_stop_timer: Rc::new(move || {
                        if let Some(app) = app_stop.upgrade() {
                            app.timer_alarm.borrow_mut().stop_timer();
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Timer);
                            app.sync_timer_ticker();
                        }
                    }),
                    on_add_alarm: Rc::new(move |spec| {
                        if let Some(app) = app_add_a.upgrade() {
                            let _ = app
                                .timer_alarm
                                .borrow_mut()
                                .add_alarm(spec, &SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Alarms);
                        }
                    }),
                    on_toggle_alarm: Rc::new(move |id, enabled| {
                        if let Some(app) = app_tog_a.upgrade() {
                            app.timer_alarm.borrow_mut().set_alarm_enabled(
                                id,
                                enabled,
                                &SystemAlarmClock,
                            );
                            app.rearm_timer_alarm_deadline();
                        }
                    }),
                    on_delete_alarm: Rc::new(move |id| {
                        if let Some(app) = app_del_a.upgrade() {
                            app.timer_alarm.borrow_mut().delete_alarm(id);
                            app.rearm_timer_alarm_deadline();
                            app.mount_timer_alarm_widget(TimerAlarmTab::Alarms);
                        }
                    }),
                    on_snooze_alarm: Rc::new(move || {
                        if let Some(app) = app_snz.upgrade() {
                            app.timer_alarm.borrow_mut().snooze_alarm(&SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.refresh_visible_surface();
                        }
                    }),
                    on_dismiss_alarm: Rc::new(move || {
                        if let Some(app) = app_dis.upgrade() {
                            app.timer_alarm
                                .borrow_mut()
                                .dismiss_alarm(&SystemAlarmClock);
                            app.rearm_timer_alarm_deadline();
                            app.refresh_visible_surface();
                        }
                    }),
                },
            )
        };
        self.outline.set_child(Some(&view.root));
        *self.timer_alarm_view.borrow_mut() = Some(view);
    }

    fn sync_timer_ticker(self: &Rc<Self>) {
        let running = self.timer_alarm.borrow().is_timer_running();
        if matches!(
            self.page.get(),
            ActivePage::TimerAlarm(TimerAlarmTab::Timer)
        ) && running
        {
            let app_weak = Rc::downgrade(self);
            self.visible_ticker.start(Duration::from_secs(1), move || {
                if let Some(app) = app_weak.upgrade()
                    && app.page.get() == ActivePage::TimerAlarm(TimerAlarmTab::Timer)
                    && let Some(view) = app.timer_alarm_view.borrow().as_ref()
                {
                    let mut st = app.timer_alarm.borrow_mut();
                    let now = st.timer_now(&SystemAlarmClock);
                    view.update_countdown(&st.timer, now);
                }
            });
        } else if matches!(self.page.get(), ActivePage::TimerAlarm(_)) {
            self.visible_ticker.stop();
        }
    }

    fn rearm_timer_alarm_deadline(self: &Rc<Self>) {
        let delay = self
            .timer_alarm
            .borrow_mut()
            .next_deadline_delay(&SystemAlarmClock);
        let app_weak = Rc::downgrade(self);
        self.timer_alarm_timer.arm(delay, move || {
            if let Some(app) = app_weak.upgrade() {
                app.advance_timer_alarm();
            }
        });
    }

    fn advance_timer_alarm(self: &Rc<Self>) {
        let ev = self.timer_alarm.borrow_mut().advance(&SystemAlarmClock);
        if let Some(label) = ev.timer_finished_label {
            self.apply_push(PushEvent::Alert {
                id: format!("timer-{}", unix_now()),
                source: "timer".to_owned(),
                title: label.clone(),
                detail: Some("Countdown complete".to_owned()),
                target_url: None,
                tone: Tone::Warning,
                ttl_secs: None,
            });
            notify_omarchy_osd(&label);
        }
        if let Some(title) = ev.alarm_rang_title {
            self.apply_push(PushEvent::Alert {
                id: format!("alarm-{}", unix_now()),
                source: "alarm".to_owned(),
                title: title.clone(),
                detail: Some("Open Alarms to snooze or dismiss".to_owned()),
                target_url: None,
                tone: Tone::Warning,
                ttl_secs: None,
            });
            notify_omarchy_osd(&title);
        }
        self.rearm_timer_alarm_deadline();
        self.refresh_visible_surface();
    }

    fn open_system(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        let target = self.panel_rect_for(ActivePage::System, false);
        if let Some(d) = self.dbus.borrow().as_ref() {
            d.start_hardware_watch();
        }
        let snap = sample_system_monitor(&mut self.sys_monitor.borrow_mut());
        *self.sys_snapshot.borrow_mut() = snap;
        self.mount_system_widget();
        self.page.set(ActivePage::System);

        // 1-second sampling ONLY while System page is visible (0 wakes when closed!).
        let app_weak = Rc::downgrade(self);
        self.visible_ticker.start(Duration::from_secs(1), move || {
            if let Some(app) = app_weak.upgrade()
                && app.page.get() == ActivePage::System
            {
                let next = sample_system_monitor(&mut app.sys_monitor.borrow_mut());
                if let (Some(view), Some(snap)) = (app.system_view.borrow().as_ref(), next.as_ref())
                {
                    view.update_snapshot(snap);
                }
                *app.sys_snapshot.borrow_mut() = next;
            }
        });
        self.morph_to_page(ActivePage::System, was_closed, target, |_| {});
    }

    fn mount_system_widget(self: &Rc<Self>) {
        let app_back = Rc::downgrade(self);
        let app_vol = Rc::downgrade(self);
        let app_br = Rc::downgrade(self);
        let app_pp = Rc::downgrade(self);
        let app_bt = Rc::downgrade(self);
        let app_ej = Rc::downgrade(self);
        let snap = self.sys_snapshot.borrow();
        let hw = self.hardware.borrow();
        let view = build_system_view(
            snap.as_ref(),
            &hw,
            self.finish.get(),
            self.surface.get(),
            SystemCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_volume: Rc::new(move |step| {
                    if let Some(app) = app_vol.upgrade() {
                        app.run_volume_step(step);
                    }
                }),
                on_brightness: Rc::new(move |step| {
                    if let Some(app) = app_br.upgrade() {
                        app.run_brightness_step(step);
                    }
                }),
                on_power_profile: Rc::new(move |profile| {
                    if let Some(app) = app_pp.upgrade() {
                        app.set_power_profile(&profile);
                    }
                }),
                on_bluetooth_toggle: Rc::new(move |path, connect| {
                    if let Some(app) = app_bt.upgrade()
                        && let Some(d) = app.dbus.borrow().as_ref()
                    {
                        d.set_bluetooth_connected(&path, connect);
                    }
                }),
                on_eject: Rc::new(move |mount| {
                    if let Some(app) = app_ej.upgrade()
                        && let Some(d) = app.dbus.borrow().as_ref()
                    {
                        d.eject_mount(&mount);
                    }
                }),
            },
        );
        self.outline.set_child(Some(&view.root));
        *self.system_view.borrow_mut() = Some(view);
    }

    fn open_day(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        self.clear_active_views();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        self.reload_calendar_entries();
        let target = self.panel_rect_for(ActivePage::Day, false);
        self.mount_day_widget();
        self.morph_to_page(ActivePage::Day, was_closed, target, |_| {});
    }

    fn mount_day_widget(self: &Rc<Self>) {
        let app_back = Rc::downgrade(self);
        let app_settings = Rc::downgrade(self);
        let clock = LocalClock::new(&detect_local_timezone_name(), false);
        let widget = build_day_widget(
            &self.calendar_entries.borrow(),
            unix_now(),
            &clock,
            self.finish.get(),
            self.surface.get(),
            DayCallbacks {
                on_back: Rc::new(move || {
                    if let Some(app) = app_back.upgrade() {
                        app.step_esc();
                    }
                }),
                on_open_settings: Rc::new(move || {
                    if let Some(app) = app_settings.upgrade() {
                        app.open_settings_window();
                    }
                }),
            },
        );
        self.outline.set_child(Some(&widget));
    }

    fn open_settings_window(self: &Rc<Self>) {
        if let Some(win) = self.settings_window.borrow().as_ref() {
            win.present();
            return;
        }
        let app_change = Rc::downgrade(self);
        let app_clear = Rc::downgrade(self);
        let win = create_settings_window(
            &self.gtk_app,
            self.settings.clone(),
            SettingsCallbacks {
                on_change: Rc::new(move |next| {
                    if let Some(app) = app_change.upgrade() {
                        app.apply_settings_live(next);
                    }
                }),
                on_clear_clipboard: Rc::new(move || {
                    if let Some(app) = app_clear.upgrade() {
                        app.clipboard_store.borrow_mut().clear_all();
                        app.refresh_visible_surface();
                    }
                }),
            },
        );
        let app_close = Rc::downgrade(self);
        win.connect_close_request(move |_| {
            if let Some(app) = app_close.upgrade() {
                app.settings_window.borrow_mut().take();
            }
            glib::Propagation::Proceed
        });
        *self.settings_window.borrow_mut() = Some(win.clone());
        win.present();
    }

    fn apply_settings_live(self: &Rc<Self>, next: AppSettings) {
        if let Some(path) = settings_path() {
            let _ = save_settings(&path, &next);
        }
        self.finish.set(next.finish);
        let next_surface = next.surface.resolve(self.probed_surface.get());
        self.surface.set(next_surface);
        self.window
            .set_preferred_monitor(next.preferred_monitor.clone());
        self.apply_layout_mode(&next);
        self.clipboard_store.borrow_mut().set_limits(
            next.clipboard_max_items,
            next.clipboard_retention_days,
            unix_now(),
        );
        self.reload_calendar_entries();
        self.rearm_day_watcher();
        self.refresh_visible_surface();
    }

    fn reload_calendar_entries(&self) {
        let paths = self.settings.borrow().day_ics_paths.clone();
        *self.day_fingerprint.borrow_mut() = ics_file_fingerprint(&paths);
        let loaded = load_calendar_entries(&paths, local_utc_offset(unix_now()));
        *self.calendar_entries.borrow_mut() = loaded;
    }

    fn run_volume_step(&self, step: Step) {
        if let Ok(mut cmd) = Tools::from_env().volume_command(step) {
            spawn_fire_and_forget(&mut cmd);
        }
    }

    fn run_brightness_step(&self, step: Step) {
        if let Ok(mut cmd) = Tools::from_env().brightness_command(step) {
            spawn_fire_and_forget(&mut cmd);
        }
    }

    fn set_power_profile(&self, profile: &str) {
        if let Some(d) = self.dbus.borrow().as_ref() {
            d.set_power_profile(profile);
        } else if let Some(bin) = islandcast_linux::which(
            OsStr::new("omarchy-powerprofiles-set"),
            std::env::var_os("PATH").as_deref(),
        ) {
            let mut cmd = Command::new(bin);
            cmd.args(["autodetect", profile]);
            spawn_fire_and_forget(&mut cmd);
        }
    }

    fn resize_launcher(self: &Rc<Self>, expanded: bool) {
        if self.page.get() != ActivePage::Launcher {
            return;
        }
        let mut nav = self.nav.borrow_mut();
        nav.set_expanded(expanded);
        drop(nav);
        let from = self.current_panel_rect.get();
        let target = self.panel_rect_for(ActivePage::Launcher, !expanded);
        if from == target {
            return;
        }
        self.current_panel_rect.set(target);
        self.apply_region_for_state(IslandState::Resizing, target, Some(from));
        let morph = if expanded { Morph::Grow } else { Morph::Shrink };
        let app_settled = Rc::downgrade(self);
        self.outline.start(
            Frame::panel(target),
            Some(Frame::panel(target)),
            morph,
            true,
            move || {
                if let Some(app) = app_settled.upgrade()
                    && app.page.get() == ActivePage::Launcher
                {
                    app.apply_region_for_state(IslandState::Open, target, None);
                }
            },
        );
    }

    fn close_panel(self: &Rc<Self>, reason: CloseReason) {
        if self.page.get() == ActivePage::Closed {
            return;
        }
        self.visible_ticker.stop();
        if self.page.get() == ActivePage::System {
            self.sys_monitor.borrow_mut().stop();
            if let Some(d) = self.dbus.borrow().as_ref() {
                d.stop_hardware_watch();
            }
        }
        self.nav.borrow_mut().close();
        self.drop_focus_grab();
        if !should_restore_focus(reason) {
            *self.captured_window.borrow_mut() = None;
        }
        let from = self.current_panel_rect.get();
        let pill_r = self.current_pill_rect();
        self.page.set(ActivePage::Closed);
        self.apply_region_for_state(IslandState::Shrinking, pill_r, Some(from));

        let app_settled = Rc::downgrade(self);
        self.outline
            .start(Frame::pill(pill_r), None, Morph::Shrink, true, move || {
                if let Some(app) = app_settled.upgrade()
                    && app.page.get() == ActivePage::Closed
                {
                    app.mount_collapsed_pill(true);
                    let paste_requested = app.pending_paste.replace(false);
                    let captured = app.captured_window.borrow_mut().take();
                    finish_close_restore_then_paste(
                        should_restore_focus(reason),
                        captured,
                        paste_requested,
                        restore_active_window,
                        trigger_universal_paste,
                    );
                }
            });
    }

    fn handle_launcher_outcome(self: &Rc<Self>, outcome: LauncherOutcome) {
        match outcome {
            LauncherOutcome::Stay => {}
            LauncherOutcome::ResizeExpanded(expanded) => self.resize_launcher(expanded),
            LauncherOutcome::ClosePanel => self.close_panel(CloseReason::User),
            LauncherOutcome::OpenView(view) => {
                let _ = self.open_ipc_view_internal(view, true);
            }
            LauncherOutcome::RunWindowCommand(wcmd) => {
                let captured = self.captured_window.borrow().clone();
                self.close_panel(CloseReason::User);
                if let Some(hypr) = hyprland_client() {
                    let _ = run_window_command_with(&hypr, captured.as_deref(), wcmd);
                }
            }
            LauncherOutcome::CaptureText => {
                self.close_panel(CloseReason::User);
                let tools = Tools::from_env();
                if let Some(mut cmd) = tools.omarchy_text_command("eng+pol") {
                    spawn_fire_and_forget(&mut cmd);
                }
            }
            LauncherOutcome::CaptureScreenshot => {
                self.close_panel(CloseReason::User);
                let tools = Tools::from_env();
                if let Some(mut cmd) =
                    tools.omarchy_screenshot_command(ScreenshotArea::Region, ShotOutput::Copy)
                {
                    spawn_fire_and_forget(&mut cmd);
                }
            }
            LauncherOutcome::PickColor => {
                self.close_panel(CloseReason::User);
                let mut cmd = Command::new("hyprpicker");
                cmd.arg("-a");
                spawn_fire_and_forget(&mut cmd);
            }
            LauncherOutcome::Volume(step) => {
                self.run_volume_step(step);
                self.close_panel(CloseReason::User);
            }
            LauncherOutcome::Brightness(step) => {
                self.run_brightness_step(step);
                self.close_panel(CloseReason::User);
            }
            LauncherOutcome::PowerProfile(profile) => {
                self.set_power_profile(&profile);
                self.close_panel(CloseReason::User);
            }
            LauncherOutcome::RunScript(path) => {
                self.close_panel(CloseReason::User);
                let mut cmd = Command::new(path);
                spawn_fire_and_forget(&mut cmd);
            }
            LauncherOutcome::CopyText(text) => {
                let _ = copy_bytes_with_self_marker(
                    &self.display,
                    "text/plain;charset=utf-8",
                    text.into_bytes(),
                );
                self.close_panel(CloseReason::User);
            }
            LauncherOutcome::QuitApp => self.gtk_app.quit(),
        }
    }

    fn step_esc(self: &Rc<Self>) {
        let step = self.nav.borrow_mut().esc();
        self.apply_esc(step);
    }

    fn apply_esc(self: &Rc<Self>, step: Esc) {
        let app_outcome = Rc::downgrade(self);
        let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |o| {
            if let Some(app) = app_outcome.upgrade() {
                app.handle_launcher_outcome(o);
            }
        });
        match step {
            Esc::Ignored => {}
            Esc::CloseMenu => {
                if let Some(l) = self.launcher_view.borrow().as_ref() {
                    l.close_menu(&on_outcome);
                }
            }
            Esc::ClearQuery => {
                if let Some(l) = self.launcher_view.borrow().as_ref() {
                    l.clear_query(&on_outcome);
                }
            }
            Esc::FoldList => {
                if let Some(l) = self.launcher_view.borrow().as_ref() {
                    l.fold_list(&on_outcome);
                }
                self.resize_launcher(false);
            }
            Esc::Back(Root::Overview) => self.open_overview(),
            Esc::Back(Root::Launcher) => self.open_launcher(None),
            Esc::ClosePanel => self.close_panel(CloseReason::User),
        }
    }

    fn apply_push(self: &Rc<Self>, event: PushEvent) {
        let now = self.monotonic_now();
        let changed = self.board.borrow_mut().apply(event, now);
        self.rearm_board_expiry();
        if changed {
            self.refresh_visible_surface();
        }
    }

    fn rearm_board_expiry(self: &Rc<Self>) {
        let now = self.monotonic_now();
        let delay = self
            .board
            .borrow()
            .next_expiry()
            .map(|exp| exp.saturating_sub(now));
        let app_weak = Rc::downgrade(self);
        self.expiry_timer.arm(delay, move || {
            if let Some(app) = app_weak.upgrade() {
                let expired = app.board.borrow_mut().expire(app.monotonic_now());
                app.rearm_board_expiry();
                if expired {
                    app.refresh_visible_surface();
                }
            }
        });
    }

    fn refresh_visible_surface(self: &Rc<Self>) {
        match self.page.get() {
            ActivePage::Closed => self.mount_collapsed_pill(false),
            ActivePage::Overview => {
                let widget = self.build_overview();
                self.outline.set_child(Some(&widget));
            }
            ActivePage::Waiting => self.mount_waiting_widget(),
            ActivePage::Clipboard => {
                if let Some(v) = self.clipboard_view.borrow().as_ref() {
                    v.render();
                }
            }
            ActivePage::Emoji => {
                if let Some(v) = self.emoji_view.borrow().as_ref() {
                    v.render();
                }
            }
            ActivePage::AiUsage => self.mount_ai_usage_widget(),
            ActivePage::NowPlaying => {
                self.mount_now_playing_widget();
                self.sync_now_playing_ticker();
            }
            ActivePage::TimerAlarm(tab) => {
                self.mount_timer_alarm_widget(tab);
                self.sync_timer_ticker();
            }
            ActivePage::System => self.mount_system_widget(),
            ActivePage::Day => self.mount_day_widget(),
            ActivePage::Launcher => {}
        }
    }

    fn handle_ipc(self: &Rc<Self>, req: Request) -> Result<Option<String>, String> {
        match req {
            Request::Push(event) => {
                self.apply_push(event);
                Ok(None)
            }
            Request::Control(Control::Close {}) => {
                self.close_panel(CloseReason::User);
                Ok(None)
            }
            Request::Control(Control::Open { view }) => self.open_ipc_view(view),
            Request::Control(Control::Toggle { view }) => {
                if view == IpcView::Settings {
                    let existing = self.settings_window.borrow_mut().take();
                    if let Some(win) = existing {
                        win.close();
                    } else {
                        self.open_settings_window();
                    }
                    return Ok(None);
                }
                let same = matches!(
                    (self.page.get(), view),
                    (ActivePage::Launcher, IpcView::Launcher)
                        | (ActivePage::Overview, IpcView::Overview)
                        | (ActivePage::Waiting, IpcView::Waiting)
                        | (ActivePage::Clipboard, IpcView::Clipboard)
                        | (ActivePage::Emoji, IpcView::Emoji)
                        | (ActivePage::AiUsage, IpcView::AiUsage)
                        | (ActivePage::NowPlaying, IpcView::NowPlaying)
                        | (ActivePage::TimerAlarm(TimerAlarmTab::Timer), IpcView::Timer)
                        | (
                            ActivePage::TimerAlarm(TimerAlarmTab::Alarms),
                            IpcView::Alarm
                        )
                        | (ActivePage::System, IpcView::System)
                        | (ActivePage::Day, IpcView::Day)
                );
                if same {
                    self.close_panel(CloseReason::User);
                    Ok(None)
                } else {
                    self.open_ipc_view(view)
                }
            }
            Request::Control(Control::Status {}) => Ok(Some(self.status_json())),
        }
    }

    fn open_ipc_view(self: &Rc<Self>, view: IpcView) -> Result<Option<String>, String> {
        self.open_ipc_view_internal(view, false)
    }

    fn open_ipc_view_internal(
        self: &Rc<Self>,
        view: IpcView,
        from_open_panel: bool,
    ) -> Result<Option<String>, String> {
        match view {
            IpcView::Launcher => self.open_launcher(None),
            IpcView::Overview => self.open_overview(),
            IpcView::Waiting => self.open_waiting(from_open_panel),
            IpcView::Clipboard => self.open_clipboard(from_open_panel),
            IpcView::Emoji => self.open_emoji(from_open_panel),
            IpcView::AiUsage => self.open_ai_usage(from_open_panel),
            IpcView::NowPlaying => self.open_now_playing(from_open_panel),
            IpcView::Timer => self.open_timer_alarm(TimerAlarmTab::Timer, from_open_panel),
            IpcView::Alarm => self.open_timer_alarm(TimerAlarmTab::Alarms, from_open_panel),
            IpcView::System => self.open_system(from_open_panel),
            IpcView::Day => self.open_day(from_open_panel),
            IpcView::Settings => {
                if self.page.get() != ActivePage::Closed {
                    self.close_panel(CloseReason::InternalWindow);
                }
                self.open_settings_window();
            }
        }
        Ok(None)
    }

    fn status_json(&self) -> String {
        let state = match self.state.get() {
            IslandState::Hidden => "hidden",
            IslandState::Bare => "bare",
            IslandState::Active(_) => "active",
            IslandState::Growing => "growing",
            IslandState::Open => "open",
            IslandState::Resizing => "resizing",
            IslandState::Shrinking => "shrinking",
        };
        let surface = match self.surface.get() {
            SurfaceMode::Glass => "glass",
            SurfaceMode::Solid => "solid",
        };
        let board = self.board.borrow();
        let settings = self.settings.borrow();
        let layout = match self.window.layout_mode() {
            LayoutMode::TopNotch { .. } => "top-notch",
            LayoutMode::Floating => "floating",
        };
        serde_json::json!({
            "state": state,
            "island_mode": settings.island_mode.slug(),
            "island_layout": layout,
            "shortcut_style": settings.shortcut_style.slug(),
            "shortcut_labels": if self.use_mac() { "mac" } else { "linux" },
            "view": self.page.get().slug(),
            "surface": surface,
            "finish": self.finish.get().slug(),
            "entries": board.len(),
            "alerts": board.alert_count(),
            "clipboard_items": self.clipboard_store.borrow().items().len(),
            "unexpected_resizes": self.window.unexpected_resizes(),
        })
        .to_string()
    }

    fn install_key_controller(self: &Rc<Self>) {
        let controller = gtk4::EventControllerKey::new();
        controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let app_weak = Rc::downgrade(self);
        controller.connect_key_pressed(move |_, keyval, _, state| {
            let Some(app) = app_weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let current_page = app.page.get();
            if current_page == ActivePage::Closed {
                return glib::Propagation::Proceed;
            }
            // Page-local navigation keys (Arrow/Tab/Space)
            match current_page {
                ActivePage::Launcher => {
                    let direct = match keyval {
                        gdk::Key::Down => Some(LauncherKey::Down),
                        gdk::Key::Up => Some(LauncherKey::Up),
                        gdk::Key::Tab => Some(LauncherKey::Tab),
                        _ => None,
                    };
                    if let Some(lkey) = direct
                        && let Some(launcher) = app.launcher_view.borrow().clone()
                    {
                        let app_cb = Rc::downgrade(&app);
                        let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |o| {
                            if let Some(a) = app_cb.upgrade() {
                                a.handle_launcher_outcome(o);
                            }
                        });
                        let outcome =
                            launcher.handle_key(lkey, LauncherModifiers::default(), &on_outcome);
                        app.handle_launcher_outcome(outcome);
                        return glib::Propagation::Stop;
                    }
                }
                ActivePage::Clipboard => {
                    if let Some(clip) = app.clipboard_view.borrow().clone() {
                        match keyval {
                            gdk::Key::Down => {
                                clip.move_selection(1);
                                return glib::Propagation::Stop;
                            }
                            gdk::Key::Up => {
                                clip.move_selection(-1);
                                return glib::Propagation::Stop;
                            }
                            _ => {}
                        }
                    }
                }
                ActivePage::Emoji => {
                    if let Some(emoji) = app.emoji_view.borrow().clone() {
                        let dir = match keyval {
                            gdk::Key::Down => Some(EmojiDirection::Down),
                            gdk::Key::Up => Some(EmojiDirection::Up),
                            gdk::Key::Right if emoji.entry.text().is_empty() => {
                                Some(EmojiDirection::Right)
                            }
                            gdk::Key::Left if emoji.entry.text().is_empty() => {
                                Some(EmojiDirection::Left)
                            }
                            _ => None,
                        };
                        if let Some(d) = dir {
                            emoji.move_dir(d);
                            return glib::Propagation::Stop;
                        }
                    }
                }
                ActivePage::NowPlaying if keyval == gdk::Key::space => {
                    if let Some(d) = app.dbus.borrow().as_ref() {
                        d.mpris_command("PlayPause");
                    }
                    return glib::Propagation::Stop;
                }
                _ => {}
            }

            let Some((panel_key, mods)) = gdk_to_panel_key(keyval, state) else {
                return glib::Propagation::Proceed;
            };
            if current_page == ActivePage::Launcher
                && let Some(launcher) = app.launcher_view.borrow().as_ref()
            {
                let mut nav = app.nav.borrow_mut();
                nav.set_query(!launcher.entry.text().is_empty());
                nav.set_expanded(!launcher.is_compact());
            }
            let action = {
                let mut nav = app.nav.borrow_mut();
                route_key(&mut nav, panel_key, mods)
            };
            match action {
                PanelAction::Ignored => glib::Propagation::Proceed,
                PanelAction::Esc(step) => {
                    app.apply_esc(step);
                    glib::Propagation::Stop
                }
                PanelAction::ClosePanel => {
                    app.close_panel(CloseReason::User);
                    glib::Propagation::Stop
                }
                PanelAction::OpenTile(tile) => {
                    app.open_tile(tile);
                    glib::Propagation::Stop
                }
                PanelAction::OpenLauncherWithChar(ch) => {
                    app.open_launcher(ch);
                    glib::Propagation::Stop
                }
                PanelAction::OpenSettings => {
                    let _ = app.open_ipc_view_internal(IpcView::Settings, true);
                    glib::Propagation::Stop
                }
                PanelAction::Refresh => {
                    if current_page == ActivePage::AiUsage {
                        app.trigger_ai_usage_refresh();
                    } else if current_page == ActivePage::Day {
                        app.reload_calendar_entries();
                        app.mount_day_widget();
                    }
                    glib::Propagation::Stop
                }
                PanelAction::ToggleLauncherActions => {
                    if let Some(launcher) = app.launcher_view.borrow().clone() {
                        let app_cb = Rc::downgrade(&app);
                        let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |o| {
                            if let Some(a) = app_cb.upgrade() {
                                a.handle_launcher_outcome(o);
                            }
                        });
                        launcher.toggle_actions(&on_outcome);
                        let is_open = app.nav.borrow().menu_open();
                        if is_open {
                            app.nav.borrow_mut().close_menu();
                        } else {
                            app.nav.borrow_mut().open_menu();
                        }
                    }
                    glib::Propagation::Stop
                }
                PanelAction::LauncherFavorite(digit) => {
                    if let Some(launcher) = app.launcher_view.borrow().clone() {
                        let app_cb = Rc::downgrade(&app);
                        let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |o| {
                            if let Some(a) = app_cb.upgrade() {
                                a.handle_launcher_outcome(o);
                            }
                        });
                        let outcome = launcher.handle_key(
                            LauncherKey::Character(digit),
                            LauncherModifiers {
                                command: true,
                                ..LauncherModifiers::default()
                            },
                            &on_outcome,
                        );
                        app.handle_launcher_outcome(outcome);
                    }
                    glib::Propagation::Stop
                }
                PanelAction::MoveDown
                | PanelAction::MoveUp
                | PanelAction::MoveRight
                | PanelAction::MoveLeft => {
                    match current_page {
                        ActivePage::Launcher => {
                            if let Some(launcher) = app.launcher_view.borrow().clone() {
                                let lkey = match action {
                                    PanelAction::MoveDown => LauncherKey::Down,
                                    PanelAction::MoveUp => LauncherKey::Up,
                                    PanelAction::MoveRight => LauncherKey::Right,
                                    PanelAction::MoveLeft => LauncherKey::Left,
                                    _ => unreachable!(),
                                };
                                let app_cb = Rc::downgrade(&app);
                                let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |o| {
                                    if let Some(a) = app_cb.upgrade() {
                                        a.handle_launcher_outcome(o);
                                    }
                                });
                                let outcome = launcher.handle_key(
                                    lkey,
                                    LauncherModifiers::default(),
                                    &on_outcome,
                                );
                                app.handle_launcher_outcome(outcome);
                            }
                        }
                        ActivePage::Clipboard => {
                            if let Some(clip) = app.clipboard_view.borrow().clone() {
                                match action {
                                    PanelAction::MoveDown => clip.move_selection(1),
                                    PanelAction::MoveUp => clip.move_selection(-1),
                                    _ => {}
                                }
                            }
                        }
                        ActivePage::Emoji => {
                            if let Some(emoji) = app.emoji_view.borrow().clone() {
                                let dir = match action {
                                    PanelAction::MoveDown => EmojiDirection::Down,
                                    PanelAction::MoveUp => EmojiDirection::Up,
                                    PanelAction::MoveRight => EmojiDirection::Right,
                                    PanelAction::MoveLeft => EmojiDirection::Left,
                                    _ => unreachable!(),
                                };
                                emoji.move_dir(dir);
                            }
                        }
                        _ => {}
                    }
                    glib::Propagation::Stop
                }
            }
        });
        self.window.window.add_controller(controller);
    }

    fn install_monitor_watcher(self: &Rc<Self>) {
        let app_weak = Rc::downgrade(self);
        self.window.connect_monitor_changes(move |has_monitor| {
            if let Some(app) = app_weak.upgrade() {
                if !has_monitor {
                    app.state.set(IslandState::Hidden);
                    return;
                }
                let settings = app.settings.borrow().clone();
                app.apply_layout_mode(&settings);
                if app.page.get() == ActivePage::Closed {
                    app.mount_collapsed_pill(true);
                }
            }
        });
    }

    fn install_ipc_watcher(self: &Rc<Self>, server: Server) {
        let app_weak = Rc::downgrade(self);
        let watcher = IpcWatcher::start(server, move |req| {
            app_weak
                .upgrade()
                .ok_or_else(|| "island shutting down".to_owned())?
                .handle_ipc(req)
        });
        *self._ipc.borrow_mut() = Some(watcher);
    }

    fn install_hyprland_watcher(self: &Rc<Self>) {
        let Some(sig) = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE") else {
            return;
        };
        let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
            return;
        };
        let Some(dir) = hyprland::instance_dir(Path::new(&runtime), &sig) else {
            return;
        };
        let Ok(events) = hyprland::Events::connect(&dir) else {
            return;
        };
        let app_weak = Rc::downgrade(self);
        let watcher = HyprlandWatcher::start(events, move |batch| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if batch.iter().any(|e| matches!(e, HyprEvent::ConfigReloaded)) {
                let probed = probe_surface_mode(false);
                app.probed_surface.set(probed);
                let next = app.settings.borrow().surface.resolve(probed);
                if next != app.surface.get() {
                    app.surface.set(next);
                    app.refresh_visible_surface();
                }
            }
        });
        *self._hypr.borrow_mut() = Some(watcher);
    }

    fn install_clipboard_watcher(self: &Rc<Self>) {
        let Ok(dc) = DataControlWatcher::connect() else {
            return;
        };
        let app_weak = Rc::downgrade(self);
        let watcher = ClipboardWatcher::start(dc, move |clips: Vec<Clip>| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let now = unix_now();
            let mut changed = false;
            {
                let mut store = app.clipboard_store.borrow_mut();
                for clip in clips {
                    changed |= store.push_clip(clip, now);
                }
            }
            if changed && matches!(app.page.get(), ActivePage::Clipboard | ActivePage::Overview) {
                app.refresh_visible_surface();
            }
        });
        *self._clipboard_watcher.borrow_mut() = Some(watcher);
    }

    fn install_launcher_watcher(self: &Rc<Self>) {
        let Ok(mut watch) = Watch::new() else {
            return;
        };
        for dir in launcher_watch_dirs() {
            let _ = watch.add(&dir);
        }
        let app_weak = Rc::downgrade(self);
        let watcher = DirWatcher::start(watch, move |_changed| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            *app.desktop_entries.borrow_mut() = scan_visible_desktop_entries();
            *app.script_commands.borrow_mut() = scan_script_commands();
        });
        *self._launcher_watcher.borrow_mut() = Some(watcher);
    }

    fn rearm_day_watcher(self: &Rc<Self>) {
        self.day_watcher.borrow_mut().take();
        let paths = self.settings.borrow().day_ics_paths.clone();
        if paths.is_empty() {
            return;
        }
        let Ok(mut watch) = Watch::new() else {
            return;
        };
        let mut added = 0_usize;
        for raw in &paths {
            let p = Path::new(raw);
            let dir = if p.is_dir() {
                p
            } else if let Some(parent) = p.parent() {
                parent
            } else {
                continue;
            };
            if watch.add(dir).is_ok() {
                added += 1;
            }
        }
        if added == 0 {
            return;
        }
        let app_weak = Rc::downgrade(self);
        let watcher = DirWatcher::start(watch, move |_changed| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let paths = app.settings.borrow().day_ics_paths.clone();
            let next_fp = ics_file_fingerprint(&paths);
            if next_fp == *app.day_fingerprint.borrow() {
                return;
            }
            *app.day_fingerprint.borrow_mut() = next_fp;
            let loaded = load_calendar_entries(&paths, local_utc_offset(unix_now()));
            *app.calendar_entries.borrow_mut() = loaded;
            if app.page.get() == ActivePage::Day {
                app.mount_day_widget();
            }
        });
        *self.day_watcher.borrow_mut() = Some(watcher);
    }

    fn install_dbus(self: &Rc<Self>) {
        let app_mpris = Rc::downgrade(self);
        let app_hw = Rc::downgrade(self);
        let app_sleep = Rc::downgrade(self);
        let host = DbusHost::start(DbusCallbacks {
            on_mpris: Rc::new(move |state| {
                if let Some(app) = app_mpris.upgrade() {
                    *app.mpris.borrow_mut() = state;
                    if matches!(
                        app.page.get(),
                        ActivePage::Closed | ActivePage::Overview | ActivePage::NowPlaying
                    ) {
                        app.refresh_visible_surface();
                    }
                }
            }),
            on_hardware: Rc::new(move |snap| {
                if let Some(app) = app_hw.upgrade() {
                    *app.hardware.borrow_mut() = snap;
                    if app.page.get() == ActivePage::System {
                        app.mount_system_widget();
                    }
                }
            }),
            on_resume_from_sleep: Rc::new(move || {
                if let Some(app) = app_sleep.upgrade() {
                    app.advance_timer_alarm();
                }
            }),
        });
        *self.dbus.borrow_mut() = Some(host);
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn guard_pill_tick_delay(raw: Option<Duration>) -> Option<Duration> {
    raw.filter(|d| !d.is_zero())
}

fn finish_close_restore_then_paste<R, P>(
    should_restore: bool,
    captured_window: Option<String>,
    paste_requested: bool,
    restore: R,
    paste: P,
) where
    R: FnOnce(&str),
    P: FnOnce(),
{
    if should_restore && let Some(addr) = captured_window.as_deref() {
        restore(addr);
    }
    if paste_requested {
        paste();
    }
}

fn trigger_universal_paste() {
    let hypr = hyprland_client();
    if let Ok(Some(mut cmd)) = Tools::from_env().universal_paste(hypr.as_ref()) {
        spawn_fire_and_forget(&mut cmd);
    }
}

fn spawn_fire_and_forget(cmd: &mut Command) {
    if let Ok(child) = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        glib::child_watch_add_local(glib::Pid(child.id() as i32), |_, _| {});
    }
}

fn notify_omarchy_osd(message: &str) {
    let path = std::env::var_os("PATH");
    if let Some(bin) = islandcast_linux::which(OsStr::new("omarchy-osd"), path.as_deref()) {
        let mut cmd = Command::new(bin);
        cmd.args(["-i", "media", "-m", message, "-d", "2500"]);
        if std::env::var_os("OMARCHY_PATH").is_none() && Path::new("/usr/share/omarchy").is_dir() {
            cmd.env("OMARCHY_PATH", "/usr/share/omarchy");
        }
        spawn_fire_and_forget(&mut cmd);
    }
}

pub fn check_nav_view(view: NavView) -> bool {
    view != NavView::Closed
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{finish_close_restore_then_paste, guard_pill_tick_delay};

    #[test]
    fn universal_paste_runs_strictly_after_focus_restore() {
        let order = std::cell::RefCell::new(Vec::new());
        finish_close_restore_then_paste(
            true,
            Some("0x1234".to_owned()),
            true,
            |addr| {
                assert_eq!(addr, "0x1234");
                order.borrow_mut().push("restore");
            },
            || order.borrow_mut().push("paste"),
        );
        assert_eq!(*order.borrow(), vec!["restore", "paste"]);
    }

    #[test]
    fn pill_tick_guard_drops_zero_duration_to_prevent_spin() {
        assert_eq!(guard_pill_tick_delay(None), None);
        assert_eq!(guard_pill_tick_delay(Some(Duration::ZERO)), None);
        assert_eq!(
            guard_pill_tick_delay(Some(Duration::from_millis(500))),
            Some(Duration::from_millis(500))
        );
    }
}
