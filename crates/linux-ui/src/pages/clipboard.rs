use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType, SelectionMode};
use islandcast_core::clipboard::TypeFilter;
use islandcast_linux::data_control::SELF_MARKER;

use crate::clipboard_store::{ClipItem, ClipKind, ClipboardStore, format_bytes};
use crate::island::surface::SurfaceMode;
use crate::pages::{
    apply_surface_classes, format_return_keycap, make_badge, make_color_swatch, make_keycap,
    scroll_widget_into_view,
};
use crate::style::Finish;
use crate::style_tokens;

const MAX_PREVIEW_CHARS: usize = 8_000;
const MAX_LIST_ROWS: usize = 200;

const FILTERS: [(TypeFilter, &str); 5] = [
    (TypeFilter::All, "All"),
    (TypeFilter::Text, "Text"),
    (TypeFilter::Image, "Image"),
    (TypeFilter::Link, "Links"),
    (TypeFilter::Color, "Colors"),
];

pub struct ClipboardCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_paste_item: Rc<dyn Fn(ClipItem)>,
    pub on_mutated: Rc<dyn Fn()>,
}

pub struct ClipboardView {
    pub root: gtk4::Box,
    pub entry: gtk4::Entry,
    list_box: gtk4::ListBox,
    list_scroll: gtk4::ScrolledWindow,
    rendered_rows: RefCell<Vec<gtk4::ListBoxRow>>,
    preview_box: gtk4::Box,
    count_label: gtk4::Label,
    chip_buttons: Vec<(TypeFilter, gtk4::Button)>,
    store: Rc<RefCell<ClipboardStore>>,
    filter: Cell<TypeFilter>,
    selected_idx: Cell<usize>,
    filtered_ids: RefCell<Vec<u64>>,
    surface: SurfaceMode,
    callbacks: ClipboardCallbacks,
}

impl ClipboardView {
    pub fn new(
        store: Rc<RefCell<ClipboardStore>>,
        finish: Finish,
        surface: SurfaceMode,
        callbacks: ClipboardCallbacks,
    ) -> Rc<Self> {
        let root = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
        root.add_css_class("island");
        root.set_hexpand(true);
        root.set_vexpand(true);
        apply_surface_classes(&root, finish, surface, false);

        // Header row: Back + Search + Clear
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
        entry.add_css_class("fw-regular");
        entry.set_placeholder_text(Some("Search clipboard history…"));
        entry.set_hexpand(true);
        entry.set_valign(Align::Center);
        header.append(&entry);

        let count_label = make_badge("0", None);
        header.append(&count_label);

        let clear_btn = gtk4::Button::with_label("Clear");
        clear_btn.add_css_class("ic-ghost");
        clear_btn.add_css_class("text-xs");
        clear_btn.set_valign(Align::Center);
        clear_btn.set_tooltip_text(Some("Clear unpinned entries"));
        header.append(&clear_btn);
        root.append(&header);

        // Filter chip bar
        let chips = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_1);
        chips.set_margin_start(style_tokens::SPACE_3);
        chips.set_margin_end(style_tokens::SPACE_3);
        let mut chip_buttons = Vec::new();
        for (kind, label) in FILTERS {
            let btn = gtk4::Button::with_label(label);
            btn.add_css_class("ic-chip");
            btn.add_css_class("text-xs");
            btn.set_valign(Align::Center);
            if kind == TypeFilter::All {
                btn.add_css_class("active");
            }
            chips.append(&btn);
            chip_buttons.push((kind, btn));
        }
        root.append(&chips);

        let sep = gtk4::Separator::new(Orientation::Horizontal);
        root.append(&sep);

        // Two-pane body: list (left) + preview (right)
        let body = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        body.set_hexpand(true);
        body.set_vexpand(true);
        body.set_margin_start(style_tokens::SPACE_3);
        body.set_margin_end(style_tokens::SPACE_3);
        body.set_margin_bottom(style_tokens::SPACE_2);

        let list_box = gtk4::ListBox::new();
        list_box.set_selection_mode(SelectionMode::None);
        list_box.add_css_class("ic-launcher-list");
        let list_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .vexpand(true)
            .width_request(330)
            .child(&list_box)
            .build();
        body.append(&list_scroll);

