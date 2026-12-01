use std::collections::HashSet;

use super::*;
use crate::launcher::index::system_action_entries;

const NOW: f64 = 1_800_000_000.0;

fn application(name: &str) -> Entry {
    let mut entry = Entry::new(format!("/Applications/{name}.app"), name, Kind::Application);
    entry.bundle_id = Some(format!("com.example.{}", name.to_lowercase()));
    entry.build_search_profile();
    entry
}

fn palette() -> Palette {
    let applications = ["Calendar", "Mail", "Notes", "Safari"]
        .map(application)
        .to_vec();
    let mut palette = Palette::new(Index::new(applications, Vec::new()));
    palette.set_compact_mode(false);
    palette.shows_suggestions = true;
    palette
}

fn environment(running: &HashSet<String>) -> Environment<'_> {
    Environment {
        now: NOW,
        running,
        version: "1.0",
    }
}

fn press(
    palette: &mut Palette,
    key: Key,
    modifiers: Modifiers,
    running: &HashSet<String>,
) -> Handled {
    palette.key(key, modifiers, environment(running))
}

const BARE: Modifiers = Modifiers {
    command: false,
    shift: false,
    option: false,
    control: false,
};
const COMMAND: Modifiers = Modifiers {
    command: true,
    ..BARE
};
const SHIFT_COMMAND: Modifiers = Modifiers {
    shift: true,
    ..COMMAND
};
const OPTION_COMMAND: Modifiers = Modifiers {
    option: true,
    ..COMMAND
};

fn names(palette: &Palette, running: &HashSet<String>) -> Vec<String> {
    let screen = palette.screen(environment(running));
    screen
        .list(&palette.index)
        .into_iter()
        .map(|item| match item {
            ListItem::Header { title, .. } => format!("# {title}"),
            ListItem::Card { .. } => "card".to_owned(),
            ListItem::File { file, slot, .. } => {
                let name = &screen.file(file).name;
                slot.map_or_else(|| name.clone(), |slot| format!("{name} ⌘{slot}"))
            }
            ListItem::FileFallback { .. } => "Search Files".into(),
            ListItem::Entry { entry, slot, .. } => {
                let name = &palette.index.entries()[entry].name;
                slot.map_or_else(|| name.clone(), |slot| format!("{name} ⌘{slot}"))
            }
        })
        .collect()
}

fn selected(palette: &Palette, running: &HashSet<String>) -> String {
    let screen = palette.screen(environment(running));
    match screen.rows()[palette.selection(&screen)] {
        Row::Entry(entry) => palette.index.entries()[entry].name.clone(),
        Row::Calc => "card".to_owned(),
        Row::File(file) => screen.file(file).name.clone(),
        Row::FileFallback => "Search Files".into(),
    }
}

#[test]
fn an_empty_query_lists_one_section_per_kind() {
    let nothing = HashSet::new();
    let palette = palette();
    let listed = names(&palette, &nothing);
    assert_eq!(
        listed[..5],
        ["# Applications", "Calendar", "Mail", "Notes", "Safari"]
    );
    assert_eq!(listed[5], "# System Actions");
    assert_eq!(listed.len(), 6 + system_action_entries().len());
    let screen = palette.screen(environment(&nothing));
    assert!(matches!(
        screen.list(&palette.index)[0],
        ListItem::Header { is_first: true, .. }
    ));
    assert_eq!(
        screen.primary_action_title(&palette.index, 0),
        "Open Application"
    );
}

