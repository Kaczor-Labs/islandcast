// Ported from Tinycast, Tinycast/Features/Emoji/UI/EmojiScreen.swift, Tinycast/Features/Emoji/Model/EmojiCatalog.swift and Tinycast/Palette/RootPaletteView.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use gpui_kit::ScrollHandle;
use islandcast_core::emoji::{Action, Category, Filter, Paste, PinMove, Zoom};
use islandcast_core::launcher::menu::SearchQuery;

use super::{Picker, Session};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Categories,
    Actions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Filter(Filter),
    Deliver(Action),
    TogglePin,
    MovePin(PinMove),
    Zoom(Zoom),
}

pub(crate) struct Item {
    pub choice: Choice,
    pub title: String,
    pub icon: &'static str,
    pub chord: &'static str,
    pub separator: bool,
    pub enabled: bool,
}

pub(crate) struct PickerMenu {
    pub surface: Surface,
    pub query: String,
    pub selection: usize,
    pub scroll: ScrollHandle,
}

impl PickerMenu {
    pub fn new(surface: Surface, filter: Filter) -> Self {
        Self {
            surface,
            query: String::new(),
            selection: match surface {
                Surface::Categories => Filter::choices()
                    .position(|choice| choice == filter)
                    .unwrap_or_default(),
                Surface::Actions => 0,
            },
            scroll: ScrollHandle::new(),
        }
    }

    pub fn items(&self, picker: &Picker, session: &Session) -> Vec<Item> {
        let items = match self.surface {
            Surface::Categories => Filter::choices()
                .map(|filter| Item {
                    choice: Choice::Filter(filter),
                    title: filter.title().into(),
                    icon: filter_icon(filter),
                    chord: "",
                    separator: filter == Filter::Pinned,
                    enabled: true,
                })
                .collect(),
            Surface::Actions => actions(picker, session),
        };
        let query = SearchQuery::new(&self.query);
        let mut pending_separator = false;
        items
            .into_iter()
            .filter_map(|mut item| {
                pending_separator |= item.separator;
                query.score(&item.title)?;
                item.separator = std::mem::take(&mut pending_separator);
                Some(item)
            })
            .collect()
    }
}

fn actions(picker: &Picker, session: &Session) -> Vec<Item> {
    let Some(entry) = session.grid.selected() else {
        return Vec::new();
    };
    let pins: Vec<_> = picker
        .library
        .pins
        .iter()
        .filter(|glyph| {
            picker
                .catalog
                .as_ref()
                .is_some_and(|catalog| catalog.entry(glyph).is_some())
        })
        .collect();
    let position = pins
        .iter()
        .position(|glyph| glyph.as_str() == entry.glyph());
    let noun = if entry.category().is_symbol() {
        "Symbol"
    } else {
        "Emoji"
    };
    let (toggle, icon) = if position.is_some() {
        ("Unpin", "pin.slash")
    } else {
        ("Pin", "pin")
    };
    let mut items = Vec::new();
    let mut add = |choice, title, icon, chord, separator, enabled| {
        items.push(Item {
            choice,
            title,
            icon,
            chord,
            separator,
            enabled,
        })
    };
    add(
        Choice::Deliver(Action::Paste(Paste::Close)),
        session.paste_title.to_string(),
        "doc.on.clipboard",
        "↵",
        false,
        true,
    );
    add(
        Choice::Deliver(Action::Copy),
        "Copy to Clipboard".into(),
        "doc.on.doc",
        "⌘↵",
        false,
        true,
    );
    add(
        Choice::Deliver(Action::Paste(Paste::KeepOpen)),
        "Paste and Keep Window Open".into(),
        "macwindow",
        "⌥↵",
        false,
        true,
    );
    add(
        Choice::TogglePin,
        format!("{toggle} {noun}"),
        icon,
        "⌘.",
        true,
        true,
    );
    if let Some(position) = position {
        add(
            Choice::MovePin(PinMove::Up),
            "Move Up in Pinned".into(),
            "arrow.up",
            "⌥⌘↑",
            false,
            position > 0,
        );
        add(
            Choice::MovePin(PinMove::Down),
            "Move Down in Pinned".into(),
            "arrow.down",
            "⌥⌘↓",
            false,
            position + 1 < pins.len(),
        );
    }
    for (zoom, title, icon, chord) in [
        (Zoom::ActualSize, "Actual Size", "magnifyingglass", "⌘0"),
        (Zoom::In, "Zoom In", "plus.magnifyingglass", "⌘+"),
        (Zoom::Out, "Zoom Out", "minus.magnifyingglass", "⌘-"),
    ] {
        let columns = session.grid.columns;
        add(
            Choice::Zoom(zoom),
            title.into(),
            icon,
            chord,
            zoom == Zoom::ActualSize,
            columns.zoom(zoom, picker.preferences.columns) != columns,
        );
    }
    items
}

pub(crate) fn filter_icon(filter: Filter) -> &'static str {
    match filter {
        Filter::All => "square.grid.3x3.square",
        Filter::Pinned => "pin",
        Filter::FrequentlyUsed => "clock",
        Filter::Category(category) => match category {
            Category::SmileysAndPeople => "face.smiling",
            Category::AnimalsAndNature => "pawprint",
            Category::FoodAndDrink => "pizza.slice",
            Category::Activity => "gamecontroller",
            Category::TravelAndPlaces => "paperplane",
            Category::Objects => "lightbulb",
            Category::Symbols => "number.sign",
            Category::Flags => "flag",
            Category::Arrows => "arrow.up.right",
            Category::Currency => "dollarsign",
            Category::Math => "squareroot",
            Category::ShapesAndPunctuation => "triangle",
            Category::CjkSymbols => "globe",
            Category::KeysAndTechnical => "command",
        },
    }
}
