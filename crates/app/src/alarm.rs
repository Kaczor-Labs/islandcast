//! Runs the island's alarms: the launcher's `Alarms` and typed `Alarm 07:30 standup`, the Alarms
//! page, the ringing pill, the ring sound and the Alarms switches on the Island settings page.
//!
//! At most one wake is pending: the earliest deadline of an enabled alarm. With no alarm armed,
//! or with the switch off, nothing is scheduled.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, AppContext, Context, Entity, Global, Task, WeakEntity};
use islandcast_core::alarm::{self, AddError, Alarms, Clock, MAX_ALARMS, ParseSpecError, Spec};
use islandcast_core::alarm::{Days, Store};
use islandcast_core::launcher::index::{Entry, Kind};
use islandcast_mac::alarm::{SystemClock, play_ring_sound};
use islandcast_ui::alarm::{Intent, Page};
use islandcast_ui::settings::island::AlarmsChange;

use crate::Island;

/// The launcher row that opens the Alarms page.
const OPEN_ENTRY: &str = "alarm:open";
/// The launcher row a typed `Alarm 07:30 standup` becomes.
const QUERY_ENTRY: &str = "alarm:query";

#[test]
fn alarm_commands_keep_their_launcher_ids() {
    assert_eq!(OPEN_ENTRY, "alarm:open");
    assert_eq!(QUERY_ENTRY, "alarm:query");
}

/// Whether a launcher row is one of the alarms' own.
pub(super) fn owns(id: &str) -> bool {
    id == OPEN_ENTRY || id == QUERY_ENTRY
}

struct Active(Entity<Runtime>);
impl Global for Active {}

struct Runtime {
    island: Rc<Island>,
    path: Option<PathBuf>,
    enabled: bool,
    sound: bool,
    alarms: Alarms,
    wake: Option<Task<()>>,
    page: Option<WeakEntity<Page>>,
    /// The launcher query last read, and the alarm its row adds.
    query: Option<(String, Option<Spec>)>,
    /// Whether the launcher lists a row for that query.
    listed: bool,
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let path = super::data_folder().map(|folder| folder.join(alarm::FILE_NAME));
    let store = path.as_deref().map(Store::load).unwrap_or_default();
    island.settings.island.update(cx, |page, cx| {
        page.set_alarms(store.enabled, store.sound, cx)
    });
    let runtime = cx.new(|cx| {
        cx.on_app_quit(|runtime: &mut Runtime, _| {
            runtime.wake = None;
            async {}
        })
        .detach();
        Runtime {
            island: island.clone(),
            path,
            enabled: store.enabled,
            sound: store.sound,
            alarms: Alarms::new(store.alarms, &SystemClock),
            wake: None,
            page: None,
            query: None,
            listed: false,
        }
    });
    cx.set_global(Active(runtime.clone()));
    cx.subscribe(&island.settings.island, |_, change: &AlarmsChange, cx| {
        let change = *change;
        update(cx, |runtime, cx| runtime.settings(change, cx));
    })
    .detach();
    cx.observe(&island.view, move |view, cx| {
        let query = view.read(cx).palette().query();
        let seen = runtime.read(cx).query.as_ref();
        if seen.is_none_or(|(seen, _)| seen != query) {
            runtime.update(cx, Runtime::sync_query);
        }
    })
    .detach();
    update(cx, |runtime, cx| {
        runtime.sync_commands(cx);
        runtime.schedule(cx);
    });
}

/// One of the alarms' launcher rows was chosen.
pub(super) fn run(id: &str, cx: &mut App) {
    let opens = id == OPEN_ENTRY;
    update(cx, |runtime, cx| {
        if !runtime.enabled {
            return;
        }
        let spec = runtime.query.as_ref().and_then(|(_, spec)| spec.clone());
        match spec.filter(|_| !opens) {
            Some(spec) => match runtime.alarms.add(spec, &SystemClock) {
                Ok(_) => {
                    runtime.changed(cx);
                    super::later_hide(&runtime.island, cx);
                }
                Err(AddError::Full) => runtime.open_page(cx),
            },
            None => runtime.open_page(cx),
        }
    });
}