#[test]
fn compact_root_expands_selects_shortcuts_and_collapses_in_stock_order() {
    let nothing = HashSet::new();
    let mut palette = Palette::new(Index::new(
        vec![application("Calendar")],
        vec![Entry::new(
            Command::SearchEmoji.id(),
            Command::SearchEmoji.name(),
            Kind::Command,
        )],
    ));
    assert!(palette.is_compact());
    assert!(palette.shows_suggestions);
    assert_eq!(
        palette.compact_commands().collect::<Vec<_>>(),
        [Command::SearchEmoji]
    );
    palette.set_file_search(Some(Path::new("/Users/example")));
    assert_eq!(
        palette.compact_commands().collect::<Vec<_>>(),
        [Command::SearchEmoji, Command::SearchFiles]
    );
    palette.set_file_search(None);
    assert!(
        press(&mut palette, Key::Return, BARE, &nothing)
            .effects
            .is_empty()
    );
    press(&mut palette, Key::Right, BARE, &nothing);
    assert_eq!(palette.compact_selection(), Some(Command::SearchEmoji));
    assert_eq!(
        press(&mut palette, Key::Down, BARE, &nothing).effects,
        [Effect::RunCommand(Command::SearchEmoji.id().to_owned())]
    );
    press(&mut palette, Key::Left, BARE, &nothing);
    press(&mut palette, Key::Down, BARE, &nothing);
    assert!(!palette.is_compact());
    assert_eq!(selected(&palette, &nothing), Command::SearchEmoji.name());
    palette.set_query("nothing matches");
    assert!(!palette.is_compact());
    press(&mut palette, Key::Escape, BARE, &nothing);
    assert!(palette.query().is_empty());
    assert!(!palette.is_compact());
    assert!(
        press(&mut palette, Key::Escape, BARE, &nothing)
            .effects
            .is_empty()
    );
    assert!(palette.is_compact());
    assert_eq!(
        press(&mut palette, Key::Escape, BARE, &nothing).effects,
        [Effect::Hide]
    );
}

// Tinycast v0.17.0, Palette/RootPaletteView.swift:764-770: `vm.query.isEmpty`.
#[test]
fn typed_spaces_leave_the_arrows_to_the_field() {
    let nothing = HashSet::new();
    let mut palette = Palette::new(Index::new(
        vec![application("Calendar")],
        vec![Entry::new(
            Command::SearchEmoji.id(),
            Command::SearchEmoji.name(),
            Kind::Command,
        )],
    ));
    palette.set_query("  ");
    assert!(palette.is_compact());
    for key in [Key::Right, Key::Left] {
        assert!(!press(&mut palette, key, BARE, &nothing).handled);
    }
    assert_eq!(palette.compact_selection(), None);
}

// Tinycast v0.17.0, Palette/PalettePanel.swift:95-108.
#[test]
fn control_letters_move_like_arrows() {
    let nothing = HashSet::new();
    let control = Modifiers {
        control: true,
        ..BARE
    };
    let mut palette = palette();
    let first = selected(&palette, &nothing);
    press(&mut palette, Key::Character('n'), control, &nothing);
    assert_ne!(selected(&palette, &nothing), first);
    press(&mut palette, Key::Character('p'), control, &nothing);
    assert_eq!(selected(&palette, &nothing), first);
}

#[test]
fn the_compact_bar_follows_the_users_order_and_the_window_mode() {
    use crate::launcher::compact_bar::Edit;

    let nothing = HashSet::new();
    let command = |command: Command| Entry::new(command.id(), command.name(), Kind::Command);
    let mut palette = Palette::new(Index::new(
        Vec::new(),
        vec![
            command(Command::ClipboardHistory),
            command(Command::SearchEmoji),
            command(Command::SearchSnippets),
        ],
    ));
    palette.edit_compact_bar(Edit::Remove(Command::SearchQuicklinks));
    palette.edit_compact_bar(Edit::Add(Command::SearchSnippets));
    palette.edit_compact_bar(Edit::MoveUp(Command::SearchEmoji));
    // Search Files is on the bar but its feature is off, so it has no button.
    assert_eq!(
        palette.compact_commands().collect::<Vec<_>>(),
        [
            Command::SearchEmoji,
            Command::ClipboardHistory,
            Command::SearchSnippets,
        ]
    );
    press(&mut palette, Key::Right, BARE, &nothing);
    assert_eq!(palette.compact_selection(), Some(Command::SearchEmoji));

    palette.set_compact_mode(false);
    assert!(!palette.is_compact());
    assert_eq!(palette.run_compact_command(Command::SearchEmoji), None);
    palette.set_compact_mode(true);
    assert!(palette.is_compact());
}

