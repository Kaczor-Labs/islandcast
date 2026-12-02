//! Script commands: reads the folder when the launcher opens or Reload is pressed, runs a chosen
//! script off the main thread, and shows its output the way its mode asks. Nothing here runs on
//! a timer except one expiry per card on the pill.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AnyView, App, AppContext, Context, Entity, Global, Task};
use islandcast_core::island::PILL_WIDTH;
use islandcast_core::launcher::palette::Effect;
use islandcast_core::script_commands::{
    self, Card, Catalog, ENTRY_PREFIX, Mode, Presentation, Tone,
};
use islandcast_ui::script_commands::{ClosePage, FolderIntent, FolderRow, OutputPage};

use super::{Island, later_hide, read, write};

/// The chosen folder, one path; absent means the default folder.
const FOLDER_FILE: &str = "script-commands-folder";
const CARD_TIME: Duration = Duration::from_secs(6);

struct Runtime {
    island: Rc<Island>,
    directory: PathBuf,
    catalog: Catalog,
    card: Option<Card>,
    card_turn: u64,
    scan: Option<Task<()>>,
}

struct Active(Entity<Runtime>);

impl Global for Active {}

/// The General page's row. Settings opens before the runtime starts, so the row is kept here.
struct Row(Entity<FolderRow>);

impl Global for Row {}

fn directory() -> PathBuf {
    read(FOLDER_FILE)
        .map(|text| PathBuf::from(text.trim()))
        .filter(|path| path.is_absolute())
        .or_else(islandcast_mac::script_commands::default_directory)
        .unwrap_or_else(|| PathBuf::from(script_commands::DEFAULT_DIRECTORY))
}

pub(super) fn folder_row(cx: &mut App) -> AnyView {
    let (path, summary) = cx
        .try_global::<Active>()
        .map(|active| active.0.read(cx).row_state())
        .unwrap_or_else(|| (directory().display().to_string(), "Not read yet".into()));
    let row = cx.new(|_| FolderRow::new(path, summary));
    cx.subscribe(&row, |_, intent: &FolderIntent, cx| {
        let intent = *intent;
        update(cx, move |runtime, cx| runtime.intent(intent, cx));
    })
    .detach();
    cx.set_global(Row(row.clone()));
    row.into()
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let runtime = cx.new(|_| Runtime {
        island: island.clone(),
        directory: directory(),
        catalog: Catalog::default(),
        card: None,
        card_turn: 0,
        scan: None,
    });
    cx.set_global(Active(runtime.clone()));
    cx.subscribe(&island.view, {
        let runtime = runtime.clone();
        move |_, effect: &Effect, cx| {
            if let Effect::RunCommand(id) = effect
                && id.starts_with(ENTRY_PREFIX)
            {
                runtime.update(cx, |runtime, cx| runtime.run(id, cx));
            }
        }
    })
    .detach();
    runtime.update(cx, Runtime::reload);
}

/// The launcher is about to open: read the folder again, so a new or edited script shows up.
pub(super) fn launcher_opening(cx: &mut App) {
    update(cx, |runtime, cx| runtime.reload(cx));
}

fn update(cx: &mut App, change: impl FnOnce(&mut Runtime, &mut Context<Runtime>)) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, change);
    }
}

impl Runtime {
    fn reload(&mut self, cx: &mut Context<Self>) {
        let directory = self.directory.clone();
        self.scan = Some(cx.spawn(async move |runtime, cx| {
            let catalog = cx
                .background_spawn(async move { script_commands::scan(&directory) })
                .await;
            let _ = runtime.update(cx, |runtime, cx| runtime.apply(catalog, cx));
        }));
    }

    fn apply(&mut self, catalog: Catalog, cx: &mut Context<Self>) {
        if catalog != self.catalog {
            let entries = catalog.entries();
            self.island.view.update(cx, |view, cx| {
                view.palette_mut()
                    .index
                    .replace_commands(|id| id.starts_with(ENTRY_PREFIX), entries);
                cx.notify();
            });
            self.catalog = catalog;
        }
        self.refresh_row(cx);
    }

    fn row_state(&self) -> (String, String) {
        let count =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut summary = count(self.catalog.commands.len(), "command", "commands");
        if !self.catalog.skipped.is_empty() {
            summary.push_str(&format!(", {} skipped", self.catalog.skipped.len()));
        }
        (self.directory.display().to_string(), summary)
    }

    fn refresh_row(&self, cx: &mut App) {
        let Some(row) = cx.try_global::<Row>().map(|row| row.0.clone()) else {
            return;
        };
        let (path, summary) = self.row_state();
        row.update(cx, |row, cx| row.set_state(path, summary, cx));
    }

