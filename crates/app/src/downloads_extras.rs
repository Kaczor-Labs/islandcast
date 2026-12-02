//! Starts the download runtime and connects the Settings, launcher and island.

mod tools;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{AnyView, App, AppContext, ClipboardItem, Context, Entity, Global, Task, Window};
use islandcast_core::downloads_extras::{
    Cancellation, Notice, NoticeStack, Store, StoreError, backup,
    commands::{Builtin, CommandPreferences, Settings},
    inline::{self, Action, Calculation, NumberFormat, RateSchedule, Rates},
    media,
    queue::{self, Queue, QueueKind},
    scripts::{self, Scripts},
    speech::ModelProgress,
    speech_use::SpeechUse,
    torrent,
};
use islandcast_core::{
    launcher::{
        index::{Entry, Kind},
        palette::Effect,
    },
    settings::tab::Tab,
};
use islandcast_mac::downloads_extras::{
    backup::FinderPreferences, calculator, desktop, downloads::Downloads,
    parakeet::ManagedParakeet, torrents,
};
use islandcast_ui::downloads_extras::{
    Binding, Intent, IslandActivity, Panel, Screen, Snapshot, Toggle,
};
use islandcast_ui::settings::downloads_extras::{ExchangeRates, Page};

use super::Island;
use tools::Desktop;

const ENTRY_PREFIX: &str = "downloads-extras:";
const UPDATE_INTERVAL: Duration = Duration::from_millis(100);
const PAGES: [Tab; 3] = [Tab::Downloads, Tab::SmallTools, Tab::ScriptCommands];

type OpenTorrent = Box<dyn Fn(Vec<torrent::Input>)>;

#[derive(Default)]
struct IncomingTorrents {
    pending: Vec<torrent::Input>,
    dispatch: Option<OpenTorrent>,
}

thread_local! {
    static INCOMING_TORRENTS: RefCell<IncomingTorrents> = RefCell::new(IncomingTorrents::default());
}

/// Queues Finder and browser opens received before the application finishes launching.
pub(super) fn open_urls(urls: Vec<String>) {
    let inputs: Vec<_> = urls
        .iter()
        .filter_map(|url| torrent::Input::parse(url))
        .collect();
    if inputs.is_empty() {
        return;
    }
    INCOMING_TORRENTS.with_borrow_mut(|incoming| {
        if let Some(dispatch) = &incoming.dispatch {
            dispatch(inputs);
        } else {
            incoming.pending.extend(inputs);
        }
    });
}

fn connect_torrent_opens(runtime: &Entity<Runtime>, cx: &mut App) {
    let app = cx.to_async();
    let foreground = cx.foreground_executor().clone();
    let runtime = runtime.downgrade();
    let dispatch = Box::new(move |inputs| {
        let (mut app, runtime) = (app.clone(), runtime.clone());
        // URL delivery can happen while AppKit is still dispatching the event.
        foreground
            .spawn(async move {
                let _ = runtime.update(&mut app, |runtime, cx| {
                    runtime.torrent_task(tools::TorrentAction::Submit(inputs), cx);
                });
            })
            .detach();
    });
    INCOMING_TORRENTS.with_borrow_mut(|incoming| {
        if !incoming.pending.is_empty() {
            dispatch(std::mem::take(&mut incoming.pending));
        }
        incoming.dispatch = Some(dispatch);
    });
}

struct Active(Entity<Runtime>);
impl Global for Active {}

struct Runtime {
    island: Rc<Island>,
    store: Store,
    settings: Settings,
    regular: Queue,
    distill: Queue,
    directories: media::Directories,
    model: PathBuf,
    speech: SpeechUse,
    model_jobs: Vec<(queue::Run, ModelProgress)>,
    manual_model: Option<Cancellation>,
    manual_progress: Option<ModelProgress>,
    rates: Option<Rates>,
    system_number_format: NumberFormat,
    schedule: RateSchedule,
    rate_timer: Option<Task<()>>,
    rates_running: bool,
    rate_cancellation: Cancellation,
    notices: NoticeStack,
    notice_timer: Option<(Instant, Task<()>)>,
    desktop: Desktop,
    finder_status: Option<backup::Status>,
    torrent_tool: Option<PathBuf>,
    handlers: Vec<String>,
}

pub(super) fn speech_access(cx: &App) -> SpeechUse {
    cx.try_global::<Active>()
        .map_or_else(SpeechUse::default, |active| {
            active.0.read(cx).speech.clone()
        })
}

pub(super) fn speech_model_dir(home: &Path) -> PathBuf {
    home.join("Library/Caches/Islandcast/Speech")
}

