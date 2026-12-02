//! Native command workers and the Settings shortcut recorder.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use gpui_kit::{AppContext, Context, Task};
use islandcast_core::chord::{self, Capture, Chord};
use islandcast_core::downloads_extras::{
    Cancellation, Notice, Store,
    commands::{Builtin, CommandPreferences},
    scripts::{self, Scripts},
    small_tools,
    torrent::{self, Torrents},
};
use islandcast_core::url_cleaner::{self, Outcome};
use islandcast_mac::{
    ActionShortcut, KeyCapture,
    downloads_extras::{
        desktop, parakeet, scripts as shell,
        torrents::{Aria2, Directories, LaunchServices},
    },
};
use islandcast_ui::downloads_extras::{Binding, IslandActivity, Screen};

use super::{ENTRY_PREFIX, Runtime, UPDATE_INTERVAL, now};

pub(super) struct Desktop {
    pub scripts: Scripts,
    pub live_logs: BTreeMap<scripts::Id, String>,
    pub small: small_tools::Operations,
    air_drop: Option<desktop::AirDrop>,
    pub recording: Option<Binding>,
    pub shortcut_error: Option<String>,
    key_capture: Option<KeyCapture>,
    shortcuts: Vec<ActionShortcut>,
    torrent: Option<(Torrents, Aria2)>,
    torrent_actions: VecDeque<TorrentAction>,
    torrent_timer: Option<Task<()>>,
    pub torrent_rows: Vec<torrent::Job>,
    pub torrent_activity: Option<IslandActivity>,
}

pub(super) enum TorrentAction {
    Submit(Vec<torrent::Input>),
    Cancel(torrent::Id),
    CancelAll,
    Retry(torrent::Id),
    Dismiss(torrent::Id),
    Associations {
        enabled: bool,
        folder: PathBuf,
        bundle: Option<String>,
    },
    Poll,
}

impl Desktop {
    pub fn new(directories: Directories) -> Self {
        Self {
            scripts: Scripts::default(),
            live_logs: BTreeMap::new(),
            small: small_tools::Operations::default(),
            air_drop: None,
            recording: None,
            shortcut_error: None,
            key_capture: None,
            shortcuts: Vec::new(),
            torrent: Some((Torrents::default(), Aria2::new(directories))),
            torrent_actions: VecDeque::new(),
            torrent_timer: None,
            torrent_rows: Vec::new(),
            torrent_activity: None,
        }
    }

    pub fn stop_torrents(&mut self) {
        self.torrent_timer = None;
        self.torrent_actions.clear();
        if let Some((torrents, aria)) = &mut self.torrent {
            torrents.cancel_all(aria);
        }
    }

    fn stop_recording(&mut self) {
        self.recording = None;
        self.key_capture = None;
    }
}

