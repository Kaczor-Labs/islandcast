//! The launcher's rules: what it lists, how a query ranks it, where it scrolls and what a row does.

mod calculator;
mod menu;
mod system_action;

pub use calculator::{Calculation, calculate};
pub use menu::{Command, FavoritePosition, Menu, MenuItem, app_menu, calculation_menu, entry_menu};
pub use system_action::{Confirmation, SystemAction, Tint};

use crate::{Preferences, Rect};

/// The open panel's size in AppKit points, the reference launcher's.
pub const PANEL_WIDTH: f64 = 750.0;
pub const PANEL_HEIGHT: f64 = 475.0;

/// How many used entries Suggestions offers while the search field is empty.
const SUGGESTION_LIMIT: usize = 5;

/// The open panel's frame: the resting pill's horizontal centre and top edge.
pub fn panel_frame(pill: Rect) -> Rect {
    Rect {
        x: (pill.x + (pill.width - PANEL_WIDTH) / 2.0).floor(),
        y: pill.y + pill.height - PANEL_HEIGHT,
        width: PANEL_WIDTH,
        height: PANEL_HEIGHT,
    }
}

/// What a row is, which decides its label, its section and its primary action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Application,
    SystemAction(SystemAction),
}

impl Kind {
    /// The muted word at the row's trailing edge.
    pub fn label(self) -> &'static str {
        match self {
            Self::Application => "Application",
            Self::SystemAction(_) => "System Action",
        }
    }

    pub fn section_title(self) -> &'static str {
        match self {
            Self::Application => "Applications",
            Self::SystemAction(_) => "System Actions",
        }
    }

    /// The primary action's name in the action bar and the actions menu.
    pub fn open_verb(self) -> &'static str {
        match self {
            Self::Application => "Open Application",
            Self::SystemAction(_) => "Run System Action",
        }
    }
}

/// One thing the launcher can open or run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    id: String,
    title: String,
    kind: Kind,
}

impl Entry {
    /// An application, identified by its absolute bundle path.
    pub fn application(path: String, name: String) -> Self {
        Self {
            id: path,
            title: name,
            kind: Kind::Application,
        }
    }

    pub fn system_action(action: SystemAction) -> Self {
        Self {
            id: action.id(),
            title: action.title(),
            kind: Kind::SystemAction(action),
        }
    }

    /// The identity stored in favourites and usage: a bundle path or a system action's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }
}

/// One selectable row. An entry is named by its index in the catalog the listing was built from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Calculation(Calculation),
    Entry(usize),
}

/// A titled group of rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// What the launcher shows for `query`, top to bottom.
///
/// An empty query lists Favorites, Suggestions, then every remaining entry by kind. A typed one
/// lists the calculator's answer, if it is arithmetic, then the ranked matches.
pub fn listing(entries: &[Entry], query: &str, preferences: &Preferences) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut add = |title, rows: Vec<Row>| {
        if !rows.is_empty() {
            sections.push(Section { title, rows });
        }
    };
    if !query.trim().is_empty() {
        add(
            "Calculator",
            calculate(query).map(Row::Calculation).into_iter().collect(),
        );
        add("Results", rank(entries, query, preferences));
        return sections;
    }

    let index_of = |id: &str| entries.iter().position(|entry| entry.id == id);
    let favorites: Vec<usize> = preferences
        .favorites
        .iter()
        .filter_map(|id| index_of(id))
        .collect();
    let mut used: Vec<_> = preferences
        .usage
        .iter()
        .filter(|(_, usage)| usage.count > 0)
        .filter_map(|(id, usage)| Some((usage, index_of(id)?)))
        .filter(|(_, index)| !favorites.contains(index))
        .collect();
    used.sort_by(|(a, a_index), (b, b_index)| {
        (b.count, b.last_used, a_index).cmp(&(a.count, a.last_used, b_index))
    });
    let suggestions: Vec<usize> = used
        .into_iter()
        .map(|(_, index)| index)
        .take(SUGGESTION_LIMIT)
        .collect();

    let mut applications: Vec<usize> = Vec::new();
    let mut actions: Vec<usize> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if favorites.contains(&index) || suggestions.contains(&index) {
            continue;
        }
        match entry.kind {
            Kind::Application => applications.push(index),
            Kind::SystemAction(_) => actions.push(index),
        }
    }
    applications.sort_by_cached_key(|&index| (entries[index].title.to_lowercase(), index));

    let rows = |indexes: Vec<usize>| indexes.into_iter().map(Row::Entry).collect();
    add("Favorites", rows(favorites));
    add("Suggestions", rows(suggestions));
    add(Kind::Application.section_title(), rows(applications));
    add(
        Kind::SystemAction(SystemAction::LockScreen).section_title(),
        rows(actions),
    );
    sections
}