        let preview_box = gtk4::Box::new(Orientation::Vertical, style_tokens::SPACE_2);
        preview_box.set_hexpand(true);
        preview_box.set_vexpand(true);
        preview_box.add_css_class("bento-tile");
        body.append(&preview_box);
        root.append(&body);

        // Footer keycap hints
        let footer = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
        footer.set_margin_start(style_tokens::SPACE_4);
        footer.set_margin_end(style_tokens::SPACE_4);
        footer.set_margin_bottom(style_tokens::SPACE_2);
        footer.set_halign(Align::Center);
        footer.set_valign(Align::Center);
        for (cap, desc) in [
            (format_return_keycap(), "Paste"),
            ("↑/↓", "Select"),
            ("Esc", "Back"),
        ] {
            let k = make_keycap(cap);
            let d = gtk4::Label::new(Some(desc));
            d.add_css_class("text-xs");
            d.add_css_class("text-secondary");
            d.set_valign(Align::Center);
            d.set_margin_end(style_tokens::SPACE_2);
            footer.append(&k);
            footer.append(&d);
        }
        root.append(&footer);

        let view = Rc::new(Self {
            root,
            entry,
            list_box,
            list_scroll,
            rendered_rows: RefCell::new(Vec::new()),
            preview_box,
            count_label,
            chip_buttons,
            store,
            filter: Cell::new(TypeFilter::All),
            selected_idx: Cell::new(0),
            filtered_ids: RefCell::new(Vec::new()),
            surface,
            callbacks,
        });

        let view_clear = Rc::downgrade(&view);
        clear_btn.connect_clicked(move |_| {
            if let Some(v) = view_clear.upgrade() {
                v.store.borrow_mut().clear_unpinned();
                v.selected_idx.set(0);
                v.render();
                (v.callbacks.on_mutated)();
            }
        });

        for (kind, btn) in &view.chip_buttons {
            let view_chip = Rc::downgrade(&view);
            let chosen = *kind;
            btn.connect_clicked(move |_| {
                if let Some(v) = view_chip.upgrade() {
                    for (k, b) in &v.chip_buttons {
                        if *k == chosen {
                            b.add_css_class("active");
                        } else {
                            b.remove_css_class("active");
                        }
                    }
                    v.filter.set(chosen);
                    v.selected_idx.set(0);
                    v.list_scroll.vadjustment().set_value(0.0);
                    v.render();
                }
            });
        }

        let view_chg = Rc::downgrade(&view);
        view.entry.connect_changed(move |_| {
            if let Some(v) = view_chg.upgrade() {
                v.selected_idx.set(0);
                v.list_scroll.vadjustment().set_value(0.0);
                v.render();
            }
        });

        let view_act = Rc::downgrade(&view);
        view.entry.connect_activate(move |_| {
            if let Some(v) = view_act.upgrade() {
                v.activate_selected();
            }
        });

