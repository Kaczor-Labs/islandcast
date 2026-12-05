use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType, SelectionMode};
use islandcast_core::downloads_extras::inline::{Answer, Value};
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_core::launcher::palette::{Effect, Environment, Key, ListItem, Palette};
use islandcast_core::launcher::shortcut::Modifiers;
use islandcast_core::script_commands::ScriptCommand;
use islandcast_linux::desktop::DesktopEntry;
use islandcast_linux::hyprland::WindowCommand;
use islandcast_linux::ipc::View as IpcView;
use islandcast_linux::wayland_tools::Step;

use crate::island::surface::SurfaceMode;
use crate::launcher_model::{
    CMD_AI_USAGE, CMD_ALARM, CMD_BRIGHTNESS_DOWN, CMD_BRIGHTNESS_UP, CMD_CAPTURE_SCREENSHOT,
    CMD_CAPTURE_TEXT, CMD_CLIPBOARD, CMD_DAY, CMD_EMOJI, CMD_NOW_PLAYING, CMD_OMARCHY_MENU,
    CMD_PICK_COLOR, CMD_POWER_BALANCED, CMD_POWER_PERFORMANCE, CMD_POWER_SAVER, CMD_QUIT,
    CMD_SETTINGS, CMD_SYSTEM, CMD_TIMER, CMD_VOLUME_DOWN, CMD_VOLUME_MUTE, CMD_VOLUME_UP,
    CMD_WAITING, build_index_with_scripts, launch_spec_for_entry, omarchy_menu_launch,
    spawn_detached, window_command_for_id,
};
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

pub const COMPACT_HEIGHT: i32 = 56;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherOutcome {
    Stay,
    ResizeExpanded(bool),
    ClosePanel,
    OpenView(IpcView),
    RunWindowCommand(WindowCommand),
    CaptureText,
    CaptureScreenshot,
    PickColor,
    Volume(Step),
    Brightness(Step),
    PowerProfile(String),
    RunScript(PathBuf),
    CopyText(String),
    QuitApp,
}

pub struct LauncherView {
    pub root: gtk4::Box,
    pub entry: gtk4::Entry,
    top_sep: gtk4::Separator,
    list_scroll: gtk4::ScrolledWindow,
    list_box: gtk4::ListBox,
    actions_box: gtk4::Box,
    bottom_sep: gtk4::Separator,
    footer: gtk4::Box,
    primary_label: gtk4::Label,
    palette: Rc<RefCell<Palette>>,
    desktop_entries: Rc<RefCell<Vec<DesktopEntry>>>,
    scripts: Rc<RefCell<Vec<ScriptCommand>>>,
    surface: SurfaceMode,
    suppress_query_signal: Rc<RefCell<bool>>,
}

impl LauncherView {
    pub fn new(
        desktop_entries: Vec<DesktopEntry>,
        finish: Finish,
        surface: SurfaceMode,
        on_outcome: Rc<dyn Fn(LauncherOutcome)>,
    ) -> Rc<Self> {
        Self::with_scripts(desktop_entries, Vec::new(), finish, surface, on_outcome)
    }

