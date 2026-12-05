use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_linux::omarchy::{self, Omarchy};

use crate::settings_store::{AppSettings, Finish, IslandMode, RendererChoice, SurfacePreference};
use crate::style::apply_finish_class;
use crate::style_tokens;

pub const SETTINGS_WIDTH: i32 = 900;
pub const SETTINGS_HEIGHT: i32 = 700;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Appearance,
    Display,
    Clipboard,
    Day,
    Shortcuts,
}

impl SettingsSection {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Appearance,
        Self::Display,
        Self::Clipboard,
        Self::Day,
        Self::Shortcuts,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Display => "Display",
            Self::Clipboard => "Clipboard",
            Self::Day => "Day",
            Self::Shortcuts => "Shortcuts",
        }
    }
}

pub struct SettingsCallbacks {
    pub on_change: Rc<dyn Fn(AppSettings)>,
    pub on_clear_clipboard: Rc<dyn Fn()>,
}

pub fn build_settings_content(
    settings: Rc<RefCell<AppSettings>>,
    monitors: Vec<String>,
    omarchy_state: Omarchy,
    initial_section: SettingsSection,
    callbacks: SettingsCallbacks,
) -> gtk4::Box {
    let root = gtk4::Box::new(Orientation::Horizontal, 0);
    root.add_css_class("canvas");
    root.set_hexpand(true);
    root.set_vexpand(true);
    apply_finish_class(&root, settings.borrow().finish);

    let active_section = Rc::new(Cell::new(initial_section));

    // Left sidebar
    let sidebar = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
    sidebar.set_size_request(210, -1);
    sidebar.add_css_class("bar-solid");
    sidebar.set_margin_top(style_tokens::SPACE_3);
    sidebar.set_margin_bottom(style_tokens::SPACE_3);
    sidebar.set_margin_start(style_tokens::SPACE_3);
    sidebar.set_margin_end(style_tokens::SPACE_2);

    let brand = gtk4::Label::new(Some("Islandcast"));
    brand.set_halign(Align::Start);
    brand.set_margin_top(style_tokens::SPACE_3);
    brand.set_margin_start(style_tokens::SPACE_3);
    brand.set_margin_bottom(style_tokens::SPACE_2);
    brand.add_css_class("text-lg");
    brand.add_css_class("fw-semibold");
    brand.add_css_class("text-strong");
    sidebar.append(&brand);

    let detail_container = gtk4::Box::new(Orientation::Vertical, 0);
    detail_container.set_hexpand(true);
    detail_container.set_vexpand(true);
    detail_container.add_css_class("sheet-solid");
    detail_container.set_margin_top(style_tokens::SPACE_3);
    detail_container.set_margin_bottom(style_tokens::SPACE_3);
    detail_container.set_margin_end(style_tokens::SPACE_3);

    let mut nav_buttons: Vec<(SettingsSection, gtk4::Button)> = Vec::new();
    for sec in SettingsSection::ALL {
        let btn = gtk4::Button::with_label(sec.title());
        btn.add_css_class("ic-ghost");
        btn.add_css_class("solid-row");
        btn.set_margin_start(style_tokens::SPACE_2);
        btn.set_margin_end(style_tokens::SPACE_2);
        if let Some(child) = btn.child() {
            child.set_halign(Align::Start);
        }
        if sec == initial_section {
            btn.add_css_class("cursor");
        }
        sidebar.append(&btn);
        nav_buttons.push((sec, btn));
    }

    root.append(&sidebar);
    root.append(&detail_container);

    let nav_buttons = Rc::new(nav_buttons);
    let monitors = Rc::new(monitors);
    let omarchy_state = Rc::new(omarchy_state);
    let callbacks = Rc::new(callbacks);

    let render_section: Rc<dyn Fn(SettingsSection)> = {
        let root_ref = root.clone();
        let detail_ref = detail_container.clone();
        let nav_ref = nav_buttons.clone();
        let settings_ref = settings.clone();
        let monitors_ref = monitors.clone();
        let omarchy_ref = omarchy_state.clone();
        let cb_ref = callbacks.clone();
        Rc::new(move |sec: SettingsSection| {
            apply_finish_class(&root_ref, settings_ref.borrow().finish);
            for (s, b) in nav_ref.iter() {
                if *s == sec {
                    b.add_css_class("cursor");
                } else {
                    b.remove_css_class("cursor");
                }
            }
            while let Some(c) = detail_ref.first_child() {
                detail_ref.remove(&c);
            }
            let page = build_section_page(
                sec,
                &root_ref,
                settings_ref.clone(),
                &monitors_ref,
                &omarchy_ref,
                cb_ref.clone(),
            );
            let scroll = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .vexpand(true)
                .hexpand(true)
                .child(&page)
                .build();
            detail_ref.append(&scroll);
        })
    };

    for (sec, btn) in nav_buttons.iter() {
        let chosen = *sec;
        let active_ref = active_section.clone();
        let render_ref = render_section.clone();
        btn.connect_clicked(move |_| {
            active_ref.set(chosen);
            render_ref(chosen);
        });
    }

    render_section(initial_section);
    root
}

