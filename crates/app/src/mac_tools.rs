//! Connects the Mac Tools page to the Finder switches and Touch ID for sudo. Every call runs
//! on a background thread, and only when the page or a launcher command asks.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::{App, AppContext, Entity, Global, Window};
use islandcast_core::mac_tools::{Error, FinderTweaks, UndoReport, set_touch_id, touch_id_status};
use islandcast_mac::mac_tools::{Defaults, SudoLocal};
use islandcast_ui::settings::mac_tools::{Change, MacTools, Notice, Values};

type Tweaks = Option<Arc<FinderTweaks<Defaults>>>;

/// The page, for the launcher's commands.
struct Page(Entity<MacTools>);

impl Global for Page {}

/// Builds the page with the hidden Settings window. Reads nothing until the page is shown.
pub(crate) fn start(folder: Option<&Path>, window: &mut Window, cx: &mut App) -> Entity<MacTools> {
    let tweaks: Tweaks = folder.map(|folder| Arc::new(FinderTweaks::new(Defaults, folder)));
    let page = cx.new(|cx| MacTools::new(Values::default(), window, cx));
    window
        .subscribe(&page, cx, move |page, change, _, cx| {
            run(page, tweaks.clone(), *change, cx);
        })
        .detach();
    cx.set_global(Page(page.clone()));
    page
}

/// The launcher's Undo All. Settings shows the page, where the result appears.
pub(crate) fn undo_all(cx: &mut App) {
    let page = cx.try_global::<Page>().map(|Page(page)| page.clone());
    if let Some(page) = page {
        page.update(cx, |page, cx| page.request(Change::UndoAll, cx));
    }
}

fn run(page: Entity<MacTools>, tweaks: Tweaks, change: Change, cx: &mut App) {
    let work = cx.background_spawn(async move { perform(tweaks.as_deref(), change) });
    cx.spawn(async move |cx| {
        let values = work.await;
        let _ = page.update(cx, |page, cx| page.set_values(values, cx));
    })
    .detach();
}

fn perform(tweaks: Option<&FinderTweaks<Defaults>>, change: Change) -> Values {
    let notice = match (change, tweaks) {
        (Change::Refresh, _) => None,
        (Change::TouchId(enable), _) => set_touch_id(&SudoLocal, enable).err().and_then(problem),
        (Change::Switch(tweak, on), Some(tweaks)) => tweaks.set(tweak, on).err().and_then(problem),
        (Change::UndoAll, Some(tweaks)) => match tweaks.undo_all() {
            Ok(report) => Some(summary(report)),
            Err(error) => problem(error),
        },
        (Change::Switch(..) | Change::UndoAll, None) => Some(Notice::Problem(
            "Islandcast has no Application Support folder for its Mac Tools journal.".into(),
        )),
    };
    let snapshot = tweaks.map(FinderTweaks::snapshot);
    Values {
        corrupt_journal: snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.corrupt_journal),
        tweaks: snapshot.map(|snapshot| snapshot.tweaks).unwrap_or_default(),
        touch_id: touch_id_status(&SudoLocal).ok(),
        busy: false,
        notice,
    }
}

/// A canceled administrator prompt is the user's own choice and needs no message.
fn problem(error: Error) -> Option<Notice> {
    (error != Error::Cancelled).then(|| Notice::Problem(error.to_string().into()))
}

fn summary(report: UndoReport) -> Notice {
    let UndoReport {
        restored,
        skipped,
        failed,
    } = report;
    if restored + skipped + failed == 0 {
        return Notice::Done("Nothing to undo.".into());
    }
    let mut parts = vec![count(
        restored,
        "Finder setting put back",
        "Finder settings put back",
    )];
    if skipped > 0 {
        parts.push(count(
            skipped,
            "setting changed outside Islandcast left as is",
            "settings changed outside Islandcast left as is",
        ));
    }
    if failed > 0 {
        parts.push(count(
            failed,
            "setting couldn’t be put back",
            "settings couldn’t be put back",
        ));
        return Notice::Problem(format!("{}.", parts.join("; ")).into());
    }
    Notice::Done(format!("{}.", parts.join("; ")).into())
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}