    pub fn with_scripts(
        desktop_entries: Vec<DesktopEntry>,
        scripts: Vec<ScriptCommand>,
        finish: Finish,
        surface: SurfaceMode,
        on_outcome: Rc<dyn Fn(LauncherOutcome)>,
    ) -> Rc<Self> {
        let index = build_index_with_scripts(&desktop_entries, &scripts);
        let palette = Rc::new(RefCell::new(Palette::new(index)));
        let desktop_entries = Rc::new(RefCell::new(desktop_entries));
        let scripts = Rc::new(RefCell::new(scripts));

        let root = gtk4::Box::new(Orientation::Vertical, 0);
        root.add_css_class("island");
        root.add_css_class("launcher");
        root.set_hexpand(true);
        root.set_vexpand(true);
        apply_surface_classes(&root, finish, surface, false);

        // Single consistent 16px horizontal rail across search bar, results, and footer.
        let search_bar = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        search_bar.set_margin_start(style_tokens::SPACE_4);
        search_bar.set_margin_end(style_tokens::SPACE_4);
        search_bar.set_margin_top(style_tokens::SPACE_2);
        search_bar.set_margin_bottom(style_tokens::SPACE_2);
        search_bar.set_valign(Align::Center);

        let search_icon = gtk4::Image::from_icon_name("system-search-symbolic");
        search_icon.add_css_class("icon-size-lg");
        search_icon.add_css_class("text-muted");
        search_icon.set_valign(Align::Center);
        search_bar.append(&search_icon);

        let entry = gtk4::Entry::new();
        entry.add_css_class("ic-search");
        entry.add_css_class("text-md");
        entry.set_placeholder_text(Some("Search apps, commands, or calculate…"));
        entry.set_hexpand(true);
        entry.set_valign(Align::Center);
        search_bar.append(&entry);
        root.append(&search_bar);

        let top_sep = gtk4::Separator::new(Orientation::Horizontal);
        top_sep.set_visible(false);
        root.append(&top_sep);

        let list_box = gtk4::ListBox::new();
        list_box.set_selection_mode(SelectionMode::None);
        list_box.add_css_class("ic-launcher-list");
        list_box.set_hexpand(true);
        list_box.set_margin_start(style_tokens::SPACE_2);
        list_box.set_margin_end(style_tokens::SPACE_2);
        list_box.set_margin_top(style_tokens::SPACE_1);
        list_box.set_margin_bottom(style_tokens::SPACE_1);

        let list_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&list_box)
            .build();
        list_scroll.set_visible(false);
        root.append(&list_scroll);

        let actions_box = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
        actions_box.add_css_class("bento-tile");
        actions_box.set_margin_start(style_tokens::SPACE_3);
        actions_box.set_margin_end(style_tokens::SPACE_3);
        actions_box.set_margin_bottom(style_tokens::SPACE_2);
        actions_box.set_visible(false);
        root.append(&actions_box);

        let bottom_sep = gtk4::Separator::new(Orientation::Horizontal);
        bottom_sep.set_visible(false);
        root.append(&bottom_sep);

        let footer = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        footer.set_margin_start(style_tokens::SPACE_4);
        footer.set_margin_end(style_tokens::SPACE_4);
        footer.set_margin_top(style_tokens::SPACE_2);
        footer.set_margin_bottom(style_tokens::SPACE_2);
        footer.set_valign(Align::Center);
        footer.set_visible(false);

        let primary_label = gtk4::Label::new(Some("Open Application"));
        primary_label.set_hexpand(true);
        primary_label.set_halign(Align::Start);
        primary_label.set_valign(Align::Center);
        primary_label.add_css_class("text-xs");
        primary_label.add_css_class("text-secondary");

        let ret_cap = gtk4::Label::new(Some("Return"));
        ret_cap.add_css_class("keycap");
        ret_cap.add_css_class("mono");
        ret_cap.add_css_class("text-xs");
        ret_cap.add_css_class("text-secondary");
        ret_cap.set_valign(Align::Center);

        let act_hint = gtk4::Label::new(Some("Actions"));
        act_hint.add_css_class("text-xs");
        act_hint.add_css_class("text-secondary");
        act_hint.set_valign(Align::Center);
        act_hint.set_margin_start(style_tokens::SPACE_2);

        let act_cap = gtk4::Label::new(Some("Ctrl+K"));
        act_cap.add_css_class("keycap");
        act_cap.add_css_class("mono");
        act_cap.add_css_class("text-xs");
        act_cap.add_css_class("text-secondary");
        act_cap.set_valign(Align::Center);

        footer.append(&primary_label);
        footer.append(&ret_cap);
        footer.append(&act_hint);
        footer.append(&act_cap);
        root.append(&footer);

        let view = Rc::new(Self {
            root,
            entry,
            top_sep,
            list_scroll,
            list_box,
            actions_box,
            bottom_sep,
            footer,
            primary_label,
            palette,
            desktop_entries,
            scripts,
            surface,
            suppress_query_signal: Rc::new(RefCell::new(false)),
        });