#[test]
fn a_pick_on_the_compact_bar_ends_with_the_window_mode_and_with_its_shortcut() {
    use crate::launcher::compact_bar::Edit;

    let nothing = HashSet::new();
    let command = |command: Command| Entry::new(command.id(), command.name(), Kind::Command);
    let mut palette = Palette::new(Index::new(
        Vec::new(),
        vec![
            command(Command::ClipboardHistory),
            command(Command::SearchEmoji),
        ],
    ));
    let pick_emoji = |palette: &mut Palette| {
        palette.clear_compact_selection();
        press(palette, Key::Right, BARE, &nothing);
        press(palette, Key::Right, BARE, &nothing);
        assert_eq!(palette.compact_selection(), Some(Command::SearchEmoji));
    };

    // Compact, Expanded, Compact again with the launcher open: Return runs nothing.
    pick_emoji(&mut palette);
    palette.set_compact_mode(false);
    palette.set_compact_mode(true);
    assert!(
        press(&mut palette, Key::Return, BARE, &nothing)
            .effects
            .is_empty()
    );

    // A shortcut taken off the bar and put back is not picked any more.
    pick_emoji(&mut palette);
    palette.edit_compact_bar(Edit::Remove(Command::SearchEmoji));
    palette.edit_compact_bar(Edit::Add(Command::SearchEmoji));
    assert_eq!(palette.compact_selection(), None);

    // Moving it keeps the pick.
    pick_emoji(&mut palette);
    palette.edit_compact_bar(Edit::MoveUp(Command::SearchEmoji));
    assert_eq!(
        press(&mut palette, Key::Return, BARE, &nothing).effects,
        [Effect::RunCommand(Command::SearchEmoji.id().to_owned())]
    );
}

#[test]
fn a_pick_on_the_compact_bar_ends_when_its_feature_is_switched_off() {
    // The source checks the pick against the shortcuts whose feature is on
    // (Tinycast/Palette/RootPaletteView.swift:430-431, 756-757).
    let nothing = HashSet::new();
    let mut palette = Palette::new(Index::new(Vec::new(), Vec::new()));
    palette.set_file_search(Some(std::path::Path::new("/Users/someone")));
    press(&mut palette, Key::Right, BARE, &nothing);
    assert_eq!(palette.compact_selection(), Some(Command::SearchFiles));

    palette.set_file_search(None);
    assert_eq!(palette.compact_selection(), None);
    assert!(
        press(&mut palette, Key::Return, BARE, &nothing)
            .effects
            .is_empty()
    );
    press(&mut palette, Key::Down, BARE, &nothing);
    assert!(!palette.is_compact());
}

#[test]
fn a_command_kept_out_of_the_lists_keeps_its_compact_button() {
    let nothing = HashSet::new();
    let snippets = Command::SearchSnippets;
    let owns = |id: &str| id == snippets.id();
    let mut palette = Palette::new(Index::new(
        Vec::new(),
        vec![Entry::new(
            Command::SearchEmoji.id(),
            Command::SearchEmoji.name(),
            Kind::Command,
        )],
    ));
    palette.set_compact_mode(true);
    palette.edit_compact_bar(crate::launcher::compact_bar::Edit::Replace(
        Command::SearchFiles,
        snippets,
    ));
    // Snippets is on but "Show in launcher" is off: no row, but the bar keeps its button.
    palette.replace_unlisted_commands(owns, [snippets.id().to_owned()]);
    assert!(palette.is_command_enabled(snippets));
    assert_eq!(
        palette.compact_commands().collect::<Vec<_>>(),
        [Command::SearchEmoji, snippets]
    );
    palette.set_query("snippets");
    assert!(names(&palette, &nothing).is_empty());

    // Snippets off altogether: the button goes too.
    palette.replace_unlisted_commands(owns, []);
    assert!(!palette.is_command_enabled(snippets));
}

