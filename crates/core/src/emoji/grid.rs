// Ported from Tinycast, Tinycast/Features/Emoji/Model/EmojiGridGeometry.swift, Tinycast/Features/Emoji/UI/EmojiGridView.swift and Tinycast/Features/Emoji/UI/EmojiScreen.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::HashSet;

use super::{Catalog, Category, Columns, Entry, Library};

/// Sections that can be chosen from the category menu.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Filter {
    #[default]
    All,
    Pinned,
    FrequentlyUsed,
    Category(Category),
}

impl Filter {
    /// Category menu choices in display order.
    pub fn choices() -> impl Iterator<Item = Self> {
        [Self::All, Self::Pinned, Self::FrequentlyUsed]
            .into_iter()
            .chain(Category::ALL.into_iter().map(Self::Category))
    }

    /// English label for the chosen category.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::All => "All Categories",
            Self::Pinned => "Pinned",
            Self::FrequentlyUsed => "Frequently Used",
            Self::Category(category) => category.title(),
        }
    }
}

/// A populated section in the picker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Pinned,
    FrequentlyUsed,
    Category(Category),
    Search,
}

impl Group {
    /// English section heading.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::FrequentlyUsed => "Frequently Used",
            Self::Category(category) => category.title(),
            Self::Search => "Results",
        }
    }
}

/// Contiguous cells in a section, indexed from the start of the entire grid.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Section<'a> {
    pub group: Group,
    pub start: usize,
    pub entries: Vec<&'a Entry>,
}

/// The picker state for the current catalog and query.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Results<'a> {
    Loading,
    Empty,
    Sections(Vec<Section<'a>>),
}

/// Produces browse sections or ranked search filtered after the global cap.
#[must_use]
pub fn results<'a>(
    catalog: Option<&'a Catalog>,
    query: &str,
    filter: Filter,
    columns: Columns,
    library: &Library,
) -> Results<'a> {
    let Some(catalog) = catalog.filter(|catalog| !catalog.entries().is_empty()) else {
        return Results::Loading;
    };
    let pins = || library.pins.iter().filter_map(|glyph| catalog.entry(glyph));
    let recent = || {
        library
            .usage
            .iter()
            .filter_map(|used| catalog.entry(&used.glyph))
            .take(columns.count() * 2)
    };
    let category_entries = |category| {
        catalog
            .entries()
            .iter()
            .filter(move |entry| entry.category() == category)
    };

    let mut sections = Vec::new();
    let mut start = 0;
    let mut append = |group, entries: Vec<_>| {
        if !entries.is_empty() {
            let count = entries.len();
            sections.push(Section {
                group,
                start,
                entries,
            });
            start += count;
        }
    };
    if query.trim().is_empty() {
        if matches!(filter, Filter::All | Filter::Pinned) {
            append(Group::Pinned, pins().collect());
        }
        if matches!(filter, Filter::All | Filter::FrequentlyUsed) {
            append(Group::FrequentlyUsed, recent().collect());
        }
        for category in Category::ALL {
            if filter == Filter::All || filter == Filter::Category(category) {
                append(
                    Group::Category(category),
                    category_entries(category).collect(),
                );
            }
        }
    } else {
        let mut entries = catalog.search(query, &library.usage);
        match filter {
            Filter::All => {}
            Filter::Category(category) => entries.retain(|entry| entry.category() == category),
            Filter::Pinned => {
                let allowed: HashSet<_> = pins().map(Entry::glyph).collect();
                entries.retain(|entry| allowed.contains(entry.glyph()));
            }
            Filter::FrequentlyUsed => {
                let allowed: HashSet<_> = recent().map(Entry::glyph).collect();
                entries.retain(|entry| allowed.contains(entry.glyph()));
            }
        }
        append(Group::Search, entries);
    }
    if sections.is_empty() {
        Results::Empty
    } else {
        Results::Sections(sections)
    }
}

/// Direction of a single keyboard move in the grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Finds the next flat selection, returning no move for an invalid index or grid edge.
#[must_use]
pub fn move_selection(
    index: usize,
    direction: Direction,
    section_lengths: &[usize],
    columns: Columns,
) -> Option<usize> {
    let columns = columns.count();
    let total = section_lengths
        .iter()
        .copied()
        .fold(0, usize::saturating_add);
    if index >= total {
        return None;
    }
    match direction {
        Direction::Left => return index.checked_sub(1),
        Direction::Right => return index.checked_add(1).filter(|&next| next < total),
        Direction::Up | Direction::Down => {}
    }

    let mut rows = section_lengths
        .iter()
        .scan(0usize, |start, &count| {
            let end = start.saturating_add(count);
            let section = *start..end;
            *start = end;
            Some(section)
        })
        .flat_map(|section| {
            let end = section.end;
            section
                .step_by(columns)
                .map(move |start| start..start.saturating_add(columns).min(end))
        });
    let mut previous = None;
    while let Some(row) = rows.next() {
        if row.contains(&index) {
            let neighbor = if direction == Direction::Up {
                previous
            } else {
                rows.next()
            }?;
            return Some(
                neighbor
                    .start
                    .saturating_add(index - row.start)
                    .min(neighbor.end - 1),
            );
        }
        previous = Some(row);
    }
    None
}

/// Selection behavior when a leading section is rewritten.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionAnchor {
    /// Keeps the slot after removing the selected pin.
    Slot,
    /// Follows a selected glyph as recents are reordered, with the slot as a fallback.
    Glyph,
}

/// Updates a flat selection after a section changes length or reorders its cells.
#[must_use]
pub fn reconcile_selection(
    index: usize,
    start: usize,
    previous: &[&Entry],
    current: &[&Entry],
    anchor: SelectionAnchor,
) -> usize {
    let Some(offset) = index.checked_sub(start) else {
        return index;
    };
    let Some(selected) = previous.get(offset) else {
        return index
            .saturating_sub(previous.len())
            .saturating_add(current.len());
    };
    let offset = if anchor == SelectionAnchor::Glyph {
        current
            .iter()
            .position(|entry| entry.glyph() == selected.glyph())
            .unwrap_or(offset)
    } else {
        offset
    };
    start.saturating_add(offset.min(current.len().saturating_sub(1)))
}