fn update(cx: &mut App, change: impl FnOnce(&mut Runtime, &mut Context<Runtime>)) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, change);
    }
}

/// A click on the ringing alarm opens the Alarms page, where it is snoozed or dismissed.
fn click_pill(cx: &mut App) {
    update(cx, Runtime::open_page);
}

impl Runtime {
    fn settings(&mut self, change: AlarmsChange, cx: &mut Context<Self>) {
        match change {
            AlarmsChange::Enabled(true) if !self.enabled => {
                self.enabled = true;
                // Times that passed while the switch was off are skipped, not rung late.
                self.alarms = Alarms::new(self.alarms.list().to_vec(), &SystemClock);
            }
            AlarmsChange::Enabled(false) => {
                self.enabled = false;
                self.alarms.dismiss(&SystemClock);
                if self.page_is_shown(cx) {
                    self.close_page(cx);
                }
            }
            AlarmsChange::Sound(sound) => self.sound = sound,
            AlarmsChange::Enabled(true) => {}
        }
        let (enabled, sound) = (self.enabled, self.sound);
        self.island
            .settings
            .island
            .update(cx, |page, cx| page.set_alarms(enabled, sound, cx));
        self.sync_commands(cx);
        self.changed(cx);
    }

    fn intent(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if intent == Intent::Close {
            return self.close_page(cx);
        }
        if !self.enabled {
            return;
        }
        let clock = SystemClock;
        let changed = match intent {
            Intent::SetEnabled(id, enabled) => self.alarms.set_enabled(id, enabled, &clock),
            Intent::Delete(id) => self.alarms.delete(id),
            Intent::Snooze => self.alarms.snooze(&clock),
            Intent::Dismiss => self.alarms.dismiss(&clock),
            Intent::Close => false,
        };
        if changed {
            self.changed(cx);
        }
    }

