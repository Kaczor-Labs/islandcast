use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::emoji::{
    Category, Columns, Direction, Filter, Results, Tone, move_selection, results,
};

use crate::emoji_store::{ALL_TONES, EmojiState};
use crate::island::surface::SurfaceMode;
use crate::pages::apply_surface_classes;
use crate::style::Finish;
use crate::style_tokens;

const QUICK_FILTERS: [(Filter, &str); 9] = [
    (Filter::All, "All"),
    (Filter::FrequentlyUsed, "Recent"),
    (Filter::Category(Category::SmileysAndPeople), "Smileys"),
    (Filter::Category(Category::AnimalsAndNature), "Nature"),
    (Filter::Category(Category::FoodAndDrink), "Food"),
    (Filter::Category(Category::Activity), "Activity"),
    (Filter::Category(Category::Objects), "Objects"),
    (Filter::Category(Category::Symbols), "Symbols"),
    (Filter::Category(Category::Flags), "Flags"),
];

pub struct EmojiCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_pick: Rc<dyn Fn(String, String)>,
}

pub struct EmojiView {
    pub root: gtk4::Box,
    pub entry: gtk4::Entry,
    sections_box: gtk4::Box,
    footer_glyph: gtk4::Label,
    footer_name: gtk4::Label,
    state: Rc<RefCell<EmojiState>>,
    filter: Cell<Filter>,
    selected_idx: Cell<usize>,
    flat_items: RefCell<Vec<(String, String, String)>>,
    surface: SurfaceMode,
    callbacks: EmojiCallbacks,
}

impl EmojiView {
    pub fn new(
        state: Rc<RefCell<EmojiState>>,
        finish: Finish,
        surface: SurfaceMode,
        callbacks: EmojiCallbacks,
    ) -> Rc<Self> {
        let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
        root.add_css_class("island");
        root.set_hexpand(true);
        root.set_vexpand(true);
        apply_surface_classes(&root, finish, surface, false);

        // Header: Back + Search + Skin tone selector
        let header = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        header.set_margin_top(style_tokens::SPACE_3);
        header.set_margin_start(style_tokens::SPACE_3);
        header.set_margin_end(style_tokens::SPACE_3);
        header.set_valign(Align::Center);

        let back = gtk4::Button::from_icon_name("go-previous-symbolic");
        back.add_css_class("ic-ghost");
        back.add_css_class("icon-size-lg");
        back.set_tooltip_text(Some("Back"));
        let on_back = callbacks.on_back.clone();
        back.connect_clicked(move |_| on_back());
        header.append(&back);

        let entry = gtk4::Entry::new();
        entry.add_css_class("ic-search");
        entry.add_css_class("text-md");
        entry.set_placeholder_text(Some("Search emoji & symbols…"));
        entry.set_hexpand(true);
        entry.set_valign(Align::Center);
        header.append(&entry);

        // Skin tone selector buttons
        let tone_box = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_HALF);
        let current_tone = state.borrow().tone;
        let mut tone_buttons = Vec::new();
        for tone in ALL_TONES {
            let swatch = match tone {
                Tone::Default => "🟡",
                Tone::Light => "🏻",
                Tone::MediumLight => "🏼",
                Tone::Medium => "🏽",
                Tone::MediumDark => "🏾",
                Tone::Dark => "🏿",
            };
            let btn = gtk4::Button::with_label(swatch);
            btn.add_css_class("ic-chip");
            btn.set_tooltip_text(Some(tone.title()));
            if tone == current_tone {
                btn.add_css_class("active");
            }
            tone_box.append(&btn);
            tone_buttons.push((tone, btn));
        }
        header.append(&tone_box);
        root.append(&header);

