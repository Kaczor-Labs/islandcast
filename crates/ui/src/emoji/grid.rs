// Ported from Tinycast, Tinycast/Features/Emoji/UI/EmojiGridView.swift and Tinycast/Features/Emoji/UI/EmojiScreen.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{ops::Range, rc::Rc};

use gpui_kit::{ListAlignment, ListOffset, ListState, px};
use islandcast_core::emoji::{
    self, Catalog, Columns, Direction, Entry, Filter, Group, Library, Results, Section,
    SelectionAnchor,
};

use super::LibraryChange;

#[derive(Clone, Debug)]
pub(crate) enum Row {
    Heading(Group, usize),
    Cells {
        group: Group,
        entries: Range<usize>,
        last: bool,
    },
}

#[derive(Default)]
struct Content {
    entries: Vec<Entry>,
    sections: Vec<(Group, Range<usize>)>,
    rows: Rc<Vec<Row>>,
    empty_message: &'static str,
}

impl Content {
    fn from_sections(sections: Vec<Section<'_>>, columns: Columns) -> Self {
        let mut content = Self::default();
        let mut rows = Vec::new();
        for section in sections {
            let count = section.entries.len();
            let start = section.start;
            let end = start + count;
            content.entries.extend(section.entries.into_iter().copied());
            content.sections.push((section.group, start..end));
            rows.push(Row::Heading(section.group, count));
            for row in (start..end).step_by(columns.count()) {
                let row_end = (row + columns.count()).min(end);
                rows.push(Row::Cells {
                    group: section.group,
                    entries: row..row_end,
                    last: row_end == end,
                });
            }
        }
        content.rows = Rc::new(rows);
        content
    }

    fn section(&self, group: Group) -> Option<(usize, Vec<&Entry>)> {
        let (_, range) = self.sections.iter().find(|(kind, _)| *kind == group)?;
        Some((range.start, self.entries[range.clone()].iter().collect()))
    }
}

pub(crate) struct Grid {
    content: Content,
    selection: usize,
    pub columns: Columns,
    pub list: ListState,
}

impl Grid {
    pub fn new(
        catalog: Option<&Catalog>,
        filter: Filter,
        columns: Columns,
        library: &Library,
    ) -> Self {
        let mut grid = Self {
            content: Content::default(),
            selection: 0,
            columns,
            list: ListState::new(0, ListAlignment::Top, px(120.0)),
        };
        grid.refresh(emoji::results(catalog, "", filter, columns, library), None);
        grid
    }

    pub fn refresh(&mut self, results: Results<'_>, change: Option<LibraryChange>) {
        let content = match results {
            Results::Loading => Content {
                empty_message: "Loading emoji…",
                ..Content::default()
            },
            Results::Empty => Content {
                empty_message: "No emoji found",
                ..Content::default()
            },
            Results::Sections(sections) => Content::from_sections(sections, self.columns),
        };
        self.selection = match change {
            None => 0,
            Some(change) => self.reconciled(&content, change),
        }
        .min(content.entries.len().saturating_sub(1));
        if content.rows.len() != self.content.rows.len() || change.is_none() {
            self.list.reset(content.rows.len());
        }
        self.content = content;
        if change.is_none() {
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.0),
            });
        } else {
            self.reveal_selection();
        }
    }

    pub fn zoom(&mut self, columns: Columns, results: Results<'_>) {
        self.columns = columns;
        self.refresh(results, Some(LibraryChange::Use));
        self.list.remeasure();
    }

    fn reconciled(&self, content: &Content, change: LibraryChange) -> usize {
        let (group, anchor) = match change {
            LibraryChange::Use => (Group::FrequentlyUsed, SelectionAnchor::Glyph),
            LibraryChange::TogglePin => (Group::Pinned, SelectionAnchor::Slot),
            LibraryChange::MovePin => (Group::Pinned, SelectionAnchor::Glyph),
        };
        let before = self.content.section(group);
        let after = content.section(group);
        let Some(start) = before.as_ref().or(after.as_ref()).map(|(start, _)| *start) else {
            return self.selection;
        };
        emoji::reconcile_selection(
            self.selection,
            start,
            before
                .as_ref()
                .map_or(&[], |(_, entries)| entries.as_slice()),
            after
                .as_ref()
                .map_or(&[], |(_, entries)| entries.as_slice()),
            anchor,
        )
    }

    pub fn selected(&self) -> Option<Entry> {
        self.content.entries.get(self.selection).copied()
    }

    pub fn selection(&self) -> usize {
        self.selection
    }

    pub fn rows(&self) -> Rc<Vec<Row>> {
        self.content.rows.clone()
    }

    pub fn entries(&self, range: Range<usize>) -> &[Entry] {
        self.content.entries.get(range).unwrap_or_default()
    }

    pub fn empty_message(&self) -> &'static str {
        self.content.empty_message
    }

    pub fn select(&mut self, index: usize) {
        if index < self.content.entries.len() {
            self.selection = index;
        }
    }

    pub fn step(&mut self, direction: Direction) -> bool {
        if matches!(direction, Direction::Left | Direction::Right)
            && self.content.entries.len() <= 1
        {
            return false;
        }
        let lengths: Vec<_> = self
            .content
            .sections
            .iter()
            .map(|(_, range)| range.len())
            .collect();
        if let Some(next) = emoji::move_selection(self.selection, direction, &lengths, self.columns)
        {
            self.selection = next;
            self.reveal_selection();
        }
        true
    }

    fn reveal_selection(&self) {
        if let Some(row) = self.content.rows.iter().position(
            |row| matches!(row, Row::Cells { entries, .. } if entries.contains(&self.selection)),
        ) {
            // Keep the first section's title visible when returning to its first row.
            self.list
                .scroll_to_reveal_item(if row == 1 { 0 } else { row });
        }
    }
}