    /// Stores the alarms, lists the right launcher row and replaces the wake.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.save();
        self.sync_query(cx);
        self.schedule(cx);
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let store = Store {
            enabled: self.enabled,
            sound: self.sound,
            alarms: self.alarms.list().to_vec(),
        };
        if let Err(error) = store.save(path) {
            eprintln!("Islandcast could not save the alarms: {error}");
        }
    }

    /// Rings an alarm whose time has come, shows the result and replaces the pending wake with
    /// the one the next deadline needs, if any.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        let clock = SystemClock;
        if self.enabled && self.alarms.advance(&clock) {
            if self.sound {
                play_ring_sound();
            }
            // A one-off that rang alongside the one ringing is off now.
            self.save();
        }
        self.publish(cx);
        let deadline = self.enabled.then(|| self.alarms.next_deadline()).flatten();
        self.wake = deadline.map(|deadline| {
            let seconds = u64::try_from(deadline.saturating_sub(clock.now())).unwrap_or(0);
            let wait = cx.background_executor().timer(Duration::from_secs(seconds));
            cx.spawn(async move |runtime, cx| {
                wait.await;
                let _ = runtime.update(cx, |runtime, cx| {
                    // This task is the one running; it ends on its own once it returns.
                    if let Some(task) = runtime.wake.take() {
                        task.detach();
                    }
                    runtime.schedule(cx);
                });
            })
        });
    }

    fn ringing(&self) -> Option<alarm::Ringing> {
        self.enabled.then(|| self.alarms.ringing()).flatten()
    }

    fn publish(&mut self, cx: &mut Context<Self>) {
        let ringing = self.ringing();
        let width = ringing.as_ref().map(islandcast_ui::alarm::pill_width);
        if let Some(page) = self.page.as_ref().and_then(WeakEntity::upgrade) {
            let (list, ringing) = (self.alarms.list().to_vec(), ringing.clone());
            page.update(cx, |page, cx| page.set_alarms(list, ringing, cx));
        }
        self.island
            .pill_view
            .update(cx, |pill, cx| pill.set_alarm(ringing, click_pill, cx));
        if self.island.alarm_pill_width.replace(width) != width {
            let island = self.island.clone();
            cx.spawn(async move |_, cx| {
                if island.pill.is_visible() {
                    island.place_now(cx);
                }
            })
            .detach();
        }
    }

    fn page_is_shown(&self, cx: &App) -> bool {
        // The launcher drops a page it no longer shows, so a live page is the one it shows.
        self.island.launcher.is_visible()
            && self.page.as_ref().and_then(WeakEntity::upgrade).is_some()
            && self.island.view.read(cx).page_on_top()
    }

    fn open_page(&mut self, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        let island = self.island.clone();
        cx.spawn(async move |runtime, cx| {
            if !island.launcher.is_visible() {
                island.show(cx);
            }
            if !island.launcher.is_visible() {
                return;
            }
            let _ = island.window.update(cx, |_, _, cx| {
                let Ok((list, ringing)) = runtime.read_with(cx, |runtime, _| {
                    (runtime.alarms.list().to_vec(), runtime.ringing())
                }) else {
                    return;
                };
                let page = cx.new(|_| Page::new(list, ringing, islandcast::images()));
                cx.subscribe(&page, |_, intent: &Intent, cx| {
                    let intent = *intent;
                    update(cx, |runtime, cx| runtime.intent(intent, cx));
                })
                .detach();
                island.view.update(cx, |view, cx| {
                    view.show_page_closed_by_escape(page.clone().into(), cx)
                });
                let _ = runtime.update(cx, |runtime, _| runtime.page = Some(page.downgrade()));
            });
        })
        .detach();
    }

    fn close_page(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        let island = self.island.clone();
        cx.spawn(async move |_, cx| {
            let _ = island.window.update(cx, |_, window, cx| {
                island
                    .view
                    .update(cx, |view, cx| view.close_page(window, cx));
            });
        })
        .detach();
    }

    /// Lists the `Alarms` row while the switch is on.
    fn sync_commands(&mut self, cx: &mut Context<Self>) {
        let entry = self.enabled.then(|| {
            let mut entry = Entry::new(OPEN_ENTRY, "Alarms", Kind::Command);
            entry.keywords = ["alarm", "wake up", "snooze"].map(str::to_owned).into();
            entry.symbol = Some("alarm".to_owned());
            entry
        });
        self.island.view.update(cx, |view, cx| {
            view.palette_mut()
                .index
                .replace_commands(|id| id == OPEN_ENTRY, entry);
            cx.notify();
        });
    }

    /// Lists a row for a typed `Alarm …` query, or takes it away.
    fn sync_query(&mut self, cx: &mut Context<Self>) {
        let query = self.island.view.read(cx).palette().query().to_owned();
        let parsed = self.enabled.then(|| alarm::query(&query)).flatten();
        let full = self.alarms.list().len() >= MAX_ALARMS;
        let entry = parsed
            .as_ref()
            .map(|parsed| query_entry(&query, parsed, full));
        let listed = entry.is_some();
        // Stored first: the launcher's notify below runs the query observer again.
        self.query = Some((query, parsed.and_then(Result::ok)));
        if listed || self.listed {
            self.island.view.update(cx, |view, cx| {
                view.palette_mut()
                    .index
                    .replace_commands(|id| id == QUERY_ENTRY, entry);
                cx.notify();
            });
        }
        self.listed = listed;
    }
}

/// The row for a typed alarm: what it adds, or why it cannot.
fn query_entry(query: &str, parsed: &Result<Spec, ParseSpecError>, full: bool) -> Entry {
    let name = match parsed {
        Ok(_) if full => format!("Alarm: {}", AddError::Full),
        Ok(Spec {
            time,
            repeat,
            label,
        }) => {
            let mut name = format!("Set Alarm for {time}");
            if *repeat != Days::ONCE {
                name.push_str(&format!(" · {repeat}"));
            }
            if let Some(label) = label {
                name.push_str(&format!(" · {label}"));
            }
            name
        }
        Err(error) => format!("Alarm: {error}"),
    };
    let mut entry = Entry::new(QUERY_ENTRY, name, Kind::Command);
    entry.add_alternate_title(query.trim());
    entry.symbol = Some("alarm".to_owned());
    entry
}
