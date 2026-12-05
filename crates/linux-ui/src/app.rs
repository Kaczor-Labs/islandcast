use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::prelude::*;
use islandcast_core::ipc::{Board, PushEvent};
use islandcast_core::island::activity::Role;
use islandcast_core::island::spring::Morph;
use islandcast_core::island::{Appearance, Esc, Nav, Root, View as NavView};
use islandcast_core::launcher::palette::Key as LauncherKey;
use islandcast_core::launcher::shortcut::Modifiers as LauncherModifiers;
use islandcast_linux::hyprland::{self, Event as HyprEvent};
use islandcast_linux::ipc::{Control, Request, Server, View as IpcView};

use crate::island::focus::{
    CloseReason, PanelAction, capture_active_window, gdk_to_panel_key, restore_active_window,
    route_key, should_restore_focus,
};
use crate::island::focus_grab::{FocusGrab, FocusGrabManager};
use crate::island::morph::{Frame, IslandOutline};
use crate::island::region::{
    IslandState, PANEL_MAX_H, PANEL_MAX_W, RectInt, centered_rect, input_region, keyboard_exclusive,
};
use crate::island::surface::{SurfaceMode, probe_surface_mode};
use crate::island::window::IslandWindow;
use crate::launcher_model::scan_visible_desktop_entries;
use crate::pages::launcher::{COMPACT_HEIGHT, LauncherOutcome, LauncherView};
use crate::pages::overview::build_overview_widget;
use crate::pages::pill::{PillCallbacks, build_pill_widget, pill_rect};
use crate::pages::waiting::{WaitingCallbacks, build_waiting_widget};
use crate::sources::glib_sources::{ExpiryTimer, HyprlandWatcher, IpcWatcher};
use crate::style::{Finish, install_styles};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePage {
    Closed,
    Overview,
    Launcher,
    Waiting,
}

impl ActivePage {
    fn slug(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Overview => "overview",
            Self::Launcher => "launcher",
            Self::Waiting => "waiting",
        }
    }
}

