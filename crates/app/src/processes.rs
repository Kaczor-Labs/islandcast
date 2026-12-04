//! Kill Process: reads the processes when the page opens or asks, and sends the chosen signal.
//!
//! Nothing is read between those moments, so the page costs nothing while it rests.

use std::io;
use std::rc::Rc;

use gpui_kit::{App, AppContext, AsyncApp, Entity};
use islandcast_core::processes::{self, Process, Target};
use islandcast_mac::processes as platform;
use islandcast_ui::processes::{Intent, Processes};

use crate::Island;

/// Shows the page in the launcher's window with a fresh snapshot.
pub(super) fn show(island: &Rc<Island>, cx: &mut AsyncApp) {
    if !island.launcher.is_visible() {
        island.show(cx);
    }
    if !island.launcher.is_visible() {
        return;
    }
    let weak = Rc::downgrade(island);
    let _ = island.window.update(cx, |_, window, cx| {
        let page = cx.new(|cx| Processes::new(snapshot(), islandcast::images(), window, cx));
        cx.subscribe(&page, move |page, intent: &Intent, cx| {
            if let Some(island) = weak.upgrade() {
                answer(&island, &page, *intent, cx);
            }
        })
        .detach();
        island
            .view
            .update(cx, |view, cx| view.show_page(page.into(), cx));
    });
}

fn snapshot() -> Vec<Process> {
    let (apps, others) = platform::snapshot();
    processes::list(apps, others, std::process::id())
}

fn answer(island: &Rc<Island>, page: &Entity<Processes>, intent: Intent, cx: &mut App) {
    match intent {
        Intent::Back => {
            let _ = island.window.update(cx, |_, window, cx| {
                island
                    .view
                    .update(cx, |view, cx| view.close_page(window, cx));
            });
        }
        Intent::Refresh => page.update(cx, |page, cx| page.set_rows(snapshot(), cx)),
        Intent::Kill {
            pid,
            signal,
            identity,
        } => {
            let sent = Target::new(pid, std::process::id())
                .map_err(|error| error.to_string())
                .and_then(|target| {
                    platform::send(target, signal, identity).map_err(|error| failure(pid, &error))
                });
            match sent {
                // A process may take a moment to leave after SIGTERM; one that ignores it is
                // listed again on the next refresh.
                Ok(()) => {
                    let rows = snapshot()
                        .into_iter()
                        .filter(|row| row.pid != pid)
                        .collect();
                    page.update(cx, |page, cx| page.set_rows(rows, cx));
                }
                Err(message) => page.update(cx, |page, cx| {
                    page.set_rows(snapshot(), cx);
                    page.set_error(message, cx);
                }),
            }
        }
    }
}

fn failure(pid: i32, error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::PermissionDenied {
        format!("Islandcast is not allowed to end process {pid}")
    } else if error.kind() == io::ErrorKind::NotFound {
        format!("Process {pid} already ended")
    } else {
        format!("Could not end process {pid}: {error}")
    }
}
