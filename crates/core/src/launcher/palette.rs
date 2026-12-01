// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/UI/LauncherScreen.swift, the section order of
// Tinycast/Features/Launcher/UI/LauncherList.swift, the key handling and menu state of
// Tinycast/Palette/RootPaletteView.swift, and the launch and copy rules of
// Tinycast/Features/Launcher/UI/LauncherCoordinator.swift and
// Tinycast/Features/Calculator/UI/CalculatorCoordinator.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source spreads this over a SwiftUI view, a screen value and three
// coordinators that act at once. Here one value owns the state and returns what the app must
// do as `Effect`s, so every rule runs in a test without a screen and without launching,
// quitting or copying anything. ⌘1…⌘0 arrive as digits rather than key codes, because gpui
// reports keys by name. The menus are drawn inside the launcher's window, so the arrow and
// delete keys the source swallows while a menu is open stay with the menu's own field. Meetings, colors, files, fallbacks, argument fields, the compact bar
// and input-method composition are left out with the features they belong to.

//! The launcher's state: what is listed, what is highlighted, and what each key does.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::aliases::Aliases;
use super::app_hotkeys::AppHotkeys;

use super::command::Command;
use super::compact_bar::{CompactBar, Edit};
use super::escape::EscapeAction;
use super::favorites::{self, Favorites};
use super::index::{Entry, Index, Kind, Stores};
use super::menu::{self, FavoriteActions, MenuAction, MenuContent, SearchQuery};
use super::order::CategoryQuery;
use super::ranking::RankingStore;
use super::search_text::SearchSensitivity;
use super::shortcut::{Modifiers, PaletteShortcut};
use super::system_action::SystemAction;
use super::visibility::Visibility;
use crate::downloads_extras::inline::{
    self, Action, Answer, Calculation, NumberFormat, Rates, Value,
};
use crate::file_search::{self, Action as FileAction, Hit};
use crate::settings::general::{CalcNumberStyle, EscapeKeyBehavior, Preferences};

/// What the app must do after the launcher handled an input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Shrink the launcher back into the pill.
    Hide,
    /// Open the application at this bundle path.
    Launch(String),
    /// Ask where the action needs it, then run it.
    RunSystemAction(SystemAction),
    /// Run the built-in command with this entry id.
    RunCommand(String),
    TextItem(String, crate::text_items::launcher::ItemAction),
    File(Hit, FileAction),
    SearchFiles(String),
    DragFile(Hit),
    ShowInFinder(String),
    /// Quit the application; the launcher hides only when something was running.
    Quit {
        path: String,
        bundle_id: String,
        force: bool,
    },
    Restart {
        path: String,
        bundle_id: String,
    },
    /// Put plain text on the clipboard.
    Copy(String),
    AcceptCalculation(Calculation, Action, NumberFormat),
    /// Favorites, visibility or ranking changed and must be stored.
    Save,
    QuitIslandcast,
    HideAndPopToRoot,
}

/// A key the launcher answers, by what it is rather than where it sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Down,
    Up,
    Left,
    Right,
    Return,
    Escape,
    Tab,
    Character(char),
}

/// What only the running system knows.
#[derive(Clone, Copy, Debug)]
pub struct Environment<'env> {
    /// Seconds since the Unix epoch.
    pub now: f64,
    /// Bundle paths of the running applications.
    pub running: &'env HashSet<String>,
    pub version: &'env str,
}

impl Environment<'_> {
    pub fn is_running(&self, entry: &Entry) -> bool {
        entry.kind == Kind::Application
            && entry.bundle_id.is_some()
            && self.running.contains(&entry.id)
    }
}

/// Where the list should scroll after the highlight moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollKind {
    /// To the origin, so the first section header shows.
    Top,
    /// The least movement that brings the highlight between the bars.
    Follow,
    Center,
}

/// One scroll request; `token` moves with every request, so the same kind twice still scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollIntent {
    pub kind: ScrollKind,
    pub token: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    /// ⌘K, at the bottom right.
    Actions,
    /// The button at the bottom left.
    App,
}

#[derive(Clone, Debug)]
struct OpenMenu {
    kind: MenuKind,
    query: String,
    selection: usize,
    /// Sampled on open, so Restart and Quit can't move while the menu is up.
    running: bool,
}

/// An open menu as the view draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuView {
    pub kind: MenuKind,
    pub content: MenuContent,
    pub selection: usize,
    pub query: String,
}

/// The card is a row like any other, so the flat selection indexes `rows` with no offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Calc,
    /// An index into the launcher index's entries.
    Entry(usize),
    File(usize),
    FileFallback,
}

/// One line of the list, in the order it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListItem {
    Header {
        title: &'static str,
        is_first: bool,
    },
    Card {
        row: usize,
    },
    Entry {
        row: usize,
        entry: usize,
        /// The digit of this favorite's ⌘ chord.
        slot: Option<char>,
    },
    File {
        row: usize,
        file: usize,
        slot: Option<char>,
    },
    FileFallback {
        row: usize,
    },
}

/// The list for one query: favorites, suggestions, then one section per kind, led by any card.
#[derive(Clone, Debug)]
pub struct Screen {
    answer: Option<Answer>,
    /// Only the empty query pins favorites.
    pins_favorites: bool,
    pinned: Vec<Row>,
    files: Vec<Hit>,
    file_fallback: bool,
    /// What follows the favorites.
    results: Vec<usize>,
    suggestion_count: usize,
    match_count: usize,
    rows: Vec<Row>,
}

impl Screen {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn answer(&self) -> Option<&Answer> {
        self.answer.as_ref()
    }

    fn lead(&self) -> usize {
        usize::from(self.answer.is_some())
    }

    fn row(&self, selection: usize) -> Option<Row> {
        self.rows.get(selection).copied()
    }

    fn entry(&self, selection: usize) -> Option<usize> {
        match self.row(selection)? {
            Row::Entry(entry) => Some(entry),
            Row::Calc | Row::File(_) | Row::FileFallback => None,
        }
    }

    fn favorite_index(&self, row: Row) -> Option<usize> {
        self.pinned.iter().position(|&pinned| pinned == row)
    }

    pub fn file(&self, index: usize) -> &Hit {
        &self.files[index]
    }

    fn selected_file(&self, selection: usize) -> Option<&Hit> {
        let Row::File(index) = self.row(selection)? else {
            return None;
        };
        self.files.get(index)
    }