        view.render();
        view
    }

    pub fn move_selection(self: &Rc<Self>, delta: isize) {
        let len = self.filtered_ids.borrow().len().min(MAX_LIST_ROWS);
        if len == 0 {
            return;
        }
        let cur = self.selected_idx.get() as isize;
        let next = (cur + delta).clamp(0, (len - 1) as isize) as usize;
        if next != self.selected_idx.get() {
            self.select(next);
        }
    }

    /// Moves the `.cursor` class to row `idx`, refreshes the preview and scrolls the row into view.
    fn select(self: &Rc<Self>, idx: usize) {
        self.selected_idx.set(idx);
        let rows = self.rendered_rows.borrow();
        if rows.is_empty() {
            drop(rows);
            self.render();
            return;
        }
        for (i, row) in rows.iter().enumerate() {
            if let Some(inner) = row.child() {
                if i == idx {
                    inner.add_css_class("cursor");
                } else {
                    inner.remove_css_class("cursor");
                }
            }
        }
        if let Some(row) = rows.get(idx) {
            scroll_widget_into_view(&self.list_scroll, &self.list_box, row);
        }
        drop(rows);
        self.render_preview();
    }

    pub fn activate_selected(&self) {
        if let Some(item) = self.selected_item() {
            (self.callbacks.on_paste_item)(item);
        }
    }

    fn selected_item(&self) -> Option<ClipItem> {
        let ids = self.filtered_ids.borrow();
        let id = *ids.get(self.selected_idx.get())?;
        self.store
            .borrow()
            .items()
            .iter()
            .find(|it| it.id == id)
            .cloned()
    }

    pub fn render(self: &Rc<Self>) {
        while let Some(c) = self.list_box.first_child() {
            self.list_box.remove(&c);
        }
        self.rendered_rows.borrow_mut().clear();

        let query = self.entry.text().to_string();
        let kind = self.filter.get();
        let store = self.store.borrow();
        let blobs_dir = store.blobs_dir();
        let matches: Vec<ClipItem> = store.filter(&query, kind).into_iter().cloned().collect();
        self.count_label.set_text(&matches.len().to_string());

        let ids: Vec<u64> = matches.iter().map(|m| m.id).collect();
        *self.filtered_ids.borrow_mut() = ids;
        if matches.is_empty() {
            self.selected_idx.set(0);
        } else if self.selected_idx.get() >= matches.len() {
            self.selected_idx.set(matches.len() - 1);
        }
        let sel = self.selected_idx.get();

        let row_cls = match self.surface {
            SurfaceMode::Glass => "glass-row",
            SurfaceMode::Solid => "solid-row",
        };

        if matches.is_empty() {
            let empty = gtk4::Label::new(Some(if store.items().is_empty() {
                "Copy text or an image to build history."
            } else {
                "No matching clips."
            }));
            empty.add_css_class("text-sm");
            empty.add_css_class("text-secondary");
            empty.set_margin_top(style_tokens::SPACE_6);
            empty.set_halign(Align::Center);
            let row = gtk4::ListBoxRow::new();
            row.set_activatable(false);
            row.set_child(Some(&empty));
            self.list_box.append(&row);
            drop(store);
            self.render_preview();
            return;
        }

        for (idx, item) in matches.iter().take(MAX_LIST_ROWS).enumerate() {
            let box_row = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            box_row.add_css_class("launcher-row");
            box_row.add_css_class(row_cls);
            if idx == sel {
                box_row.add_css_class("cursor");
            }

            if let Some(rgba) = item.color_rgba(&blobs_dir) {
                box_row.append(&make_color_swatch(rgba, 16, false));
            } else {
                let icon_name = match &item.kind {
                    ClipKind::Image { .. } => "image-x-generic-symbolic",
                    ClipKind::Text(_) => match item.type_filter(&blobs_dir) {
                        TypeFilter::Link => "insert-link-symbolic",
                        TypeFilter::Color => "color-select-symbolic",
                        _ => "edit-copy-symbolic",
                    },
                };
                let icon = gtk4::Image::from_icon_name(icon_name);
                icon.add_css_class("icon-size");
                icon.add_css_class("text-secondary");
                icon.set_valign(Align::Center);
                box_row.append(&icon);
            }

            let excerpt = gtk4::Label::new(Some(&item.excerpt(&blobs_dir)));
            excerpt.set_hexpand(true);
            excerpt.set_halign(Align::Start);
            excerpt.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            excerpt.add_css_class("text-sm");
            excerpt.add_css_class("text-strong");
            box_row.append(&excerpt);

            if item.pinned {
                box_row.append(&make_badge("PIN", Some("ok")));
            }

            let click = gtk4::GestureClick::new();
            click.set_button(1);
            let view_click = Rc::downgrade(self);
            click.connect_released(move |_, n_press, _, _| {
                if let Some(v) = view_click.upgrade() {
                    if n_press >= 2 {
                        v.selected_idx.set(idx);
                        v.activate_selected();
                    } else {
                        v.select(idx);
                    }
                }
            });
            box_row.add_controller(click);

            let row_widget = gtk4::ListBoxRow::new();
            row_widget.set_child(Some(&box_row));
            self.list_box.append(&row_widget);
            self.rendered_rows.borrow_mut().push(row_widget);
        }
        drop(store);
        self.render_preview();
    }

    fn render_preview(self: &Rc<Self>) {
        while let Some(c) = self.preview_box.first_child() {
            self.preview_box.remove(&c);
        }
        let Some(item) = self.selected_item() else {
            let ph = gtk4::Label::new(Some("Nothing selected"));
            ph.add_css_class("text-sm");
            ph.add_css_class("text-secondary");
            ph.set_vexpand(true);
            ph.set_valign(Align::Center);
            ph.set_halign(Align::Center);
            self.preview_box.append(&ph);
            return;
        };
        let item = &item;
        let store = self.store.borrow();
        let blobs_dir = store.blobs_dir();
        {
            let actions = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_1);
            actions.set_valign(Align::Center);
            let paste_btn = gtk4::Button::with_label("Paste");
            paste_btn.add_css_class("primary");
            paste_btn.add_css_class("text-xs");
            paste_btn.set_valign(Align::Center);
            let item_paste = item.clone();
            let on_paste = self.callbacks.on_paste_item.clone();
            paste_btn.connect_clicked(move |_| on_paste(item_paste.clone()));
            actions.append(&paste_btn);

            let pin_btn = gtk4::Button::with_label(if item.pinned { "Unpin" } else { "Pin" });
            pin_btn.add_css_class("ic-ghost");
            pin_btn.add_css_class("text-xs");
            pin_btn.set_valign(Align::Center);
            let pin_id = item.id;
            let view_pin = Rc::downgrade(self);
            pin_btn.connect_clicked(move |_| {
                if let Some(v) = view_pin.upgrade() {
                    v.store.borrow_mut().toggle_pin(pin_id);
                    v.render();
                    (v.callbacks.on_mutated)();
                }
            });
            actions.append(&pin_btn);

            let spacer = gtk4::Box::new(Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            actions.append(&spacer);

            let del_btn = gtk4::Button::with_label("Delete");
            del_btn.add_css_class("ic-destructive");
            del_btn.add_css_class("text-xs");
            del_btn.set_valign(Align::Center);
            let del_id = item.id;
            let view_del = Rc::downgrade(self);
            del_btn.connect_clicked(move |_| {
                if let Some(v) = view_del.upgrade() {
                    v.store.borrow_mut().delete(del_id);
                    v.render();
                    (v.callbacks.on_mutated)();
                }
            });
            actions.append(&del_btn);
            self.preview_box.append(&actions);

            let content_scroll = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Automatic)
                .vscrollbar_policy(PolicyType::Automatic)
                .vexpand(true)
                .hexpand(true)
                .build();

            match &item.kind {
                ClipKind::Text(text) => {
                    let preview_text: String = if text.chars().count() > MAX_PREVIEW_CHARS {
                        let truncated: String = text.chars().take(MAX_PREVIEW_CHARS).collect();
                        format!("{truncated}\n… (truncated)")
                    } else {
                        text.clone()
                    };
                    if let Some(rgba) = item.color_rgba(&blobs_dir) {
                        let swatch_row =
                            gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
                        swatch_row.set_valign(Align::Center);
                        swatch_row.append(&make_color_swatch(rgba, 28, false));
                        let hex_lbl = gtk4::Label::new(Some(&preview_text));
                        hex_lbl.set_selectable(true);
                        hex_lbl.add_css_class("text-md");
                        hex_lbl.add_css_class("text-strong");
                        hex_lbl.add_css_class("mono");
                        swatch_row.append(&hex_lbl);
                        content_scroll.set_child(Some(&swatch_row));
                    } else {
                        let preview_lbl = gtk4::Label::new(Some(&preview_text));
                        preview_lbl.set_wrap(true);
                        preview_lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                        preview_lbl.set_xalign(0.0);
                        preview_lbl.set_yalign(0.0);
                        preview_lbl.set_selectable(true);
                        preview_lbl.add_css_class("text-sm");
                        preview_lbl.add_css_class("text-strong");
                        preview_lbl.add_css_class("mono");
                        content_scroll.set_child(Some(&preview_lbl));
                    }
                }
                ClipKind::Image { .. } => {
                    if let Some(bytes) = store.load_blob(item)
                        && let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes))
                    {
                        let pic = gtk4::Picture::for_paintable(&tex);
                        pic.set_can_shrink(true);
                        pic.set_halign(Align::Center);
                        pic.set_valign(Align::Center);
                        content_scroll.set_child(Some(&pic));
                    } else {
                        let missing = gtk4::Label::new(Some("Image preview unavailable"));
                        missing.add_css_class("text-sm");
                        missing.add_css_class("text-secondary");
                        content_scroll.set_child(Some(&missing));
                    }
                }
            }
            self.preview_box.append(&content_scroll);

            // Metadata bar
            let meta = gtk4::Box::new(Orientation::Horizontal, style_tokens::SPACE_2);
            let mime_lbl = gtk4::Label::new(Some(item.mime()));
            mime_lbl.add_css_class("text-xs");
            mime_lbl.add_css_class("text-secondary");
            mime_lbl.add_css_class("mono");
            mime_lbl.set_hexpand(true);
            mime_lbl.set_halign(Align::Start);
            mime_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            meta.append(&mime_lbl);

            let size_text = match &item.kind {
                ClipKind::Text(t) => {
                    format!("{} chars · {}", t.chars().count(), format_bytes(t.len()))
                }
                ClipKind::Image { size_bytes, .. } => format_bytes(*size_bytes),
            };
            let size_lbl = gtk4::Label::new(Some(&size_text));
            size_lbl.add_css_class("text-xs");
            size_lbl.add_css_class("numeric");
            size_lbl.add_css_class("text-secondary");
            meta.append(&size_lbl);

            let time_str = glib::DateTime::from_unix_local(item.copied_at)
                .ok()
                .and_then(|dt| dt.format("%H:%M").ok())
                .map(|g| g.to_string())
                .unwrap_or_default();
            if !time_str.is_empty() {
                let t_lbl = gtk4::Label::new(Some(&time_str));
                t_lbl.add_css_class("text-xs");
                t_lbl.add_css_class("numeric");
                t_lbl.add_css_class("text-secondary");
                meta.append(&t_lbl);
            }
            self.preview_box.append(&meta);
        }
    }
}