        let view_changed = Rc::downgrade(&view);
        let outcome_changed = on_outcome.clone();
        view.entry.connect_changed(move |ent| {
            let Some(view_changed) = view_changed.upgrade() else {
                return;
            };
            if *view_changed.suppress_query_signal.borrow() {
                return;
            }
            let text = ent.text().to_string();
            let was_compact = view_changed.palette.borrow().is_compact();
            view_changed.palette.borrow_mut().set_query(&text);
            let now_compact = view_changed.palette.borrow().is_compact();
            view_changed.render(&outcome_changed);
            if was_compact != now_compact {
                outcome_changed(LauncherOutcome::ResizeExpanded(!now_compact));
            }
        });

        let view_activate = Rc::downgrade(&view);
        let outcome_activate = on_outcome.clone();
        view.entry.connect_activate(move |_| {
            if let Some(view_activate) = view_activate.upgrade() {
                let outcome = view_activate.activate_selection();
                outcome_activate(outcome);
            }
        });

        view.render(&on_outcome);
        view
    }

    pub fn is_compact(&self) -> bool {
        self.palette.borrow().is_compact()
    }

    pub fn set_query_text(self: &Rc<Self>, text: &str, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        *self.suppress_query_signal.borrow_mut() = true;
        self.entry.set_text(text);
        self.entry.set_position(-1);
        *self.suppress_query_signal.borrow_mut() = false;
        self.palette.borrow_mut().set_query(text);
        self.render(on_outcome);
    }

    pub fn clear_query(self: &Rc<Self>, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        self.set_query_text("", on_outcome);
    }

    pub fn fold_list(self: &Rc<Self>, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        self.palette.borrow_mut().opened();
        self.render(on_outcome);
    }

    pub fn close_menu(self: &Rc<Self>, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        self.palette.borrow_mut().close_menu();
        self.render(on_outcome);
    }

    pub fn toggle_actions(self: &Rc<Self>, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        let running = HashSet::new();
        let env = current_env(&running);
        self.palette.borrow_mut().toggle_actions(env);
        self.render(on_outcome);
    }

    pub fn handle_key(
        self: &Rc<Self>,
        key: Key,
        modifiers: Modifiers,
        on_outcome: &Rc<dyn Fn(LauncherOutcome)>,
    ) -> LauncherOutcome {
        let running = HashSet::new();
        let env = current_env(&running);
        let was_compact = self.palette.borrow().is_compact();
        let handled = self.palette.borrow_mut().key(key, modifiers, env);
        let now_compact = self.palette.borrow().is_compact();
        let outcome = self.perform_effects(handled.effects);
        self.render(on_outcome);
        if outcome != LauncherOutcome::Stay {
            outcome
        } else if was_compact != now_compact {
            LauncherOutcome::ResizeExpanded(!now_compact)
        } else {
            LauncherOutcome::Stay
        }
    }

    pub fn activate_selection(&self) -> LauncherOutcome {
        let running = HashSet::new();
        let env = current_env(&running);
        let effects = self.palette.borrow_mut().activate_selection(env);
        self.perform_effects(effects)
    }

    pub fn click_row(&self, row: usize) -> LauncherOutcome {
        let running = HashSet::new();
        let env = current_env(&running);
        let effects = self.palette.borrow_mut().click_row(row, env);
        self.perform_effects(effects)
    }

    fn perform_effects(&self, effects: Vec<Effect>) -> LauncherOutcome {
        let mut outcome = LauncherOutcome::Stay;
        let path = std::env::var_os("PATH");
        for effect in effects {
            match effect {
                Effect::Launch(id) => {
                    if let Some(entry) = self
                        .desktop_entries
                        .borrow()
                        .iter()
                        .find(|entry| entry.id == id)
                        && let Some(spec) = launch_spec_for_entry(entry, path.as_deref())
                        && let Err(err) = spawn_detached(&spec)
                    {
                        eprintln!("islandcast-ui: failed to launch {id}: {err}");
                    }
                    outcome = LauncherOutcome::ClosePanel;
                }
                Effect::RunCommand(cmd) => match cmd.as_str() {
                    CMD_OMARCHY_MENU => {
                        if let Err(err) = spawn_detached(&omarchy_menu_launch()) {
                            eprintln!("islandcast-ui: failed to spawn omarchy-menu: {err}");
                        }
                        outcome = LauncherOutcome::ClosePanel;
                    }
                    CMD_WAITING => outcome = LauncherOutcome::OpenView(IpcView::Waiting),
                    CMD_CLIPBOARD => outcome = LauncherOutcome::OpenView(IpcView::Clipboard),
                    CMD_EMOJI => outcome = LauncherOutcome::OpenView(IpcView::Emoji),
                    CMD_AI_USAGE => outcome = LauncherOutcome::OpenView(IpcView::AiUsage),
                    CMD_NOW_PLAYING => outcome = LauncherOutcome::OpenView(IpcView::NowPlaying),
                    CMD_TIMER => outcome = LauncherOutcome::OpenView(IpcView::Timer),
                    CMD_ALARM => outcome = LauncherOutcome::OpenView(IpcView::Alarm),
                    CMD_SYSTEM => outcome = LauncherOutcome::OpenView(IpcView::System),
                    CMD_DAY => outcome = LauncherOutcome::OpenView(IpcView::Day),
                    CMD_SETTINGS => outcome = LauncherOutcome::OpenView(IpcView::Settings),
                    CMD_CAPTURE_TEXT => outcome = LauncherOutcome::CaptureText,
                    CMD_CAPTURE_SCREENSHOT => outcome = LauncherOutcome::CaptureScreenshot,
                    CMD_PICK_COLOR => outcome = LauncherOutcome::PickColor,
                    CMD_VOLUME_UP => outcome = LauncherOutcome::Volume(Step::Raise),
                    CMD_VOLUME_DOWN => outcome = LauncherOutcome::Volume(Step::Lower),
                    CMD_VOLUME_MUTE => outcome = LauncherOutcome::Volume(Step::MuteToggle),
                    CMD_BRIGHTNESS_UP => outcome = LauncherOutcome::Brightness(Step::Raise),
                    CMD_BRIGHTNESS_DOWN => outcome = LauncherOutcome::Brightness(Step::Lower),
                    CMD_POWER_SAVER => {
                        outcome = LauncherOutcome::PowerProfile("power-saver".to_owned());
                    }
                    CMD_POWER_BALANCED => {
                        outcome = LauncherOutcome::PowerProfile("balanced".to_owned());
                    }
                    CMD_POWER_PERFORMANCE => {
                        outcome = LauncherOutcome::PowerProfile("performance".to_owned());
                    }
                    CMD_QUIT => outcome = LauncherOutcome::QuitApp,
                    other => {
                        if let Some(wcmd) = window_command_for_id(other) {
                            outcome = LauncherOutcome::RunWindowCommand(wcmd);
                        } else if let Some(script) =
                            self.scripts.borrow().iter().find(|s| s.entry_id() == other)
                        {
                            outcome = LauncherOutcome::RunScript(script.path.clone());
                        } else {
                            outcome = LauncherOutcome::ClosePanel;
                        }
                    }
                },
                Effect::Copy(text) => {
                    outcome = LauncherOutcome::CopyText(text);
                }
                Effect::Hide | Effect::HideAndPopToRoot => {
                    outcome = LauncherOutcome::ClosePanel;
                }
                Effect::QuitIslandcast => {
                    outcome = LauncherOutcome::QuitApp;
                }
                _ => {}
            }
        }
        outcome
    }

    pub fn render(self: &Rc<Self>, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }
        while let Some(child) = self.actions_box.first_child() {
            self.actions_box.remove(&child);
        }

        let palette = self.palette.borrow();
        let compact = palette.is_compact();
        self.top_sep.set_visible(!compact);
        self.list_scroll.set_visible(!compact);
        self.bottom_sep.set_visible(!compact);
        self.footer.set_visible(!compact);
        if compact {
            self.actions_box.set_visible(false);
            return;
        }

        let running = HashSet::new();
        let env = current_env(&running);
        let screen = palette.screen(env);
        let selected = palette.selection(&screen);
        self.primary_label
            .set_text(screen.primary_action_title(&palette.index, selected));

        let row_surface_class = match self.surface {
            SurfaceMode::Glass => "glass-row",
            SurfaceMode::Solid => "solid-row",
        };

        for item in screen.list().iter().take(48) {
            match *item {
                ListItem::Header { title, .. } => {
                    let lbl = gtk4::Label::new(Some(title));
                    lbl.set_halign(Align::Start);
                    lbl.add_css_class("text-xs");
                    lbl.add_css_class("fw-semibold");
                    lbl.add_css_class("text-secondary");
                    lbl.set_margin_top(style_tokens::SPACE_2);
                    lbl.set_margin_bottom(style_tokens::SPACE_1);
                    lbl.set_margin_start(style_tokens::SPACE_2);
                    let row_widget = gtk4::ListBoxRow::new();
                    row_widget.set_activatable(false);
                    row_widget.set_selectable(false);
                    row_widget.set_child(Some(&lbl));
                    self.list_box.append(&row_widget);
                }
                ListItem::Card { row } => {
                    if let Some(answer) = screen.answer() {
                        let text = match answer {
                            Answer::Calculator(calc) => match &calc.value {
                                Value::Answer { display, .. } => format!("= {display}"),
                                Value::Error(err) => err.clone(),
                            },
                            Answer::Swatch(swatch) => swatch.primary(),
                        };
                        let box_row =
                            gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
                        box_row.add_css_class("launcher-row");
                        box_row.add_css_class(row_surface_class);
                        if row == selected {
                            box_row.add_css_class("cursor");
                        }
                        let icon = gtk4::Image::from_icon_name("accessories-calculator-symbolic");
                        icon.add_css_class("icon-size-lg");
                        icon.add_css_class("text-secondary");
                        icon.set_valign(Align::Center);
                        box_row.append(&icon);

                        let lbl = gtk4::Label::new(Some(&text));
                        lbl.add_css_class("text-xl");
                        lbl.add_css_class("fw-semibold");
                        lbl.add_css_class("text-strong");
                        lbl.add_css_class("numeric");
                        lbl.set_valign(Align::Center);
                        box_row.append(&lbl);

                        let row_widget = gtk4::ListBoxRow::new();
                        row_widget.set_child(Some(&box_row));
                        self.list_box.append(&row_widget);
                    }
                }
                ListItem::Entry { row, entry, slot } => {
                    let item_entry = &palette.index.entries()[entry];
                    let box_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
                    box_row.add_css_class("launcher-row");
                    box_row.add_css_class(row_surface_class);
                    if row == selected {
                        box_row.add_css_class("cursor");
                    }

                    let icon = gtk4::Image::from_icon_name(row_icon_name(item_entry));
                    icon.add_css_class("icon-size-lg");
                    icon.add_css_class("text-secondary");
                    icon.set_valign(Align::Center);
                    box_row.append(&icon);

                    let title = gtk4::Label::new(Some(&item_entry.name));
                    title.set_halign(Align::Start);
                    title.set_valign(Align::Center);
                    title.add_css_class("text-base");
                    title.add_css_class("fw-medium");
                    title.add_css_class("text-strong");
                    box_row.append(&title);

                    if let Some(sub) = &item_entry.subtitle {
                        let sub_lbl = gtk4::Label::new(Some(sub));
                        sub_lbl.set_hexpand(true);
                        sub_lbl.set_halign(Align::Start);
                        sub_lbl.set_valign(Align::Center);
                        sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        sub_lbl.add_css_class("text-sm");
                        sub_lbl.add_css_class("text-secondary");
                        box_row.append(&sub_lbl);
                    } else {
                        title.set_hexpand(true);
                    }

                    let kind = gtk4::Label::new(Some(item_entry.kind_label()));
                    kind.add_css_class("text-xs");
                    kind.add_css_class("text-secondary");
                    kind.set_valign(Align::Center);
                    box_row.append(&kind);

                    if let Some(digit) = slot {
                        let cap = gtk4::Label::new(Some(&format!("Ctrl+{digit}")));
                        cap.add_css_class("keycap");
                        cap.add_css_class("mono");
                        cap.add_css_class("text-xs");
                        cap.set_valign(Align::Center);
                        box_row.append(&cap);
                    }

                    let click = gtk4::GestureClick::new();
                    click.set_button(1);
                    let view_click = Rc::downgrade(self);
                    let outcome_click = on_outcome.clone();
                    click.connect_released(move |_, _, _, _| {
                        if let Some(view) = view_click.upgrade() {
                            let outcome = view.click_row(row);
                            if outcome != LauncherOutcome::Stay {
                                outcome_click(outcome);
                            }
                        }
                    });
                    box_row.add_controller(click);

                    let row_widget = gtk4::ListBoxRow::new();
                    row_widget.set_child(Some(&box_row));
                    self.list_box.append(&row_widget);
                }
                ListItem::File { .. } | ListItem::FileFallback { .. } => {}
            }
        }

        if let Some(menu) = palette.menu(env) {
            self.actions_box.set_visible(true);
            for (idx, item) in menu.content.items.iter().enumerate() {
                let row_lbl = gtk4::Label::new(Some(&item.title));
                row_lbl.set_halign(Align::Start);
                row_lbl.add_css_class("launcher-row");
                row_lbl.add_css_class(row_surface_class);
                if item.is_destructive {
                    row_lbl.add_css_class("destructive");
                }
                if idx == menu.selection {
                    row_lbl.add_css_class("cursor");
                    row_lbl.add_css_class("text-strong");
                }
                self.actions_box.append(&row_lbl);
            }
        } else {
            self.actions_box.set_visible(false);
        }
    }
}