pub(super) fn speech_notice(text: &str, cx: &mut App) {
    if let Some(active) = cx.try_global::<Active>() {
        let runtime = active.0.clone();
        runtime.update(cx, |runtime, cx| runtime.error(text, cx));
    }
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let folders = super::data_folder().zip(std::env::var_os("HOME"));
    let Some((folder, home)) = folders else {
        return;
    };
    let runtime = Runtime::open(island.clone(), &folder, PathBuf::from(home));
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Islandcast could not open downloads storage: {error}");
            return;
        }
    };
    let runtime = cx.new(|_| runtime);
    cx.set_global(Active(runtime.clone()));
    connect_torrent_opens(&runtime, cx);
    cx.subscribe(&island.view, {
        let runtime = runtime.clone();
        move |_, effect: &Effect, cx| {
            if let Effect::RunCommand(id) = effect
                && id.starts_with(ENTRY_PREFIX)
            {
                runtime.update(cx, |runtime, cx| runtime.dispatch(id, cx));
            }
        }
    })
    .detach();
    cx.subscribe(&island.settings.view, {
        let runtime = runtime.clone();
        move |_, _: &islandcast_ui::settings::EndRecording, cx| {
            runtime.update(cx, |runtime, cx| {
                if runtime.desktop.recording.is_some() {
                    runtime.stop_recording(cx);
                    runtime.publish(cx);
                }
            });
        }
    })
    .detach();
    runtime.update(cx, |runtime, cx| {
        runtime.calculator(cx);
        runtime.update_commands(cx);
        runtime.update_shortcuts(cx);
        runtime.pump(cx);
        runtime.toggle_torrents(runtime.settings.torrents, cx);
        runtime.arm_rates(cx);
        runtime.update_notice_clock(cx);
        runtime.publish(cx);
        super::timer::set_enabled(runtime.settings.timer, cx);
        cx.on_app_quit(|runtime, _| {
            runtime.shutdown();
            async {}
        })
        .detach();
    });
}

pub(super) fn update_notice_clock(cx: &mut App) {
    if let Some(active) = cx.try_global::<Active>() {
        active.0.clone().update(cx, Runtime::update_notice_clock);
    }
}

/// The exchange-rate row for the General page's Calculator section.
pub(super) fn calculator_rows(cx: &mut App) -> AnyView {
    let rates = cx.new(|_| ExchangeRates);
    cx.subscribe(&rates, |_, intent: &Intent, cx| forward(intent.clone(), cx))
        .detach();
    rates.into()
}

pub(super) fn panes(window: &mut Window, cx: &mut App) -> Vec<(Tab, AnyView)> {
    PAGES
        .into_iter()
        .map(|tab| {
            let entity = cx.new(|cx| Page::new(tab, window, cx));
            cx.subscribe(&entity, |_, intent: &Intent, cx| {
                forward(intent.clone(), cx)
            })
            .detach();
            (tab, entity.into())
        })
        .collect()
}

fn forward(intent: Intent, cx: &mut App) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, |runtime, cx| runtime.intent(intent, cx));
    }
}

pub(super) fn update_calculator(cx: &mut App) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, |runtime, cx| {
            runtime.calculator(cx);
            runtime.publish(cx);
        });
    }
}