/// Copies `bytes` with `mime` PLUS `application/x-islandcast-source` via GDK clipboard so
/// `data_control::Watcher` ignores Islandcast's own selection with zero self-echo loop.
pub fn copy_bytes_with_self_marker(display: &gdk::Display, mime: &str, bytes: Vec<u8>) -> bool {
    let payload = glib::Bytes::from_owned(bytes);
    let marker = gdk::ContentProvider::for_bytes(SELF_MARKER, &glib::Bytes::from_static(b"1"));
    let providers = if mime.starts_with("text/") {
        vec![
            gdk::ContentProvider::for_bytes("text/plain;charset=utf-8", &payload),
            gdk::ContentProvider::for_bytes("text/plain", &payload),
            marker,
        ]
    } else {
        vec![gdk::ContentProvider::for_bytes(mime, &payload), marker]
    };
    let union = gdk::ContentProvider::new_union(&providers);
    display.clipboard().set_content(Some(&union)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::test_support::{host, pump_until};
    use islandcast_linux::data_control::Clip;

    #[gtk4::test]
    fn arrow_keys_scroll_the_selected_clip_into_view() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ClipboardStore::open_at(dir.path().join("clip"), 100, 30, 1_000_000);
        for i in 0..40 {
            store.push_clip(Clip::Text(format!("clip number {i:02}")), 1_000_000 + i);
        }
        let view = ClipboardView::new(
            Rc::new(RefCell::new(store)),
            Finish::Graphite,
            SurfaceMode::Solid,
            ClipboardCallbacks {
                on_back: Rc::new(|| {}),
                on_paste_item: Rc::new(|_| {}),
                on_mutated: Rc::new(|| {}),
            },
        );
        let win = host(&view.root, 750, 320);
        let scroll = view
            .list_box
            .ancestor(gtk4::ScrolledWindow::static_type())
            .and_downcast::<gtk4::ScrolledWindow>()
            .expect("clip list scroller");
        let adj = scroll.vadjustment();
        assert!(pump_until(|| adj.page_size() > 0.0));
        for _ in 0..20 {
            view.move_selection(1);
        }
        assert!(
            pump_until(|| adj.value() > 0.0),
            "Down x20 left the clip list at the top"
        );
        let scrolled = adj.value();
        for _ in 0..20 {
            view.move_selection(-1);
        }
        assert!(pump_until(|| adj.value() < scrolled));
        win.destroy();
    }
}