#[test]
fn a_query_lists_its_matches_as_results() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.set_query("saf");
    assert_eq!(names(&palette, &nothing), ["# Results", "Safari"]);
    palette.set_query("zzzz");
    assert!(names(&palette, &nothing).is_empty());
}

#[test]
fn arrows_move_the_highlight_and_stop_at_the_ends() {
    let nothing = HashSet::new();
    let mut palette = palette();
    assert!(press(&mut palette, Key::Up, BARE, &nothing).handled);
    assert_eq!(selected(&palette, &nothing), "Calendar");
    press(&mut palette, Key::Down, BARE, &nothing);
    assert_eq!(selected(&palette, &nothing), "Mail");
    assert_eq!(palette.scroll().kind, ScrollKind::Follow);
    palette.set_query("s");
    assert_eq!(palette.scroll().kind, ScrollKind::Top);
    for _ in 0..500 {
        press(&mut palette, Key::Down, BARE, &nothing);
    }
    let screen = palette.screen(environment(&nothing));
    assert_eq!(palette.selection(&screen), screen.rows().len() - 1);
}

#[test]
fn return_launches_and_teaches_the_ranking() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.set_query("no");
    let outcome = press(&mut palette, Key::Return, BARE, &nothing);
    assert_eq!(
        outcome.effects,
        [
            Effect::Hide,
            Effect::Launch("/Applications/Notes.app".to_owned()),
            Effect::Save,
        ]
    );
    assert!(palette.ranking.has_ranking("com.example.notes"));
    let usage = palette.ranking.usage("com.example.notes", NOW);
    assert_eq!(usage.search_terms, ["no"]);

    // A query that names the category says nothing about the entry it opened.
    palette.set_query("applications");
    press(&mut palette, Key::Return, BARE, &nothing);
    let learned = palette
        .ranking
        .usage(&selected_key(&palette, &nothing), NOW);
    assert!(!learned.search_terms.contains(&"applications".to_owned()));
}

fn selected_key(palette: &Palette, running: &HashSet<String>) -> String {
    format!("com.example.{}", selected(palette, running).to_lowercase())
}

#[test]
fn a_system_action_is_handed_over_and_never_run_here() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.set_query("empty trash");
    let outcome = press(&mut palette, Key::Return, BARE, &nothing);
    assert_eq!(
        outcome.effects,
        [
            Effect::Save,
            Effect::RunSystemAction(SystemAction::EmptyTrash)
        ]
    );
    for action in crate::launcher::system_action::ALL {
        palette.set_query(action.name());
        let outcome = press(&mut palette, Key::Return, BARE, &nothing);
        assert!(
            outcome.effects.contains(&Effect::RunSystemAction(action)),
            "{action:?}"
        );
    }
}

#[test]
fn favorites_pin_reorder_and_answer_their_digit() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.set_query("");
    press(&mut palette, Key::Down, BARE, &nothing);
    press(&mut palette, Key::Down, BARE, &nothing);
    assert_eq!(selected(&palette, &nothing), "Notes");
    let outcome = press(&mut palette, Key::Character('f'), SHIFT_COMMAND, &nothing);
    assert_eq!(outcome.effects, [Effect::Save]);
    // The highlight stays in Favorites, at the top.
    assert_eq!(selected(&palette, &nothing), "Notes");
    assert_eq!(names(&palette, &nothing)[..2], ["# Favorites", "Notes ⌘1"]);

    press(&mut palette, Key::Down, BARE, &nothing);
    assert_eq!(selected(&palette, &nothing), "Calendar");
    press(&mut palette, Key::Character('f'), SHIFT_COMMAND, &nothing);
    assert_eq!(
        names(&palette, &nothing)[..3],
        ["# Favorites", "Notes ⌘1", "Calendar ⌘2"]
    );
    assert_eq!(selected(&palette, &nothing), "Notes");

    // ⌥⌘↓ swaps with the neighbour and follows the row; the end has nowhere to go.
    assert!(press(&mut palette, Key::Down, OPTION_COMMAND, &nothing).handled);
    assert_eq!(
        names(&palette, &nothing)[..3],
        ["# Favorites", "Calendar ⌘1", "Notes ⌘2"]
    );
    assert_eq!(selected(&palette, &nothing), "Notes");
    let before = palette.favorites.keys().to_vec();
    press(&mut palette, Key::Down, OPTION_COMMAND, &nothing);
    assert_eq!(palette.favorites.keys(), before);

    let outcome = press(&mut palette, Key::Character('1'), COMMAND, &nothing);
    assert!(
        outcome
            .effects
            .contains(&Effect::Launch("/Applications/Calendar.app".to_owned()))
    );
    assert!(
        press(&mut palette, Key::Character('9'), COMMAND, &nothing)
            .effects
            .is_empty()
    );

    // Removing a favorite moves the highlight to the neighbour above.
    press(&mut palette, Key::Character('f'), SHIFT_COMMAND, &nothing);
    assert_eq!(
        names(&palette, &nothing)[..2],
        ["# Favorites", "Calendar ⌘1"]
    );
    assert_eq!(selected(&palette, &nothing), "Calendar");
}