/// Matching entries, best first: exact, prefix, word prefix, substring, then letters in order.
/// More used entries win ties, then names and ids.
fn rank(entries: &[Entry], query: &str, preferences: &Preferences) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut ranked: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let title = entry.title.to_lowercase();
            let score = match_score(&title, &query)?;
            let uses = preferences
                .usage
                .get(&entry.id)
                .map_or(0, |usage| usage.count);
            Some((score, u32::MAX - uses, title, &entry.id, index))
        })
        .collect();
    ranked.sort_unstable();
    ranked
        .into_iter()
        .map(|(.., index)| Row::Entry(index))
        .collect()
}

fn match_score(title: &str, query: &str) -> Option<(u8, usize)> {
    if title == query {
        return Some((0, 0));
    }
    if title.starts_with(query) {
        return Some((1, 0));
    }
    if title
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| word.starts_with(query))
    {
        return Some((2, 0));
    }
    if title.contains(query) {
        return Some((3, 0));
    }

    let mut letters = title.chars().enumerate();
    let mut start = None;
    let mut span = 0;
    for wanted in query.chars() {
        let (position, _) = letters.find(|&(_, letter)| letter == wanted)?;
        span = position - *start.get_or_insert(position);
    }
    Some((4, span))
}

/// The scroll offset that shows content between `top` and `bottom` inside a viewport whose first
/// `top_clear` and last `bottom_clear` points are covered by the header and the action bar.
/// Returns `offset` unchanged when the content is already clear of both.
pub fn scroll_to_reveal(
    offset: f64,
    (top, bottom): (f64, f64),
    viewport: f64,
    (top_clear, bottom_clear): (f64, f64),
) -> f64 {
    if top < offset + top_clear {
        top - top_clear
    } else if bottom > offset + viewport - bottom_clear {
        bottom - viewport + bottom_clear
    } else {
        offset
    }
}

/// How the list dissolves under the header and the action bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeDissolve {
    /// The panel's height: the list scrolls under both bars.
    pub height: f64,
    /// The length of the band at each edge.
    pub top_band: f64,
    pub bottom_band: f64,
    /// How much content is scrolled out beyond each edge.
    pub hidden_above: f64,
    pub hidden_below: f64,
}

impl EdgeDissolve {
    /// The lowest opacity the middle of each band reaches once a full band is scrolled out.
    const TOP_FLOOR: f64 = 0.15;
    const BOTTOM_FLOOR: f64 = 0.25;

    /// The opacity of content `y` points below the panel's top edge: clear at both edges, opaque
    /// between the bands, and fainter in a band the more content is hidden beyond it. A list that
    /// fits is opaque everywhere.
    pub fn opacity(&self, y: f64) -> f32 {
        if self.hidden_above <= 0.0 && self.hidden_below <= 0.0 {
            return 1.0;
        }
        let middle = |floor: f64, hidden: f64, band: f64| {
            1.0 - (1.0 - floor) * (hidden / band).clamp(0.0, 1.0)
        };
        let band = |distance: f64, length: f64, middle: f64| {
            let half = length / 2.0;
            if distance >= length {
                1.0
            } else if distance >= half {
                middle + (1.0 - middle) * (distance - half) / half
            } else {
                middle * (distance / half).max(0.0)
            }
        };
        let top = band(
            y,
            self.top_band,
            middle(Self::TOP_FLOOR, self.hidden_above, self.top_band),
        );
        let bottom = band(
            self.height - y,
            self.bottom_band,
            middle(Self::BOTTOM_FLOOR, self.hidden_below, self.bottom_band),
        );
        top.min(bottom) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str) -> Entry {
        Entry::application(id.into(), name.into())
    }