    /// The pinned favorites followed by the rest, without the card.
    fn entry_rows(&self) -> Vec<Row> {
        self.rows[self.lead()..].to_vec()
    }

    /// False when the selection can't be acted on, which hides the footer pill and swallows ⌘K.
    pub fn has_primary_action(&self, selection: usize) -> bool {
        !matches!(
            (self.row(selection), &self.answer),
            (
                Some(Row::Calc),
                Some(Answer::Calculator(Calculation {
                    value: Value::Error(_),
                    ..
                }))
            )
        )
    }

    pub fn primary_action_title(&self, index: &Index, selection: usize) -> &'static str {
        match self.row(selection) {
            Some(Row::Calc) if matches!(self.answer, Some(Answer::Swatch(_))) => "Copy Color",
            Some(Row::Calc) => "Copy Answer",
            Some(Row::Entry(entry)) => {
                let entry = &index.entries()[entry];
                entry
                    .text_item_menu
                    .map_or(entry.kind.descriptor().open_verb, |menu| {
                        menu.primary_title()
                    })
            }
            Some(Row::File(file)) if self.file(file).directory => "Open Folder",
            Some(Row::File(_)) => "Open File",
            Some(Row::FileFallback) => "Search Files",
            None => "Open Application",
        }
    }

    /// The headers, the card and the rows in drawing order; empty when nothing is listed.
    pub fn list(&self, index: &Index) -> Vec<ListItem> {
        let mut items = Vec::new();
        let header = |items: &mut Vec<ListItem>, title| {
            let is_first = items.is_empty();
            items.push(ListItem::Header { title, is_first });
        };
        let mut row = 0;
        if let Some(answer) = &self.answer {
            header(
                &mut items,
                match answer {
                    Answer::Calculator(_) => "Calculator",
                    Answer::Swatch(_) => "Color",
                },
            );
            items.push(ListItem::Card { row });
            row += 1;
        }
        if !self.pinned.is_empty() {
            header(&mut items, "Favorites");
            for (position, pinned) in self.pinned.iter().enumerate() {
                let slot = favorites::slot_digit(position);
                match *pinned {
                    Row::Entry(entry) => items.push(ListItem::Entry { row, entry, slot }),
                    Row::File(file) => items.push(ListItem::File { row, file, slot }),
                    Row::Calc | Row::FileFallback => {
                        unreachable!("only files and entries can be pinned")
                    }
                }
                row += 1;
            }
        }
        let mut section = |items: &mut Vec<ListItem>, title, entries: &[usize]| {
            if entries.is_empty() {
                return;
            }
            header(items, title);
            for &entry in entries {
                items.push(ListItem::Entry {
                    row,
                    entry,
                    slot: None,
                });
                row += 1;
            }
        };
        let suggestions = self.suggestion_count.min(self.results.len());
        let matches = (suggestions + self.match_count).min(self.results.len());
        section(&mut items, "Suggestions", &self.results[..suggestions]);
        section(&mut items, "Results", &self.results[suggestions..matches]);
        let rest = &self.results[matches..];
        let mut start = 0;
        while start < rest.len() {
            let kind = index.entries()[rest[start]].kind;
            let run = rest[start..]
                .iter()
                .take_while(|&&entry| index.entries()[entry].kind == kind)
                .count();
            let title = kind.descriptor().section_title;
            section(&mut items, title, &rest[start..start + run]);
            start += run;
        }
        if !self.pins_favorites && !self.files.is_empty() {
            header(&mut items, "Files");
            for file in 0..self.files.len() {
                items.push(ListItem::File {
                    row,
                    file,
                    slot: None,
                });
                row += 1;
            }
        }
        if self.file_fallback {
            header(&mut items, "Use with…");
            items.push(ListItem::FileFallback { row });
        }
        items
    }
}

/// The launcher: its index, its stores and what the user is doing in it.
#[derive(Clone, Debug)]
pub struct Palette {
    pub index: Index,
    pub favorites: Favorites,
    pub visibility: Visibility,
    pub ranking: RankingStore,
    pub aliases: Aliases,
    pub app_hotkeys: AppHotkeys,
    /// The key caps of the hot key a feature gave one of its entries, by entry id: what the
    /// entry's row spells, and why it leaves the suggestions. Each feature keeps and registers
    /// its own hot keys and reports them with [`Palette::replace_hotkey_caps`].
    hotkey_caps: HashMap<String, Vec<String>>,
    compact_mode: bool,
    /// The compact bar's shortcuts as the user arranged them.
    compact_bar: CompactBar,
    /// The commands, by entry id, whose feature is on but kept out of the launcher's lists. The
    /// compact bar still offers them: the source keeps a command's switch apart from its listing
    /// (Tinycast/Features/Snippets/UI/SnippetCoordinator.swift:101-102).
    unlisted_commands: HashSet<String>,
    pub shows_suggestions: bool,
    /// Where applications are looked for, as `search_scopes` stores them.
    pub search_scopes: Vec<String>,
    pub sensitivity: SearchSensitivity,
    query: String,
    selection: usize,
    scroll: ScrollIntent,
    menu: Option<OpenMenu>,
    force_expanded: bool,
    compact_selection: Option<Command>,
    calculator: inline::Environment,
    rates: Option<Rates>,
    pub preferences: Preferences,
    pub file_preferences: file_search::Preferences,
    pub file_shortcut: Option<crate::chord::Chord>,
    file_home: Option<PathBuf>,
    file_results: Vec<Hit>,
    file_paste_target: Option<String>,
}