#[test]
fn hiding_a_row_gives_its_place_to_the_next_one() {
    let nothing = HashSet::new();
    let mut palette = palette();
    press(&mut palette, Key::Down, BARE, &nothing);
    assert!(press(&mut palette, Key::Character('h'), SHIFT_COMMAND, &nothing).handled);
    assert!(!palette.visibility.is_item_visible("com.example.mail"));
    assert_eq!(selected(&palette, &nothing), "Notes");
    assert!(!names(&palette, &nothing).contains(&"Mail".to_owned()));
}

#[test]
fn the_actions_menu_filters_moves_and_runs() {
    let running: HashSet<String> = ["/Applications/Calendar.app".to_owned()].into();
    let mut palette = palette();
    assert!(press(&mut palette, Key::Character('k'), COMMAND, &running).handled);
    let menu = palette
        .menu(environment(&running))
        .expect("⌘K opens the actions");
    assert_eq!(menu.kind, MenuKind::Actions);
    assert_eq!(menu.content.header.as_deref(), Some("Calendar"));
    assert!(
        menu.content
            .items
            .iter()
            .any(|item| item.action == MenuAction::Quit)
    );

    press(&mut palette, Key::Down, BARE, &running);
    assert_eq!(
        palette
            .menu(environment(&running))
            .map(|menu| menu.selection),
        Some(1)
    );
    // The list beneath does not move while the menu is up.
    assert_eq!(selected(&palette, &running), "Calendar");

    palette.set_menu_query("force", environment(&running));
    let menu = palette.menu(environment(&running)).expect("still open");
    assert_eq!(menu.content.items.len(), 1);
    assert_eq!(menu.selection, 0);
    // The first Escape clears the menu's query, the second closes it, the third hides.
    press(&mut palette, Key::Escape, BARE, &running);
    assert_eq!(palette.menu_query(), Some(""));
    palette.set_menu_query("force", environment(&running));
    let outcome = press(&mut palette, Key::Return, BARE, &running);
    assert_eq!(
        outcome.effects,
        [Effect::Quit {
            path: "/Applications/Calendar.app".to_owned(),
            bundle_id: "com.example.calendar".to_owned(),
            force: true,
        }]
    );
    assert!(!palette.is_menu_open());
    assert_eq!(
        press(&mut palette, Key::Escape, BARE, &running).effects,
        [Effect::Hide]
    );
}

#[test]
fn quit_and_restart_need_a_running_application() {
    let nothing = HashSet::new();
    let mut palette = palette();
    let quit = Modifiers {
        control: true,
        shift: true,
        ..BARE
    };
    assert!(!press(&mut palette, Key::Character('q'), quit, &nothing).handled);
    assert!(!press(&mut palette, Key::Character('r'), COMMAND, &nothing).handled);
    let running: HashSet<String> = ["/Applications/Calendar.app".to_owned()].into();
    let outcome = press(&mut palette, Key::Character('r'), COMMAND, &running);
    assert_eq!(
        outcome.effects,
        [
            Effect::Hide,
            Effect::Restart {
                path: "/Applications/Calendar.app".to_owned(),
                bundle_id: "com.example.calendar".to_owned(),
            }
        ]
    );
}