pub fn create_settings_window(
    gtk_app: &gtk4::Application,
    settings: Rc<RefCell<AppSettings>>,
    callbacks: SettingsCallbacks,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(gtk_app)
        .title("Islandcast Settings")
        .default_width(SETTINGS_WIDTH)
        .default_height(SETTINGS_HEIGHT)
        .resizable(true)
        .build();
    win.add_css_class("ic-settings");
    apply_finish_class(&win, settings.borrow().finish);

    let monitors = connected_monitors();
    let omarchy_state = std::env::var_os("HOME")
        .map(|h| omarchy::read(Path::new(&h)))
        .unwrap_or_default();

    let win_for_finish = win.clone();
    let wrapped_cb = SettingsCallbacks {
        on_change: Rc::new(move |next| {
            apply_finish_class(&win_for_finish, next.finish);
            (callbacks.on_change)(next);
        }),
        on_clear_clipboard: callbacks.on_clear_clipboard,
    };

    let content = build_settings_content(
        settings,
        monitors,
        omarchy_state,
        SettingsSection::General,
        wrapped_cb,
    );
    win.set_child(Some(&content));
    win
}

fn connected_monitors() -> Vec<String> {
    let Some(display) = gdk::Display::default() else {
        return Vec::new();
    };
    let list = display.monitors();
    let mut out = Vec::new();
    for idx in 0..list.n_items() {
        if let Some(obj) = list.item(idx)
            && let Ok(mon) = obj.downcast::<gdk::Monitor>()
            && let Some(conn) = mon.connector()
        {
            out.push(conn.to_string());
        }
    }
    out
}