pub struct IslandApp {
    gtk_app: gtk4::Application,
    window: IslandWindow,
    outline: IslandOutline,
    grab_manager: Option<FocusGrabManager>,
    active_grab: Rc<RefCell<Option<FocusGrab>>>,
    nav: RefCell<Nav>,
    state: Cell<IslandState>,
    page: Cell<ActivePage>,
    surface: Cell<SurfaceMode>,
    finish: Cell<Finish>,
    board: RefCell<Board>,
    started_at: Instant,
    expiry_timer: ExpiryTimer,
    captured_window: RefCell<Option<String>>,
    current_panel_rect: Cell<RectInt>,
    launcher_view: RefCell<Option<Rc<LauncherView>>>,
    _ipc: RefCell<Option<IpcWatcher>>,
    _hypr: RefCell<Option<HyprlandWatcher>>,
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
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_cursor_blink(false);
        }

        let appearance = Appearance::linux_default();
        let surface = probe_surface_mode(false);
        let window = IslandWindow::new(gtk_app, appearance, is_cairo);
        let outline = IslandOutline::new();
        window.window.set_child(Some(&outline));

        let grab_manager = FocusGrabManager::from_display(&display);
        let initial_pill = pill_rect(appearance, window.layout_mode(), None);

        let app = Rc::new(Self {
            gtk_app: gtk_app.clone(),
            window,
            outline,
            grab_manager,
            active_grab: Rc::new(RefCell::new(None)),
            nav: RefCell::new(Nav::default()),
            state: Cell::new(IslandState::Bare),
            page: Cell::new(ActivePage::Closed),
            surface: Cell::new(surface),
            finish: Cell::new(Finish::Graphite),
            board: RefCell::new(Board::default()),
            started_at: Instant::now(),
            expiry_timer: ExpiryTimer::default(),
            captured_window: RefCell::new(None),
            current_panel_rect: Cell::new(initial_pill),
            launcher_view: RefCell::new(None),
            _ipc: RefCell::new(None),
            _hypr: RefCell::new(None),
        });

        app.install_key_controller();
        app.install_monitor_watcher();
        app.install_ipc_watcher(ipc_server);
        app.install_hyprland_watcher();

        app.mount_collapsed_pill(false);
        app.window.window.present();
        Ok(app)
    }

    fn monotonic_now(&self) -> Duration {
        self.started_at.elapsed()
    }

    fn current_pill_rect(&self) -> RectInt {
        let board = self.board.borrow();
        let badge = board.badge();
        pill_rect(
            self.window.appearance(),
            self.window.layout_mode(),
            badge.as_ref(),
        )
    }

    fn panel_rect_for(&self, page: ActivePage, launcher_compact: bool) -> RectInt {
        let mode = self.window.layout_mode();
        match page {
            ActivePage::Closed => self.current_pill_rect(),
            ActivePage::Launcher if launcher_compact => {
                centered_rect(PANEL_MAX_W, COMPACT_HEIGHT, mode)
            }
            ActivePage::Overview | ActivePage::Launcher | ActivePage::Waiting => {
                centered_rect(PANEL_MAX_W, PANEL_MAX_H, mode)
            }
        }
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
        // Drop any open page subtree so no text entry or timer stays alive at idle.
        self.launcher_view.borrow_mut().take();
        let badge = self.board.borrow().badge();
        let pill_r = pill_rect(
            self.window.appearance(),
            self.window.layout_mode(),
            badge.as_ref(),
        );
        let state = if badge.is_some() {
            IslandState::Active(Role::Push)
        } else {
            IslandState::Bare
        };

        let callbacks = if badge.is_some() {
            let app_open = Rc::downgrade(self);
            let app_quit = Rc::downgrade(self);
            Some(PillCallbacks {
                on_open_waiting: Rc::new(move || {
                    if let Some(app) = app_open.upgrade() {
                        app.open_waiting(false);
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

        let widget = build_pill_widget(
            badge.as_ref(),
            self.finish.get(),
            self.surface.get(),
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
        let was_closed = self.page.get() == ActivePage::Closed;
        if was_closed {
            *self.captured_window.borrow_mut() = capture_active_window();
            self.arm_focus_grab();
        }
        was_closed
    }

    fn open_overview(self: &Rc<Self>) {
        let was_closed = self.begin_open_if_closed();
        self.launcher_view.borrow_mut().take();
        self.nav.borrow_mut().open_overview();
        let target = self.panel_rect_for(ActivePage::Overview, false);
        let from = self.current_panel_rect.get();

        let app_tile = Rc::downgrade(self);
        let widget = build_overview_widget(
            &self.board.borrow(),
            self.finish.get(),
            self.surface.get(),
            Rc::new(move |tile| {
                if tile == 1
                    && let Some(app) = app_tile.upgrade()
                {
                    app.open_waiting(true);
                }
            }),
        );
        self.outline.set_child(Some(&widget));
        self.page.set(ActivePage::Overview);
        self.current_panel_rect.set(target);

        let edge_state = if was_closed {
            IslandState::Growing
        } else {
            IslandState::Resizing
        };
        self.apply_region_for_state(edge_state, target, Some(from));
        widget.grab_focus();

        let app_settled = Rc::downgrade(self);
        self.outline.start(
            Frame::panel(target),
            Some(Frame::panel(target)),
            Morph::Grow,
            true,
            move || {
                if let Some(app) = app_settled.upgrade()
                    && app.page.get() == ActivePage::Overview
                {
                    app.apply_region_for_state(IslandState::Open, target, None);
                }
            },
        );
    }

    fn open_launcher(self: &Rc<Self>, initial_char: Option<char>) {
        let was_closed = self.begin_open_if_closed();
        {
            let mut nav = self.nav.borrow_mut();
            nav.open_launcher();
            if initial_char.is_some() {
                nav.set_query(true);
            }
        }
        let entries = scan_visible_desktop_entries();
        let app_outcome = Rc::downgrade(self);
        let on_outcome: Rc<dyn Fn(LauncherOutcome)> = Rc::new(move |outcome| {
            if let Some(app) = app_outcome.upgrade() {
                app.handle_launcher_outcome(outcome);
            }
        });
        let launcher = LauncherView::new(
            entries,
            self.finish.get(),
            self.surface.get(),
            on_outcome.clone(),
        );
        if let Some(ch) = initial_char {
            launcher.set_query_text(&ch.to_string(), &on_outcome);
        }
        let compact = launcher.is_compact();
        let target = self.panel_rect_for(ActivePage::Launcher, compact);
        let from = self.current_panel_rect.get();

        self.outline.set_child(Some(&launcher.root));
        launcher.entry.grab_focus();
        *self.launcher_view.borrow_mut() = Some(launcher);
        self.page.set(ActivePage::Launcher);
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
                    && app.page.get() == ActivePage::Launcher
                {
                    app.apply_region_for_state(IslandState::Open, target, None);
                    if let Some(l) = app.launcher_view.borrow().as_ref() {
                        l.entry.grab_focus();
                    }
                }
            },
        );
    }

    fn open_waiting(self: &Rc<Self>, from_open_panel: bool) {
        let was_closed = self.begin_open_if_closed();
        if !from_open_panel && was_closed {
            self.nav.borrow_mut().close();
        }
        self.nav.borrow_mut().open_page();
        self.launcher_view.borrow_mut().take();
        let target = self.panel_rect_for(ActivePage::Waiting, false);
        let from = self.current_panel_rect.get();

        self.mount_waiting_widget();
        self.page.set(ActivePage::Waiting);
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
                    && app.page.get() == ActivePage::Waiting
                {
                    app.apply_region_for_state(IslandState::Open, target, None);
                }
            },
        );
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
                    if should_restore_focus(reason)
                        && let Some(addr) = app.captured_window.borrow_mut().take()
                    {
                        restore_active_window(&addr);
                    }
                }
            });
    }

    fn handle_launcher_outcome(self: &Rc<Self>, outcome: LauncherOutcome) {
        match outcome {
            LauncherOutcome::Stay => {}
            LauncherOutcome::ResizeExpanded(expanded) => self.resize_launcher(expanded),
            LauncherOutcome::ClosePanel => self.close_panel(CloseReason::User),
            LauncherOutcome::OpenWaiting => self.open_waiting(true),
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
                let app_tile = Rc::downgrade(self);
                let widget = build_overview_widget(
                    &self.board.borrow(),
                    self.finish.get(),
                    self.surface.get(),
                    Rc::new(move |tile| {
                        if tile == 1
                            && let Some(app) = app_tile.upgrade()
                        {
                            app.open_waiting(true);
                        }
                    }),
                );
                self.outline.set_child(Some(&widget));
            }
            ActivePage::Waiting => self.mount_waiting_widget(),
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
                let same = matches!(
                    (self.page.get(), view),
                    (ActivePage::Launcher, IpcView::Launcher)
                        | (ActivePage::Overview, IpcView::Overview)
                        | (ActivePage::Waiting, IpcView::Waiting)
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
        match view {
            IpcView::Launcher => {
                self.open_launcher(None);
                Ok(None)
            }
            IpcView::Overview => {
                self.open_overview();
                Ok(None)
            }
            IpcView::Waiting => {
                self.open_waiting(false);
                Ok(None)
            }
            other => Err(format!("view {other:?} is not available in this build")),
        }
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
        serde_json::json!({
            "state": state,
            "view": self.page.get().slug(),
            "surface": surface,
            "finish": self.finish.get().slug(),
            "entries": board.len(),
            "alerts": board.alert_count(),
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
            if app.page.get() == ActivePage::Closed {
                return glib::Propagation::Proceed;
            }
            // Arrow/Tab keys inside the Launcher go straight to the core Palette.
            if app.page.get() == ActivePage::Launcher {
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

            let Some((panel_key, mods)) = gdk_to_panel_key(keyval, state) else {
                return glib::Propagation::Proceed;
            };
            // Sync nav query/menu state from Launcher before routing Esc.
            if app.page.get() == ActivePage::Launcher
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
                PanelAction::OpenTile(1) => {
                    app.open_waiting(true);
                    glib::Propagation::Stop
                }
                PanelAction::OpenTile(_) => glib::Propagation::Stop,
                PanelAction::OpenLauncherWithChar(ch) => {
                    app.open_launcher(ch);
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
                        let outcome =
                            launcher.handle_key(lkey, LauncherModifiers::default(), &on_outcome);
                        app.handle_launcher_outcome(outcome);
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
                } else if app.page.get() == ActivePage::Closed {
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
                let next = probe_surface_mode(false);
                if next != app.surface.get() {
                    app.surface.set(next);
                    app.refresh_visible_surface();
                }
            }
        });
        *self._hypr.borrow_mut() = Some(watcher);
    }
}

pub fn check_nav_view(view: NavView) -> bool {
    view != NavView::Closed
}