#[test]
fn escape_clears_the_query_before_it_hides() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.set_query("notes");
    assert!(
        press(&mut palette, Key::Escape, BARE, &nothing)
            .effects
            .is_empty()
    );
    assert_eq!(palette.query(), "");
    assert_eq!(
        press(&mut palette, Key::Escape, BARE, &nothing).effects,
        [Effect::Hide]
    );
}

#[test]
fn command_return_reveals_an_application_only() {
    let nothing = HashSet::new();
    let mut palette = palette();
    let outcome = press(&mut palette, Key::Return, COMMAND, &nothing);
    assert_eq!(
        outcome.effects,
        [
            Effect::Hide,
            Effect::ShowInFinder("/Applications/Calendar.app".to_owned())
        ]
    );
    palette.set_query("lock screen");
    assert!(!press(&mut palette, Key::Return, COMMAND, &nothing).handled);
}

#[test]
fn the_app_menu_quits_islandcast() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.toggle_app_menu();
    let menu = palette.menu(environment(&nothing)).expect("open");
    assert_eq!(menu.content.header.as_deref(), Some("Islandcast v1.0"));
    assert_eq!(
        palette.activate_menu_item(2, environment(&nothing)),
        [Effect::QuitIslandcast]
    );
    assert!(!palette.is_menu_open());
}

#[test]
fn the_app_menu_and_command_comma_open_settings() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.toggle_app_menu();
    assert_eq!(
        palette.activate_menu_item(0, environment(&nothing)),
        [Effect::RunCommand("command:about".to_owned())]
    );
    palette.toggle_app_menu();
    assert_eq!(
        palette.activate_menu_item(1, environment(&nothing)),
        [Effect::RunCommand("command:settings".to_owned())]
    );
    let command = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    palette.toggle_app_menu();
    let handled = palette.key(Key::Character(','), command, environment(&nothing));
    assert!(handled.handled);
    assert_eq!(
        handled.effects,
        [Effect::RunCommand("command:settings".to_owned())]
    );
    assert!(!palette.is_menu_open());
}

#[test]
fn settings_lists_one_row_for_two_copies_of_an_app() {
    let mail = application("Mail");
    let mut copy = Entry::new(
        "/Users/example/Applications/Mail.app",
        "Mail",
        Kind::Application,
    );
    copy.bundle_id = mail.bundle_id.clone();
    copy.primary_installation_id = Some(mail.id.clone());
    copy.build_search_profile();
    let mut first = mail.clone();
    first.primary_installation_id = Some(mail.id.clone());
    let palette = Palette::new(Index::new(vec![first, copy], Vec::new()));
    for query in ["", "mail"] {
        let listed: Vec<_> = palette
            .settings_items(Kind::Application, query, NOW)
            .into_iter()
            .map(|index| palette.index.entries()[index].id.clone())
            .collect();
        assert_eq!(listed, std::slice::from_ref(&mail.id), "query {query:?}");
    }
}

#[test]
fn settings_lists_a_kind_whole_and_a_query_only_narrows_it() {
    let mut palette = palette();
    let name = |palette: &Palette, index: usize| palette.index.entries()[index].name.clone();
    palette
        .visibility
        .set_item_visible(false, "com.example.mail");
    let all: Vec<String> = palette
        .settings_items(Kind::Application, "", NOW)
        .into_iter()
        .map(|index| name(&palette, index))
        .collect();
    assert_eq!(
        all,
        ["Calendar", "Mail", "Notes", "Safari"],
        "hidden rows stay listed"
    );

    palette.sensitivity = SearchSensitivity::Low;
    let found: Vec<String> = palette
        .settings_items(Kind::Application, "a", NOW)
        .into_iter()
        .map(|index| name(&palette, index))
        .collect();
    assert_eq!(
        found,
        ["Calendar", "Mail", "Safari"],
        "index order, not ranking order"
    );

    let actions = palette.settings_items(Kind::SystemAction, "", NOW);
    assert_eq!(actions.len(), system_action_entries().len());
    assert!(
        palette
            .settings_items(Kind::SystemAction, "zzqqx", NOW)
            .is_empty()
    );
}