impl Palette {
    pub fn new(index: Index) -> Self {
        Self {
            index,
            favorites: Favorites::default(),
            visibility: Visibility::default(),
            ranking: RankingStore::default(),
            aliases: Aliases::default(),
            app_hotkeys: AppHotkeys::default(),
            hotkey_caps: HashMap::new(),
            compact_mode: true,
            compact_bar: CompactBar::default(),
            unlisted_commands: HashSet::new(),
            shows_suggestions: true,
            search_scopes: super::search_scopes::defaults(),
            sensitivity: SearchSensitivity::default(),
            query: String::new(),
            selection: 0,
            scroll: ScrollIntent {
                kind: ScrollKind::Top,
                token: 0,
            },
            menu: None,
            force_expanded: false,
            compact_selection: None,
            calculator: inline::Environment {
                unix_seconds: 0,
                time_zone: "UTC".into(),
                region: None,
                twelve_hour_clock: false,
                meridiem: None,
                calendar_names: None,
                week_rules: inline::WeekRules::default(),
                numbers: NumberFormat::ENGLISH,
            },
            rates: None,
            preferences: Preferences::default(),
            file_preferences: file_search::Preferences::default(),
            file_shortcut: None,
            file_home: None,
            file_results: Vec::new(),
            file_paste_target: None,
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// A blank root opens as the compact bar unless Down or Escape kept the list open.
    pub fn is_compact(&self) -> bool {
        self.compact_mode && !self.force_expanded && self.query.trim().is_empty()
    }

    /// The compact bar's shortcuts whose commands are currently enabled, in the user's order.
    pub fn compact_commands(&self) -> impl Iterator<Item = Command> + '_ {
        self.compact_bar
            .commands()
            .iter()
            .copied()
            .filter(|&command| self.is_command_enabled(command))
    }

    /// Whether `command` is in the launcher: a command whose feature is off is not, one only
    /// kept out of the lists is.
    pub fn is_command_enabled(&self, command: Command) -> bool {
        self.index.entry(command.id()).is_some() || self.unlisted_commands.contains(command.id())
    }

    /// Replaces the commands one feature keeps out of the lists while it is on.
    pub fn replace_unlisted_commands(
        &mut self,
        owns: impl Fn(&str) -> bool,
        ids: impl IntoIterator<Item = String>,
    ) {
        self.unlisted_commands.retain(|id| !owns(id));
        self.unlisted_commands.extend(ids);
    }

    /// Whether the launcher opens as the compact bar.
    pub fn compact_mode(&self) -> bool {
        self.compact_mode
    }

    /// Switches the window mode. A shortcut picked on the bar does not outlive it, as the
    /// source resets the pick whenever the palette folds or unfolds
    /// (Tinycast/Palette/RootPaletteView.swift:530-531).
    pub fn set_compact_mode(&mut self, compact: bool) {
        if self.compact_mode != compact {
            self.compact_mode = compact;
            self.compact_selection = None;
        }
    }

    pub fn compact_bar(&self) -> &CompactBar {
        &self.compact_bar
    }

    /// Changes the bar's shortcuts. A picked shortcut the change took off the bar is dropped,
    /// as the source reconciles the pick with the bar
    /// (Tinycast/Features/Launcher/Model/CompactBarSelection.swift:12-14).
    pub fn edit_compact_bar(&mut self, edit: Edit) {
        self.compact_bar.apply(edit);
        if self
            .compact_selection
            .is_some_and(|picked| !self.compact_bar.commands().contains(&picked))
        {
            self.compact_selection = None;
        }
    }

    /// Puts back a stored bar.
    pub fn set_compact_bar(&mut self, bar: CompactBar) {
        self.compact_bar = bar;
        self.compact_selection = None;
    }

    pub fn compact_selection(&self) -> Option<Command> {
        self.compact_selection
            .filter(|selected| self.compact_commands().any(|command| command == *selected))
    }

    pub fn clear_compact_selection(&mut self) {
        self.compact_selection = None;
    }

    pub fn run_compact_command(&self, command: Command) -> Option<Effect> {
        (self.is_compact() && self.compact_commands().any(|entry| entry == command))
            .then(|| Effect::RunCommand(command.id().to_owned()))
    }

    pub fn scroll(&self) -> ScrollIntent {
        self.scroll
    }

    pub fn is_menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn menu_query(&self) -> Option<&str> {
        self.menu.as_ref().map(|menu| menu.query.as_str())
    }

    /// The highlight, clamped to the rows that exist.
    pub fn selection(&self, screen: &Screen) -> usize {
        match screen.rows.len() {
            0 => 0,
            count => self.selection.min(count - 1),
        }
    }

    /// The entry highlighted in root search, when the selection is a regular row.
    pub fn selected_entry(&self, environment: Environment<'_>) -> Option<&Entry> {
        let screen = self.screen(environment);
        screen
            .entry(self.selection(&screen))
            .and_then(|index| self.index.entries().get(index))
    }

    /// Replaces the hot keys of the entries one feature owns.
    pub fn replace_hotkey_caps(
        &mut self,
        owns: impl Fn(&str) -> bool,
        keycaps: impl IntoIterator<Item = (String, Vec<String>)>,
    ) {
        self.hotkey_caps.retain(|id, _| !owns(id));
        self.hotkey_caps.extend(keycaps);
    }

    /// The key caps of the hot key an entry's feature reported for it.
    pub fn hotkey_caps(&self, entry: &Entry) -> Option<&[String]> {
        self.hotkey_caps.get(&entry.id).map(Vec::as_slice)
    }

    fn stores(&self, now: f64) -> Stores<'_> {
        Stores {
            visibility: &self.visibility,
            favorites: &self.favorites,
            ranking: &self.ranking,
            aliases: &self.aliases,
            hotkeys: &self.app_hotkeys,
            hotkey_caps: &self.hotkey_caps,
            shows_suggestions: self.shows_suggestions,
            sensitivity: self.sensitivity,
            now,
        }
    }

    /// One kind's list in Settings: every entry of the kind, hidden ones included, narrowed by
    /// what `query` finds.
    pub fn settings_items(&self, kind: Kind, query: &str, now: f64) -> Vec<usize> {
        self.index.settings_items(kind, query, self.stores(now))
    }

    /// Updates the platform's regional settings and the quote table used by root search.
    pub fn set_calculator(&mut self, environment: inline::Environment, rates: Option<Rates>) {
        self.calculator = environment;
        self.rates = rates;
    }

    /// The format the calculator reads and writes: the system's, or English when the General
    /// page says so.
    pub fn number_format(&self) -> NumberFormat {
        match self.preferences.calc_number_style {
            CalcNumberStyle::System => self.calculator.numbers,
            CalcNumberStyle::English => NumberFormat::ENGLISH,
        }
    }

    /// The exchange rates the calculator converts with, once they are loaded.
    pub fn rates(&self) -> Option<&Rates> {
        self.rates.as_ref()
    }

    /// Language & Region's format, whatever the General page chose.
    pub fn system_number_format(&self) -> NumberFormat {
        self.calculator.numbers
    }