        // Category strip
        let cat_box = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_1);
        cat_box.set_margin_start(style_tokens::SPACE_3);
        cat_box.set_margin_end(style_tokens::SPACE_3);
        let mut cat_buttons = Vec::new();
        for (filt, label) in QUICK_FILTERS {
            let btn = gtk4::Button::with_label(label);
            btn.add_css_class("ic-chip");
            btn.add_css_class("text-xs");
            if filt == Filter::All {
                btn.add_css_class("active");
            }
            cat_box.append(&btn);
            cat_buttons.push((filt, btn));
        }
        root.append(&cat_box);

        let sep = gtk4::Separator::new(Orientation::Horizontal);
        root.append(&sep);

        let sections_box = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
        sections_box.set_margin_start(style_tokens::SPACE_3);
        sections_box.set_margin_end(style_tokens::SPACE_3);
        sections_box.set_margin_bottom(style_tokens::SPACE_2);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&sections_box)
            .build();
        root.append(&scroll);

        let bottom_sep = gtk4::Separator::new(Orientation::Horizontal);
        root.append(&bottom_sep);

        let footer = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        footer.set_margin_start(style_tokens::SPACE_4);
        footer.set_margin_end(style_tokens::SPACE_4);
        footer.set_margin_bottom(style_tokens::SPACE_2);
        footer.set_valign(Align::Center);

        let footer_glyph = gtk4::Label::new(Some(""));
        footer_glyph.add_css_class("text-xl");
        footer.append(&footer_glyph);

        let footer_name = gtk4::Label::new(Some(""));
        footer_name.set_hexpand(true);
        footer_name.set_halign(Align::Start);
        footer_name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        footer_name.add_css_class("text-sm");
        footer_name.add_css_class("text-strong");
        footer.append(&footer_name);

        let ret_cap = gtk4::Label::new(Some("Return"));
        ret_cap.add_css_class("keycap");
        ret_cap.add_css_class("mono");
        ret_cap.add_css_class("text-xs");
        let ret_lbl = gtk4::Label::new(Some("Paste"));
        ret_lbl.add_css_class("text-xs");
        ret_lbl.add_css_class("text-secondary");
        footer.append(&ret_cap);
        footer.append(&ret_lbl);
        root.append(&footer);

        let view = Rc::new(Self {
            root,
            entry,
            sections_box,
            footer_glyph,
            footer_name,
            state,
            filter: Cell::new(Filter::All),
            selected_idx: Cell::new(0),
            flat_items: RefCell::new(Vec::new()),
            surface,
            callbacks,
        });

        let all_tones = Rc::new(tone_buttons);
        for (tone, btn) in all_tones.iter() {
            let v_weak = Rc::downgrade(&view);
            let btns = all_tones.clone();
            let chosen = *tone;
            btn.connect_clicked(move |_| {
                for (t, b) in btns.iter() {
                    if *t == chosen {
                        b.add_css_class("active");
                    } else {
                        b.remove_css_class("active");
                    }
                }
                if let Some(v) = v_weak.upgrade() {
                    v.state.borrow_mut().set_tone(chosen);
                    v.render();
                }
            });
        }

        let all_cats = Rc::new(cat_buttons);
        for (filt, btn) in all_cats.iter() {
            let v_weak = Rc::downgrade(&view);
            let btns = all_cats.clone();
            let chosen = *filt;
            btn.connect_clicked(move |_| {
                for (f, b) in btns.iter() {
                    if *f == chosen {
                        b.add_css_class("active");
                    } else {
                        b.remove_css_class("active");
                    }
                }
                if let Some(v) = v_weak.upgrade() {
                    v.filter.set(chosen);
                    v.selected_idx.set(0);
                    v.render();
                }
            });
        }

        let v_chg = Rc::downgrade(&view);
        view.entry.connect_changed(move |_| {
            if let Some(v) = v_chg.upgrade() {
                v.selected_idx.set(0);
                v.render();
            }
        });

        let v_act = Rc::downgrade(&view);
        view.entry.connect_activate(move |_| {
            if let Some(v) = v_act.upgrade() {
                v.activate_selected();
            }
        });

        view.render();
        view
    }

    pub fn move_dir(self: &Rc<Self>, direction: Direction) {
        let query = self.entry.text().to_string();
        let st = self.state.borrow();
        let res = results(
            Some(st.catalog()),
            &query,
            self.filter.get(),
            Columns::Eight,
            &st.library,
        );
        let Results::Sections(sections) = res else {
            return;
        };
        let lengths: Vec<usize> = sections.iter().map(|s| s.entries.len()).collect();
        let next = move_selection(self.selected_idx.get(), direction, &lengths, Columns::Eight);
        let total = self.flat_items.borrow().len();
        drop(st);
        if let Some(idx) = next
            && idx < total
        {
            self.selected_idx.set(idx);
            self.render();
        }
    }

    pub fn activate_selected(&self) {
        let items = self.flat_items.borrow();
        if let Some((base_glyph, display_glyph, _name)) = items.get(self.selected_idx.get()) {
            (self.callbacks.on_pick)(base_glyph.clone(), display_glyph.clone());
        }
    }

    pub fn render(self: &Rc<Self>) {
        while let Some(c) = self.sections_box.first_child() {
            self.sections_box.remove(&c);
        }

        let query = self.entry.text().to_string();
        let st = self.state.borrow();
        let tone = st.tone;
        let res = results(
            Some(st.catalog()),
            &query,
            self.filter.get(),
            Columns::Eight,
            &st.library,
        );

        let Results::Sections(sections) = res else {
            self.flat_items.borrow_mut().clear();
            self.footer_glyph.set_text("");
            self.footer_name.set_text("No matching emoji");
            let empty = gtk4::Label::new(Some("No matching emoji or symbols."));
            empty.add_css_class("text-sm");
            empty.add_css_class("text-secondary");
            empty.set_margin_top(style_tokens::SPACE_6);
            empty.set_halign(Align::Center);
            self.sections_box.append(&empty);
            return;
        };

        let row_cls = match self.surface {
            SurfaceMode::Glass => "glass-row",
            SurfaceMode::Solid => "solid-row",
        };

        let mut flat = Vec::new();
        let max_cells = 160_usize;
        let sel = self.selected_idx.get();

        for section in &sections {
            if flat.len() >= max_cells {
                break;
            }
            let heading = gtk4::Label::new(Some(section.group.title()));
            heading.set_halign(Align::Start);
            heading.add_css_class("text-xs");
            heading.add_css_class("fw-semibold");
            heading.add_css_class("text-secondary");
            heading.set_margin_top(style_tokens::SPACE_1);
            self.sections_box.append(&heading);

            let flow = gtk4::FlowBox::new();
            flow.set_homogeneous(true);
            flow.set_min_children_per_line(8);
            flow.set_max_children_per_line(8);
            flow.set_column_spacing(style_tokens::SPACE_1 as u32);
            flow.set_row_spacing(style_tokens::SPACE_1 as u32);
            flow.set_selection_mode(gtk4::SelectionMode::None);

            for entry in &section.entries {
                if flat.len() >= max_cells {
                    break;
                }
                let idx = flat.len();
                let display = entry.display(tone).into_owned();
                let base = entry.glyph().to_owned();
                let name = entry.name().to_owned();
                flat.push((base.clone(), display.clone(), name.clone()));

                let cell = gtk4::Label::new(Some(&display));
                cell.add_css_class("emoji-cell");
                cell.add_css_class(row_cls);
                cell.set_tooltip_text(Some(&name));
                if idx == sel {
                    cell.add_css_class("cursor");
                }

                let click = gtk4::GestureClick::new();
                click.set_button(1);
                let on_pick = self.callbacks.on_pick.clone();
                let base_click = base;
                let disp_click = display;
                click.connect_released(move |_, _, _, _| {
                    on_pick(base_click.clone(), disp_click.clone());
                });
                cell.add_controller(click);
                flow.append(&cell);
            }
            self.sections_box.append(&flow);
        }

        if sel >= flat.len() && !flat.is_empty() {
            self.selected_idx.set(0);
        }
        let active = self.selected_idx.get();
        if let Some((_, disp, name)) = flat.get(active) {
            self.footer_glyph.set_text(disp);
            self.footer_name.set_text(name);
        }
        *self.flat_items.borrow_mut() = flat;
    }
}