#[test]
fn escape_still_clears_text_before_close_and_pop_to_root() {
    let running = HashSet::new();
    let mut palette = palette();
    palette.preferences.escape_key_behavior = EscapeKeyBehavior::CloseAndPopToRoot;
    palette.set_query("mail");
    assert!(
        press(&mut palette, Key::Escape, BARE, &running)
            .effects
            .is_empty()
    );
    assert_eq!(palette.query(), "");
    assert_eq!(
        press(&mut palette, Key::Escape, BARE, &running).effects,
        [Effect::HideAndPopToRoot],
    );
}

#[test]
fn calculator_style_applies_to_the_card_and_the_text_copied_from_it() {
    /// The text the accepted calculation puts on the clipboard.
    fn copied(palette: &mut Palette, query: &str) -> Option<String> {
        palette.set_query(query);
        let effects = press(palette, Key::Return, BARE, &HashSet::new()).effects;
        let [
            Effect::Hide,
            Effect::AcceptCalculation(calculation, action, format),
        ] = effects.as_slice()
        else {
            panic!("Return accepts the calculation, got {effects:?}");
        };
        calculation.action_text(*action, *format)
    }

    let mut palette = palette();
    palette.calculator.numbers = NumberFormat::DECIMAL_COMMA;
    assert_eq!(palette.system_number_format(), NumberFormat::DECIMAL_COMMA);
    assert_eq!(copied(&mut palette, "2,5 + 1").as_deref(), Some("3,5"));
    palette.preferences.calc_number_style = CalcNumberStyle::English;
    assert_eq!(palette.number_format(), NumberFormat::ENGLISH);
    assert_eq!(copied(&mut palette, "2.5 + 1").as_deref(), Some("3.5"));
}

#[test]
fn an_application_with_a_hot_key_leaves_the_suggestions() {
    fn suggested(palette: &Palette) -> Vec<String> {
        let results = palette.index.ordered_results("", palette.stores(NOW));
        results.entries[results.favorite_count..][..results.suggestion_count]
            .iter()
            .map(|&index| palette.index.entries()[index].name.clone())
            .collect()
    }

    let mut palette = palette();
    for _ in 0..3 {
        palette.ranking.visit("com.example.notes", None, NOW);
        palette.ranking.visit("com.example.mail", None, NOW);
    }
    assert_eq!(suggested(&palette), ["Mail", "Notes"]);
    palette.shows_suggestions = false;
    assert!(suggested(&palette).is_empty());
    palette.shows_suggestions = true;
    palette
        .app_hotkeys
        .set("com.example.notes", Some(crate::launcher::DEFAULT_SHORTCUT));
    assert_eq!(suggested(&palette), ["Mail"]);

    // So does an entry whose own feature reported a hot key for it.
    let mail = palette
        .index
        .entries()
        .iter()
        .find(|entry| entry.name == "Mail")
        .expect("Mail is listed")
        .clone();
    assert_eq!(palette.hotkey_caps(&mail), None);
    palette.replace_hotkey_caps(|_| true, [(mail.id.clone(), vec!["⌘".to_owned()])]);
    assert_eq!(palette.hotkey_caps(&mail), Some(&["⌘".to_owned()][..]));
    assert!(suggested(&palette).is_empty());
    // A feature replaces only what it owns.
    palette.replace_hotkey_caps(|id| id != mail.id, []);
    assert!(suggested(&palette).is_empty());
    palette.replace_hotkey_caps(|id| id == mail.id, []);
    assert_eq!(suggested(&palette), ["Mail"]);
}