    fn titles<'a>(entries: &'a [Entry], section: &Section) -> Vec<&'a str> {
        section
            .rows
            .iter()
            .map(|row| match row {
                Row::Entry(index) => entries[*index].title(),
                Row::Calculation(_) => "calculation",
            })
            .collect()
    }

    fn catalog() -> Vec<Entry> {
        vec![
            app("/a/notes", "Notes"),
            app("/a/mail", "Mail"),
            app("/a/calendar", "Calendar"),
            Entry::system_action(SystemAction::LockScreen),
            Entry::system_action(SystemAction::Volume(50)),
        ]
    }

    #[test]
    fn an_empty_query_lists_every_entry_once_by_kind() {
        let entries = catalog();
        let sections = listing(&entries, "  ", &Preferences::default());
        let shown: Vec<_> = sections
            .iter()
            .map(|section| (section.title, titles(&entries, section)))
            .collect();
        assert_eq!(
            shown,
            [
                ("Applications", vec!["Calendar", "Mail", "Notes"]),
                ("System Actions", vec!["Lock Screen", "Set Volume to 50%"]),
            ]
        );
    }

    #[test]
    fn favourites_and_used_entries_lead_and_leave_their_kind_sections() {
        let entries = catalog();
        let mut preferences = Preferences::default();
        preferences.toggle_favorite("/a/mail");
        preferences.toggle_favorite("/a/gone");
        preferences.record_use("/a/mail", 5);
        preferences.record_use("system-action:lock-screen", 1);
        preferences.record_use("/a/notes", 2);
        preferences.record_use("/a/notes", 3);
        let sections = listing(&entries, "", &preferences);
        let shown: Vec<_> = sections
            .iter()
            .map(|section| (section.title, titles(&entries, section)))
            .collect();
        assert_eq!(
            shown,
            [
                ("Favorites", vec!["Mail"]),
                ("Suggestions", vec!["Notes", "Lock Screen"]),
                ("Applications", vec!["Calendar"]),
                ("System Actions", vec!["Set Volume to 50%"]),
            ]
        );
    }

    #[test]
    fn suggestions_stop_at_five() {
        let entries: Vec<_> = (0..8)
            .map(|index| app(&format!("/a/{index}"), &format!("App {index}")))
            .collect();
        let mut preferences = Preferences::default();
        for (index, entry) in entries.iter().enumerate() {
            preferences.record_use(entry.id(), index as u64);
        }
        let sections = listing(&entries, "", &preferences);
        assert_eq!(sections[0].title, "Suggestions");
        // Equal counts: the most recently used lead.
        assert_eq!(
            titles(&entries, &sections[0]),
            ["App 7", "App 6", "App 5", "App 4", "App 3"]
        );
    }

    #[test]
    fn a_query_ranks_exact_prefix_word_substring_and_gapped_matches_in_that_order() {
        let entries = [
            app("editor", "Text Editor"),
            app("viewer", "Plain Text Viewer"),
            app("game", "The Example Game"),
            app("text", "Text"),
            app("gaps", "T e x t"),
            app("context", "Context"),
        ];
        let ranked = |query| {
            let sections = listing(&entries, query, &Preferences::default());
            sections
                .first()
                .map(|section| titles(&entries, section).join(", "))
                .unwrap_or_default()
        };
        assert_eq!(
            ranked(" tEXT "),
            "Text, Text Editor, Plain Text Viewer, Context, T e x t"
        );
        assert_eq!(ranked("tev"), "Plain Text Viewer");
        assert_eq!(ranked("terminal"), "");
    }

    #[test]
    fn use_breaks_ties_between_equal_matches() {
        let entries = [app("/a/mail", "Mail"), app("/a/maps", "Maps")];
        let mut preferences = Preferences::default();
        preferences.record_use("/a/maps", 1);
        let sections = listing(&entries, "ma", &preferences);
        assert_eq!(titles(&entries, &sections[0]), ["Maps", "Mail"]);
    }

    #[test]
    fn arithmetic_leads_the_results_with_its_answer() {
        let entries = catalog();
        let sections = listing(&entries, "12*4.5", &Preferences::default());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].title, "Calculator");
        assert!(matches!(
            &sections[0].rows[..],
            [Row::Calculation(calculation)] if calculation.answer == "54"
        ));
    }

    #[test]
    fn the_panel_keeps_the_pills_centre_and_top_edge() {
        let pill = Rect {
            x: -940.,
            y: 845.,
            width: 96.,
            height: 24.,
        };
        let panel = panel_frame(pill);
        assert_eq!(panel.x + panel.width / 2., pill.x + pill.width / 2.);
        assert_eq!(panel.y + panel.height, pill.y + pill.height);
        assert_eq!((panel.width, panel.height), (PANEL_WIDTH, PANEL_HEIGHT));
    }

    #[test]
    fn scrolling_moves_only_as_far_as_the_selection_needs() {
        let reveal = |offset, row| scroll_to_reveal(offset, row, 475.0, (46.0, 52.0));
        // Already between the bars.
        assert_eq!(reveal(100.0, (200.0, 238.0)), 100.0);
        // Under the action bar: its bottom edge comes up to the bar's top.
        assert_eq!(reveal(0.0, (420.0, 458.0)), 35.0);
        // Under the header: its top edge comes down to the header's bottom.
        assert_eq!(reveal(300.0, (320.0, 358.0)), 274.0);
    }

    #[test]
    fn the_list_dissolves_only_where_content_is_hidden() {
        let resting = EdgeDissolve {
            height: 475.0,
            top_band: 78.0,
            bottom_band: 80.0,
            hidden_above: 0.0,
            hidden_below: 0.0,
        };
        assert_eq!(resting.opacity(470.0), 1.0, "a list that fits never fades");

        let scrollable = EdgeDissolve {
            hidden_below: 300.0,
            ..resting
        };
        assert_eq!(
            scrollable.opacity(60.0),
            1.0,
            "the top rests against its edge"
        );
        assert_eq!(scrollable.opacity(300.0), 1.0);
        assert_eq!(scrollable.opacity(435.0), 0.25);
        assert_eq!(scrollable.opacity(475.0), 0.0);
        assert!(scrollable.opacity(415.0) > scrollable.opacity(455.0));

        let scrolled = EdgeDissolve {
            hidden_above: 200.0,
            ..scrollable
        };
        assert!((scrolled.opacity(39.0) - 0.15).abs() < 1e-6);
        assert_eq!(scrolled.opacity(78.0), 1.0);
    }
}