pub(super) fn accept(
    calculation: &Calculation,
    action: Action,
    format: NumberFormat,
    cx: &mut App,
) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, |runtime, cx| {
            if let Err(error) = calculation.accept_with_format(&mut runtime.store, action, format) {
                runtime.error(error, cx);
            }
            runtime.publish(cx);
        });
    }
    if action != Action::Chain
        && let Some(text) = calculation.action_text(action, format)
    {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl Runtime {
    fn open(island: Rc<Island>, folder: &Path, home: PathBuf) -> Result<Self, StoreError> {
        let mut store = Store::open(folder)?;
        let settings = Settings::load(&store)?;
        let mut regular = Queue::open(&mut store, QueueKind::Downloads, now())?;
        let mut distill = Queue::open(&mut store, QueueKind::Distill, now())?;
        let rates = Rates::load(&store).unwrap_or_else(|error| {
            eprintln!("Islandcast could not read saved exchange rates: {error}");
            None
        });
        let directories = media::Directories {
            downloads: home.join("Downloads"),
            scratch: folder.join("Download Work"),
        };
        let model = speech_model_dir(&home);
        let desktop = Desktop::new(torrents::Directories {
            downloads: directories.downloads.clone(),
            state: folder.join("Torrents"),
        });
        let mut notices = NoticeStack::default();
        for notice in [
            regular.take_recovery_notice(),
            distill.take_recovery_notice(),
        ]
        .into_iter()
        .flatten()
        {
            notices.push(notice);
        }
        if let Err(error) = backup::reconcile(&store, &mut FinderPreferences) {
            notices.push(Notice {
                text: error.to_string(),
                failure: true,
            });
        }
        let finder_status = backup::status(&store, &mut FinderPreferences).ok();
        Ok(Self {
            island,
            store,
            settings,
            regular,
            distill,
            directories,
            model,
            desktop,
            speech: SpeechUse::default(),
            model_jobs: Vec::new(),
            manual_model: None,
            manual_progress: None,
            schedule: RateSchedule::from_cache(rates.as_ref()),
            rates,
            system_number_format: NumberFormat::ENGLISH,
            rate_timer: None,
            rates_running: false,
            rate_cancellation: Cancellation::default(),
            notices,
            notice_timer: None,
            finder_status,
            torrent_tool: None,
            handlers: Vec::new(),
        })
    }

    fn entries(&self) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .settings
            .search("")
            .map(|command| {
                let (title, terms) = command.metadata();
                let mut entry = Entry::new(command.entry_id(), title, Kind::Command);
                for term in terms {
                    entry.add_alternate_title(term);
                }
                entry
            })
            .collect();
        if let Ok(rows) = Scripts::search(&self.store, &self.settings, "") {
            entries.extend(rows.iter().filter_map(scripts::Row::entry));
        }
        entries
    }

    /// One value from the preferences of each built-in command and each script, by entry id.
    fn bindings<T>(&self, value: impl Fn(&CommandPreferences) -> Option<T>) -> Vec<(String, T)> {
        let builtins = Builtin::ALL.into_iter().filter_map(|command| {
            Some((
                command.entry_id().to_owned(),
                value(&self.settings.command(command))?,
            ))
        });
        let scripts = Scripts::list(&self.store).unwrap_or_default();
        // A switched-off script holds no shortcut, as its row leaves with its module
        // (Tinycast/Features/…/Core/Service/…Controller.swift:186).
        let scripts = scripts.iter().filter_map(|row| {
            row.title()?;
            (self.settings.scripts && row.draft.enabled).then_some(())?;
            Some((row.id.entry_id(), value(&row.draft.command)?))
        });
        builtins.chain(scripts).collect()
    }

    fn update_commands(&self, cx: &mut Context<Self>) {
        let entries = self.entries();
        let aliases = self.bindings(|prefs| Some(prefs.alias.clone()));
        self.island.view.update(cx, |view, cx| {
            let palette = view.palette_mut();
            palette
                .index
                .replace_commands(|id| id.starts_with(ENTRY_PREFIX), entries);
            // The launcher's own alias table, so the alias ranks and shows as one.
            for (id, alias) in aliases {
                palette.aliases.set_alias(&alias, &id);
            }
            cx.notify();
        });
    }

    fn calculator(&mut self, cx: &mut Context<Self>) {
        // The General page's number format is applied by the palette, over the system's.
        let environment = calculator::environment(None);
        self.system_number_format = environment.numbers;
        let rates = self.rates.clone();
        self.island.view.update(cx, |view, cx| {
            view.palette_mut().set_calculator(environment, rates);
            cx.notify();
        });
    }

    fn arm_rates(&mut self, cx: &mut Context<Self>) {
        let delay = self.schedule.delay(now());
        self.rate_timer = Some(cx.spawn(async move |runtime, cx| {
            cx.background_executor().timer(delay).await;
            let _ = runtime.update(cx, |runtime, cx| {
                if let Some(task) = runtime.rate_timer.take() {
                    task.detach();
                }
                runtime.fetch_rates(false, cx);
            });
        }));
    }

    fn fetch_rates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.rates_running {
            return;
        }
        self.rates_running = true;
        self.rate_timer = None;
        let cancellation = self.rate_cancellation.clone();
        cx.spawn(async move |runtime, cx| {
            let result = cx
                .background_spawn(async move { calculator::refresh(&cancellation) })
                .await;
            let _ = runtime.update(cx, |runtime, cx| {
                runtime.rates_running = false;
                match result {
                    Ok((rates, complete)) => {
                        if complete {
                            runtime.schedule.completed(&rates);
                            if let Err(error) = rates.save(&runtime.store) {
                                runtime.error(error, cx);
                            }
                        } else {
                            runtime.schedule.retry_after_attempt(now());
                        }
                        runtime.rates = Some(rates);
                        runtime.calculator(cx);
                        // A partial feed answers fiat only, so it is not reported as a refresh.
                        if manual {
                            runtime.notice(
                                if complete {
                                    "Exchange Rates Refreshed"
                                } else {
                                    "Only Fiat Rates Refreshed"
                                },
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        runtime.schedule.retry_after_attempt(now());
                        if manual {
                            runtime.error(error, cx);
                        }
                    }
                }
                runtime.arm_rates(cx);
            });
        })
        .detach();
    }

    fn dispatch(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(command) = Builtin::for_entry(id) {
            self.command(command, cx);
            return;
        }
        if let Ok(rows) = Scripts::list(&self.store)
            && let Some(row) = rows.iter().find(|row| row.id.entry_id() == id)
        {
            self.run_script(row, cx);
        }
    }

    fn command(&mut self, command: Builtin, cx: &mut Context<Self>) {
        if !command.enabled(&self.settings) {
            let notice = Notice {
                text: format!("{} is off", command.metadata().0),
                failure: true,
            };
            if matches!(
                command,
                Builtin::Password | Builtin::ShortLink | Builtin::AirDrop
            ) {
                self.small_result(notice, cx);
            } else {
                self.result(notice, cx);
            }
            return;
        }
        match command {
            Builtin::CalculatorHistory => self.screen(Screen::History, cx),
            Builtin::Video
            | Builtin::Audio
            | Builtin::Transcript
            | Builtin::Webpage
            | Builtin::AddToDistill
            | Builtin::RunDistill => {
                self.hide_launcher(cx);
                self.queue_command(command, cx);
            }
            Builtin::TorrentClipboard | Builtin::TorrentFile | Builtin::CancelTorrents => {
                self.hide_launcher(cx);
                self.torrent_command(command, cx);
            }
            Builtin::Password | Builtin::ShortLink | Builtin::AirDrop | Builtin::CleanUrl => {
                self.hide_launcher(cx);
                self.small_tool(command, cx);
            }
            Builtin::StartTimer
            | Builtin::Timer5
            | Builtin::Timer10
            | Builtin::Timer15
            | Builtin::Timer25
            | Builtin::PauseResumeTimer
            | Builtin::AddTimerMinute
            | Builtin::StopTimer => super::timer::command(command, cx),
        }
    }

    fn queue_command(&mut self, command: Builtin, cx: &mut Context<Self>) {
        let queue = if matches!(command, Builtin::AddToDistill | Builtin::RunDistill) {
            &mut self.distill
        } else {
            &mut self.regular
        };
        match queue.dispatch(
            &mut self.store,
            command,
            &self.settings,
            desktop::clipboard_text,
            now(),
        ) {
            Ok(Some(notice)) => self.result(notice, cx),
            Ok(None) => {}
            Err(error) => self.error(error, cx),
        }
        self.pump(cx);
        self.publish(cx);
    }

    fn hide_launcher(&self, cx: &mut App) {
        super::later_hide(&self.island, cx);
    }

    fn screen(&self, screen: Screen, cx: &mut App) {
        let island = self.island.clone();
        cx.spawn(async move |cx| {
            if !island.launcher.is_visible() {
                island.show(cx);
            }
            let _ = island.window.update(cx, |_, window, cx| {
                let panel = cx.new(|cx| Panel::new(screen, islandcast::images(), window, cx));
                cx.subscribe(&panel, |_, intent: &Intent, cx| forward(intent.clone(), cx))
                    .detach();
                island.view.update(cx, |view, cx| {
                    view.show_page_closed_by_escape(panel.into(), cx)
                });
            });
        })
        .detach();
    }

    fn close_screen(&self, cx: &mut App) {
        let island = self.island.clone();
        cx.spawn(async move |cx| {
            let _ = island.window.update(cx, |_, window, cx| {
                island
                    .view
                    .update(cx, |view, cx| view.close_page(window, cx));
            });
        })
        .detach();
    }

    fn update_preferences(
        &mut self,
        binding: Binding,
        change: impl FnOnce(&mut CommandPreferences),
    ) -> Result<(), StoreError> {
        match binding {
            Binding::Builtin(command) => {
                Settings::edit(&mut self.store, |settings| {
                    change(settings.commands.entry(command).or_default())
                })?;
                self.settings = Settings::load(&self.store)?;
            }
            Binding::Script(id) => {
                if let Some(row) = Scripts::list(&self.store)?
                    .into_iter()
                    .find(|row| row.id == id)
                {
                    let mut draft = row.draft;
                    change(&mut draft.command);
                    Scripts::edit(&mut self.store, id, draft)?;
                }
            }
        }
        Ok(())
    }

    fn intent(&mut self, intent: Intent, cx: &mut Context<Self>) {
        if let Err(error) = self.apply(intent, cx) {
            self.error(error, cx);
        }
        self.publish(cx);
    }

    fn apply(&mut self, intent: Intent, cx: &mut Context<Self>) -> Result<(), StoreError> {
        match intent {
            Intent::Toggle(toggle, value) => self.set_toggle(toggle, value, cx)?,
            Intent::ChooseFolder => self.choose_folder(cx),
            Intent::ClearFolder => {
                Settings::edit(&mut self.store, |settings| settings.markdown_folder = None)?;
                self.settings.markdown_folder = None;
            }
            // Settings runs the same command as the launcher
            // (Tinycast/Features/…/Downloads/Service/DownloadsModule+DistillQueue.swift:18).
            Intent::ReleaseDistill => self.queue_command(Builtin::RunDistill, cx),
            Intent::Retry(kind, jobs) => {
                let queue = if kind == QueueKind::Distill {
                    &self.distill
                } else {
                    &self.regular
                };
                queue.retry(&mut self.store, &jobs, now())?;
                self.pump(cx);
            }
            Intent::Remove(kind, job) => {
                let queue = if kind == QueueKind::Distill {
                    &mut self.distill
                } else {
                    &mut self.regular
                };
                queue.remove(&mut self.store, job)?;
                self.pump(cx);
            }
            Intent::RemoveFailed(ids) => self.distill.remove_failed(&mut self.store, &ids)?,
            Intent::Reveal(path) => desktop::reveal(&path),
            Intent::TorrentCancel(id) => self.torrent_task(tools::TorrentAction::Cancel(id), cx),
            Intent::TorrentRetry(id) => self.torrent_task(tools::TorrentAction::Retry(id), cx),
            Intent::TorrentDismiss(id) => self.torrent_task(tools::TorrentAction::Dismiss(id), cx),
            Intent::Record(binding) => self.record(binding, cx),
            Intent::StopRecording => self.stop_recording(cx),
            Intent::ClearShortcut(binding) => {
                self.update_preferences(binding, |prefs| prefs.set_chord(None))?;
                self.update_shortcuts(cx);
            }
            Intent::Show(binding, shown) => {
                self.update_preferences(binding, |prefs| prefs.shown = shown)?;
                self.update_commands(cx);
            }
            Intent::Alias(binding, alias) => {
                self.update_preferences(binding, |prefs| prefs.alias = alias.trim().to_owned())?;
                self.update_commands(cx);
            }
            Intent::NewScript => {
                self.screen(Screen::Editor(None), cx);
            }
            Intent::EditScript(id) => {
                if let Some(row) = Scripts::list(&self.store)?
                    .into_iter()
                    .find(|row| row.id == id)
                {
                    self.screen(Screen::Editor(Some(row)), cx);
                }
            }
            Intent::SaveScript(id, draft) => {
                if let Some(id) = id {
                    Scripts::edit(&mut self.store, id, draft)?;
                } else {
                    Scripts::create_with_draft(&mut self.store, draft)?;
                }
                self.update_commands(cx);
                self.update_shortcuts(cx);
                self.close_screen(cx);
            }
            Intent::EnableScript(id, enabled) => {
                if let Some(row) = Scripts::list(&self.store)?
                    .into_iter()
                    .find(|row| row.id == id)
                {
                    let mut draft = row.draft;
                    draft.enabled = enabled;
                    Scripts::edit(&mut self.store, id, draft)?;
                    if !enabled {
                        self.desktop.scripts.cancel(id);
                    }
                    self.update_commands(cx);
                    self.update_shortcuts(cx);
                }
            }
            Intent::DeleteScript(id) => {
                self.desktop.scripts.delete(&mut self.store, id)?;
                self.desktop.live_logs.remove(&id);
                self.update_commands(cx);
                self.update_shortcuts(cx);
            }
            Intent::RunScript(id) => {
                if let Some(row) = Scripts::list(&self.store)?
                    .into_iter()
                    .find(|row| row.id == id)
                {
                    self.run_script(&row, cx);
                }
            }
            Intent::SubmitScript(id, arguments) => {
                if let Some(row) = Scripts::list(&self.store)?
                    .into_iter()
                    .find(|row| row.id == id)
                {
                    self.execute_script(&row, arguments, cx);
                }
            }
            Intent::StopScript(id) => self.desktop.scripts.cancel(id),
            Intent::DownloadModel => self.prepare_model(cx),
            Intent::CancelModel => {
                if let Some(cancellation) = &self.manual_model {
                    cancellation.cancel();
                } else {
                    for (run, _) in &self.model_jobs {
                        run.cancellation.cancel();
                    }
                }
            }
            Intent::RemoveModel => self.remove_model(cx),
            Intent::RefreshRates => self.fetch_rates(true, cx),
            Intent::RequestBackup => self.apply_backup(backup::request(&self.store), cx),
            Intent::DismissBackup => {
                self.apply_backup(backup::dismiss_confirmation(&self.store), cx)
            }
            Intent::ConfirmBackup => self.apply_backup(
                backup::confirm(&self.store, &mut FinderPreferences).map(|_| ()),
                cx,
            ),
            Intent::DisableBackup => self.apply_backup(
                backup::disable(&self.store, &mut FinderPreferences).map(|_| ()),
                cx,
            ),
            Intent::ClosePanel => self.close_screen(cx),
            Intent::CopiedHistory => self.hide_launcher(cx),
        }
        Ok(())
    }

    fn apply_backup(&mut self, result: Result<(), backup::Error>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            self.error(error, cx);
        }
        self.finder_status = backup::status(&self.store, &mut FinderPreferences).ok();
    }

    fn set_toggle(
        &mut self,
        toggle: Toggle,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        Settings::edit(&mut self.store, |settings| {
            let flag = match toggle {
                Toggle::Downloads => &mut settings.downloads,
                Toggle::Fast => &mut settings.fast_downloads,
                Toggle::Distill => &mut settings.distill,
                Toggle::Timestamps => &mut settings.timestamps,
                Toggle::Torrents => &mut settings.torrents,
                Toggle::Bonding => &mut settings.bonding,
                Toggle::SmallTools => &mut settings.small_tools,
                Toggle::Scripts => &mut settings.scripts,
                Toggle::EnglishNumbers => &mut settings.english_numbers,
                Toggle::Timer => &mut settings.timer,
            };
            *flag = enabled;
        })?;
        self.settings = Settings::load(&self.store)?;
        match toggle {
            Toggle::Downloads if !enabled => {
                if let Some(notice) = self.regular.stop(&mut self.store, now())? {
                    self.result(notice, cx);
                }
            }
            Toggle::Distill if !enabled => {
                if let Some(notice) = self.distill.stop(&mut self.store, now())? {
                    self.result(notice, cx);
                }
            }
            Toggle::Scripts => {
                if !enabled {
                    self.desktop.scripts.stop();
                    self.desktop.live_logs.clear();
                }
                self.update_shortcuts(cx);
            }
            Toggle::SmallTools if !enabled => self.desktop.small.stop(),
            Toggle::EnglishNumbers => self.calculator(cx),
            Toggle::Torrents => self.toggle_torrents(enabled, cx),
            Toggle::Timer => super::timer::set_enabled(enabled, cx),
            _ => {}
        }
        self.update_commands(cx);
        self.pump(cx);
        Ok(())
    }

    fn choose_folder(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |runtime, cx| {
            if let Some(folder) = desktop::choose_markdown_folder() {
                let _ = runtime.update(cx, |runtime, cx| {
                    let result = Settings::edit(&mut runtime.store, |settings| {
                        settings.markdown_folder = Some(folder.clone())
                    });
                    match result {
                        Ok(()) => runtime.settings.markdown_folder = Some(folder),
                        Err(error) => runtime.error(error, cx),
                    }
                    runtime.publish(cx);
                });
            }
        })
        .detach();
    }

    fn queue_mut(&mut self, kind: QueueKind) -> (&mut Queue, &mut Store) {
        let queue = match kind {
            QueueKind::Downloads => &mut self.regular,
            QueueKind::Distill => &mut self.distill,
        };
        (queue, &mut self.store)
    }

    fn flush_queue(&mut self, kind: QueueKind, cx: &mut Context<Self>) -> Result<(), StoreError> {
        let (queue, store) = self.queue_mut(kind);
        for (notice, reveal) in queue.flush_completed(store)? {
            self.reveal_result(notice, reveal, cx);
        }
        Ok(())
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        for kind in [QueueKind::Downloads, QueueKind::Distill] {
            if let Err(error) = self.flush_queue(kind, cx) {
                self.error(error, cx);
                continue;
            }
            let (queue, store) = match kind {
                QueueKind::Downloads => (&mut self.regular, &mut self.store),
                QueueKind::Distill => (&mut self.distill, &mut self.store),
            };
            match queue.start(store, &self.settings) {
                Ok(runs) => {
                    for run in runs {
                        self.worker(kind, run, cx);
                    }
                }
                Err(error) => self.error(error, cx),
            }
        }
    }

    fn worker(&self, kind: QueueKind, run: queue::Run, cx: &mut Context<Self>) {
        #[derive(Default)]
        struct Updates {
            progress: Option<queue::Progress>,
            model: Option<Option<ModelProgress>>,
            outcome: Option<queue::Outcome>,
        }

        let (send, receive) = async_channel::bounded(1);
        let pending = Arc::new(Mutex::new(Updates::default()));
        let updates = pending.clone();
        let dirs = self.directories.clone();
        let model = self.model.clone();
        let access = self.speech.clone();
        let work = run.clone();
        cx.background_spawn(async move {
            let outcome = {
                let model_updates = updates.clone();
                let model_signal = send.clone();
                let speech = ManagedParakeet::new(model, access, move |data| {
                    model_updates
                        .lock()
                        .expect("download updates poisoned")
                        .model = Some(data);
                    let _ = model_signal.try_send(());
                });
                let mut system = Downloads { speech };
                media::execute(&work, &dirs, &mut system, |data| {
                    updates.lock().expect("download updates poisoned").progress = Some(data);
                    let _ = send.try_send(());
                })
            };
            updates.lock().expect("download updates poisoned").outcome = Some(outcome);
            let _ = send.try_send(());
        })
        .detach();
        cx.spawn(async move |runtime, cx| {
            loop {
                let closed = receive.recv().await.is_err();
                if !closed {
                    cx.background_executor().timer(UPDATE_INTERVAL).await;
                }
                let Updates {
                    progress,
                    model,
                    outcome,
                } = std::mem::take(&mut *pending.lock().expect("download updates poisoned"));
                let outcome = outcome.or_else(|| {
                    closed.then(|| queue::Outcome::Failed("Download worker stopped".into()))
                });
                let Some(outcome) = outcome else {
                    if progress.is_none() && model.is_none() {
                        continue;
                    }
                    if runtime
                        .update(cx, |runtime, cx| {
                            if let Some(progress) = progress {
                                runtime.queue_mut(kind).0.progress(&run, progress);
                            }
                            if let Some(model) = model {
                                runtime.model_jobs.retain(|(active, _)| {
                                    !active.cancellation.same(&run.cancellation)
                                });
                                if let Some(progress) = model {
                                    runtime.model_jobs.push((run.clone(), progress));
                                }
                            }
                            runtime.publish_queue_progress(kind, model.is_some(), cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                    continue;
                };

                let completed = runtime.update(cx, |runtime, cx| {
                    runtime
                        .model_jobs
                        .retain(|(active, _)| !active.cancellation.same(&run.cancellation));
                    let (queue, store) = runtime.queue_mut(kind);
                    let saved = match queue.complete(store, &run, outcome, now()) {
                        Ok(notices) => {
                            for (notice, reveal) in notices {
                                runtime.reveal_result(notice, reveal, cx);
                            }
                            runtime.pump(cx);
                            true
                        }
                        Err(error) => {
                            runtime.error(error, cx);
                            false
                        }
                    };
                    runtime.publish(cx);
                    saved
                });
                if matches!(completed, Ok(false)) {
                    for delay in [1, 2, 4] {
                        cx.background_executor()
                            .timer(Duration::from_secs(delay))
                            .await;
                        let retry = runtime.update(cx, |runtime, cx| {
                            if runtime.flush_queue(kind, cx).is_err() {
                                return false;
                            }
                            runtime.pump(cx);
                            runtime.publish(cx);
                            true
                        });
                        if !matches!(retry, Ok(false)) {
                            break;
                        }
                    }
                }
                break;
            }
        })
        .detach();
    }

    fn publish_queue_progress(&self, kind: QueueKind, model_changed: bool, cx: &mut Context<Self>) {
        let snapshot = cx.global_mut::<Snapshot>();
        match kind {
            QueueKind::Downloads => {
                snapshot.downloads = self.regular.list(&self.store).unwrap_or_default();
            }
            QueueKind::Distill => {
                snapshot.distill = self.distill.distill_list(&self.store).unwrap_or_default();
            }
        }
        if model_changed {
            snapshot.model_progress = self.model_progress();
            snapshot.model_installed =
                islandcast_mac::downloads_extras::parakeet::installed(&self.model);
        }
        self.update_pill(cx);
    }

    fn publish(&self, cx: &mut Context<Self>) {
        let scripts = Scripts::list(&self.store).unwrap_or_default();
        let script_output = scripts
            .iter()
            .map(|row| {
                (
                    row.id,
                    self.desktop.scripts.is_running(row.id),
                    self.desktop
                        .live_logs
                        .get(&row.id)
                        .cloned()
                        .or_else(|| self.desktop.scripts.output(row.id)),
                )
            })
            .collect();
        let number_format = self.island.view.read(cx).palette().number_format();
        cx.set_global(Snapshot {
            settings: self.settings.clone(),
            downloads: self.regular.list(&self.store).unwrap_or_default(),
            distill: self.distill.distill_list(&self.store).unwrap_or_default(),
            torrents: self.desktop.torrent_rows.clone(),
            torrent_tool: self.torrent_tool.clone(),
            handlers: self.handlers.clone(),
            scripts,
            script_output,
            history: inline::history(&self.store).unwrap_or_default(),
            number_format,
            system_number_format: self.system_number_format,
            model_installed: islandcast_mac::downloads_extras::parakeet::installed(&self.model),
            model_preparing: self.manual_model.is_some(),
            model_progress: self.model_progress(),
            recording: self.desktop.recording,
            shortcut_error: self.desktop.shortcut_error.clone(),
            backup: self.finder_status,
        });
        self.update_pill(cx);
    }

    fn model_progress(&self) -> Option<ModelProgress> {
        self.manual_progress
            .or_else(|| self.model_jobs.last().map(|(_, progress)| *progress))
    }

    fn update_pill(&self, cx: &mut Context<Self>) {
        let activity = self
            .notices
            .visible()
            .map(|notice| IslandActivity {
                text: notice.text.clone(),
                fraction: None,
                failure: notice.failure,
                reveal: self.notices.visible_reveal().map(Path::to_path_buf),
            })
            .or_else(|| {
                if self.manual_model.is_some() || self.model_progress().is_some() {
                    return Some(IslandActivity {
                        text: "Downloading Parakeet Ultra".into(),
                        fraction: self.model_progress().and_then(ModelProgress::fraction),
                        failure: false,
                        reveal: None,
                    });
                }
                let download = match (
                    self.regular
                        .activity(&self.store)
                        .ok()
                        .flatten()
                        .filter(|_| self.settings.downloads),
                    self.distill
                        .activity(&self.store)
                        .ok()
                        .flatten()
                        .filter(|_| self.settings.distill),
                ) {
                    (Some(regular), _) => Some(regular),
                    (_, distill) => distill,
                };
                download
                    .map(|activity| {
                        let title = activity
                            .count
                            .map_or(activity.title.clone(), |(done, total)| {
                                format!("{done}/{total} · {}", activity.title)
                            });
                        let title = if activity.progress.bonded {
                            format!("iPhone · {title}")
                        } else {
                            title
                        };
                        IslandActivity {
                            text: title,
                            fraction: activity.progress.fraction,
                            failure: false,
                            reveal: None,
                        }
                    })
                    .or_else(|| self.desktop.torrent_activity.clone())
            });
        self.island.set_download_activity(activity, cx);
    }

    fn notice(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.result(
            Notice {
                text: text.into(),
                failure: false,
            },
            cx,
        );
    }

    fn error(&mut self, error: impl std::fmt::Display, cx: &mut Context<Self>) {
        self.result(
            Notice {
                text: error.to_string(),
                failure: true,
            },
            cx,
        );
    }

    fn small_result(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.pause_notice_clock(cx);
        self.notices.push_small_tool(notice);
        self.update_pill(cx);
        self.update_notice_clock(cx);
    }

    fn result(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.reveal_result(notice, None, cx);
    }

    fn reveal_result(&mut self, notice: Notice, reveal: Option<PathBuf>, cx: &mut Context<Self>) {
        self.pause_notice_clock(cx);
        self.notices.push_with_reveal(notice, reveal);
        self.update_pill(cx);
        self.update_notice_clock(cx);
    }

    fn pause_notice_clock(&mut self, cx: &Context<Self>) {
        if let Some((started, _timer)) = self.notice_timer.take() {
            self.notices.advance(
                cx.background_executor()
                    .now()
                    .saturating_duration_since(started),
            );
        }
    }

    fn update_notice_clock(&mut self, cx: &mut Context<Self>) {
        if !self.island.pill.is_visible() {
            if self.notice_timer.is_some() {
                self.pause_notice_clock(cx);
                self.update_pill(cx);
            }
            return;
        }
        if self.notice_timer.is_some() {
            return;
        }
        let Some(remaining) = self.notices.remaining() else {
            return;
        };
        let started = cx.background_executor().now();
        let wait = cx.background_executor().timer(remaining);
        let timer = cx.spawn(async move |runtime, cx| {
            wait.await;
            let _ = runtime.update(cx, |runtime, cx| {
                if let Some((_, timer)) = runtime.notice_timer.take() {
                    timer.detach();
                }
                runtime.notices.advance(remaining);
                runtime.update_pill(cx);
                runtime.update_notice_clock(cx);
            });
        });
        self.notice_timer = Some((started, timer));
    }

    fn shutdown(&mut self) {
        let _ = self.regular.flush_completed(&mut self.store);
        let _ = self.distill.flush_completed(&mut self.store);
        let _ = self.regular.stop(&mut self.store, now());
        let _ = self.distill.stop(&mut self.store, now());
        self.rate_cancellation.cancel();
        if let Some(task) = &self.manual_model {
            task.cancel();
        }
        self.desktop.scripts.stop();
        self.desktop.small.stop();
        self.desktop.stop_torrents();
    }
}

fn now() -> i64 {
    islandcast::now() as i64
}

/// The first active slot holds the pill, in the order the pill draws, and hides the ones after
/// it. Activity widens the pill, never narrows it below the resting width.
fn active_pill_width<const N: usize>(slots: [Option<f64>; N]) -> f64 {
    let rest = islandcast_core::island::PILL_WIDTH;
    slots
        .into_iter()
        .flatten()
        .next()
        .map_or(rest, |width| width.max(rest))
}

impl Island {
    pub(super) fn download_pill_frame(
        &self,
        mut frame: islandcast_core::Rect,
    ) -> islandcast_core::Rect {
        let width = active_pill_width([
            self.alarm_pill_width.get(),
            self.archive_pill_width.get(),
            self.system_pill_width.get(),
            self.bluetooth_pill_width.get(),
            self.script_pill_width.get(),
            self.dictation_pill_width.get(),
            self.timer_pill_width.get(),
            super::push::pill_width(),
            self.download_pill_width.get(),
            self.music.pill_width(),
        ])
        .max(frame.width);
        frame.x -= (width - frame.width) / 2.0;
        frame.width = width;
        frame
    }

    fn set_download_activity(self: &Rc<Self>, activity: Option<IslandActivity>, cx: &mut App) {
        let width = activity.as_ref().map(|item| {
            (28.0
                + 7.0 * item.text.chars().count() as f64
                + if item.fraction.is_some() { 41.0 } else { 0.0 })
            .clamp(islandcast_core::island::PILL_WIDTH, 460.0)
        });
        self.pill_view
            .update(cx, |pill, cx| pill.set_download_activity(activity, cx));
        if self.download_pill_width.replace(width) != width {
            let island = self.clone();
            cx.spawn(async move |cx| {
                if island.pill.is_visible() {
                    island.place_now(cx);
                }
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use islandcast_core::island::PILL_WIDTH;

    use super::active_pill_width;

    #[test]
    fn a_short_active_item_keeps_hidden_items_from_widening_the_pill() {
        let short = Some(PILL_WIDTH - 10.0);
        let hidden = Some(300.0);
        assert_eq!(
            active_pill_width([None, short, None, None, None, None, None, hidden, None]),
            PILL_WIDTH
        );
        assert_eq!(
            active_pill_width([None, None, None, None, None, None, None, hidden, short]),
            300.0
        );
        assert_eq!(active_pill_width([None; 9]), PILL_WIDTH);
    }

    #[test]
    fn a_ringing_alarm_widens_the_pill_over_downloads_and_music() {
        let alarm = Some(PILL_WIDTH + 20.0);
        let wider = Some(PILL_WIDTH + 200.0);
        assert_eq!(
            active_pill_width([alarm, None, None, None, None, None, None, None, None]),
            PILL_WIDTH + 20.0
        );
        assert_eq!(
            active_pill_width([alarm, None, None, None, None, None, None, wider, wider]),
            PILL_WIDTH + 20.0
        );
    }
}