// Tinycast v0.17.0, Launcher/Model/CommandID.swift:238-246.
#[test]
fn a_new_user_is_offered_search_files_after_clipboard_history() {
    let commands = [Command::SearchEmoji, Command::ClipboardHistory]
        .map(|command| Entry::new(command.id(), command.name(), Kind::Command));
    let mut palette = Palette::new(Index::new(Vec::new(), commands.to_vec()));
    palette.set_file_search(Some(Path::new("/Users/example")));
    let results = palette.index.ordered_results("", palette.stores(NOW));
    let suggested: Vec<_> = results.entries[results.favorite_count..][..results.suggestion_count]
        .iter()
        .map(|&index| palette.index.entries()[index].name.as_str())
        .collect();
    assert_eq!(
        suggested,
        [
            Command::ClipboardHistory.name(),
            Command::SearchFiles.name(),
            Command::SearchEmoji.name()
        ]
    );
}

#[test]
fn file_favorites_share_slots_and_stay_searchable_without_indexed_hits() {
    let nothing = HashSet::new();
    let home = Path::new("/Users/example");
    let hit = Hit::new(home.join("Documents/Notes.pdf"), false, home);
    let mut palette = palette();
    assert!(Command::for_entry_id("command:search-files").is_some());
    assert!(
        !palette
            .index
            .entries()
            .iter()
            .any(|entry| entry.id == Command::SearchFiles.id())
    );
    palette.set_file_search(Some(home));
    palette.favorites.toggle(&hit.favorite_key().unwrap());
    palette.favorites.toggle("com.example.notes");
    assert_eq!(
        &names(&palette, &nothing)[..3],
        ["# Favorites", "Notes.pdf ⌘1", "Notes ⌘2"]
    );
    assert_eq!(
        press(&mut palette, Key::Character('1'), COMMAND, &nothing).effects,
        [Effect::File(hit.clone(), FileAction::Open)]
    );
    palette.set_query("note");
    let rows = names(&palette, &nothing);
    let app = rows.iter().position(|row| row == "Notes").unwrap();
    let file = rows.iter().position(|row| row == "Notes.pdf").unwrap();
    let fallback = rows.iter().rposition(|row| row == "Search Files").unwrap();
    assert!(app < file && file < fallback);
    palette.set_file_search(None);
    assert!(
        !names(&palette, &nothing)
            .iter()
            .any(|row| row == "Notes.pdf")
    );
    assert_eq!(
        palette.favorites.keys().len(),
        2,
        "disabling preserves the favorite"
    );
}

#[test]
fn fallback_passes_the_query_to_file_search() {
    let mut palette = palette();
    let nothing = HashSet::new();
    palette.set_file_search(Some(Path::new("/Users/example")));
    palette.set_query("unmatchable notes draft");
    let screen = palette.screen(environment(&nothing));
    let fallback = screen
        .rows()
        .iter()
        .position(|row| *row == Row::FileFallback)
        .unwrap();
    let effects = palette.click_row(fallback, environment(&nothing));
    assert_eq!(
        effects,
        [Effect::SearchFiles("unmatchable notes draft".into())]
    );
}

// Tinycast/Features/Launcher/UI/LauncherCoordinator.swift:156-158 expands a snippet from the
// launcher whatever Search Snippets' default action is.
#[test]
fn return_on_a_root_snippet_pastes_it() {
    let nothing = HashSet::new();
    let mut palette = palette();
    palette.index.replace_kind(
        Kind::Snippet,
        vec![Entry::new("snippet:/s/sig.md", "Signature", Kind::Snippet)],
    );
    palette.set_query("signature");
    let outcome = press(&mut palette, Key::Return, BARE, &nothing);
    assert_eq!(
        outcome.effects.last(),
        Some(&Effect::TextItem(
            "snippet:/s/sig.md".to_owned(),
            crate::text_items::launcher::ItemAction::Paste
        ))
    );
}
