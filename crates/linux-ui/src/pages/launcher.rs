use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType, SelectionMode, gdk};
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
    CMD_WAITING, IconSource, build_index_with_scripts, icon_search_dirs, launch_spec_for_entry,
    omarchy_menu_launch, resolve_desktop_icon, spawn_detached, window_command_for_id,
};
use crate::pages::{
    apply_surface_classes, format_return_keycap, make_keycap, make_keycap_chord,
    scroll_widget_into_view, shortcut_modifier,
};
use crate::style::Finish;
use crate::style_tokens;

pub const COMPACT_HEIGHT: i32 = 56;
const MAX_ROWS: usize = 200;
const APP_ICON_PX: i32 = 28;

#[derive(Clone)]
enum AppIcon {
    File(gtk4::IconPaintable),
    Theme(String),
}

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
    actions_scroll: gtk4::ScrolledWindow,
    actions_box: gtk4::Box,
    bottom_sep: gtk4::Separator,
    footer: gtk4::Box,
    primary_label: gtk4::Label,
    settings_button: gtk4::Button,
    actions_cap: gtk4::Box,
    palette: Rc<RefCell<Palette>>,
    desktop_entries: Rc<RefCell<Vec<DesktopEntry>>>,
    scripts: Rc<RefCell<Vec<ScriptCommand>>>,
    surface: SurfaceMode,
    suppress_query_signal: Rc<RefCell<bool>>,
    rendered_rows: RefCell<Vec<(usize, gtk4::ListBoxRow, gtk4::Box)>>,
    last_rendered_query: RefCell<Option<String>>,
    use_mac: Cell<bool>,
    icon_names: HashMap<String, Option<String>>,
    icon_dirs: Vec<PathBuf>,
    icon_cache: RefCell<HashMap<String, Option<AppIcon>>>,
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
        let icon_names = desktop_entries
            .iter()
            .map(|e| (e.id.clone(), e.icon.clone()))
            .collect();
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
        search_icon.add_css_class("text-secondary");
        search_icon.set_valign(Align::Center);
        search_bar.append(&search_icon);

        let entry = gtk4::Entry::new();
        entry.add_css_class("ic-search");
        entry.add_css_class("text-2xl");
        entry.add_css_class("fw-regular");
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
        list_scroll.set_margin_top(style_tokens::SPACE_1);
        list_scroll.set_margin_bottom(style_tokens::SPACE_2);
        list_scroll.set_visible(false);
        root.append(&list_scroll);

        let actions_box = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
        actions_box.add_css_class("bento-tile");
        let actions_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(200)
            .child(&actions_box)
            .build();
        actions_scroll.set_margin_start(style_tokens::SPACE_3);
        actions_scroll.set_margin_end(style_tokens::SPACE_3);
        actions_scroll.set_margin_bottom(style_tokens::SPACE_2);
        actions_scroll.set_visible(false);
        root.append(&actions_scroll);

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

        let settings_button = gtk4::Button::with_label("Settings");
        settings_button.add_css_class("ic-ghost");
        settings_button.add_css_class("text-xs");
        settings_button.set_valign(Align::Center);
        let outcome_settings = on_outcome.clone();
        settings_button.connect_clicked(move |_| {
            outcome_settings(LauncherOutcome::OpenView(IpcView::Settings))
        });

        let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);

        let primary_label = gtk4::Label::new(Some("Open Application"));
        primary_label.set_valign(Align::Center);
        primary_label.add_css_class("text-xs");
        primary_label.add_css_class("text-secondary");

        let ret_cap = make_keycap(format_return_keycap());

        let act_hint = gtk4::Label::new(Some("Actions"));
        act_hint.add_css_class("text-xs");
        act_hint.add_css_class("text-secondary");
        act_hint.set_valign(Align::Center);
        act_hint.set_margin_start(style_tokens::SPACE_2);

        let actions_cap = gtk4::Box::new(Orientation::Horizontal, 0);
        actions_cap.set_valign(Align::Center);

        footer.append(&settings_button);
        footer.append(&spacer);
        footer.append(&primary_label);
        footer.append(&ret_cap);
        footer.append(&act_hint);
        footer.append(&actions_cap);
        root.append(&footer);

        let view = Rc::new(Self {
            root,
            entry,
            top_sep,
            list_scroll,
            list_box,
            actions_scroll,
            actions_box,
            bottom_sep,
            footer,
            primary_label,
            settings_button,
            actions_cap,
            palette,
            desktop_entries,
            scripts,
            surface,
            suppress_query_signal: Rc::new(RefCell::new(false)),
            rendered_rows: RefCell::new(Vec::new()),
            last_rendered_query: RefCell::new(None),
            use_mac: Cell::new(false),
            icon_names,
            icon_dirs: icon_search_dirs(),
            icon_cache: RefCell::new(HashMap::new()),
        });
        view.apply_shortcut_labels();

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

    /// Switches keycaps between `⌘` and `Ctrl` labels.
    pub fn set_use_mac(self: &Rc<Self>, use_mac: bool, on_outcome: &Rc<dyn Fn(LauncherOutcome)>) {
        if self.use_mac.replace(use_mac) != use_mac {
            self.apply_shortcut_labels();
            self.render(on_outcome);
        }
    }

    fn apply_shortcut_labels(&self) {
        let modifier = shortcut_modifier(self.use_mac.get());
        while let Some(child) = self.actions_cap.first_child() {
            self.actions_cap.remove(&child);
        }
        self.actions_cap
            .append(&make_keycap_chord(Some(modifier), "K"));
        let sep = if self.use_mac.get() { "" } else { "+" };
        self.settings_button
            .set_tooltip_text(Some(&format!("Open Settings ({modifier}{sep},)")));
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
        let menu_before = self.palette.borrow().is_menu_open();
        let handled = self.palette.borrow_mut().key(key, modifiers, env);
        let now_compact = self.palette.borrow().is_compact();
        let menu_after = self.palette.borrow().is_menu_open();
        let outcome = self.perform_effects(handled.effects);
        let moves_cursor = matches!(key, Key::Up | Key::Down)
            && !menu_before
            && !menu_after
            && !now_compact
            && was_compact == now_compact
            && outcome == LauncherOutcome::Stay;
        if moves_cursor && !self.rendered_rows.borrow().is_empty() {
            self.update_selection_in_place();
        } else {
            self.render(on_outcome);
        }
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

    /// Moves the `.cursor` class to the selected row and scrolls it into view without a rebuild.
    fn update_selection_in_place(&self) {
        let palette = self.palette.borrow();
        let running = HashSet::new();
        let env = current_env(&running);
        let screen = palette.screen(env);
        let selected = palette.selection(&screen);
        self.primary_label
            .set_text(screen.primary_action_title(&palette.index, selected));
        drop(palette);
        let rows = self.rendered_rows.borrow();
        for (row, _, box_row) in rows.iter() {
            if *row == selected {
                box_row.add_css_class("cursor");
            } else {
                box_row.remove_css_class("cursor");
            }
        }
        if let Some((_, row_widget, _)) = rows.iter().find(|(row, _, _)| *row == selected) {
            scroll_widget_into_view(&self.list_scroll, &self.list_box, row_widget);
        }
    }

    fn app_icon(&self, id: &str) -> Option<AppIcon> {
        if let Some(hit) = self.icon_cache.borrow().get(id) {
            return hit.clone();
        }
        let theme = gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
        let pick = |source: Option<IconSource>| match source? {
            IconSource::File(path) => Some(AppIcon::File(gtk4::IconPaintable::for_file(
                &gio::File::for_path(path),
                APP_ICON_PX,
                2,
            ))),
            IconSource::ThemeName(name) => theme
                .as_ref()
                .is_some_and(|t| t.has_icon(&name))
                .then_some(AppIcon::Theme(name)),
        };
        let declared = self.icon_names.get(id).cloned().flatten();
        let icon = pick(resolve_desktop_icon(
            declared.as_deref(),
            id,
            &self.icon_dirs,
        ))
        .or_else(|| pick(resolve_desktop_icon(None, id, &self.icon_dirs)));
        self.icon_cache
            .borrow_mut()
            .insert(id.to_owned(), icon.clone());
        icon
    }

    fn row_icon(&self, entry: &Entry) -> gtk4::Widget {
        let app = (entry.kind == Kind::Application)
            .then(|| self.app_icon(&entry.id))
            .flatten();
        let image = match app {
            Some(AppIcon::File(paintable)) => gtk4::Image::from_paintable(Some(&paintable)),
            Some(AppIcon::Theme(name)) => gtk4::Image::from_icon_name(&name),
            None => return icon_tile(row_icon_name(entry)),
        };
        image.set_pixel_size(APP_ICON_PX);
        image.set_valign(Align::Center);
        image.upcast()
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
        self.rendered_rows.borrow_mut().clear();

        let palette = self.palette.borrow();
        let compact = palette.is_compact();
        self.top_sep.set_visible(!compact);
        self.list_scroll.set_visible(!compact);
        self.bottom_sep.set_visible(!compact);
        self.footer.set_visible(!compact);
        if compact {
            self.actions_scroll.set_visible(false);
            return;
        }

        let query = self.entry.text().to_string();
        let query_changed = self.last_rendered_query.borrow().as_deref() != Some(query.as_str());
        *self.last_rendered_query.borrow_mut() = Some(query);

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
        let modifier = shortcut_modifier(self.use_mac.get());
        let mut rendered = Vec::new();

        for item in screen.list().iter().take(MAX_ROWS) {
            match *item {
                ListItem::Header { title, .. } => {
                    let lbl = gtk4::Label::new(Some(title));
                    lbl.set_halign(Align::Start);
                    lbl.add_css_class("text-sm");
                    lbl.add_css_class("fw-medium");
                    lbl.add_css_class("text-muted");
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
                            gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_3);
                        box_row.add_css_class("launcher-row");
                        box_row.add_css_class(row_surface_class);
                        if row == selected {
                            box_row.add_css_class("cursor");
                        }
                        box_row.append(&icon_tile("accessories-calculator-symbolic"));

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
                        rendered.push((row, row_widget, box_row));
                    }
                }
                ListItem::Entry { row, entry, slot } => {
                    let item_entry = &palette.index.entries()[entry];
                    let box_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_3);
                    box_row.add_css_class("launcher-row");
                    box_row.add_css_class(row_surface_class);
                    if row == selected {
                        box_row.add_css_class("cursor");
                    }

                    box_row.append(&self.row_icon(item_entry));

                    let title = gtk4::Label::new(Some(&item_entry.name));
                    title.set_halign(Align::Start);
                    title.set_valign(Align::Center);
                    title.add_css_class("text-base");
                    title.add_css_class("fw-regular");
                    title.add_css_class("text-strong");
                    box_row.append(&title);

                    if let Some(sub) = &item_entry.subtitle {
                        let sub_lbl = gtk4::Label::new(Some(sub));
                        sub_lbl.set_hexpand(true);
                        sub_lbl.set_halign(Align::Start);
                        sub_lbl.set_valign(Align::Center);
                        sub_lbl.set_margin_start(style_tokens::SPACE_1);
                        sub_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                        sub_lbl.add_css_class("text-base");
                        sub_lbl.add_css_class("text-muted");
                        box_row.append(&sub_lbl);
                    } else {
                        title.set_hexpand(true);
                    }

                    let kind = gtk4::Label::new(Some(item_entry.kind_label()));
                    kind.add_css_class("text-sm");
                    kind.add_css_class("text-muted");
                    kind.set_valign(Align::Center);
                    box_row.append(&kind);

                    if let Some(digit) = slot {
                        box_row.append(&make_keycap_chord(Some(modifier), &digit.to_string()));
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
                    rendered.push((row, row_widget, box_row));
                }
                ListItem::File { .. } | ListItem::FileFallback { .. } => {}
            }
        }

        let adj = self.list_scroll.vadjustment();
        if query_changed {
            adj.set_value(0.0);
        } else if let Some((_, row_widget, _)) =
            rendered.iter().find(|(row, _, _)| *row == selected)
        {
            scroll_widget_into_view(&self.list_scroll, &self.list_box, row_widget);
        }
        *self.rendered_rows.borrow_mut() = rendered;

        let Some(menu) = palette.menu(env) else {
            self.actions_scroll.set_visible(false);
            return;
        };
        self.actions_scroll.set_visible(true);
        let mut cursor_row = None;
        for (idx, item) in menu.content.items.iter().enumerate() {
            let row_lbl = gtk4::Label::new(Some(&item.title));
            row_lbl.set_halign(Align::Fill);
            row_lbl.set_xalign(0.0);
            row_lbl.add_css_class("launcher-row");
            row_lbl.add_css_class(row_surface_class);
            if item.is_destructive {
                row_lbl.add_css_class("destructive");
            }
            if idx == menu.selection {
                row_lbl.add_css_class("cursor");
                row_lbl.add_css_class("text-strong");
                cursor_row = Some(row_lbl.clone());
            }
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            let view_click = Rc::downgrade(self);
            let outcome_click = on_outcome.clone();
            click.connect_released(move |_, _, _, _| {
                if let Some(view) = view_click.upgrade() {
                    let outcome = view.activate_menu_item(idx);
                    view.render(&outcome_click);
                    if outcome != LauncherOutcome::Stay {
                        outcome_click(outcome);
                    }
                }
            });
            row_lbl.add_controller(click);
            self.actions_box.append(&row_lbl);
        }
        if let Some(row) = cursor_row {
            scroll_widget_into_view(&self.actions_scroll, &self.actions_box, &row);
        }
    }

    fn activate_menu_item(&self, row: usize) -> LauncherOutcome {
        let running = HashSet::new();
        let env = current_env(&running);
        let effects = self.palette.borrow_mut().activate_menu_item(row, env);
        self.perform_effects(effects)
    }
}

