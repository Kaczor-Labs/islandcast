//! Synthetic examples of the download surfaces. No workers or platform commands are started.

use std::{cell::Cell, path::Path, rc::Rc};

use gpui_kit::{AnyView, AnyWindowHandle, App, AppContext, Entity, HeadlessAppContext};
use islandcast_core::downloads_extras::{
    Store,
    inline::{HistoryEntry, Rates},
    queue::{JobKind, Outcome, Queue, QueueKind},
    scripts::{Draft, Scripts},
    speech::ModelProgress,
};
use islandcast_core::settings::tab::Tab;
use islandcast_ui::downloads_extras::{IslandActivity, Panel, Screen, Snapshot};
use islandcast_ui::island::{Outline, Pill};
use islandcast_ui::launcher::Launcher;
use islandcast_ui::settings::downloads_extras::Page;

pub const PAGES: [Tab; 4] = [
    Tab::Downloads,
    Tab::SmallTools,
    Tab::ScriptCommands,
    Tab::Dictation,
];

pub fn panes(window: &mut gpui_kit::Window, cx: &mut App) -> Vec<(Tab, AnyView)> {
    PAGES
        .into_iter()
        .map(|tab| (tab, cx.new(|cx| Page::new(tab, window, cx)).into()))
        .collect()
}

pub fn general(
    general: &Entity<islandcast_ui::settings::general::General>,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| islandcast_ui::settings::downloads_extras::Numbers::new(window, cx));
    general.update(cx, |general, _| general.attach_calculator(view.into()));
}

pub fn seed(cx: &mut HeadlessAppContext, folder: &Path) {
    // All database rows are generated in a deliberately separate example directory.
    let mut store =
        Store::open(&folder.join("sample-database")).expect("the sample database opens");
    let mut queue =
        Queue::open(&mut store, QueueKind::Distill, 1_800_000_000).expect("the sample queue opens");
    let mut state = Snapshot::default();
    state.settings.downloads = true;
    state.settings.small_tools = true;
    state.settings.scripts = true;
    state.settings.torrents = true;
    state.settings.fast_downloads = true;
    state.handlers = vec!["Example Torrent App".into()];
    state.model_preparing = true;
    state.model_progress = Some(ModelProgress {
        received: 456,
        total: 1000,
    });
    for link in [
        "https://example.com/handbook",
        "https://example.org/notes",
        "https://example.net/review",
    ] {
        queue
            .enqueue(&mut store, JobKind::Distill, link, 1_800_000_000)
            .expect("the sample link queues");
    }
    queue
        .release_distill(&mut store)
        .expect("the sample work is queued");
    let run = queue
        .start(&mut store, &state.settings)
        .expect("the sample reservation exists");
    if let Some(run) = run.first() {
        queue
            .complete(
                &mut store,
                run,
                Outcome::Failed("The webpage could not be saved.".into()),
                1_800_000_001,
            )
            .expect("the sample result is stored");
    }
    state.distill = queue.distill_list(&store).expect("the sample rows exist");
    let row = Scripts::create(&mut store).expect("a sample script can be made");
    let draft = Draft {
        name: "Print an Example".into(),
        script: "printf 'Hello from Islandcast\\n'".into(),
        folder: "/tmp".into(),
        timeout_minutes: 1,
        ..Draft::default()
    };
    Scripts::edit(&mut store, row.id, draft).expect("the sample script can be edited");
    state.scripts = Scripts::list(&store).expect("sample scripts can be listed");
    state.script_output = vec![(row.id, false, Some("Hello from Islandcast\n".into()))];
    state.history = vec![
        HistoryEntry {
            expression: "3.5 mi to km".into(),
            result: "5.6327 km".into(),
        },
        HistoryEntry {
            expression: "128×4+16".into(),
            result: "528".into(),
        },
    ];
    cx.update(|cx| cx.set_global(state));
}

pub fn screen(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    view: &Entity<Launcher>,
    folder: &Path,
) {
    let script = cx.update(|cx| cx.global::<Snapshot>().scripts[0].clone());
    for (name, screen) in [
        ("18-calculator-history.png", Screen::History),
        ("19-script-editor.png", Screen::Editor(Some(script.clone()))),
        (
            "20-script-output.png",
            Screen::Output(script.id, script.draft.name),
        ),
    ] {
        cx.update_window(window, |_, window, cx| {
            let panel = cx.new(|cx| Panel::new(screen, window, cx));
            view.update(cx, |view, cx| {
                view.set_extra_view(Some(panel.into()), window, cx)
            });
        })
        .expect("the stage window is open");
        super::capture(cx, window, folder, name);
    }
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.set_extra_view(None, window, cx));
    })
    .expect("the stage window is open");
}

pub fn calculator(palette: &mut islandcast_core::launcher::palette::Palette) {
    let rates = Rates::from_feeds(
        br#"{"success":true,"source":"USD","quotes":{"USDEUR":0.84}}"#,
        None,
        1_800_000_000,
    )
    .map(|(rates, _)| rates);
    palette.set_calculator(
        islandcast_mac::downloads_extras::calculator::environment(None),
        rates,
    );
}

pub fn pill(cx: &mut HeadlessAppContext, folder: &Path) {
    let size = (290.0, super::PILL.1);
    let outline = Outline {
        x: 0.0,
        y: 0.0,
        width: size.0,
        height: size.1,
        radius: size.1 / 2.0,
    };
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(super::options(super::STAGE), cx, |_, cx| {
                let pill = cx.new(|_| Pill::new(|_| {}, |_| {}));
                pill.update(cx, |pill, cx| {
                    pill.set_download_activity(
                        Some(IslandActivity {
                            text: "Downloading Parakeet Ultra".into(),
                            fraction: Some(0.456),
                            failure: false,
                            reveal: None,
                        }),
                        cx,
                    )
                });
                cx.new(|_| super::Stage {
                    size: super::STAGE,
                    outline: Rc::new(Cell::new(outline)),
                    surface: pill.into(),
                    surface_size: size,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    super::capture(cx, window, folder, "25-speech-progress-pill.png");
}
