use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType};
use islandcast_core::emoji::{
    Category, Columns, Direction, Filter, Results, Tone, move_selection, results,
};

use crate::emoji_store::{ALL_TONES, EmojiState};
use crate::island::surface::SurfaceMode;
use crate::pages::{
    apply_surface_classes, format_return_keycap, make_color_swatch, make_keycap,
    scroll_widget_into_view,
};
use crate::style::Finish;
use crate::style_tokens;

fn tone_swatch_rgba(tone: Tone) -> [f32; 4] {
    match tone {
        Tone::Default => [0.98, 0.80, 0.08, 1.0],
        Tone::Light => [0.97, 0.84, 0.77, 1.0],
        Tone::MediumLight => [0.88, 0.69, 0.55, 1.0],
        Tone::Medium => [0.78, 0.55, 0.35, 1.0],
        Tone::MediumDark => [0.62, 0.39, 0.24, 1.0],
        Tone::Dark => [0.36, 0.23, 0.16, 1.0],
    }
}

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
    scroll: gtk4::ScrolledWindow,
    rendered_cells: RefCell<Vec<gtk4::Label>>,
    footer_glyph: gtk4::Label,
    footer_name: gtk4::Label,
    tone_buttons: Vec<(Tone, gtk4::Button)>,
    cat_buttons: Vec<(Filter, gtk4::Button)>,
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

        // Skin tone selector buttons (uniform 24x24 circular swatches)
        let tone_box = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_1);
        tone_box.set_valign(Align::Center);
        let current_tone = state.borrow().tone;
        let mut tone_buttons = Vec::new();
        for tone in ALL_TONES {
            let btn = gtk4::Button::new();
            btn.add_css_class("ic-tone");
            btn.set_valign(Align::Center);
            btn.set_tooltip_text(Some(tone.title()));
            btn.set_child(Some(&make_color_swatch(tone_swatch_rgba(tone), 14, true)));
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
            btn.set_valign(Align::Center);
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
        scroll.set_margin_bottom(style_tokens::SPACE_2);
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

        let pin_cap = make_keycap("Right-click");
        let pin_lbl = gtk4::Label::new(Some("Pin"));
        pin_lbl.add_css_class("text-xs");
        pin_lbl.add_css_class("text-secondary");
        pin_lbl.set_valign(Align::Center);
        pin_lbl.set_margin_end(style_tokens::SPACE_2);
        footer.append(&pin_cap);
        footer.append(&pin_lbl);

        let ret_cap = make_keycap(format_return_keycap());
        let ret_lbl = gtk4::Label::new(Some("Paste"));
        ret_lbl.add_css_class("text-xs");
        ret_lbl.add_css_class("text-secondary");
        ret_lbl.set_valign(Align::Center);
        footer.append(&ret_cap);
        footer.append(&ret_lbl);
        root.append(&footer);

        let view = Rc::new(Self {
            root,
            entry,
            sections_box,
            scroll,
            rendered_cells: RefCell::new(Vec::new()),
            footer_glyph,
            footer_name,
            tone_buttons,
            cat_buttons,
            state,
            filter: Cell::new(Filter::All),
            selected_idx: Cell::new(0),
            flat_items: RefCell::new(Vec::new()),
            surface,
            callbacks,
        });

        for (tone, btn) in &view.tone_buttons {
            let v_weak = Rc::downgrade(&view);
            let chosen = *tone;
            btn.connect_clicked(move |_| {
                if let Some(v) = v_weak.upgrade() {
                    for (t, b) in &v.tone_buttons {
                        if *t == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    v.state.borrow_mut().set_tone(chosen);
                    v.render();
                }
            });
        }

        for (filt, btn) in &view.cat_buttons {
            let v_weak = Rc::downgrade(&view);
            let chosen = *filt;
            btn.connect_clicked(move |_| {
                if let Some(v) = v_weak.upgrade() {
                    for (f, b) in &v.cat_buttons {
                        if *f == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    v.filter.set(chosen);
                    v.selected_idx.set(0);
                    v.scroll.vadjustment().set_value(0.0);
                    v.render();
                }
            });
        }

        let v_chg = Rc::downgrade(&view);
        view.entry.connect_changed(move |_| {
            if let Some(v) = v_chg.upgrade() {
                v.selected_idx.set(0);
                v.scroll.vadjustment().set_value(0.0);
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
            self.select(idx);
        }
    }

    fn select(self: &Rc<Self>, idx: usize) {
        self.selected_idx.set(idx);
        let cells = self.rendered_cells.borrow();
        if cells.len() != self.flat_items.borrow().len() {
            drop(cells);
            self.render();
            return;
        }
        for (i, cell) in cells.iter().enumerate() {
            if i == idx {
                cell.add_css_class("cursor");
            } else {
                cell.remove_css_class("cursor");
            }
        }
        if let Some(cell) = cells.get(idx) {
            scroll_widget_into_view(&self.scroll, &self.sections_box, cell);
        }
        if let Some((_, disp, name)) = self.flat_items.borrow().get(idx) {
            self.footer_glyph.set_text(disp);
            self.footer_name.set_text(name);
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
        self.rendered_cells.borrow_mut().clear();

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
                cell.set_size_request(46, 46);
                cell.set_halign(Align::Center);
                cell.set_valign(Align::Center);
                cell.set_tooltip_text(Some(&name));
                if idx == sel {
                    cell.add_css_class("cursor");
                }

                let click = gtk4::GestureClick::new();
                click.set_button(1);
                let on_pick = self.callbacks.on_pick.clone();
                let base_click = base.clone();
                let disp_click = display;
                click.connect_released(move |_, _, _, _| {
                    on_pick(base_click.clone(), disp_click.clone());
                });
                cell.add_controller(click);

                let right_click = gtk4::GestureClick::new();
                right_click.set_button(3);
                let v_pin = Rc::downgrade(self);
                let base_pin = base;
                right_click.connect_released(move |_, _, _, _| {
                    if let Some(v) = v_pin.upgrade() {
                        v.state.borrow_mut().toggle_pin(&base_pin);
                        v.render();
                    }
                });
                cell.add_controller(right_click);
                flow.append(&cell);
                self.rendered_cells.borrow_mut().push(cell);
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