    pub fn screen(&self, environment: Environment<'_>) -> Screen {
        let stores = self.stores(environment.now);
        let ordered = self.index.ordered_results(&self.query, stores);
        let mut results = ordered.entries;
        let calculator = inline::Environment {
            unix_seconds: environment.now as i64,
            numbers: self.number_format(),
            ..self.calculator.clone()
        };
        let answer = inline::answer(&self.query, &calculator, self.rates.as_ref());
        let pins_favorites = self.query.trim().is_empty();
        let favorite_count = ordered.favorite_count.min(results.len());
        let entries = self.index.entries();
        let favorites = self.file_home.as_deref().into_iter().flat_map(|home| {
            self.favorites
                .keys()
                .iter()
                .filter_map(move |key| Hit::from_favorite(key, home))
        });
        let files: Vec<_> = if pins_favorites {
            favorites.collect()
        } else if self.file_home.is_some() {
            file_search::launcher_results(&self.query, favorites, &self.file_results)
        } else {
            Vec::new()
        };
        let mut pinned: Vec<Row> = results.drain(..favorite_count).map(Row::Entry).collect();
        if pins_favorites {
            pinned.extend((0..files.len()).map(Row::File));
        }
        let file_keys: Vec<_> = if pins_favorites {
            files.iter().map(Hit::favorite_key).collect()
        } else {
            Vec::new()
        };
        let (pinned, _) = self.favorites.ordered(&pinned, |row| match row {
            Row::Entry(entry) => entries[entry].preference_key(),
            Row::File(file) => file_keys[file].as_deref().unwrap_or_default(),
            Row::Calc | Row::FileFallback => "",
        });
        let file_fallback = self.file_home.is_some() && !pins_favorites;
        let mut rows: Vec<Row> = answer.iter().map(|_| Row::Calc).collect();
        rows.extend(pinned.iter().copied());
        rows.extend(results.iter().map(|&entry| Row::Entry(entry)));
        if !pins_favorites {
            rows.extend((0..files.len()).map(Row::File));
        }
        if file_fallback {
            rows.push(Row::FileFallback);
        }
        Screen {
            answer,
            pins_favorites,
            pinned,
            files,
            file_fallback,
            results,
            suggestion_count: if pins_favorites {
                ordered.suggestion_count
            } else {
                0
            },
            match_count: ordered.match_count,
            rows,
        }
    }

    /// Projects the feature's command when it is enabled.
    pub fn set_file_search(&mut self, home: Option<&Path>) {
        let command = Command::SearchFiles;
        self.file_home = home.map(Path::to_owned);
        self.index.replace_commands(
            |id| id == command.id(),
            home.map(|_| Entry::new(command.id(), command.name(), Kind::Command)),
        );
        if home.is_none() {
            self.file_results.clear();
        }
    }

    pub fn set_file_results(&mut self, results: Vec<Hit>) {
        self.file_results = results;
    }

    pub fn set_file_paste_target(&mut self, name: Option<String>) {
        self.file_paste_target = name;
    }

    fn favorite_key(&self, screen: &Screen, row: Row) -> Option<String> {
        match row {
            Row::Entry(entry) => Some(self.index.entries()[entry].preference_key().to_owned()),
            Row::File(file) => screen.file(file).favorite_key(),
            Row::Calc | Row::FileFallback => None,
        }
    }

    /// The launcher was summoned: an empty field, the first row, no menu.
    pub fn opened(&mut self) {
        self.reopened();
        self.query.clear();
        self.file_results.clear();
        self.land();
    }

    /// The launcher reopened before the pop-to-root delay elapsed.
    pub fn reopened(&mut self) {
        self.menu = None;
        self.force_expanded = false;
        self.clear_compact_selection();
    }

