// Ported from Tinycast, Archives/Service/{ArchivesModule,ArchivesEnvironment}.swift and
// Archives/ArchivesSettingsEndpoint.swift, fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b,
// AGPL-3.0-or-later.

use std::cell::RefCell;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    AnyView, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, Global, Window,
    WindowBounds, WindowOptions, px, size,
};
use islandcast_core::archives::{
    Cancellation, Command, CompressionPlan, Error, ExtractionEnd, Fingerprint, Format, Job,
    Question, Route, Settings, name,
};
use islandcast_core::chord::{self, Capture, Chord};
use islandcast_core::island::PILL_WIDTH;
use islandcast_core::launcher::palette::Effect;
use islandcast_core::settings::tab::Tab;
use islandcast_mac::{ActionShortcut, KeyCapture, archives as mac};
use islandcast_ui::archives::{Change, Notice, Prompt, QuestionView, SettingsSection, Snapshot};

use super::{Island, clipboard, data_folder, images, read, write};

const PREFS: &str = "archive-settings.json";
const JOURNAL: &str = "archives.json";
const ENTRY_PREFIX: &str = "archive:";

type Dispatch = Box<dyn Fn(Vec<PathBuf>)>;
type PromptAnswer = Box<dyn FnOnce(Option<String>, &mut App)>;

#[derive(Default)]
struct Incoming {
    paths: Vec<PathBuf>,
    dispatch: Option<Dispatch>,
}

thread_local! {
    static INCOMING: RefCell<Incoming> = RefCell::new(Incoming::default());
}

struct Active(Entity<Runtime>);
impl Global for Active {}