    fn intent(&mut self, intent: FolderIntent, cx: &mut Context<Self>) {
        match intent {
            FolderIntent::Reload => self.reload(cx),
            FolderIntent::Open => islandcast_mac::script_commands::open_directory(&self.directory),
            FolderIntent::Choose => {
                let cx = cx.to_async();
                islandcast_mac::script_commands::choose_directory(move |chosen| {
                    let Some(chosen) = chosen else { return };
                    write(FOLDER_FILE, &chosen.to_string_lossy());
                    cx.update(|cx| {
                        update(cx, |runtime, cx| {
                            runtime.directory = chosen;
                            runtime.refresh_row(cx);
                            runtime.reload(cx);
                        });
                    });
                });
            }
        }
    }

    fn run(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(command) = self.catalog.command(id).cloned() else {
            return;
        };
        let values = self.island.view.read(cx).quicklink_arguments(id, cx);
        let plan = match command.plan(&values) {
            Ok(plan) => plan,
            Err(error) => {
                let mut card = Card::text(error.to_string());
                card.tone = Tone::Danger;
                return self.show_card(card, cx);
            }
        };
        let title = command.header.title;
        let mode = command.header.mode;
        let page = if mode == Mode::FullOutput {
            Some(self.open_page(title.clone(), cx))
        } else {
            later_hide(&self.island, cx);
            None
        };
        cx.spawn(async move |runtime, cx| {
            let finished = cx
                .background_spawn(async move { islandcast_mac::script_commands::run(&plan) })
                .await;
            let shown = script_commands::presentation(&title, mode, &finished);
            let _ = runtime.update(cx, |runtime, cx| match shown {
                Presentation::Nothing => {}
                Presentation::Card(card) => runtime.show_card(card, cx),
                Presentation::Page { text, .. } => {
                    if let Some(page) = &page {
                        page.update(cx, |page, cx| page.set_text(text, cx));
                    }
                }
            });
        })
        .detach();
    }

    fn open_page(&self, title: String, cx: &mut App) -> Entity<OutputPage> {
        let page = cx.new(|_| OutputPage::new(title, islandcast::images()));
        cx.subscribe(&page, {
            let island = self.island.clone();
            move |_, _: &ClosePage, cx| {
                let island = island.clone();
                cx.spawn(async move |cx| {
                    let _ = island.window.update(cx, |_, window, cx| {
                        island
                            .view
                            .update(cx, |view, cx| view.close_page(window, cx));
                    });
                })
                .detach();
            }
        })
        .detach();
        let island = self.island.clone();
        let shown = page.clone();
        cx.spawn(async move |cx| {
            if !island.launcher.is_visible() {
                island.show(cx);
            }
            let _ = island.window.update(cx, |_, _, cx| {
                island.view.update(cx, |view, cx| {
                    view.show_page_closed_by_escape(shown.into(), cx)
                });
            });
        })
        .detach();
        page
    }

    /// Puts the card on the pill, replacing any earlier one, and takes it down after a while.
    fn show_card(&mut self, card: Card, cx: &mut Context<Self>) {
        self.card_turn += 1;
        let turn = self.card_turn;
        self.card = Some(card);
        self.refresh_pill(cx);
        cx.spawn(async move |runtime, cx| {
            cx.background_executor().timer(CARD_TIME).await;
            let _ = runtime.update(cx, |runtime, cx| {
                if runtime.card_turn == turn {
                    runtime.card = None;
                    runtime.refresh_pill(cx);
                }
            });
        })
        .detach();
    }

    fn refresh_pill(&self, cx: &mut Context<Self>) {
        let width = self.card.as_ref().map_or(PILL_WIDTH, Card::pill_width);
        let card = self.card.clone();
        let island = self.island.clone();
        island.pill_view.update(cx, |pill, cx| {
            pill.set_script_card(card, click_card, islandcast::images(), cx);
        });
        if island.script_pill_width.replace(width) != width {
            cx.spawn(async move |_, cx| island.place_now(cx)).detach();
        }
    }
}

/// A click opens the card's link, or its detail as a page; either way the card goes.
fn click_card(cx: &mut App) {
    update(cx, |runtime, cx| {
        let Some(card) = runtime.card.take() else {
            return;
        };
        runtime.card_turn += 1;
        runtime.refresh_pill(cx);
        if let Some(action) = &card.action {
            islandcast_mac::open_url(&action.url);
        } else if let Some(detail) = card.detail {
            let page = runtime.open_page(card.title, cx);
            page.update(cx, |page, cx| page.set_text(detail, cx));
        }
    });
}