fn row_icon_name(entry: &Entry) -> &'static str {
    match entry.id.as_str() {
        CMD_OMARCHY_MENU => "open-menu-symbolic",
        CMD_WAITING => "preferences-system-notifications-symbolic",
        CMD_CLIPBOARD => "edit-paste-symbolic",
        CMD_EMOJI => "face-smile-symbolic",
        CMD_AI_USAGE => "utilities-system-monitor-symbolic",
        CMD_NOW_PLAYING => "audio-x-generic-symbolic",
        CMD_TIMER | CMD_ALARM => "alarm-symbolic",
        CMD_SYSTEM => "computer-symbolic",
        CMD_DAY => "x-office-calendar-symbolic",
        CMD_SETTINGS => "emblem-system-symbolic",
        CMD_CAPTURE_TEXT | CMD_CAPTURE_SCREENSHOT => "camera-photo-symbolic",
        CMD_PICK_COLOR => "color-select-symbolic",
        CMD_VOLUME_UP | CMD_VOLUME_DOWN | CMD_VOLUME_MUTE => "audio-volume-high-symbolic",
        CMD_BRIGHTNESS_UP | CMD_BRIGHTNESS_DOWN => "display-brightness-symbolic",
        CMD_POWER_SAVER | CMD_POWER_BALANCED | CMD_POWER_PERFORMANCE => "battery-good-symbolic",
        CMD_QUIT => "application-exit-symbolic",
        _ => match entry.kind {
            Kind::Application => "application-x-executable-symbolic",
            Kind::SystemAction => "system-run-symbolic",
            Kind::Command => "utilities-terminal-symbolic",
            Kind::WindowCommand => "view-grid-symbolic",
            Kind::Quicklink => "emblem-web-symbolic",
            Kind::Snippet => "document-edit-symbolic",
        },
    }
}

fn current_env<'a>(running: &'a HashSet<String>) -> Environment<'a> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    Environment {
        now,
        running,
        version: env!("CARGO_PKG_VERSION"),
    }
}