impl Runtime {
    pub(super) fn update_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.desktop.shortcuts.clear();
        self.desktop.shortcut_error = None;
        let bindings = self.bindings(CommandPreferences::chord);
        let keycaps: Vec<_> = bindings
            .iter()
            .map(|(command, chord)| (command.clone(), chord.keycaps()))
            .collect();
        self.island.view.update(cx, |view, cx| {
            view.palette_mut()
                .replace_hotkey_caps(|id| id.starts_with(ENTRY_PREFIX), keycaps);
            cx.notify();
        });
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let runtime = cx.weak_entity();
        for (command, chord) in bindings {
            let (executor, app, runtime) = (executor.clone(), app.clone(), runtime.clone());
            match ActionShortcut::register(chord, move || {
                let (mut app, runtime, command) = (app.clone(), runtime.clone(), command.clone());
                executor
                    .spawn(async move {
                        let _ =
                            runtime.update(&mut app, |runtime, cx| runtime.dispatch(&command, cx));
                    })
                    .detach();
            }) {
                Ok(token) => self.desktop.shortcuts.push(token),
                Err(_) => {
                    self.desktop.shortcut_error = Some(format!(
                        "macOS did not take {}. Record another shortcut.",
                        chord.keycaps().join("")
                    ))
                }
            }
        }
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.desktop.recording.is_some() {
            self.desktop.stop_recording();
            self.island.register_shortcut();
            self.update_shortcuts(cx);
        }
    }

    pub(super) fn record(&mut self, target: Binding, cx: &mut Context<Self>) {
        let was_recording = self.desktop.recording;
        self.stop_recording(cx);
        if was_recording == Some(target) {
            return;
        }
        let app = cx.to_async();
        let runtime = cx.weak_entity();
        let executor = cx.foreground_executor().clone();
        self.desktop.key_capture = KeyCapture::start(move |key| {
            let (mut app, runtime) = (app.clone(), runtime.clone());
            executor
                .spawn(async move {
                    let _ =
                        runtime.update(&mut app, |runtime, cx| runtime.recorded(target, key, cx));
                })
                .detach();
            true
        });
        if self.desktop.key_capture.is_some() {
            self.desktop.shortcuts.clear();
            let _ = islandcast_mac::set_launcher_shortcut(None);
            self.desktop.recording = Some(target);
        } else {
            self.desktop.shortcut_error = Some("The shortcut recorder could not start.".into());
        }
    }

    fn recorded(&mut self, target: Binding, chord: Chord, cx: &mut Context<Self>) {
        if self.desktop.recording != Some(target) {
            return;
        }
        let chord = match chord::capture(chord) {
            Capture::Ignore => return,
            Capture::Cancel => {
                self.stop_recording(cx);
                self.publish(cx);
                return;
            }
            Capture::Clear => None,
            Capture::Bind(chord) => Some(chord),
        };
        self.stop_recording(cx);
        if let Some(chord) = chord {
            // Keep the existing binding if a different command or another app owns this chord.
            let previous = match target {
                Binding::Builtin(command) => self.settings.command(command).chord(),
                Binding::Script(id) => Scripts::list(&self.store).ok().and_then(|rows| {
                    rows.into_iter()
                        .find(|row| row.id == id)
                        .and_then(|row| row.draft.command.chord())
                }),
            };
            if previous != Some(chord) && ActionShortcut::register(chord, || {}).is_err() {
                self.desktop.shortcut_error =
                    Some("macOS did not take this shortcut. Record another one.".into());
                self.publish(cx);
                return;
            }
        }
        if let Err(error) = self.update_preferences(target, |prefs| prefs.set_chord(chord)) {
            self.error(error, cx);
        }
        self.update_shortcuts(cx);
        self.publish(cx);
    }

    pub(super) fn run_script(&mut self, row: &scripts::Row, cx: &mut Context<Self>) {
        if !self.settings.scripts || !row.draft.enabled {
            self.error(scripts::RunError::Disabled, cx);
        } else if self.desktop.scripts.is_running(row.id) {
            self.screen(
                Screen::Output(row.id, row.title().unwrap_or("Command Output").into()),
                cx,
            );
        } else if row.draft.confirmation || !row.draft.arguments.is_empty() {
            self.screen(Screen::Arguments(row.clone()), cx);
        } else {
            self.execute_script(row, Vec::new(), cx);
        }
    }

    pub(super) fn execute_script(
        &mut self,
        row: &scripts::Row,
        arguments: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let environment = match shell::Shell::current() {
            Ok(environment) => environment,
            Err(error) => return self.error(error, cx),
        };
        let run = match self.desktop.scripts.run_with_arguments(
            row,
            &self.settings,
            &arguments,
            &environment,
        ) {
            Ok(run) => run,
            Err(error) => return self.error(error, cx),
        };
        let id = row.id;
        let show_output = row.draft.show_output;
        let success_notice = row.draft.success_notice;
        if show_output {
            self.screen(
                Screen::Output(id, row.title().unwrap_or("Command Output").into()),
                cx,
            );
        } else {
            self.hide_launcher(cx);
        }
        self.publish(cx);
        let work = run.clone();
        let log = Arc::new(Mutex::new((Vec::<u8>::new(), false)));
        let collect = log.clone();
        let (send, receive) = mpsc::sync_channel(1);
        cx.background_spawn(async move {
            let result = shell::execute(&work, |line| {
                if show_output {
                    let mut log = collect.lock().expect("script output lock poisoned");
                    log.0.extend_from_slice(line.as_bytes());
                    log.0.push(b'\n');
                    let trim = log.0.len().saturating_sub(scripts::OUTPUT_LIMIT);
                    log.0.drain(..trim);
                    log.1 = true;
                }
            });
            let _ = send.send(result);
        })
        .detach();
        cx.spawn(async move |runtime, cx| {
            let result = loop {
                cx.background_executor().timer(UPDATE_INTERVAL).await;
                match receive.try_recv() {
                    Ok(result) => break result,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        break (
                            scripts::Exit::Start("The command worker stopped.".into()),
                            Vec::new(),
                        );
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                let bytes = {
                    let mut log = log.lock().expect("script output lock poisoned");
                    std::mem::take(&mut log.1).then(|| log.0.clone())
                };
                if let Some(bytes) = bytes
                    && runtime
                        .update(cx, |runtime, cx| {
                            if runtime.desktop.scripts.is_running(id)
                                && !run.cancellation.is_cancelled()
                            {
                                runtime
                                    .desktop
                                    .live_logs
                                    .insert(id, scripts::format_output(&bytes));
                                runtime.publish(cx);
                            }
                        })
                        .is_err()
                {
                    return;
                }
            };
            let _ = runtime.update(cx, |runtime, cx| {
                if !runtime.desktop.scripts.is_current(&run) {
                    return;
                }
                runtime.desktop.live_logs.remove(&id);
                if let Some(notice) = runtime.desktop.scripts.complete(&run, result.0, &result.1)
                    && (notice.failure || success_notice)
                {
                    runtime.result(notice, cx);
                }
                runtime.publish(cx);
            });
        })
        .detach();
    }

    pub(super) fn small_tool(&mut self, command: Builtin, cx: &mut Context<Self>) {
        let operation = self.desktop.small.start();
        self.desktop.air_drop = None;
        match command {
            Builtin::Password => {
                let result = operation.copy_password(&mut desktop::SmallTools);
                self.complete_small(&operation, result, cx);
            }
            Builtin::CleanUrl => {
                let result = clean_url(desktop::clipboard_text(), |url| {
                    desktop::copy(url, small_tools::ClipboardVisibility::Ordinary)
                });
                self.complete_small(&operation, result, cx);
            }
            Builtin::ShortLink => {
                let work = operation.clone();
                cx.spawn(async move |runtime, cx| {
                    let result = cx
                        .background_spawn(
                            async move { work.shorten_link(&mut desktop::SmallTools) },
                        )
                        .await;
                    let _ = runtime.update(cx, |runtime, cx| {
                        runtime.complete_small(&operation, result, cx)
                    });
                })
                .detach();
            }
            Builtin::AirDrop => {
                let cancellation = operation.cancellation.clone();
                cx.spawn(async move |runtime, cx| {
                    let files = cx
                        .background_spawn(async move { desktop::finder_selection(&cancellation) })
                        .await;
                    if operation.cancellation.is_cancelled() {
                        return;
                    }
                    match files {
                        Ok(files) => {
                            let mut app = cx.clone();
                            let executor = cx.foreground_executor().clone();
                            let weak = runtime.clone();
                            let task = operation.clone();
                            let share = desktop::air_drop(
                                files,
                                operation.cancellation.clone(),
                                move |result| {
                                    executor
                                        .spawn(async move {
                                            let _ = weak.update(&mut app, |runtime, cx| {
                                                if !task.cancellation.is_cancelled() {
                                                    runtime.desktop.air_drop = None;
                                                    runtime.complete_small(&task, result, cx);
                                                }
                                            });
                                        })
                                        .detach();
                                },
                            );
                            let _ = runtime.update(cx, |runtime, cx| match share {
                                Ok(sheet) => runtime.desktop.air_drop = Some(sheet),
                                Err(error) => runtime.complete_small(&operation, Err(error), cx),
                            });
                        }
                        Err(error) => {
                            let _ = runtime.update(cx, |runtime, cx| {
                                runtime.complete_small(&operation, Err(error), cx)
                            });
                        }
                    }
                })
                .detach();
            }
            _ => {}
        }
    }

    fn complete_small(
        &mut self,
        operation: &small_tools::Operation,
        result: Result<String, small_tools::Error>,
        cx: &mut Context<Self>,
    ) {
        if let Some(notice) = self.desktop.small.complete(operation, result) {
            self.result(notice, cx);
        }
    }

    pub(super) fn torrent_command(&mut self, command: Builtin, cx: &mut Context<Self>) {
        match command {
            Builtin::TorrentClipboard => {
                let inputs = desktop::clipboard_text()
                    .map_or_else(Vec::new, |text| torrent::Input::clipboard(&text));
                self.torrent_task(TorrentAction::Submit(inputs), cx);
            }
            Builtin::TorrentFile => {
                cx.spawn(async move |runtime, cx| {
                    let files = desktop::choose_torrent_files();
                    if !files.is_empty() {
                        let _ = runtime.update(cx, |runtime, cx| {
                            let inputs = files.into_iter().map(torrent::Input::File).collect();
                            runtime.torrent_task(TorrentAction::Submit(inputs), cx);
                        });
                    }
                })
                .detach();
            }
            Builtin::CancelTorrents => self.torrent_task(TorrentAction::CancelAll, cx),
            _ => {}
        }
    }

    pub(super) fn toggle_torrents(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !enabled {
            self.torrent_task(TorrentAction::CancelAll, cx);
        }
        if let Some(folder) = crate::data_folder() {
            let bundle = islandcast_mac::downloads_extras::torrents::bundle_id();
            self.torrent_task(
                TorrentAction::Associations {
                    enabled,
                    folder,
                    bundle,
                },
                cx,
            );
        }
    }

    pub(super) fn torrent_task(&mut self, action: TorrentAction, cx: &mut Context<Self>) {
        self.desktop.torrent_actions.push_back(action);
        self.desktop.torrent_timer = None;
        self.pump_torrents(cx);
    }

    fn pump_torrents(&mut self, cx: &mut Context<Self>) {
        if self.desktop.torrent_actions.is_empty() {
            if self.desktop.torrent_activity.is_some() && self.desktop.torrent_timer.is_none() {
                self.desktop.torrent_timer = Some(cx.spawn(async move |runtime, cx| {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let _ = runtime.update(cx, |runtime, cx| {
                        if let Some(task) = runtime.desktop.torrent_timer.take() {
                            task.detach();
                        }
                        runtime.torrent_task(TorrentAction::Poll, cx);
                    });
                }));
            }
            return;
        }
        let Some((mut torrents, mut aria)) = self.desktop.torrent.take() else {
            return;
        };
        let Some(action) = self.desktop.torrent_actions.pop_front() else {
            return;
        };
        let enabled = self.settings.torrents;
        let bonding = self.settings.bonding;
        cx.spawn(async move |runtime, cx| {
            let (torrents, aria, result, handlers) = cx.background_spawn(async move {
                let now = now().max(0) as u64;
                let mut handlers = None;
                aria.set_bonding(bonding);
                let result = match action {
                    TorrentAction::Submit(inputs) => torrents.submit(&mut aria, &inputs, enabled, now),
                    TorrentAction::Retry(id) => torrents.retry(&mut aria, id, enabled, now),
                    TorrentAction::Poll => Ok(torrents.poll(&mut aria, now)),
                    TorrentAction::Cancel(id) => {
                        torrents.cancel(&mut aria, id);
                        Ok(Vec::new())
                    }
                    TorrentAction::CancelAll => {
                        torrents.cancel_all(&mut aria);
                        Ok(Vec::new())
                    }
                    TorrentAction::Dismiss(id) => {
                        torrents.dismiss(id);
                        Ok(Vec::new())
                    }
                    TorrentAction::Associations { enabled, folder, bundle } => {
                        let mut system = LaunchServices;
                        let result = if let Some(bundle) = bundle {
                            Store::open(&folder).map_err(torrent::HandlerError::from).and_then(|mut store| {
                                if enabled {
                                    let has_aria2 = islandcast_mac::downloads_extras::find_tool(
                                        islandcast_core::downloads_extras::media::Tool::Aria2,
                                    ).is_some();
                                    torrent::claim(&mut store, &mut system, &bundle, has_aria2)
                                }
                                else { torrent::restore(&mut store, &mut system, &bundle) }
                            }).map_err(|error| error.to_string())
                        } else if enabled {
                            Err("Default torrent apps can be changed from the Islandcast app bundle.".into())
                        } else {
                            Ok(())
                        };
                        handlers = Some(torrent::handler_names(&system));
                        Ok(result.err().map(|message| torrent::Notice { text: message, reveal: None, failure: true }).into_iter().collect())
                    }
                };
                (torrents, aria, result, handlers)
            }).await;
            let _ = runtime.update(cx, |runtime, cx| {
                if let Some(handlers) = handlers {
                    runtime.handlers = handlers;
                    runtime.torrent_tool = islandcast_mac::downloads_extras::find_tool(
                        islandcast_core::downloads_extras::media::Tool::Aria2
                    );
                }
                runtime.desktop.torrent_rows = torrents.list().cloned().collect();
                runtime.desktop.torrent_activity = torrents.activity().map(|activity| {
                    let mut text = activity.title;
                    if activity.finding_peers {
                        text.push_str(" · Finding peers");
                    } else if activity.bytes_per_second > 0 {
                        text.push_str(&format!(" · {} KB/s", activity.bytes_per_second / 1024));
                    }
                    if let Some(eta) = activity.eta {
                        text.push_str(&format!(" · {eta}s left"));
                    }
                    if activity.bonded {
                        text.insert_str(0, "iPhone · ");
                    }
                    IslandActivity { text, fraction: activity.fraction, failure: false, reveal: None }
                });
                runtime.desktop.torrent = Some((torrents, aria));
                match result {
                    Ok(notices) => {
                        for notice in notices {
                            runtime.reveal_result(Notice { text: notice.text, failure: notice.failure }, notice.reveal, cx);
                        }
                    }
                    Err(error) => runtime.error(error, cx),
                }
                runtime.pump_torrents(cx);
                runtime.publish(cx);
            });
        }).detach();
    }

    pub(super) fn prepare_model(&mut self, cx: &mut Context<Self>) {
        if self.manual_model.is_some() {
            return;
        }
        let Some(handoff) = self.speech.yield_to_user() else {
            return;
        };
        let cancellation = Cancellation::default();
        self.manual_model = Some(cancellation.clone());
        let cache = self.model.clone();
        let (send, receive) = std::sync::mpsc::channel();
        cx.spawn(async move |runtime, cx| {
            while !handoff.ready() && !cancellation.is_cancelled() {
                cx.background_executor().timer(UPDATE_INTERVAL).await;
            }
            let work = cancellation.clone();
            let task = cx.background_spawn(async move {
                parakeet::prepare(&cache, &work, |value| {
                    let _ = send.send(value);
                })
            });
            loop {
                cx.background_executor().timer(UPDATE_INTERVAL).await;
                let mut last = None;
                let disconnected = loop {
                    match receive.try_recv() {
                        Ok(progress) => last = Some(progress),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
                    }
                };
                if disconnected {
                    break;
                }
                if let Some(progress) = last
                    && runtime
                        .update(cx, |runtime, cx| {
                            runtime.manual_progress = progress;
                            runtime.publish(cx);
                        })
                        .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            drop(handoff);
            let _ = runtime.update(cx, |runtime, cx| {
                runtime.manual_model = None;
                runtime.manual_progress = None;
                if !cancellation.is_cancelled() {
                    match result {
                        Ok(()) => runtime.notice("Parakeet Ultra Downloaded", cx),
                        Err(error) => runtime.error(error, cx),
                    }
                }
                runtime.publish(cx);
            });
        })
        .detach();
    }

    pub(super) fn remove_model(&mut self, cx: &mut Context<Self>) {
        if self.manual_model.is_some()
            || !self.model_jobs.is_empty()
            || self.speech.before_preparing().is_err()
        {
            self.error("Parakeet Ultra is in use.", cx);
            return;
        }
        match parakeet::remove(&self.model) {
            Ok(()) => self.notice("Parakeet Ultra Removed", cx),
            Err(error) => self.error(error, cx),
        }
    }
}

/// Cleans the clipboard's address and writes it back only when something was removed.
fn clean_url(
    clipboard: Option<String>,
    copy: impl FnOnce(&str) -> Result<(), small_tools::Error>,
) -> Result<String, small_tools::Error> {
    match url_cleaner::clean(clipboard.as_deref().unwrap_or_default()) {
        Outcome::Cleaned(url) => copy(&url).map(|()| "Clean URL Copied".into()),
        Outcome::AlreadyClean => Ok("URL Already Clean".into()),
        Outcome::NotUrl => Err(small_tools::Error::NoClipboardLink),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_url_writes_only_a_changed_address() {
        let mut written = None;
        let result = clean_url(
            Some("https://example.com/?q=1&utm_source=x".into()),
            |url| {
                written = Some(url.to_owned());
                Ok(())
            },
        );
        assert_eq!(result.as_deref(), Ok("Clean URL Copied"));
        assert_eq!(written.as_deref(), Some("https://example.com/?q=1"));
        let untouched = |_: &str| -> Result<(), small_tools::Error> { panic!("wrote") };
        assert_eq!(
            clean_url(Some("https://example.com/".into()), untouched).as_deref(),
            Ok("URL Already Clean")
        );
        assert_eq!(
            clean_url(Some("hello".into()), untouched),
            Err(small_tools::Error::NoClipboardLink)
        );
        assert_eq!(
            clean_url(None, untouched),
            Err(small_tools::Error::NoClipboardLink)
        );
        assert_eq!(
            clean_url(Some("https://example.com/?fbclid=1".into()), |_| {
                Err(small_tools::Error::Clipboard)
            }),
            Err(small_tools::Error::Clipboard)
        );
    }
}