    /// The search field's text changed.
    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            query.clone_into(&mut self.query);
            self.clear_compact_selection();
            self.file_results.clear();
            self.land();
        }
    }

    /// The open menu's search text changed: the highlight takes the best match.
    pub fn set_menu_query(&mut self, query: &str, environment: Environment<'_>) {
        let Some(menu) = &mut self.menu else { return };
        if menu.query == query {
            return;
        }
        query.clone_into(&mut menu.query);
        let Some((content, preferred)) = self.filtered_menu(environment) else {
            return;
        };
        let first = content.items.iter().position(menu::MenuItem::is_selectable);
        if let Some(menu) = &mut self.menu {
            menu.selection = preferred.or(first).unwrap_or(0);
        }
    }

    /// The pointer moved onto a menu row.
    pub fn hover_menu_row(&mut self, row: usize) {
        if let Some(menu) = &mut self.menu {
            menu.selection = row;
        }
    }

    pub fn menu(&self, environment: Environment<'_>) -> Option<MenuView> {
        let menu = self.menu.as_ref()?;
        let (content, _) = self.filtered_menu(environment)?;
        Some(MenuView {
            kind: menu.kind,
            content,
            selection: menu.selection,
            query: menu.query.clone(),
        })
    }

    /// False when ⌘K would open on nothing, which hides the Actions half of the footer group.
    pub fn has_actions(&self, screen: &Screen, environment: Environment<'_>) -> bool {
        self.actions(screen, self.selection(screen), false, environment)
            .is_some()
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers, environment: Environment<'_>) -> Handled {
        let mut effects = Vec::new();
        let handled = (self.menu.is_some()
            && self.menu_key(key, modifiers, environment, &mut effects))
            || self.palette_key(key, modifiers, environment, &mut effects);
        self.refresh_actions_menu(environment);
        Handled { handled, effects }
    }

    /// A click on a row: it runs without moving the highlight, except on the card.
    pub fn click_row(&mut self, row: usize, environment: Environment<'_>) -> Vec<Effect> {
        let screen = self.screen(environment);
        let mut effects = Vec::new();
        if screen.row(row) == Some(Row::Calc) {
            self.selection = row;
        }
        self.activate(&screen, row, environment, &mut effects);
        effects
    }

    /// A right click on a row: the highlight moves there and its actions open.
    pub fn open_row_actions(&mut self, row: usize, environment: Environment<'_>) {
        let screen = self.screen(environment);
        if row >= screen.rows.len() || !screen.has_primary_action(row) {
            return;
        }
        self.selection = row;
        self.open_actions(&screen, environment);
    }

    /// The footer's Actions button, or ⌘K.
    pub fn toggle_actions(&mut self, environment: Environment<'_>) {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == MenuKind::Actions)
        {
            self.menu = None;
        } else {
            let screen = self.screen(environment);
            self.open_actions(&screen, environment);
        }
    }

    /// The button at the bottom left.
    pub fn toggle_app_menu(&mut self) {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == MenuKind::App)
        {
            self.menu = None;
        } else {
            self.open(MenuKind::App, false);
        }
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    /// A click on a menu row, or Return on the highlighted one.
    pub fn activate_menu_item(&mut self, row: usize, environment: Environment<'_>) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.run_menu_item(row, environment, &mut effects);
        self.refresh_actions_menu(environment);
        effects
    }

    /// The footer's primary button.
    pub fn activate_selection(&mut self, environment: Environment<'_>) -> Vec<Effect> {
        let screen = self.screen(environment);
        let mut effects = Vec::new();
        self.activate(&screen, self.selection(&screen), environment, &mut effects);
        effects
    }

    fn scroll_to(&mut self, kind: ScrollKind) {
        self.scroll = ScrollIntent {
            kind,
            token: self.scroll.token.wrapping_add(1),
        };
    }

    /// Where an open or a new query puts the highlight.
    fn land(&mut self) {
        self.selection = 0;
        self.scroll_to(ScrollKind::Top);
    }

    fn select(&mut self, screen: &Screen, row: usize) {
        self.selection = row + screen.lead();
        self.scroll_to(ScrollKind::Follow);
    }

    fn open(&mut self, kind: MenuKind, running: bool) {
        self.menu = Some(OpenMenu {
            kind,
            query: String::new(),
            selection: 0,
            running,
        });
    }

    fn open_actions(&mut self, screen: &Screen, environment: Environment<'_>) {
        let selection = self.selection(screen);
        let running = screen
            .entry(selection)
            .is_some_and(|entry| environment.is_running(&self.index.entries()[entry]));
        self.open(MenuKind::Actions, running);
    }

    /// An action can remove what the menu was about; never leave an empty menu owning input.
    fn refresh_actions_menu(&mut self, environment: Environment<'_>) {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == MenuKind::Actions)
            && self.filtered_menu(environment).is_none()
        {
            self.menu = None;
        }
    }

    fn actions(
        &self,
        screen: &Screen,
        selection: usize,
        running: bool,
        environment: Environment<'_>,
    ) -> Option<MenuContent> {
        match screen.row(selection)? {
            Row::Calc => match screen.answer()? {
                Answer::Calculator(result) if screen.has_primary_action(selection) => {
                    Some(menu::calc_actions(&result.localized(self.number_format())))
                }
                Answer::Swatch(swatch) => Some(menu::color_actions(swatch)),
                Answer::Calculator(_) => None,
            },
            Row::File(file) => {
                let hit = screen.file(file);
                let position = screen.favorite_index(Row::File(file));
                let favorites = FavoriteActions {
                    is_favorite: hit
                        .favorite_key()
                        .is_some_and(|key| self.favorites.is_favorite(&key)),
                    can_move_up: position.is_some_and(|position| position > 0),
                    can_move_down: position
                        .is_some_and(|position| position + 1 < screen.pinned.len()),
                };
                Some(file_search::actions(
                    hit,
                    favorites,
                    self.file_paste_target.as_deref(),
                ))
            }
            Row::FileFallback => None,
            Row::Entry(entry) => {
                let app = &self.index.entries()[entry];
                let position = screen.favorite_index(Row::Entry(entry));
                let favorites = FavoriteActions {
                    is_favorite: self.favorites.is_favorite(app.preference_key()),
                    can_move_up: position.is_some_and(|position| position > 0),
                    can_move_down: position
                        .is_some_and(|position| position + 1 < screen.pinned.len()),
                };
                let _ = environment;
                Some(menu::app_actions(
                    app,
                    running,
                    favorites,
                    self.ranking.has_ranking(app.preference_key()),
                ))
            }
        }
    }

    fn filtered_menu(&self, environment: Environment<'_>) -> Option<(MenuContent, Option<usize>)> {
        let menu = self.menu.as_ref()?;
        let content = match menu.kind {
            MenuKind::App => menu::app_menu(environment.version),
            MenuKind::Actions => {
                let screen = self.screen(environment);
                self.actions(&screen, self.selection(&screen), menu.running, environment)?
            }
        };
        Some(content.matching(&SearchQuery::new(&menu.query)))
    }

    /// The keys the menu answers before the list beneath it; false leaves the key to the list.
    fn menu_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let Modifiers {
            command,
            shift,
            option,
            control,
        } = modifiers;
        let bare = !(command || shift || option || control);
        match key {
            Key::Escape => {
                self.escape_menu();
                return true;
            }
            Key::Down if bare => {
                self.move_menu(1, environment);
                return true;
            }
            Key::Up if bare => {
                self.move_menu(-1, environment);
                return true;
            }
            Key::Return => {
                let screen = self.screen(environment);
                let selection = self.selection(&screen);
                if command && shift && self.copy_calculation(&screen, selection, effects) {
                    return true;
                }
                if command {
                    return self.secondary(&screen, selection, effects);
                }
                if option {
                    return false;
                }
                let row = self.menu.as_ref().map_or(0, |menu| menu.selection);
                self.run_menu_item(row, environment, effects);
                return true;
            }
            Key::Tab => return true,
            _ => {}
        }
        if !(command || control) {
            return false;
        }
        let Key::Character(character) = key else {
            return false;
        };
        let character = character.to_ascii_lowercase();
        if control && character == 'n' {
            self.move_menu(1, environment);
            return true;
        }
        if control && character == 'p' {
            self.move_menu(-1, environment);
            return true;
        }
        if command && character == 'k' {
            self.toggle_actions(environment);
            return true;
        }
        if let Some(shortcut) =
            PaletteShortcut::resolve(modifiers, false, |letter| letter == character)
        {
            if !self.perform(shortcut, environment, effects) {
                return false;
            }
            if shortcut.closes_menu() {
                self.menu = None;
            }
            return true;
        }
        false
    }

    fn palette_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) -> bool {
        // ⌃N/⌃P/⌃F/⌃B are the arrows (Tinycast/Palette/PalettePanel.swift:95-108).
        let only_control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        if modifiers == only_control
            && let Key::Character(character) = key
            && let Some(arrow) = match character.to_ascii_lowercase() {
                'n' => Some(Key::Down),
                'p' => Some(Key::Up),
                'f' => Some(Key::Right),
                'b' => Some(Key::Left),
                _ => None,
            }
        {
            return self.palette_key(arrow, Modifiers::default(), environment, effects);
        }
        let Modifiers {
            command,
            shift,
            option,
            ..
        } = modifiers;
        let menu_open = self.menu.is_some();
        if self.is_compact()
            && let Some(handled) = self.compact_key(key, modifiers, effects)
        {
            return handled;
        }
        match key {
            Key::Down | Key::Up => {
                let delta = if key == Key::Down { 1 } else { -1 };
                if command && option {
                    if self.move_favorite(delta, environment, effects) && menu_open {
                        self.menu = None;
                    }
                } else if menu_open {
                    self.move_menu(delta, environment);
                } else {
                    self.move_selection(delta, environment);
                }
                true
            }
            Key::Return => {
                if menu_open && !command && !option {
                    let row = self.menu.as_ref().map_or(0, |menu| menu.selection);
                    self.run_menu_item(row, environment, effects);
                    return true;
                }
                let screen = self.screen(environment);
                let selection = self.selection(&screen);
                if !command && !option {
                    self.activate(&screen, selection, environment, effects);
                    return true;
                }
                if command && shift && self.copy_calculation(&screen, selection, effects) {
                    return true;
                }
                command && self.secondary(&screen, selection, effects)
            }
            Key::Escape => {
                match EscapeAction::resolve(self.menu_query(), &self.query) {
                    EscapeAction::ClearMenuQuery | EscapeAction::CloseMenu => self.escape_menu(),
                    EscapeAction::ClearQuery => {
                        self.force_expanded = self.compact_mode;
                        self.set_query("");
                    }
                    EscapeAction::HidePalette => {
                        if self.compact_mode && self.force_expanded {
                            self.force_expanded = false;
                            return true;
                        }
                        effects.push(match self.preferences.escape_key_behavior {
                            EscapeKeyBehavior::NavigateBackOrClose => Effect::Hide,
                            EscapeKeyBehavior::CloseAndPopToRoot => Effect::HideAndPopToRoot,
                        })
                    }
                }
                true
            }
            Key::Tab => true,
            Key::Left | Key::Right => menu_open,
            Key::Character(character) => {
                let character = character.to_ascii_lowercase();
                if command && character == 'k' {
                    let screen = self.screen(environment);
                    let selection = self.selection(&screen);
                    if !screen.rows.is_empty()
                        && screen.has_primary_action(selection)
                        && self
                            .actions(&screen, selection, false, environment)
                            .is_some()
                    {
                        self.toggle_actions(environment);
                    }
                    return true;
                }
                // ⌘W hides (Tinycast/Palette/PaletteWindowController.swift:456-458).
                if command && !shift && !option && !modifiers.control && character == 'w' {
                    self.menu = None;
                    effects.push(Effect::Hide);
                    return true;
                }
                // ⌘, opens Settings, as it does from an application's own menu.
                if command && !shift && !option && !modifiers.control && character == ',' {
                    self.menu = None;
                    effects.push(Effect::RunCommand(Command::Settings.id().to_owned()));
                    return true;
                }
                if command
                    && !shift
                    && !option
                    && !modifiers.control
                    && let Some(slot) = favorites::slot_for_digit(character)
                {
                    self.perform(PaletteShortcut::FavoriteSlot(slot), environment, effects);
                    return true;
                }
                let Some(shortcut) =
                    PaletteShortcut::resolve(modifiers, false, |letter| letter == character)
                else {
                    return false;
                };
                if self.is_compact() {
                    return false;
                }
                if !self.perform(shortcut, environment, effects) {
                    return false;
                }
                if shortcut.closes_menu() && menu_open {
                    self.menu = None;
                }
                true
            }
        }
    }

    // Tinycast v0.17.0, Launcher/Model/CompactBarSelection.swift and RootPaletteView.swift.
    fn compact_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        effects: &mut Vec<Effect>,
    ) -> Option<bool> {
        let bare = modifiers == Modifiers::default();
        match key {
            // Typed spaces keep the bar compact, but the arrows then move the caret.
            Key::Left | Key::Right if bare && self.query.is_empty() => {
                let commands: Vec<_> = self.compact_commands().collect();
                let position = self
                    .compact_selection()
                    .and_then(|current| commands.iter().position(|&command| command == current))
                    .map_or(0, |index| index + 1);
                let next = if key == Key::Right {
                    (position + 1).min(commands.len())
                } else {
                    position.saturating_sub(1)
                };
                self.compact_selection = next.checked_sub(1).map(|index| commands[index]);
                Some(true)
            }
            Key::Down | Key::Return if bare => {
                if let Some(command) = self.compact_selection() {
                    effects.extend(self.run_compact_command(command));
                } else if key == Key::Down {
                    self.force_expanded = true;
                    self.land();
                }
                Some(true)
            }
            Key::Down | Key::Up | Key::Return => Some(false),
            Key::Character('k' | 'K') if modifiers.command => Some(true),
            _ => None,
        }
    }

    fn escape_menu(&mut self) {
        if let Some(menu) = &mut self.menu {
            if menu.query.is_empty() {
                self.menu = None;
            } else {
                menu.query.clear();
                menu.selection = 0;
            }
        }
    }

    fn move_selection(&mut self, delta: isize, environment: Environment<'_>) {
        let screen = self.screen(environment);
        let count = screen.rows.len();
        if count == 0 {
            return;
        }
        self.selection = self
            .selection(&screen)
            .saturating_add_signed(delta)
            .min(count - 1);
        self.scroll_to(ScrollKind::Follow);
    }

    /// Steps over rows that only state themselves and stops at the ends.
    fn move_menu(&mut self, delta: isize, environment: Environment<'_>) {
        let Some((content, _)) = self.filtered_menu(environment) else {
            return;
        };
        let Some(menu) = &mut self.menu else { return };
        let mut row = menu.selection.checked_add_signed(delta);
        while let Some(candidate) = row
            && let Some(item) = content.items.get(candidate)
        {
            if item.is_selectable() {
                menu.selection = candidate;
                return;
            }
            row = candidate.checked_add_signed(delta);
        }
    }

    fn run_menu_item(
        &mut self,
        row: usize,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) {
        let Some((content, _)) = self.filtered_menu(environment) else {
            return;
        };
        let Some(item) = content.items.get(row).filter(|item| item.is_selectable()) else {
            return;
        };
        // Close first, so the action finds the launcher in its resting state.
        self.menu = None;
        let screen = self.screen(environment);
        let selection = self.selection(&screen);
        match item.action {
            MenuAction::Open | MenuAction::CopyAnswer => {
                self.activate(&screen, selection, environment, effects);
            }
            MenuAction::ShowInFinder | MenuAction::PutAnswerInSearchBar => {
                self.secondary(&screen, selection, effects);
            }
            MenuAction::ToggleFavorite => {
                self.perform(PaletteShortcut::ToggleFavorite, environment, effects);
            }
            MenuAction::MoveFavorite(delta) => {
                self.move_favorite(delta, environment, effects);
            }
            MenuAction::ResetRanking => {
                self.reset_ranking(&screen, selection, environment, effects)
            }
            MenuAction::HideFromSearch => {
                self.perform(PaletteShortcut::HideFromSearch, environment, effects);
            }
            MenuAction::Restart => {
                self.perform(PaletteShortcut::Restart, environment, effects);
            }
            MenuAction::Quit => {
                self.perform(PaletteShortcut::Quit, environment, effects);
            }
            MenuAction::ForceQuit => {
                self.perform(PaletteShortcut::ForceQuit, environment, effects);
            }
            MenuAction::CopyColor(format) => {
                if let Some(Answer::Swatch(swatch)) = screen.answer() {
                    effects.push(Effect::Hide);
                    effects.push(Effect::Copy(swatch.format(format)));
                }
            }
            MenuAction::CopyCalculation => {
                self.copy_calculation(&screen, selection, effects);
            }
            MenuAction::RunCommand(command) => {
                effects.push(Effect::RunCommand(command.id().to_owned()));
            }
            MenuAction::TextItem(action) => {
                if action == crate::text_items::launcher::ItemAction::Open {
                    self.activate(&screen, selection, environment, effects);
                } else if let Some(ix) = screen.entry(selection) {
                    effects.push(Effect::TextItem(
                        self.index.entries()[ix].id.clone(),
                        action,
                    ));
                }
            }
            MenuAction::File(action) => {
                if let Some(hit) = screen.selected_file(selection) {
                    effects.push(Effect::File(hit.clone(), action));
                }
            }
            MenuAction::QuitIslandcast => effects.push(Effect::QuitIslandcast),
        }
    }

    fn activate(
        &mut self,
        screen: &Screen,
        selection: usize,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) {
        match screen.row(selection) {
            Some(Row::Calc) => match screen.answer() {
                Some(Answer::Calculator(result)) if screen.has_primary_action(selection) => {
                    effects.push(Effect::Hide);
                    effects.push(Effect::AcceptCalculation(
                        result.clone(),
                        Action::Copy,
                        self.number_format(),
                    ));
                }
                Some(Answer::Swatch(swatch)) => {
                    effects.push(Effect::Hide);
                    effects.push(Effect::Copy(swatch.primary()));
                }
                _ => {}
            },
            Some(Row::Entry(entry)) => self.launch(entry, environment, effects),
            Some(Row::File(file)) => {
                effects.push(Effect::File(screen.file(file).clone(), FileAction::Open))
            }
            Some(Row::FileFallback) => effects.push(Effect::SearchFiles(self.query.clone())),
            None => {}
        }
    }

    /// The one funnel a launch runs through: it is what ranking learns from.
    fn launch(&mut self, entry: usize, environment: Environment<'_>, effects: &mut Vec<Effect>) {
        let app = &self.index.entries()[entry];
        // A query that names the entry's category says nothing about the entry itself.
        let names_category = Kind::matching(&CategoryQuery::new(&self.query)).contains(&app.kind);
        let term = (!names_category).then_some(self.query.as_str());
        self.ranking
            .visit(app.preference_key(), term, environment.now);
        // An application opens before the files are written, so ↵ never waits on the disk
        // (Tinycast/Features/Launcher/Model/LauncherRankingStore.swift:154-164). Every other
        // kind saves first: Quit, for one, ends the process before a later effect runs.
        if app.kind == Kind::Application {
            effects.extend([Effect::Hide, Effect::Launch(app.id.clone()), Effect::Save]);
            return;
        }
        effects.push(Effect::Save);
        match app.kind {
            Kind::SystemAction => {
                if let Some(action) = SystemAction::for_entry_id(&app.id) {
                    effects.push(Effect::RunSystemAction(action));
                }
            }
            Kind::Command | Kind::WindowCommand => effects.push(Effect::RunCommand(app.id.clone())),
            Kind::Quicklink | Kind::Snippet => effects.push(Effect::TextItem(
                app.id.clone(),
                crate::text_items::launcher::ItemAction::Open,
            )),
            Kind::Application => {} // Opened above.
        }
    }

    /// ⌘↵: an answer becomes the query, an entry on disk is revealed.
    fn secondary(&mut self, screen: &Screen, selection: usize, effects: &mut Vec<Effect>) -> bool {
        match screen.row(selection) {
            Some(Row::Calc) => {
                let Some(Answer::Calculator(result)) = screen.answer() else {
                    return false;
                };
                let Value::Answer {
                    copy,
                    chainable: true,
                    ..
                } = &result.value
                else {
                    return false;
                };
                self.set_query(&self.number_format().localized(copy));
                effects.push(Effect::AcceptCalculation(
                    result.clone(),
                    Action::Chain,
                    self.number_format(),
                ));
                true
            }
            Some(Row::Entry(entry)) => {
                let app = &self.index.entries()[entry];
                if app.kind == Kind::Snippet {
                    effects.push(Effect::TextItem(
                        app.id.clone(),
                        crate::text_items::launcher::ItemAction::Reveal,
                    ));
                    return true;
                }
                if !app.kind.descriptor().can_reveal_in_finder {
                    return false;
                }
                effects.push(Effect::Hide);
                effects.push(Effect::ShowInFinder(app.id.clone()));
                true
            }
            Some(Row::File(file)) => {
                effects.push(Effect::File(screen.file(file).clone(), FileAction::Reveal));
                true
            }
            Some(Row::FileFallback) => false,
            None => false,
        }
    }

    /// False when the launcher has no answer to the chord, leaving the key unhandled.
    fn perform(
        &mut self,
        shortcut: PaletteShortcut,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let screen = self.screen(environment);
        let selection = self.selection(&screen);
        if let Some(ix) = screen.entry(selection) {
            let entry = &self.index.entries()[ix];
            use crate::text_items::launcher::ItemAction;
            let action = match (entry.kind, shortcut) {
                (Kind::Quicklink | Kind::Snippet, PaletteShortcut::Edit) => Some(ItemAction::Edit),
                (Kind::Quicklink, PaletteShortcut::CopyPath) => Some(ItemAction::Copy),
                _ => None,
            };
            if let Some(action) = action {
                effects.push(Effect::TextItem(entry.id.clone(), action));
                return true;
            }
        }
        if let Some(hit) = screen.selected_file(selection)
            && let Some(action) = FileAction::shortcut(shortcut)
            && action != FileAction::Favorite
        {
            effects.push(Effect::File(hit.clone(), action));
            return true;
        }
        match shortcut {
            PaletteShortcut::ToggleFavorite => {
                self.toggle_favorite(&screen, selection, environment, effects)
            }
            PaletteShortcut::HideFromSearch => {
                self.hide_from_search(&screen, selection, environment, effects)
            }
            PaletteShortcut::Quit | PaletteShortcut::ForceQuit => {
                let Some((path, bundle_id)) =
                    self.running_application(&screen, selection, environment)
                else {
                    return false;
                };
                effects.push(Effect::Quit {
                    path,
                    bundle_id,
                    force: shortcut == PaletteShortcut::ForceQuit,
                });
                true
            }
            PaletteShortcut::Restart => {
                let Some((path, bundle_id)) =
                    self.running_application(&screen, selection, environment)
                else {
                    return false;
                };
                effects.push(Effect::Hide);
                effects.push(Effect::Restart { path, bundle_id });
                true
            }
            PaletteShortcut::FavoriteSlot(slot) => {
                if slot >= screen.pinned.len() {
                    return false;
                }
                self.activate(&screen, slot + screen.lead(), environment, effects);
                true
            }
            PaletteShortcut::CopyCalculation => self.copy_calculation(&screen, selection, effects),
            _ => false,
        }
    }

    fn running_application(
        &self,
        screen: &Screen,
        selection: usize,
        environment: Environment<'_>,
    ) -> Option<(String, String)> {
        let app = &self.index.entries()[screen.entry(selection)?];
        if !environment.is_running(app) {
            return None;
        }
        Some((app.id.clone(), app.bundle_id.clone()?))
    }

    fn copy_calculation(
        &mut self,
        screen: &Screen,
        selection: usize,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let (Some(Row::Calc), Some(Answer::Calculator(result))) =
            (screen.row(selection), screen.answer())
        else {
            return false;
        };
        if !matches!(result.value, Value::Answer { .. }) {
            return false;
        }
        effects.push(Effect::Hide);
        effects.push(Effect::AcceptCalculation(
            result.clone(),
            Action::CopyExpression,
            self.number_format(),
        ));
        true
    }

    /// The highlight stays in Favorites: the top on add, the neighbour above on remove.
    fn toggle_favorite(
        &mut self,
        screen: &Screen,
        selection: usize,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let Some(row) = screen.row(selection) else {
            return false;
        };
        let Some(key) = self.favorite_key(screen, row) else {
            return false;
        };
        let removed = screen.favorite_index(row);
        self.favorites.toggle(&key);
        effects.push(Effect::Save);
        // A typed query pins no favorites, so nothing moved and the highlight stays.
        if !screen.pins_favorites {
            return true;
        }
        let reordered = self.screen(environment);
        let target = removed.map_or(0, |index| index.saturating_sub(1));
        self.select(
            &reordered,
            target.min(reordered.pinned.len().saturating_sub(1)),
        );
        true
    }

    /// ⌥⌘↑/↓: swap with the neighbouring favorite; the ends of the section have nowhere to go.
    fn move_favorite(
        &mut self,
        delta: isize,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let screen = self.screen(environment);
        let Some(row) = screen.row(self.selection(&screen)) else {
            return false;
        };
        let Some(index) = screen.favorite_index(row) else {
            return false;
        };
        let Some(&target) = index
            .checked_add_signed(delta)
            .and_then(|target| screen.pinned.get(target))
        else {
            return false;
        };
        let Some(first) = self.favorite_key(&screen, row) else {
            return false;
        };
        let Some(second) = self.favorite_key(&screen, target) else {
            return false;
        };
        self.favorites.exchange(&first, &second);
        effects.push(Effect::Save);
        self.follow(row, environment);
        true
    }

    /// ⇧⌘H: the row leaves the list for good, so the highlight takes the place it vacated.
    fn hide_from_search(
        &mut self,
        screen: &Screen,
        selection: usize,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let Some(entry) = screen.entry(selection) else {
            return false;
        };
        let app = &self.index.entries()[entry];
        if app.kind == Kind::Quicklink {
            effects.push(Effect::TextItem(
                app.id.clone(),
                crate::text_items::launcher::ItemAction::HideFromRoot,
            ));
            self.scroll_to(ScrollKind::Follow);
            return true;
        }
        if !app.can_hide_from_search() {
            return false;
        }
        let key = app.preference_key().to_owned();
        self.visibility.set_item_visible(false, &key);
        effects.push(Effect::Save);
        let reordered = self.screen(environment);
        let last = reordered.entry_rows().len().saturating_sub(1);
        self.select(&reordered, (selection - screen.lead()).min(last));
        true
    }

    fn reset_ranking(
        &mut self,
        screen: &Screen,
        selection: usize,
        environment: Environment<'_>,
        effects: &mut Vec<Effect>,
    ) {
        let Some(entry) = screen.entry(selection) else {
            return;
        };
        let key = self.index.entries()[entry].preference_key().to_owned();
        self.ranking.reset(&key);
        effects.push(Effect::Save);
        self.follow(Row::Entry(entry), environment);
    }

    /// The list reordered under an action; keep the highlight and the scroll on the row that moved.
    fn follow(&mut self, row: Row, environment: Environment<'_>) {
        let reordered = self.screen(environment);
        if let Some(index) = reordered
            .entry_rows()
            .iter()
            .position(|&moved| moved == row)
        {
            self.select(&reordered, index);
        }
    }
}

/// What one key press came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Handled {
    /// False leaves the key to the search field.
    pub handled: bool,
    pub effects: Vec<Effect>,
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
