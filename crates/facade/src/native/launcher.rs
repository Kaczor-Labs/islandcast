use std::{collections::HashSet, path::Path};

use core_rules::{
    downloads_extras::{
        Store,
        commands::Builtin,
        inline::{
            self, Action as CalcAction, Answer, Environment as CalculatorEnvironment,
            Value as CalculationValue,
        },
    },
    launcher::{
        command::{self, Command},
        index::{self, Entry, Index, Kind, ScannedBundle},
        palette::{Effect, Environment, Key, ListItem, Palette},
        ranking::RankingStore,
        shortcut::Modifiers,
        stored::Stored,
        system_action::{self, SystemAction},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::pages::commands::Commands;

#[derive(Deserialize)]
pub(super) struct Input {
    now: f64,
    #[serde(default)]
    running: HashSet<String>,
    #[serde(default)]
    finder_warns: bool,
    #[serde(default)]
    quit_targets: usize,
    #[serde(flatten)]
    change: Change,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Change {
    Refresh,
    CalculatorHistory {
        query: String,
        decimal: Option<String>,
        grouping: Option<String>,
    },
    CalculatorAccept {
        row: inline::HistoryEntry,
    },
    ResetRanking,
    TextCatalogue {
        quicklinks: Vec<EntryInput>,
        snippets: Vec<EntryInput>,
        reset: bool,
        complete: bool,
    },
    QuicklinkOpened {
        id: String,
    },
    PageCommands {
        pages: Commands,
    },
    ScriptCatalogue {
        commands: Vec<EntryInput>,
    },
    CaptureCommands,
    Catalogue {
        bundles: Vec<Bundle>,
        reset: bool,
        complete: bool,
    },
    Load {
        settings: Value,
        ranking: String,
    },
    Open {
        reset: bool,
        decimal: String,
        grouping: String,
        time_zone: String,
        region: Option<String>,
    },
    Query {
        query: String,
    },
    Key {
        key: String,
        command: bool,
        shift: bool,
        option: bool,
        control: bool,
    },
    Row {
        row: usize,
    },
    Primary,
    Actions {
        row: Option<usize>,
    },
    MenuRow {
        row: usize,
    },
    Items {
        category: String,
        query: String,
    },
    Alias {
        id: String,
        alias: String,
    },
    Visible {
        id: String,
        visible: bool,
    },
    Category {
        category: String,
        enabled: bool,
    },
}

#[derive(Deserialize)]
struct EntryInput {
    id: String,
    title: String,
    subtitle: Option<String>,
    symbol: Option<String>,
    #[serde(default)]
    keywords: Vec<String>,
}

impl EntryInput {
    fn entry(self, kind: Kind, prefix: Option<&str>) -> Entry {
        let id = match prefix {
            Some(prefix) => format!("{prefix}:{}", self.id),
            None => self.id,
        };
        let mut entry = Entry::new(id, self.title, kind);
        entry.subtitle = self.subtitle;
        entry.symbol = self.symbol;
        entry.keywords = self.keywords;
        entry
    }
}

#[derive(Deserialize)]
struct Bundle {
    path: String,
    bundle_id: Option<String>,
    names: Vec<String>,
    alternate_names: Vec<String>,
    declared_name: Option<String>,
    version: Option<String>,
    installed_at: Option<f64>,
}

#[derive(Default)]
pub(super) struct Launcher {
    bundles: Vec<ScannedBundle>,
    palette: Option<Palette>,
    quicklinks: Vec<Entry>,
    snippets: Vec<Entry>,
    pages: Commands,
}

fn action_for(id: &str) -> Option<SystemAction> {
    system_action::ALL
        .into_iter()
        .find(|action| action.entry_id() == id)
}

fn initial_palette() -> Palette {
    let mut commands: Vec<_> = command::entries()
        .into_iter()
        .filter(|entry| {
            matches!(
                Command::for_entry_id(&entry.id),
                Some(
                    Command::Settings
                        | Command::About
                        | Command::Quit
                        | Command::ClipboardHistory
                        | Command::SearchEmoji
                        | Command::SearchQuicklinks
                        | Command::CreateQuicklink
                        | Command::ImportQuicklinks
                        | Command::ExportQuicklinks
                        | Command::SearchSnippets
                        | Command::CreateSnippet
                        | Command::NoiseControlAnc
                        | Command::NoiseControlTransparency
                        | Command::NoiseControlAdaptive
                        | Command::NoiseControlOff
                )
            )
        })
        .collect();
    commands.extend(
        [Builtin::CleanUrl, Builtin::CalculatorHistory]
            .into_iter()
            .map(|builtin| {
                let (title, keywords) = builtin.metadata();
                let mut entry = Entry::new(builtin.entry_id(), title, Kind::Command);
                entry.keywords = keywords.iter().map(|key| (*key).to_owned()).collect();
                entry
            }),
    );
    let mut index = Index::new(Vec::new(), commands);
    let actions = index::system_action_entries()
        .into_iter()
        .filter(|entry| {
            use SystemAction::*;
            matches!(
                action_for(&entry.id),
                Some(
                    Restart
                        | ShutDown
                        | LogOut
                        | OpenTrash
                        | EmptyTrash
                        | QuitAllApps
                        | HideOtherApps
                        | UnhideAllApps
                        | Sleep
                        | SleepDisplays
                        | ShowScreenSaver
                        | ShowDesktop
                        | ToggleMute
                        | Volume0
                        | Volume25
                        | Volume50
                        | Volume75
                        | Volume100
                        | VolumeUp
                        | VolumeDown
                        | ToggleAppearance
                )
            )
        })
        .collect();
    index.replace_kind(Kind::SystemAction, actions);
    Palette::new(index)
}

fn category_kind(category: &str) -> Kind {
    if category == "applications" {
        Kind::Application
    } else {
        Kind::SystemAction
    }
}

impl Launcher {
    #[cfg(target_os = "macos")]
    pub(super) fn set_window_commands(&mut self, commands: Vec<Entry>) {
        self.palette
            .get_or_insert_with(initial_palette)
            .index
            .replace_kind(Kind::WindowCommand, commands);
    }

    pub(super) fn update(&mut self, input: Input, data: Option<&Path>) -> Value {
        let palette = self.palette.get_or_insert_with(initial_palette);
        let env = Environment {
            now: input.now,
            running: &input.running,
            version: "",
        };
        let mut handled = true;
        let mut effects = Vec::new();
        match input.change {
            Change::Refresh => {}
            Change::ResetRanking => {
                palette.ranking.reset_all();
                effects.push(Effect::Save);
            }
            Change::QuicklinkOpened { id } => {
                effects.extend(palette.confirm_quicklink_open(&id, input.now));
            }
            Change::TextCatalogue {
                quicklinks,
                snippets,
                reset,
                complete,
            } => {
                if reset {
                    self.quicklinks.clear();
                    self.snippets.clear();
                }
                self.quicklinks.extend(
                    quicklinks
                        .into_iter()
                        .map(|item| item.entry(Kind::Quicklink, Some("quicklink"))),
                );
                self.snippets.extend(
                    snippets
                        .into_iter()
                        .map(|item| item.entry(Kind::Snippet, Some("snippet"))),
                );
                if complete {
                    palette
                        .index
                        .replace_kind(Kind::Quicklink, std::mem::take(&mut self.quicklinks));
                    palette
                        .index
                        .replace_kind(Kind::Snippet, std::mem::take(&mut self.snippets));
                }
            }
            Change::CalculatorAccept { row } => {
                let Some(path) = data else { return Value::Null };
                return match Store::open(path)
                    .and_then(|mut store| inline::record_history(&mut store, row))
                {
                    Ok(()) => json!({"saved": true}),
                    Err(error) => json!({"error": error.to_string()}),
                };
            }
            Change::CalculatorHistory {
                query,
                decimal,
                grouping,
            } => {
                let format = decimal
                    .and_then(|decimal| {
                        inline::NumberFormat::from_separators(&decimal, grouping.as_deref(), 3, 3)
                    })
                    .unwrap_or_else(|| palette.number_format());
                let rows = data.and_then(|path| Store::open(path).ok()).and_then(|store| inline::history(&store).ok())
                    .unwrap_or_default().into_iter().enumerate().filter(|(_, row)| row.matches(&query, format))
                    .map(|(index, row)| json!({"id": index, "title": row.result, "subtitle": row.expression, "text": row.copy_text()}))
                    .collect::<Vec<_>>();
                return json!({"rows": rows});
            }
            Change::ScriptCatalogue { commands } => {
                let owns = |id: &str| id.starts_with(core_rules::script_commands::ENTRY_PREFIX);
                let scripts = commands
                    .into_iter()
                    .filter(|item| owns(&item.id))
                    .map(|item| item.entry(Kind::Command, None));
                palette.index.replace_commands(owns, scripts);
            }
            Change::CaptureCommands => {
                if let Some(store) =
                    data.and_then(|path| core_rules::capture::Store::open(path).ok())
                {
                    crate::capture::populate(&store, palette);
                }
            }
            Change::PageCommands { pages } => {
                self.pages = pages;
                self.pages.install(&mut palette.index);
                let query = palette.query().to_owned();
                self.pages.update_query(&mut palette.index, &query);
            }
            Change::Catalogue {
                bundles,
                reset,
                complete,
            } => {
                if reset {
                    self.bundles.clear();
                }
                self.bundles
                    .extend(bundles.into_iter().map(|bundle| ScannedBundle {
                        path: bundle.path,
                        bundle_id: bundle.bundle_id,
                        names: bundle.names,
                        alternate_names: bundle.alternate_names,
                        declared_name: bundle.declared_name,
                        version: bundle.version,
                        installed_at: bundle.installed_at,
                    }));
                if complete {
                    let apps = index::scan(std::mem::take(&mut self.bundles), str::to_owned);
                    palette
                        .index
                        .replace_applications(Index::new(apps, Vec::new()));
                }
                return Value::Null;
            }
            Change::Load { settings, ranking } => {
                Stored::from_json(&settings.to_string()).apply(palette);
                palette.ranking = RankingStore::from_json(&ranking, input.now);
                return json!({ "scopes": palette.search_scopes });
            }
            Change::Open {
                reset,
                decimal,
                grouping,
                time_zone,
                region,
            } => {
                use core_rules::downloads_extras::inline::NumberFormat;
                let numbers = NumberFormat::from_separators(&decimal, Some(&grouping), 3, 3)
                    .unwrap_or_default();
                palette.set_calculator(
                    CalculatorEnvironment {
                        numbers,
                        unix_seconds: input.now as i64,
                        time_zone,
                        region,
                        twelve_hour_clock: false,
                        meridiem: None,
                        calendar_names: None,
                        week_rules: Default::default(),
                    },
                    None,
                );
                if reset {
                    palette.opened();
                } else {
                    palette.reopened();
                }
            }
            Change::Query { query } => {
                if palette.is_menu_open() {
                    palette.set_menu_query(&query, env);
                } else {
                    self.pages.update_query(&mut palette.index, &query);
                    palette.set_query(&query);
                }
            }
            Change::Key {
                key,
                command,
                shift,
                option,
                control,
            } => {
                let key = match key.as_str() {
                    "down" => Key::Down,
                    "up" => Key::Up,
                    "left" => Key::Left,
                    "right" => Key::Right,
                    "return" => Key::Return,
                    "escape" => Key::Escape,
                    "tab" => Key::Tab,
                    _ => match key.chars().next() {
                        Some(letter) => Key::Character(letter),
                        None => return Value::Null,
                    },
                };
                let result = palette.key(
                    key,
                    Modifiers {
                        command,
                        shift,
                        option,
                        control,
                    },
                    env,
                );
                handled = result.handled;
                effects = result.effects;
            }
            Change::Row { row } => effects = palette.click_row(row, env),
            Change::Primary => effects = palette.activate_selection(env),
            Change::Actions { row: Some(row) } => palette.open_row_actions(row, env),
            Change::Actions { row: None } => palette.toggle_actions(env),
            Change::MenuRow { row } => effects = palette.activate_menu_item(row, env),
            Change::Items { category, query } => {
                let kind = category_kind(&category);
                let items: Vec<_> = palette
                    .settings_items(kind, &query, input.now)
                    .into_iter()
                    .map(|index| {
                        let entry = &palette.index.entries()[index];
                        let mut row = entry_value(entry, palette, env);
                        row["alias"] =
                            json!(palette.aliases.alias(entry.preference_key()).unwrap_or(""));
                        row["visible"] =
                            json!(palette.visibility.is_item_visible(entry.preference_key()));
                        row
                    })
                    .collect();
                return json!({ "enabled": palette.visibility.is_kind_enabled(kind), "items": items });
            }
            Change::Alias { id, alias } => {
                if let Some(entry) = palette.index.entry(&id) {
                    palette.aliases.set_alias(&alias, entry.preference_key());
                    effects.push(Effect::Save);
                }
            }
            Change::Visible { id, visible } => {
                if let Some(entry) = palette.index.entry(&id) {
                    palette
                        .visibility
                        .set_item_visible(visible, entry.preference_key());
                    effects.push(Effect::Save);
                }
            }
            Change::Category { category, enabled } => {
                palette
                    .visibility
                    .set_kind_enabled(enabled, category_kind(&category));
                effects.push(Effect::Save);
            }
        }
        let screen = palette.screen(env);
        let menu = palette.menu(env).map(|menu| {
            let items: Vec<_> = menu
                .content
                .items
                .iter()
                .map(|item| {
                    json!({
                        "title": item.title, "symbol": item.symbol, "enabled": item.is_enabled,
                        "shortcut": item.shortcut, "divider": item.starts_section
                    })
                })
                .collect();
            json!({ "header": menu.content.header, "items": items, "selection": menu.selection })
        });
        let rows: Vec<_> = screen.list().iter().filter_map(|line| match *line {
            ListItem::Header { title, .. } => Some(json!({ "title": title })),
            ListItem::Card { row } => {
                let (title, subtitle) = match screen.answer()? {
                    Answer::Calculator(calculation) => {
                        let display = match &calculation.value {
                            CalculationValue::Answer { display, .. } | CalculationValue::Error(display) => display,
                        };
                        (display.clone(), calculation.expression.clone())
                    }
                    Answer::Swatch(swatch) => (swatch.primary(), "Color".to_owned()),
                };
                Some(json!({ "row": row, "title": title, "subtitle": subtitle, "symbol": "equal" }))
            }
            ListItem::Entry { row, entry, slot } => {
                let mut value = entry_value(&palette.index.entries()[entry], palette, env);
                value["row"] = json!(row);
                value["slot"] = json!(slot);
                Some(value)
            }
            ListItem::File { .. } | ListItem::FileFallback { .. } => None,
        }).collect();
        let effects: Vec<_> = effects
            .into_iter()
            .filter_map(|effect| {
                effect_value(effect, palette, input.finder_warns, input.quit_targets)
            })
            .collect();
        json!({ "query": palette.menu_query().unwrap_or_else(|| palette.query()),
            "compact": palette.is_compact(), "selection": palette.selection(&screen), "rows": rows,
            "menu": menu, "handled": handled, "effects": effects, "has_actions": palette.has_actions(&screen),
            "primary": screen.primary_action_title(&palette.index, palette.selection(&screen)) })
    }
}

fn entry_value(entry: &Entry, palette: &Palette, env: Environment<'_>) -> Value {
    let symbol = action_for(&entry.id)
        .map(SystemAction::sf_symbol)
        .or_else(|| Command::for_entry_id(&entry.id).map(Command::sf_symbol))
        .or_else(|| Builtin::for_entry(&entry.id).map(Builtin::symbol))
        .or_else(|| {
            core_rules::capture::Command::from_id(&entry.id).map(|command| command.icon().0)
        })
        .or(entry.symbol.as_deref());
    json!({ "id": entry.id, "title": entry.name, "subtitle": entry.subtitle,
        "type": entry.kind_label(), "symbol": symbol, "path": (entry.kind == Kind::Application).then_some(&entry.id),
        "running": env.is_running(entry), "keycaps": palette.hotkey_caps(entry) })
}

fn effect_value(
    effect: Effect,
    palette: &Palette,
    finder_warns: bool,
    quit_targets: usize,
) -> Option<Value> {
    Some(match effect {
        Effect::Hide => json!({ "kind": "hide" }),
        Effect::HideAndPopToRoot => json!({ "kind": "hide_and_reset" }),
        Effect::Launch(path) => json!({ "kind": "launch", "value": path }),
        Effect::ShowInFinder(path) => json!({ "kind": "reveal", "value": path }),
        Effect::Quit { path, force, .. } => {
            json!({ "kind": "quit_app", "value": path, "force": force })
        }
        Effect::Restart { path, .. } => json!({ "kind": "restart_app", "value": path }),
        Effect::RunCommand(id) => json!({ "kind": "command", "value": id }),
        Effect::QuitIslandcast => json!({ "kind": "command", "value": Command::Quit.id() }),
        Effect::Copy(text) => json!({ "kind": "copy", "value": text }),
        Effect::AcceptCalculation(calculation, action, format) => {
            let text = calculation.action_text(action, format)?;
            let CalculationValue::Answer { display, .. } = calculation.value else {
                return None;
            };
            json!({"kind": "calculator_accept", "value": (action != CalcAction::Chain).then_some(text),
                "history": inline::HistoryEntry { expression: calculation.expression, result: display }})
        }
        Effect::TextItem(id, action) => {
            use core_rules::text_items::launcher::ItemAction;
            let name = match action {
                ItemAction::Open => "open",
                ItemAction::Paste => "paste",
                ItemAction::Copy => "copy",
                ItemAction::Edit => "edit",
                _ => return None,
            };
            json!({"kind": "text_item", "value": id, "action": name})
        }
        Effect::RunSystemAction(action) => {
            if action == SystemAction::QuitAllApps && quit_targets == 0 {
                return None;
            }
            let prompt = if action == SystemAction::QuitAllApps {
                system_action::quit_all_prompt(quit_targets)
            } else {
                action.prompt(|| finder_warns)
            };
            json!({ "kind": "system", "value": action.id(), "prompt": prompt.map(|prompt|
                json!({ "title": prompt.title, "message": prompt.message, "button": prompt.confirm_title })) })
        }
        Effect::Save => {
            let stored = Stored::of(palette, None);
            json!({ "kind": "save", "settings": {
                "favoriteApps": stored.favorite_apps, "hiddenLauncherItems": stored.hidden_launcher_items,
                "hiddenLauncherKinds": stored.hidden_launcher_kinds, "launcherAliases": stored.launcher_aliases
            }, "ranking": palette.ranking.to_json() })
        }
        _ => return None,
    })
}