fn build_section_page(
    section: SettingsSection,
    root_for_finish: &gtk4::Box,
    settings: Rc<RefCell<AppSettings>>,
    monitors: &[String],
    omarchy_state: &Omarchy,
    callbacks: Rc<SettingsCallbacks>,
) -> gtk4::Box {
    let page = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_3);
    page.set_margin_top(style_tokens::SPACE_5);
    page.set_margin_bottom(style_tokens::SPACE_5);
    page.set_margin_start(style_tokens::SPACE_5);
    page.set_margin_end(style_tokens::SPACE_5);

    let heading = gtk4::Label::new(Some(section.title()));
    heading.set_halign(Align::Start);
    heading.add_css_class("text-xl");
    heading.add_css_class("fw-semibold");
    heading.add_css_class("text-strong");
    page.append(&heading);

    match section {
        SettingsSection::General => {
            let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
            card.add_css_class("bento-tile");
            let sub = gtk4::Label::new(Some("Omarchy 4.6 Integration & Plugin Ownership"));
            sub.set_halign(Align::Start);
            sub.add_css_class("text-sm");
            sub.add_css_class("fw-semibold");
            sub.add_css_class("text-strong");
            card.append(&sub);

            let rows = [
                ("omarchy.clipboard", "Clipboard History (Islandcast owns)"),
                ("omarchy.emojis", "Emoji Picker (Islandcast owns)"),
                ("omarchy.agents", "AI Usage (Islandcast owns)"),
                ("omarchy.osd", "Volume & Brightness OSD (Omarchy keeps)"),
                ("omarchy.audio", "Audio Bar Widget"),
            ];
            for (plugin, desc) in rows {
                let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
                let name = gtk4::Label::new(Some(plugin));
                name.add_css_class("mono");
                name.add_css_class("text-xs");
                name.add_css_class("text-strong");
                name.set_size_request(160, -1);
                name.set_halign(Align::Start);

                let d = gtk4::Label::new(Some(desc));
                d.set_hexpand(true);
                d.set_halign(Align::Start);
                d.add_css_class("text-xs");
                d.add_css_class("text-secondary");

                let (status_txt, status_cls) = match omarchy_state.runs(plugin) {
                    Some(true) => ("ACTIVE", "ok"),
                    Some(false) => ("HANDED OFF", "warning"),
                    None => ("N/A", "text-muted"),
                };
                let badge = gtk4::Label::new(Some(status_txt));
                badge.add_css_class("badge");
                badge.add_css_class(status_cls);
                badge.add_css_class("text-xs");
                badge.add_css_class("tracking-wide");

                row.append(&name);
                row.append(&d);
                row.append(&badge);
                card.append(&row);
            }

            let hint = gtk4::Label::new(Some(
                "Run `islandcast-omarchy-setup` to hand off Clipboard, Emoji, and AI Usage (reversible with `--undo`).",
            ));
            hint.set_halign(Align::Start);
            hint.set_wrap(true);
            hint.add_css_class("text-xs");
            hint.add_css_class("text-muted");
            card.append(&hint);
            page.append(&card);
        }
        SettingsSection::Appearance => {
            let cur = settings.borrow().clone();

            // Finish
            let fin_card = setting_group("Finish (live)");
            let fin_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut fin_btns = Vec::new();
            for finish in Finish::ALL {
                let btn = gtk4::Button::with_label(finish.title());
                btn.add_css_class("ic-chip");
                if finish == cur.finish {
                    btn.add_css_class("active");
                }
                fin_row.append(&btn);
                fin_btns.push((finish, btn));
            }
            let all_fin = Rc::new(fin_btns);
            for (finish, btn) in all_fin.iter() {
                let chosen = *finish;
                let btns = all_fin.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                let root_ref = root_for_finish.clone();
                btn.connect_clicked(move |_| {
                    for (f, b) in btns.iter() {
                        if *f == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().finish = chosen;
                    apply_finish_class(&root_ref, chosen);
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            fin_card.append(&fin_row);
            page.append(&fin_card);

            // Surface
            let surf_card = setting_group("Surface Material (live)");
            let surf_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut surf_btns = Vec::new();
            for pref in SurfacePreference::ALL {
                let btn = gtk4::Button::with_label(pref.title());
                btn.add_css_class("ic-chip");
                if pref == cur.surface {
                    btn.add_css_class("active");
                }
                surf_row.append(&btn);
                surf_btns.push((pref, btn));
            }
            let all_surf = Rc::new(surf_btns);
            for (pref, btn) in all_surf.iter() {
                let chosen = *pref;
                let btns = all_surf.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                btn.connect_clicked(move |_| {
                    for (p, b) in btns.iter() {
                        if *p == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().surface = chosen;
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            surf_card.append(&surf_row);
            page.append(&surf_card);

            // Island Mode
            let mode_card = setting_group("Island Position Mode (live)");
            let mode_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut mode_btns = Vec::new();
            for mode in IslandMode::ALL {
                let btn = gtk4::Button::with_label(mode.title());
                btn.add_css_class("ic-chip");
                if mode == cur.island_mode {
                    btn.add_css_class("active");
                }
                mode_row.append(&btn);
                mode_btns.push((mode, btn));
            }
            let all_modes = Rc::new(mode_btns);
            for (mode, btn) in all_modes.iter() {
                let chosen = *mode;
                let btns = all_modes.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                btn.connect_clicked(move |_| {
                    for (m, b) in btns.iter() {
                        if *m == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().island_mode = chosen;
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            mode_card.append(&mode_row);
            page.append(&mode_card);

            // Startup Renderer
            let ren_card = setting_group("Startup GTK Renderer (applies on next start)");
            let ren_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut ren_btns = Vec::new();
            for ren in RendererChoice::ALL {
                let btn = gtk4::Button::with_label(ren.title());
                btn.add_css_class("ic-chip");
                if ren == cur.renderer {
                    btn.add_css_class("active");
                }
                ren_row.append(&btn);
                ren_btns.push((ren, btn));
            }
            let all_ren = Rc::new(ren_btns);
            for (ren, btn) in all_ren.iter() {
                let chosen = *ren;
                let btns = all_ren.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                btn.connect_clicked(move |_| {
                    for (r, b) in btns.iter() {
                        if *r == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().renderer = chosen;
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            ren_card.append(&ren_row);
            page.append(&ren_card);

            // Resting pill opacity
            let dim_card = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            dim_card.add_css_class("bento-tile");
            let dim_lbl = gtk4::Label::new(Some("Dim resting pill when idle"));
            dim_lbl.set_hexpand(true);
            dim_lbl.set_halign(Align::Start);
            dim_lbl.add_css_class("text-base");
            dim_lbl.add_css_class("text-strong");
            let sw = gtk4::Switch::new();
            sw.set_active(cur.dim_resting_pill);
            sw.set_valign(Align::Center);
            let st = settings.clone();
            let cb = callbacks.clone();
            sw.connect_state_set(move |_, active| {
                st.borrow_mut().dim_resting_pill = active;
                let next = st.borrow().clone();
                (cb.on_change)(next);
                glib::Propagation::Proceed
            });
            dim_card.append(&dim_lbl);
            dim_card.append(&sw);
            page.append(&dim_card);
        }
        SettingsSection::Display => {
            let cur = settings.borrow().clone();
            let card = setting_group("Target Monitor");
            let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut choices: Vec<(Option<String>, String)> = vec![(None, "Auto".to_owned())];
            for m in monitors {
                choices.push((Some(m.clone()), m.clone()));
            }
            let mut btns = Vec::new();
            for (opt, label) in &choices {
                let btn = gtk4::Button::with_label(label);
                btn.add_css_class("ic-chip");
                if cur.preferred_monitor == *opt {
                    btn.add_css_class("active");
                }
                row.append(&btn);
                btns.push((opt.clone(), btn));
            }
            let all_btns = Rc::new(btns);
            for (opt, btn) in all_btns.iter() {
                let chosen = opt.clone();
                let list = all_btns.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                btn.connect_clicked(move |_| {
                    for (o, b) in list.iter() {
                        if *o == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().preferred_monitor = chosen.clone();
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            card.append(&row);
            page.append(&card);
        }
        SettingsSection::Clipboard => {
            let cur = settings.borrow().clone();
            let size_card = setting_group("History Capacity");
            let size_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut size_btns = Vec::new();
            for cap in [50_usize, 200, 500, 1000] {
                let btn = gtk4::Button::with_label(&format!("{cap} items"));
                btn.add_css_class("ic-chip");
                btn.add_css_class("numeric");
                if cur.clipboard_max_items == cap {
                    btn.add_css_class("active");
                }
                size_row.append(&btn);
                size_btns.push((cap, btn));
            }
            let all_size = Rc::new(size_btns);
            for (cap, btn) in all_size.iter() {
                let chosen = *cap;
                let list = all_size.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                btn.connect_clicked(move |_| {
                    for (c, b) in list.iter() {
                        if *c == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().clipboard_max_items = chosen;
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            size_card.append(&size_row);
            page.append(&size_card);

            let ret_card = setting_group("Retention Period");
            let ret_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mut ret_btns = Vec::new();
            for (days, lbl) in [
                (7_u32, "7 days"),
                (30, "30 days"),
                (90, "90 days"),
                (0, "Forever"),
            ] {
                let btn = gtk4::Button::with_label(lbl);
                btn.add_css_class("ic-chip");
                if cur.clipboard_retention_days == days {
                    btn.add_css_class("active");
                }
                ret_row.append(&btn);
                ret_btns.push((days, btn));
            }
            let all_ret = Rc::new(ret_btns);
            for (days, btn) in all_ret.iter() {
                let chosen = *days;
                let list = all_ret.clone();
                let st = settings.clone();
                let cb = callbacks.clone();
                btn.connect_clicked(move |_| {
                    for (d, b) in list.iter() {
                        if *d == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    st.borrow_mut().clipboard_retention_days = chosen;
                    let next = st.borrow().clone();
                    (cb.on_change)(next);
                });
            }
            ret_card.append(&ret_row);
            page.append(&ret_card);

            let clear_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let clear_btn = gtk4::Button::with_label("Clear All Clipboard History");
            clear_btn.add_css_class("ic-destructive");
            let on_clear = callbacks.on_clear_clipboard.clone();
            clear_btn.connect_clicked(move |_| on_clear());
            clear_row.append(&clear_btn);
            page.append(&clear_row);
        }
        SettingsSection::Day => {
            let card = setting_group("Calendar .ics Files & Folders");
            let add_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let entry = gtk4::Entry::new();
            entry.add_css_class("ic-input");
            entry.set_hexpand(true);
            entry.set_placeholder_text(Some("/path/to/calendar.ics or folder"));
            let add_btn = gtk4::Button::with_label("Add");
            add_btn.add_css_class("primary");

            let list_box = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_1);
            let render_paths = Rc::new({
                let list_ref = list_box.clone();
                let st_ref = settings.clone();
                let cb_ref = callbacks.clone();
                move || {
                    while let Some(c) = list_ref.first_child() {
                        list_ref.remove(&c);
                    }
                    let paths = st_ref.borrow().day_ics_paths.clone();
                    if paths.is_empty() {
                        let empty = gtk4::Label::new(Some("No .ics calendars configured."));
                        empty.set_halign(Align::Start);
                        empty.add_css_class("text-xs");
                        empty.add_css_class("text-muted");
                        list_ref.append(&empty);
                        return;
                    }
                    for p in paths {
                        let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
                        let lbl = gtk4::Label::new(Some(&p));
                        lbl.set_hexpand(true);
                        lbl.set_halign(Align::Start);
                        lbl.add_css_class("mono");
                        lbl.add_css_class("text-xs");
                        lbl.add_css_class("text-strong");
                        let rem = gtk4::Button::with_label("Remove");
                        rem.add_css_class("ic-ghost");
                        rem.add_css_class("text-xs");
                        let st_rem = st_ref.clone();
                        let cb_rem = cb_ref.clone();
                        let row_rm = row.clone();
                        let list_rm = list_ref.clone();
                        let target = p.clone();
                        rem.connect_clicked(move |_| {
                            st_rem.borrow_mut().day_ics_paths.retain(|x| x != &target);
                            let next = st_rem.borrow().clone();
                            (cb_rem.on_change)(next);
                            list_rm.remove(&row_rm);
                        });
                        row.append(&lbl);
                        row.append(&rem);
                        list_ref.append(&row);
                    }
                }
            });
            render_paths();

            let ent_add = entry.clone();
            let st_add = settings.clone();
            let cb_add = callbacks.clone();
            let rp_add = render_paths.clone();
            add_btn.connect_clicked(move |_| {
                let raw = ent_add.text().trim().to_owned();
                if raw.is_empty() {
                    return;
                }
                {
                    let mut st = st_add.borrow_mut();
                    if !st.day_ics_paths.contains(&raw) {
                        st.day_ics_paths.push(raw);
                    }
                }
                ent_add.set_text("");
                let next = st_add.borrow().clone();
                (cb_add.on_change)(next);
                rp_add();
            });

            add_row.append(&entry);
            add_row.append(&add_btn);
            card.append(&add_row);
            card.append(&list_box);
            page.append(&card);
        }
        SettingsSection::Shortcuts => {
            let card = setting_group("Omarchy 4.6 & Panel Keybindings (D4)");
            let bindings = [
                ("SUPER + SPACE", "Toggle Launcher"),
                ("SUPER + ALT + I", "Toggle Overview"),
                ("SUPER + ALT + M", "Open Omarchy Root Menu"),
                ("SUPER + CTRL + V", "Toggle Clipboard History"),
                ("SUPER + CTRL + E", "Toggle Emoji Picker"),
                ("SUPER + CTRL + X", "Toggle AI Usage"),
                ("Ctrl + 1..4", "Open Overview tile 1–4"),
                ("Ctrl + K", "Launcher Actions / Jump to Launcher"),
                ("Ctrl + R", "Refresh AI Usage"),
                ("Ctrl + W / Esc", "Back / Close Island"),
            ];
            for (keys, desc) in bindings {
                let row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
                let d = gtk4::Label::new(Some(desc));
                d.set_hexpand(true);
                d.set_halign(Align::Start);
                d.add_css_class("text-sm");
                d.add_css_class("text-strong");
                let cap = gtk4::Label::new(Some(keys));
                cap.add_css_class("keycap");
                cap.add_css_class("mono");
                cap.add_css_class("text-xs");
                row.append(&d);
                row.append(&cap);
                card.append(&row);
            }
            page.append(&card);
        }
    }
    page
}

fn setting_group(title: &str) -> gtk4::Box {
    let card = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
    card.add_css_class("bento-tile");
    let lbl = gtk4::Label::new(Some(title));
    lbl.set_halign(Align::Start);
    lbl.add_css_class("text-sm");
    lbl.add_css_class("fw-semibold");
    lbl.add_css_class("text-strong");
    card.append(&lbl);
    card
}