fn icon_tile(icon_name: &str) -> gtk4::Widget {
    let tile = gtk4::Box::new(Orientation::Horizontal, 0);
    tile.add_css_class("launcher-icon-tile");
    tile.set_size_request(APP_ICON_PX, APP_ICON_PX);
    // Explicit, so the centred icon's hexpand does not spread the tile across the row.
    tile.set_hexpand(false);
    tile.set_halign(Align::Center);
    tile.set_valign(Align::Center);
    let icon = gtk4::Image::from_icon_name(icon_name);
    icon.add_css_class("icon-size-lg");
    icon.add_css_class("text-secondary");
    icon.set_hexpand(true);
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    tile.append(&icon);
    tile.upcast()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::test_support::{host, pump_until};

    fn app(i: usize) -> DesktopEntry {
        DesktopEntry {
            id: format!("app{i:02}.desktop"),
            file: PathBuf::from(format!("/usr/share/applications/app{i:02}.desktop")),
            name: format!("App {i:02}"),
            generic_name: None,
            comment: None,
            keywords: Vec::new(),
            exec: "true".into(),
            icon: None,
            no_display: false,
            only_show_in: Vec::new(),
            not_show_in: Vec::new(),
            try_exec: None,
            terminal: false,
            path: None,
        }
    }

    fn cursor_row(list: &gtk4::ListBox) -> Option<gtk4::Widget> {
        let mut child = list.first_child();
        while let Some(row) = child {
            if row
                .first_child()
                .is_some_and(|inner| inner.has_css_class("cursor"))
            {
                return Some(row);
            }
            child = row.next_sibling();
        }
        None
    }

    fn cursor_visible(view: &LauncherView) -> bool {
        let adj = view.list_scroll.vadjustment();
        let Some(bounds) =
            cursor_row(&view.list_box).and_then(|row| row.compute_bounds(&view.list_box))
        else {
            return false;
        };
        let top = f64::from(bounds.y());
        let bottom = top + f64::from(bounds.height());
        top >= adj.value() - 0.5 && bottom <= adj.value() + adj.page_size() + 0.5
    }

    #[gtk4::test]
    fn arrow_keys_scroll_the_cursor_row_into_view() {
        let noop: Rc<dyn Fn(LauncherOutcome)> = Rc::new(|_| {});
        let view = LauncherView::new(
            (0..40).map(app).collect(),
            Finish::Graphite,
            SurfaceMode::Solid,
            noop.clone(),
        );
        view.set_query_text("app", &noop);
        let win = host(&view.root, 750, 320);
        let adj = view.list_scroll.vadjustment();
        assert!(pump_until(|| adj.page_size() > 0.0));
        for _ in 0..15 {
            view.handle_key(Key::Down, Modifiers::default(), &noop);
        }
        assert!(
            pump_until(|| adj.value() > 0.0),
            "Down x15 left the list at the top"
        );
        assert!(
            pump_until(|| cursor_visible(&view)),
            "cursor row off screen"
        );
        let scrolled = adj.value();
        for _ in 0..15 {
            view.handle_key(Key::Up, Modifiers::default(), &noop);
        }
        assert!(pump_until(|| adj.value() < scrolled));
        assert!(
            pump_until(|| cursor_visible(&view)),
            "cursor row off screen"
        );
        win.destroy();
    }
}