pub(super) fn open_urls(urls: &[String]) {
    let paths: Vec<_> = urls
        .iter()
        .filter_map(|url| mac::file_path(url))
        .filter(|path| Route::for_path(path).is_some())
        .collect();
    if paths.is_empty() {
        return;
    }
    INCOMING.with_borrow_mut(|incoming| {
        if let Some(dispatch) = &incoming.dispatch {
            dispatch(paths);
        } else {
            incoming.paths.extend(paths);
        }
    });
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> AnyView {
    let view = cx.new(|cx| SettingsSection::new(window, cx));
    cx.subscribe(&view, |_, change: &Change, cx| {
        update(cx, |runtime, cx| runtime.change(change.clone(), cx));
    })
    .detach();
    view.into()
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let Some(folder) = data_folder() else { return };
    let settings = Settings::decode(&read(PREFS).unwrap_or_default());
    let jobs = Job::decode(&read(JOURNAL).unwrap_or_default());
    let runtime = cx.new(|_| Runtime {
        island: island.clone(),
        folder,
        settings,
        jobs,
        extraction: None,
        compression: None,
        result: None,
        notice_turn: 0,
        question: None,
        next_prompt: 0,
        picking: false,
        picker: None,
        association: None,
        quitting: false,
        shortcuts: Vec::new(),
        capture: None,
        recording: None,
        shortcut_error: None,
    });
    cx.set_global(Active(runtime.clone()));
    cx.subscribe(&island.view, {
        let runtime = runtime.clone();
        move |_, effect: &Effect, cx| {
            if let Effect::RunCommand(id) = effect
                && let Some(command) = Command::ALL.into_iter().find(|command| command.id() == id)
            {
                runtime.update(cx, |runtime, cx| runtime.run(command, cx));
            }
        }
    })
    .detach();
    cx.observe(&island.settings.view, {
        let runtime = runtime.clone();
        move |view, cx| {
            if view.read(cx).tab() != Tab::ClipboardFiles {
                runtime.update(cx, |runtime, cx| runtime.finish_recording(cx));
            }
        }
    })
    .detach();
    cx.subscribe(&island.settings.view, {
        let runtime = runtime.clone();
        move |_, _: &islandcast_ui::settings::Close, cx| {
            runtime.update(cx, |runtime, cx| runtime.finish_recording(cx));
        }
    })
    .detach();

    let foreground = cx.foreground_executor().clone();
    let app = cx.to_async();
    let weak = runtime.downgrade();
    let dispatch = Box::new(move |paths| {
        let (mut app, weak) = (app.clone(), weak.clone());
        foreground
            .spawn(async move {
                let _ = weak.update(&mut app, |runtime, cx| runtime.enqueue(paths, cx));
            })
            .detach();
    });
    INCOMING.with_borrow_mut(|incoming| {
        let paths = std::mem::take(&mut incoming.paths);
        if !paths.is_empty() {
            dispatch(paths);
        }
        incoming.dispatch = Some(dispatch);
    });
    runtime.update(cx, |runtime, cx| {
        runtime.sync_commands(cx);
        runtime.sync_shortcuts(cx);
        runtime.update_associations(cx);
        runtime.prune(cx);
        runtime.pump(cx);
        runtime.publish_settings(cx);
        cx.on_app_quit(|runtime, cx| {
            runtime.quitting = true;
            runtime.stop_all_workers(cx);
            async {}
        })
        .detach();
    });
}

pub(super) fn has_pending_password_question(cx: &App) -> bool {
    cx.try_global::<Active>().is_some_and(|active| {
        let runtime = active.0.read(cx);
        has_pending_password(
            &runtime.settings,
            runtime.extraction.as_ref(),
            &runtime.jobs,
        )
    })
}

fn update(cx: &mut App, act: impl FnOnce(&mut Runtime, &mut Context<Runtime>)) {
    if let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) {
        runtime.update(cx, act);
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Work {
    Extraction,
    Compression,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PasswordPrompt {
    // The journal can request priority before the worker presents a question.
    CheckJournal,
    Pending(u64),
    Answered,
}

struct Running {
    cancel: Cancellation,
    label: Option<String>,
    paused_for_switch: bool,
    password_prompt: PasswordPrompt,
}

impl Running {
    fn new(label: Option<String>) -> Self {
        Self {
            cancel: Cancellation::default(),
            label,
            paused_for_switch: false,
            password_prompt: PasswordPrompt::CheckJournal,
        }
    }

    fn finish_password_prompt(&mut self, id: u64) {
        if self.password_prompt == PasswordPrompt::Pending(id) {
            self.password_prompt = PasswordPrompt::Answered;
        }
    }
}

fn has_pending_password(settings: &Settings, extraction: Option<&Running>, jobs: &[Job]) -> bool {
    settings.enabled
        && extraction.is_some_and(|run| {
            !run.cancel.is_cancelled()
                && match run.password_prompt {
                    PasswordPrompt::CheckJournal => jobs
                        .iter()
                        .any(|job| job.stopped.is_none() && job.needs_password),
                    PasswordPrompt::Pending(_) => true,
                    PasswordPrompt::Answered => false,
                }
        })
}

struct OpenQuestion {
    id: u64,
    work: Work,
    window: AnyWindowHandle,
    view: Entity<QuestionView>,
}

struct ResultNotice {
    notice: Notice,
    path: Option<PathBuf>,
}

struct Runtime {
    island: Rc<Island>,
    folder: PathBuf,
    settings: Settings,
    jobs: Vec<Job>,
    extraction: Option<Running>,
    compression: Option<Running>,
    result: Option<ResultNotice>,
    notice_turn: u64,
    question: Option<OpenQuestion>,
    next_prompt: u64,
    picking: bool,
    picker: Option<mac::Picker>,
    association: Option<bool>,
    quitting: bool,
    shortcuts: Vec<ActionShortcut>,
    capture: Option<KeyCapture>,
    recording: Option<Command>,
    shortcut_error: Option<(Command, String)>,
}

impl Runtime {
    fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        if !self.settings.enabled || self.quitting {
            return;
        }
        if let Some(format) = command.format() {
            self.compress(format, cx);
        } else {
            match command {
                Command::Extract => self.pick(cx),
                Command::CancelAll => {
                    self.cancel_all(cx);
                    super::later_hide(&self.island, cx);
                }
                _ => {}
            }
        }
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        let island = self.island.clone();
        cx.spawn(async move |this, cx| {
            island.hide(cx);
            let (send, receive) = async_channel::bounded(1);
            if !this
                .update(cx, |runtime, _| {
                    runtime.settings.enabled && !runtime.quitting
                })
                .unwrap_or(false)
            {
                let _ = this.update(cx, |runtime, _| runtime.picking = false);
                return;
            }
            let picker = mac::pick_archives(move |paths| {
                let _ = send.try_send(paths);
            });
            let _ = this.update(cx, |runtime, _| runtime.picker = picker);
            let paths = receive.recv().await.unwrap_or_default();
            let _ = this.update(cx, |runtime, cx| {
                runtime.picking = false;
                runtime.picker = None;
                runtime.enqueue(paths, cx);
            });
        })
        .detach();
    }

    fn enqueue(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !self.settings.enabled || self.quitting {
            return;
        }
        for path in paths {
            if Route::for_path(&path).is_none() {
                self.failure(Error::NotArchive(name(&path)), None, cx);
            } else if !self
                .jobs
                .iter()
                .any(|job| job.archive == path && job.stopped.is_none())
            {
                self.jobs.push(Job::new(path, self.settings.in_place));
            }
        }
        self.save_jobs(cx);
        self.pump(cx);
    }

    fn save_jobs(&mut self, cx: &mut Context<Self>) -> bool {
        let save = || -> io::Result<()> {
            fs::create_dir_all(&self.folder)?;
            let mut temp = tempfile::NamedTempFile::new_in(&self.folder)?;
            temp.write_all(&Job::encode(&self.jobs)?)?;
            temp.persist(self.folder.join(JOURNAL))
                .map_err(|error| error.error)?;
            Ok(())
        };
        if let Err(error) = save() {
            self.failure(
                format!("Could not save the extraction queue. {error}"),
                None,
                cx,
            );
            return false;
        }
        true
    }

    fn prune(&mut self, cx: &mut Context<Self>) {
        let expired: Vec<_> = self
            .jobs
            .iter()
            .filter(|job| {
                job.stopped.is_some_and(Fingerprint::expired)
                    && job
                        .archive
                        .symlink_metadata()
                        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
            })
            .cloned()
            .collect();
        if expired.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let removed = cx
                .background_spawn(async move {
                    expired
                        .into_iter()
                        .filter(clear_staging)
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |runtime, cx| {
                runtime
                    .jobs
                    .retain(|job| !removed.iter().any(|expired| expired.id == job.id));
                runtime.save_jobs(cx);
            });
        })
        .detach();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.settings.enabled || self.extraction.is_some() || self.quitting {
            return;
        }
        let Some(job) = self.jobs.iter().find(|job| job.stopped.is_none()).cloned() else {
            return;
        };
        if !self.save_jobs(cx) {
            return;
        }
        let candidates: Vec<_> = self
            .jobs
            .iter()
            .filter(|candidate| candidate.archive == job.archive && candidate.stopped.is_some())
            .cloned()
            .collect();
        let running = Running::new(Some(job.name()));
        let cancel = running.cancel.clone();
        self.extraction = Some(running);
        // The new extraction takes the pill from the last result, so a click asks to stop it.
        self.result = None;
        self.refresh_pill(cx);

        let (send, receive) = async_channel::bounded(1);
        let (answer_send, answer_receive) = async_channel::bounded(1);
        cx.spawn(async move |this, cx| {
            let active = job.clone();
            let extraction = cx.background_spawn(async move {
                let size = fs::metadata(&active.archive).ok().map(|file| file.len());
                let side_file = active.side_file().is_file();
                let mut discarded = Vec::new();
                let mut resume = None;
                for candidate in candidates {
                    if side_file {
                        if candidate.stopped.map(|stopped| stopped.size) == size
                            && candidate
                                .staging()
                                .symlink_metadata()
                                .is_ok_and(|entry| entry.is_dir())
                        {
                            resume = Some(candidate);
                            break;
                        }
                    } else if clear_staging(&candidate) {
                        discarded.push(candidate);
                    }
                }
                let end = mac::tools().extract(&active, resume.as_ref(), &cancel, |question| {
                    if send.send_blocking(question).is_err() {
                        return None;
                    }
                    answer_receive.recv_blocking().ok().flatten()
                });
                (end, resume, discarded)
            });
            while let Ok(question) = receive.recv().await {
                let send = answer_send.clone();
                if this
                    .update(cx, |runtime, cx| {
                        runtime.extraction_question(&job, question, send, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
            let (end, resume, discarded) = extraction.await;
            let _ = this.update(cx, |runtime, cx| {
                runtime.extracted(job, end, resume, discarded, cx)
            });
        })
        .detach();
    }

    fn extraction_question(
        &mut self,
        job: &Job,
        question: Question,
        send: async_channel::Sender<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        if let Question::InPlaceChanged(in_place) = question {
            if let Some(job) = self.jobs.iter_mut().find(|queued| queued.id == job.id) {
                job.in_place = in_place;
            }
            let stored = self.save_jobs(cx);
            let _ = send.try_send(stored.then(String::new));
            return;
        }
        if self
            .extraction
            .as_ref()
            .is_none_or(|run| run.cancel.is_cancelled())
        {
            let _ = send.try_send(None);
            return;
        }
        let prompt = match question {
            Question::Password { wrong } => {
                if let Some(job) = self.jobs.iter_mut().find(|queued| queued.id == job.id)
                    && !job.needs_password
                {
                    job.needs_password = true;
                    self.save_jobs(cx);
                }
                let detail = if wrong {
                    "That password did not work."
                } else {
                    ""
                };
                Prompt {
                    title: format!("Password for {}", job.name()),
                    detail: detail.into(),
                    submit: "Extract",
                    secret: true,
                }
            }
            Question::InPlace(plan) => Prompt {
                title: format!("Not enough space to keep {}", job.name()),
                detail: format!(
                    "Extract in place instead? The archive is removed as its files come out.\n\n{plan}"
                ),
                submit: "Extract in Place",
                secret: false,
            },
            Question::InPlaceChanged(_) => {
                unreachable!("state changes are acknowledged before prompting")
            }
        };
        self.close_question(None, cx);
        self.prompt(
            Work::Extraction,
            prompt,
            Box::new(move |response, _| {
                let _ = send.try_send(response);
            }),
            cx,
        );
    }

    fn extracted(
        &mut self,
        job: Job,
        end: ExtractionEnd,
        resume: Option<Job>,
        discarded: Vec<Job>,
        cx: &mut Context<Self>,
    ) {
        let paused = self
            .extraction
            .take()
            .is_some_and(|run| run.paused_for_switch);
        self.close_question(Some(Work::Extraction), cx);
        let id = job.id;
        let cancelled = matches!(end.result, Err(Error::Cancelled));
        if let Some(queued) = self.jobs.iter_mut().find(|queued| queued.id == id) {
            if let Some(size) = end.stopped_size {
                queued.stopped = Some(Fingerprint::now(size));
            } else if (paused || self.quitting) && cancelled && !end.in_place && resume.is_none() {
                let mut retry = Job::new(job.archive.clone(), false);
                retry.needs_password = queued.needs_password;
                *queued = retry;
            } else {
                self.jobs.retain(|queued| queued.id != id);
            }
        }
        self.jobs.retain(|queued| {
            !discarded.iter().any(|job| job.id == queued.id)
                && !(end.result.is_ok() && resume.as_ref().is_some_and(|job| job.id == queued.id))
        });
        self.save_jobs(cx);
        match end.result {
            Ok(Some(path)) => self.result(
                format!("Extracted {}", name(&path)),
                "checkmark.circle",
                Some(path),
                false,
                cx,
            ),
            Ok(None) => self.result(
                format!("{} is empty", job.name()),
                "archivebox",
                None,
                false,
                cx,
            ),
            Err(Error::Cancelled) => self.result(
                format!("Stopped extracting {}", job.name()),
                "xmark.circle",
                end.salvaged,
                false,
                cx,
            ),
            Err(error) => self.failure(error, end.salvaged, cx),
        }
        self.pump(cx);
    }

    fn cancel_all(&mut self, cx: &mut Context<Self>) {
        let active = self
            .extraction
            .is_some()
            .then(|| {
                self.jobs
                    .iter()
                    .find(|job| job.stopped.is_none())
                    .map(|job| job.id)
            })
            .flatten();
        self.jobs
            .retain(|job| job.stopped.is_some() || Some(job.id) == active);
        if let Some(run) = &mut self.extraction {
            run.paused_for_switch = false;
        }
        self.stop(Work::Extraction, cx);
        self.save_jobs(cx);
    }

    fn compress(&mut self, format: Format, cx: &mut Context<Self>) {
        if let Some(running) = &self.compression {
            if let Some(label) = &running.label {
                self.failure(format!("Wait for {label} to finish."), None, cx);
            }
            return;
        }
        let running = Running::new(None);
        let cancel = running.cancel.clone();
        self.compression = Some(running);
        let island = self.island.clone();
        cx.spawn(async move |this, cx| {
            island.hide(cx);
            let plan = cx
                .background_spawn(async move {
                    mac::finder_selection().and_then(|paths| CompressionPlan::new(format, paths))
                })
                .await;
            let result = match plan {
                Ok(plan) => {
                    let _ = this.update(cx, |runtime, cx| {
                        if let Some(running) = &mut runtime.compression
                            && !running.cancel.is_cancelled()
                        {
                            running.label = Some(plan.label());
                        }
                        runtime.refresh_pill(cx);
                    });
                    cx.background_spawn(async move { mac::tools().compress(&plan, &cancel) })
                        .await
                }
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |runtime, cx| runtime.compressed(result, cx));
        })
        .detach();
    }

    fn compressed(&mut self, result: Result<PathBuf, Error>, cx: &mut Context<Self>) {
        let running = self.compression.take();
        self.close_question(Some(Work::Compression), cx);
        match result {
            Ok(path) => self.result(
                format!("Compressed {}", name(&path)),
                "checkmark.circle",
                Some(path),
                false,
                cx,
            ),
            Err(Error::Cancelled) => {
                if let Some(label) = running.and_then(|run| run.label) {
                    self.result(
                        format!("Stopped compressing {label}"),
                        "xmark.circle",
                        None,
                        false,
                        cx,
                    );
                } else {
                    self.refresh_pill(cx);
                }
            }
            Err(error) => self.failure(error, None, cx),
        }
    }

    fn running(&self, work: Work) -> Option<&Running> {
        match work {
            Work::Extraction => self.extraction.as_ref(),
            Work::Compression => self.compression.as_ref(),
        }
    }

    fn stop(&mut self, work: Work, cx: &mut Context<Self>) {
        if let Some(running) = self.running(work) {
            running.cancel.cancel();
        }
        self.close_question(Some(work), cx);
    }

    fn stop_all_workers(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.take() {
            cx.spawn(async move |_, _| picker.cancel()).detach();
        }
        self.stop(Work::Extraction, cx);
        self.stop(Work::Compression, cx);
    }

    fn confirm_stop(&mut self, work: Work, cx: &mut Context<Self>) {
        let Some(running) = self.running(work) else {
            return;
        };
        if self.question.is_some() || running.cancel.is_cancelled() {
            return;
        }
        let Some(label) = running.label.as_deref() else {
            return;
        };
        let (verb, detail) = match work {
            Work::Extraction => (
                "extracting",
                "A kept archive stays as it was. One extracted in place keeps what is already out.",
            ),
            Work::Compression => (
                "compressing",
                "Nothing is kept. The selected files stay as they are.",
            ),
        };
        let prompt = Prompt {
            title: format!("Stop {verb} {label}?"),
            detail: detail.into(),
            submit: "Stop",
            secret: false,
        };
        // A late answer stops only the job it asked about, never the next one in the slot.
        let cancel = running.cancel.clone();
        self.prompt(
            work,
            prompt,
            Box::new(move |response, _| {
                if response.is_some() {
                    cancel.cancel();
                }
            }),
            cx,
        );
    }

    fn can_open_prompt(&self, work: Work, id: u64) -> bool {
        self.next_prompt == id
            && self
                .running(work)
                .is_some_and(|run| !run.cancel.is_cancelled())
    }

    fn prompt(&mut self, work: Work, prompt: Prompt, answer: PromptAnswer, cx: &mut Context<Self>) {
        self.next_prompt += 1;
        let id = self.next_prompt;
        let secret = prompt.secret;
        if secret && let Some(run) = &mut self.extraction {
            run.password_prompt = PasswordPrompt::Pending(id);
        }
        let island = self.island.clone();
        cx.spawn(async move |this, cx| {
            if secret
                && this
                    .read_with(cx, |runtime, _| runtime.can_open_prompt(work, id))
                    .unwrap_or(false)
            {
                island.hide(cx);
            }
            let _ = this.update(cx, |runtime, cx| {
                if !runtime.can_open_prompt(work, id) {
                    runtime.finish_password_prompt(id);
                    answer(None, cx);
                    return;
                }
                if secret {
                    clipboard::begin_secret_prompt();
                }
                let mut answer = Some(answer);
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(480.0), px(240.0)),
                        cx,
                    ))),
                    is_resizable: false,
                    is_minimizable: false,
                    ..Default::default()
                };
                let opened = gpui_kit::open_window(options, cx, |window, cx| {
                    window.set_window_title("Archives");
                    let answer = answer.take().expect("archive prompt created once");
                    cx.new(|cx| {
                        QuestionView::new(
                            prompt,
                            Box::new(move |value, cx| {
                                if secret {
                                    clipboard::end_secret_prompt(value.as_deref(), cx);
                                }
                                update(cx, |runtime, _| {
                                    runtime.finish_password_prompt(id);
                                    if runtime.question.as_ref().is_some_and(|item| item.id == id) {
                                        runtime.question = None;
                                    }
                                });
                                answer(value, cx);
                            }),
                            window,
                            cx,
                        )
                    })
                });
                match opened {
                    Ok((window, view)) => {
                        let _ = window.update(cx, |_, window, cx| {
                            let weak = view.downgrade();
                            window.on_window_should_close(cx, move |window, cx| {
                                let _ = weak.update(cx, |view, cx| view.cancel(window, cx));
                                false
                            });
                            view.update(cx, |view, cx| view.focus(window, cx));
                        });
                        runtime.question = Some(OpenQuestion {
                            id,
                            work,
                            window,
                            view,
                        });
                    }
                    Err(_) => {
                        if secret {
                            clipboard::end_secret_prompt(None, cx);
                            runtime.finish_password_prompt(id);
                        }
                        if let Some(answer) = answer {
                            answer(None, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    fn finish_password_prompt(&mut self, id: u64) {
        if let Some(run) = &mut self.extraction {
            run.finish_password_prompt(id);
        }
    }

    fn close_question(&mut self, work: Option<Work>, cx: &mut Context<Self>) {
        if self
            .question
            .as_ref()
            .is_some_and(|question| work.is_none_or(|work| work == question.work))
            && let Some(question) = self.question.take()
        {
            self.finish_password_prompt(question.id);
            cx.spawn(async move |_, cx| {
                let _ = question.window.update(cx, |_, window, cx| {
                    question.view.update(cx, |view, cx| view.cancel(window, cx));
                });
            })
            .detach();
        }
    }

    fn failure(
        &mut self,
        failure: impl std::fmt::Display,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.result(
            failure.to_string(),
            "exclamationmark.triangle",
            path,
            true,
            cx,
        );
    }

    fn result(
        &mut self,
        text: String,
        symbol: &'static str,
        path: Option<PathBuf>,
        failed: bool,
        cx: &mut Context<Self>,
    ) {
        let notice = Notice {
            text,
            symbol,
            running: false,
            failed,
        };
        self.result = Some(ResultNotice { notice, path });
        self.notice_turn += 1;
        let turn = self.notice_turn;
        self.refresh_pill(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |runtime, cx| {
                if runtime.notice_turn == turn {
                    runtime.result = None;
                    runtime.refresh_pill(cx);
                }
            });
        })
        .detach();
    }

    fn progress(&self) -> Option<(Work, &str)> {
        self.extraction
            .as_ref()
            .and_then(|run| run.label.as_deref())
            .map(|label| (Work::Extraction, label))
            .or_else(|| {
                self.compression
                    .as_ref()
                    .and_then(|run| run.label.as_deref())
                    .map(|label| (Work::Compression, label))
            })
    }

    fn refresh_pill(&self, cx: &mut Context<Self>) {
        let notice = self
            .result
            .as_ref()
            .map(|result| result.notice.clone())
            .or_else(|| {
                let (work, label) = self.progress()?;
                let (verb, symbol) = match work {
                    Work::Extraction => ("Extracting", "archivebox"),
                    Work::Compression => ("Compressing", "doc.zipper"),
                };
                Some(Notice {
                    text: format!("{verb} {label}"),
                    symbol,
                    running: true,
                    failed: false,
                })
            });
        let width = notice.as_ref().map_or(PILL_WIDTH, |notice| {
            let spinner = if notice.running { 28.0 } else { 0.0 };
            (50.0 + 7.0 * notice.text.chars().count() as f64 + spinner).clamp(PILL_WIDTH, 460.0)
        });
        let island = self.island.clone();
        island.pill_view.update(cx, |pill, cx| {
            pill.set_archive_notice(notice, click_pill, images(), cx)
        });
        if island.archive_pill_width.replace(width) != width {
            cx.spawn(async move |_, cx| island.place_now(cx)).detach();
        }
    }
}

fn click_pill(cx: &mut App) {
    update(cx, |runtime, cx| {
        if let Some(result) = &runtime.result {
            if let Some(path) = result.path.as_deref() {
                mac::reveal(path);
            }
            runtime.result = None;
            runtime.refresh_pill(cx);
        } else if let Some((work, _)) = runtime.progress() {
            runtime.confirm_stop(work, cx);
        }
    });
}

fn clear_staging(job: &Job) -> bool {
    match fs::remove_dir_all(job.staging()) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

impl Runtime {
    fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        match change {
            Change::Enabled(on) => {
                self.settings.enabled = on;
                if !on {
                    if let Some(extraction) = &mut self.extraction {
                        extraction.paused_for_switch = true;
                    }
                    // Switching off ends compression quietly: no running or stopped notice.
                    if let Some(compression) = &mut self.compression {
                        compression.label = None;
                    }
                    self.stop_all_workers(cx);
                    self.refresh_pill(cx);
                    self.finish_recording(cx);
                }
                self.sync_commands(cx);
                self.sync_shortcuts(cx);
                self.update_associations(cx);
                self.pump(cx);
            }
            Change::DefaultApp(on) => {
                self.settings.default_app = on;
                self.update_associations(cx);
            }
            Change::InPlace(on) => self.settings.in_place = on,
            Change::Alias(command, alias) => {
                self.settings.commands.entry(command).or_default().alias = alias;
                self.sync_commands(cx);
            }
            Change::Visible(command, visible) => {
                self.settings.commands.entry(command).or_default().visible = visible;
                self.sync_commands(cx);
            }
            Change::Record(command) => self.record(command, cx),
            Change::EndRecording => self.finish_recording(cx),
            Change::ClearHotkey(command) => {
                self.finish_recording(cx);
                self.settings.commands.entry(command).or_default().hotkey = None;
                self.sync_shortcuts(cx);
            }
        }
        self.save_settings();
        self.publish_settings(cx);
    }

    fn save_settings(&self) {
        write(PREFS, &self.settings.encode());
    }

    fn publish_settings(&self, cx: &mut Context<Self>) {
        cx.set_global(Snapshot {
            settings: self.settings.clone(),
            recording: self.recording,
            error: self.shortcut_error.clone(),
        });
    }

    fn update_associations(&mut self, cx: &mut Context<Self>) {
        let desired = self.settings.enabled && self.settings.default_app;
        if self.association.is_some() || self.settings.claimed == desired {
            return;
        }
        self.association = Some(desired);
        cx.spawn(async move |this, cx| {
            let success = cx
                .background_spawn(async move { mac::set_default_app(desired) })
                .await;
            let _ = this.update(cx, |runtime, cx| {
                runtime.association = None;
                if success {
                    runtime.settings.claimed = desired;
                    runtime.save_settings();
                } else {
                    // Left unrecorded, so the next launch or settings change tries again.
                    runtime.failure(
                        "macOS could not change the default app for all archive types.",
                        None,
                        cx,
                    );
                }
                let wanted = runtime.settings.enabled && runtime.settings.default_app;
                if success || wanted != desired {
                    runtime.update_associations(cx);
                }
            });
        })
        .detach();
    }

    fn sync_commands(&self, cx: &mut Context<Self>) {
        self.island.view.update(cx, |view, cx| {
            let palette = view.palette_mut();
            let enabled = self.settings.enabled;
            let entries = Command::ALL
                .into_iter()
                .filter(|&command| enabled && self.settings.binding(command).visible)
                .map(Command::entry);
            palette
                .index
                .replace_commands(|id| id.starts_with(ENTRY_PREFIX), entries);
            for command in Command::ALL {
                palette
                    .aliases
                    .set_alias(&self.settings.binding(command).alias, command.id());
            }
            cx.notify();
        });
    }

    fn sync_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts.clear();
        self.shortcut_error = None;
        let mut keycaps = Vec::new();
        if self.settings.enabled && self.recording.is_none() {
            let executor = cx.foreground_executor().clone();
            let app = cx.to_async();
            let runtime = cx.weak_entity();
            for command in Command::ALL {
                let Some(chord) = self.settings.binding(command).hotkey else {
                    continue;
                };
                let (executor, app, runtime) = (executor.clone(), app.clone(), runtime.clone());
                match ActionShortcut::register(chord, move || {
                    let (mut app, runtime) = (app.clone(), runtime.clone());
                    executor
                        .spawn(async move {
                            let _ =
                                runtime.update(&mut app, |runtime, cx| runtime.run(command, cx));
                        })
                        .detach();
                }) {
                    Ok(shortcut) => {
                        keycaps.push((command.id().to_owned(), chord.keycaps()));
                        self.shortcuts.push(shortcut);
                    }
                    Err(_) => {
                        self.shortcut_error = Some((
                            command,
                            "macOS did not take this shortcut. Record another one.".into(),
                        ))
                    }
                }
            }
        }
        self.island.view.update(cx, |view, cx| {
            view.palette_mut()
                .replace_hotkey_caps(|id| id.starts_with(ENTRY_PREFIX), keycaps);
            cx.notify();
        });
    }

    fn record(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.recording == Some(command) {
            self.finish_recording(cx);
            return;
        }
        self.finish_recording(cx);
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let runtime = cx.weak_entity();
        self.capture = KeyCapture::start(move |chord| {
            let (mut app, runtime) = (app.clone(), runtime.clone());
            executor
                .spawn(async move {
                    let _ = runtime
                        .update(&mut app, |runtime, cx| runtime.recorded(command, chord, cx));
                })
                .detach();
            true
        });
        if self.capture.is_some() {
            self.recording = Some(command);
            self.shortcut_error = None;
            self.shortcuts.clear();
            let _ = islandcast_mac::set_launcher_shortcut(None);
        } else {
            self.shortcut_error = Some((command, "Could not start the shortcut recorder.".into()));
        }
    }

    fn recorded(&mut self, command: Command, chord: Chord, cx: &mut Context<Self>) {
        if self.recording != Some(command) {
            return;
        }
        let binding = match chord::capture(chord) {
            Capture::Ignore => return,
            Capture::Cancel => {
                self.finish_recording(cx);
                return;
            }
            Capture::Clear => None,
            Capture::Bind(chord) => {
                let taken = self.island.shortcut.get() == Some(chord)
                    || Command::ALL.into_iter().any(|other| {
                        other != command && self.settings.binding(other).hotkey == Some(chord)
                    });
                if taken || ActionShortcut::register(chord, || {}).is_err() {
                    self.shortcut_error = Some((
                        command,
                        "macOS did not take this shortcut. Record another one.".into(),
                    ));
                    self.publish_settings(cx);
                    return;
                }
                Some(chord)
            }
        };
        self.settings.commands.entry(command).or_default().hotkey = binding;
        self.finish_recording(cx);
        self.save_settings();
    }

    fn finish_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.take().is_some() {
            self.capture = None;
            self.island.register_shortcut();
            self.sync_shortcuts(cx);
            self.publish_settings(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password_job() -> Job {
        let mut job = Job::new("locked.zip".into(), false);
        job.needs_password = true;
        job
    }

    fn enabled() -> Settings {
        Settings {
            enabled: true,
            ..Settings::default()
        }
    }

    #[test]
    fn disabling_archives_releases_launcher_during_password_question() {
        let mut settings = enabled();
        let mut extraction = Running::new(None);
        extraction.password_prompt = PasswordPrompt::Pending(1);
        let jobs = [password_job()];

        assert!(has_pending_password(&settings, Some(&extraction), &jobs));
        settings.enabled = false;
        assert!(!has_pending_password(&settings, Some(&extraction), &jobs));
    }

    #[test]
    fn cancelling_extraction_releases_launcher_before_the_question_closes() {
        let settings = enabled();
        let mut extraction = Running::new(None);
        extraction.password_prompt = PasswordPrompt::Pending(1);
        let jobs = [password_job()];

        assert!(has_pending_password(&settings, Some(&extraction), &jobs));
        extraction.cancel.cancel();
        assert!(!has_pending_password(&settings, Some(&extraction), &jobs));
    }

    #[test]
    fn journaled_password_job_loses_priority_when_the_worker_ends_without_prompting() {
        let settings = enabled();
        let extraction = Running::new(None);
        let mut stopped = password_job();
        stopped.stopped = Some(Fingerprint {
            size: 1,
            stopped_at: 0,
        });
        let jobs = [stopped, password_job()];

        assert!(has_pending_password(&settings, Some(&extraction), &jobs));
        assert!(!has_pending_password(&settings, None, &jobs));
        assert!(!has_pending_password(
            &settings,
            Some(&extraction),
            &jobs[..1]
        ));
    }

    #[test]
    fn answering_releases_launcher_until_the_next_password_question() {
        let settings = enabled();
        let mut extraction = Running::new(None);
        let jobs = [password_job()];
        extraction.password_prompt = PasswordPrompt::Pending(2);

        extraction.finish_password_prompt(1);
        assert!(has_pending_password(&settings, Some(&extraction), &jobs));
        extraction.finish_password_prompt(2);
        assert!(!has_pending_password(&settings, Some(&extraction), &jobs));
        extraction.password_prompt = PasswordPrompt::Pending(3);
        assert!(has_pending_password(&settings, Some(&extraction), &jobs));
    }
}
