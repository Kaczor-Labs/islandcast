//! Durable scheduling and Settings projections for downloads and Distill.

use std::collections::HashSet;
#[cfg(feature = "storage")]
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

use super::Cancellation;
#[cfg(feature = "storage")]
use super::commands::Builtin;
use super::commands::Settings;
#[cfg(feature = "storage")]
use super::{Notice, shorten};
#[cfg(feature = "storage")]
use super::{Store, StoreError};

static HTTP_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>"`]+"#).expect("HTTP link pattern is valid"));
#[cfg(feature = "storage")]
const RETAIN_SECONDS: i64 = 7 * 24 * 60 * 60;

/// Extracts explicit HTTP(S) links in copy order, deduplicating their exact spelling.
pub fn links(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    HTTP_LINK
        .find_iter(text)
        .filter_map(|m| {
            if text[..m.start()]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | ':' | '='))
            {
                return None;
            }
            let mut raw = m
                .as_str()
                .trim_end_matches(['.', ',', ';', '!', '?', '\'', '’']);
            for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
                while raw.ends_with(close) && raw.matches(close).count() > raw.matches(open).count()
                {
                    raw = raw.strip_suffix(close)?;
                }
            }
            http_url(raw)?;
            seen.insert(raw).then(|| raw.to_owned())
        })
        .collect()
}

pub(super) fn http_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let authority = raw.split_once("://")?.1.split(['/', '?', '#']).next()?;
    (matches!(url.scheme(), "http" | "https")
        && !authority.is_empty()
        && !authority.contains('@')
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

/// Separates the regular download queue from the serial Distill queue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueKind {
    Downloads,
    Distill,
}

impl QueueKind {
    #[cfg(feature = "storage")]
    fn key(self) -> &'static str {
        match self {
            Self::Downloads => "downloads",
            Self::Distill => "distill",
        }
    }

    #[cfg(feature = "storage")]
    fn accepts(self, kind: JobKind) -> bool {
        (self == Self::Distill) == (kind == JobKind::Distill)
    }
}

/// The operation to perform for a copied URL.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum JobKind {
    Video,
    Audio,
    Transcript,
    Webpage,
    Distill,
}

/// An opaque ID for a persisted job.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct JobId(u64);

/// Download progress, including the optional currently available interface mark.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Progress {
    pub fraction: Option<f64>,
    pub detail: Option<String>,
    pub bonded: bool,
}

impl Progress {
    /// Floors a known fraction for the compact progress display.
    pub fn percent(&self) -> Option<u8> {
        let fraction = self.fraction.filter(|fraction| fraction.is_finite())?;
        Some((fraction.clamp(0.0, 1.0) * 100.0).floor() as u8)
    }

    /// Chooses the actual total first, falling back to the estimated total.
    pub fn from_bytes(bytes: u64, total: Option<u64>, estimate: Option<u64>) -> Self {
        let fraction = total
            .filter(|n| *n > 0)
            .or(estimate.filter(|n| *n > 0))
            .map(|total| ((bytes as f64) / (total as f64)).min(1.0));
        Self {
            fraction,
            ..Self::default()
        }
    }
}

/// The state and associated data in a queue row.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum State {
    Held(Option<String>),
    Waiting,
    Running(Progress),
    Saved(PathBuf),
    Failed(String),
    Cancelled,
    Interrupted,
}

impl State {
    /// Reports whether a row can be retried or removed as a failure.
    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed(_) | Self::Cancelled | Self::Interrupted)
    }

    #[cfg(feature = "storage")]
    fn unfinished(&self) -> bool {
        matches!(self, Self::Held(_) | Self::Waiting | Self::Running(_))
    }
}

/// The persistent properties of one download.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    pub source: String,
    pub title: String,
    pub created: i64,
    pub completed: Option<i64>,
    pub state: State,
    #[serde(default)]
    pub options: Options,
}

impl Job {
    /// Returns the copied link for display in Settings without scheme or leading www.
    pub fn display_link(&self) -> &str {
        let link = self
            .source
            .split_once("://")
            .map_or(self.source.as_str(), |(_, rest)| rest);
        link.strip_prefix("www.").unwrap_or(link)
    }
}

/// Options captured from current Settings when a job begins.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Options {
    pub fast: bool,
    pub bonding: bool,
    pub timestamps: bool,
    pub markdown_folder: Option<PathBuf>,
}

impl Options {
    /// Captures the options relevant to a particular job.
    pub fn capture(kind: JobKind, settings: &Settings) -> Self {
        match kind {
            JobKind::Audio | JobKind::Video => Self {
                fast: settings.fast_downloads,
                bonding: settings.bonding,
                ..Self::default()
            },
            JobKind::Distill => Self {
                timestamps: settings.timestamps,
                markdown_folder: settings.markdown_folder.clone(),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

/// A scheduled job and the signal the platform worker must observe.
#[derive(Clone, Debug)]
pub struct Run {
    pub job: Job,
    pub cancellation: Cancellation,
    #[cfg(feature = "storage")]
    attempt: u64,
}

/// The result of a worker run, classified for the queue's hold policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved(PathBuf),
    Failed(String),
    Hold(String),
    Cancelled,
}

/// Clipboard input results for the command's notice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Enqueued {
    NoLinks,
    Duplicates,
    Added(usize),
    ReleasedTranscripts(usize),
}

/// A Distill Settings snapshot, including the failure IDs for bulk actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DistillList {
    pub rows: Vec<Job>,
    pub pending_count: usize,
    pub failures: Vec<JobId>,
    pub common_failure: Option<(String, usize)>,
    pub offer_dictation_settings: bool,
}

/// The notice to display while a batch still owns active work.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub title: String,
    pub count: Option<(usize, usize)>,
    pub progress: Progress,
}

#[cfg(feature = "storage")]
#[derive(Debug, Default, Deserialize, Serialize)]
struct Data {
    next_id: u64,
    jobs: Vec<Job>,
}

#[cfg(feature = "storage")]
/// A regular or Distill queue with one runtime owner and persisted rows.
#[derive(Debug)]
pub struct Queue {
    kind: QueueKind,
    active: BTreeMap<JobId, (u64, Cancellation)>,
    attempt: u64,
    batch: HashSet<JobId>,
    saved: Vec<PathBuf>,
    recovery_notice: Option<Notice>,
}

#[cfg(feature = "storage")]
impl Queue {
    /// Recovers interrupted rows and removes expired results using caller-supplied Unix seconds.
    pub fn open(store: &mut Store, kind: QueueKind, now: i64) -> Result<Self, StoreError> {
        let recovery_notice = match store.read::<Data>(kind.key()) {
            Err(error @ StoreError::Encoding(_)) => {
                store.preserve_bad(kind.key())?;
                Some(Notice {
                    text: error.to_string(),
                    failure: true,
                })
            }
            result => {
                result?;
                None
            }
        };
        store.update::<Data, _>(kind.key(), |data| {
            for job in &mut data.jobs {
                if matches!(job.state, State::Running(_)) {
                    job.state = State::Interrupted;
                    job.completed = Some(now);
                }
            }
            prune(data, now);
            Ok(())
        })?;
        Ok(Self {
            kind,
            active: BTreeMap::new(),
            attempt: 0,
            batch: HashSet::new(),
            saved: Vec::new(),
            recovery_notice,
        })
    }

    /// Takes the one-time message for a corrupt queue recovered at open.
    pub fn take_recovery_notice(&mut self) -> Option<Notice> {
        self.recovery_notice.take()
    }

    /// Lists saved queue records in arrival order.
    pub fn list(&self, store: &Store) -> Result<Vec<Job>, StoreError> {
        Ok(store
            .read::<Data>(self.kind.key())?
            .unwrap_or_default()
            .jobs)
    }

    /// Applies a download command and returns its immediate result for the launcher.
    pub fn dispatch(
        &mut self,
        store: &mut Store,
        command: Builtin,
        settings: &Settings,
        clipboard: impl FnOnce() -> Option<String>,
        now: i64,
    ) -> Result<Option<Notice>, StoreError> {
        let (kind, queue) = match command {
            Builtin::Video => (Some(JobKind::Video), QueueKind::Downloads),
            Builtin::Audio => (Some(JobKind::Audio), QueueKind::Downloads),
            Builtin::Transcript => (Some(JobKind::Transcript), QueueKind::Downloads),
            Builtin::Webpage => (Some(JobKind::Webpage), QueueKind::Downloads),
            Builtin::AddToDistill => (Some(JobKind::Distill), QueueKind::Distill),
            Builtin::RunDistill => (None, QueueKind::Distill),
            _ => return Ok(None),
        };
        if self.kind != queue {
            return Ok(None);
        }
        if !command.enabled(settings) {
            return Ok(Some(Notice {
                text: format!("{} is off", command.metadata().0),
                failure: true,
            }));
        }
        let Some(kind) = kind else {
            let count = self.release_distill(store)?;
            return Ok((count == 0).then(|| Notice {
                text: "No Links Waiting for Distill".into(),
                failure: true,
            }));
        };
        if kind == JobKind::Transcript
            && self
                .list(store)?
                .iter()
                .any(|job| job.kind == JobKind::Transcript && matches!(job.state, State::Held(_)))
        {
            self.enqueue(store, kind, "", now)?;
            return Ok(None);
        }
        let result = self.enqueue(store, kind, &clipboard().unwrap_or_default(), now)?;
        let text = match result {
            Enqueued::NoLinks => "No Web Links in Clipboard".into(),
            // The notice counts every held link, not only the new ones
            // (Tinycast/Features/Notchcast/Downloads/Service/DownloadsModule.swift:134).
            Enqueued::Added(_) if kind == JobKind::Distill => {
                let held = self
                    .list(store)?
                    .iter()
                    .filter(|job| matches!(job.state, State::Held(_)))
                    .count();
                format!("Waiting for Distill: {held}")
            }
            Enqueued::Duplicates if kind == JobKind::Distill => "Already in Distill".into(),
            _ => return Ok(None),
        };
        Ok(Some(Notice {
            text,
            failure: matches!(result, Enqueued::NoLinks),
        }))
    }

    /// Adds clipboard links, or releases held transcripts before inspecting the clipboard.
    pub fn enqueue(
        &mut self,
        store: &mut Store,
        kind: JobKind,
        clipboard: &str,
        now: i64,
    ) -> Result<Enqueued, StoreError> {
        if !self.kind.accepts(kind) {
            return Ok(Enqueued::NoLinks);
        }
        store.update::<Data, _>(self.kind.key(), |data| {
            prune(data, now);
            if kind == JobKind::Transcript {
                let count = release(data, |job| job.kind == JobKind::Transcript);
                if count > 0 {
                    return Ok(Enqueued::ReleasedTranscripts(count));
                }
            }
            let sources = links(clipboard);
            if sources.is_empty() {
                return Ok(Enqueued::NoLinks);
            }
            let mut count = 0;
            for source in sources {
                if data
                    .jobs
                    .iter()
                    .any(|job| job.kind == kind && job.source == source && job.state.unfinished())
                {
                    continue;
                }
                data.next_id = data.next_id.checked_add(1).ok_or(StoreError::IdExhausted)?;
                data.jobs.push(Job {
                    id: JobId(data.next_id),
                    kind,
                    title: source.clone(),
                    source,
                    created: now,
                    completed: None,
                    options: Options::default(),
                    state: if kind == JobKind::Distill {
                        State::Held(None)
                    } else {
                        State::Waiting
                    },
                });
                count += 1;
            }
            Ok(if count == 0 {
                Enqueued::Duplicates
            } else {
                Enqueued::Added(count)
            })
        })
    }

    /// Releases the held Distill links for serial dispatch.
    pub fn release_distill(&self, store: &mut Store) -> Result<usize, StoreError> {
        if self.kind != QueueKind::Distill {
            return Ok(0);
        }
        store.update(self.kind.key(), |data| Ok(release(data, |_| true)))
    }

    /// Reserves each eligible job in arrival order, allowing only one running transcript.
    pub fn start(
        &mut self,
        store: &mut Store,
        settings: &Settings,
    ) -> Result<Vec<Run>, StoreError> {
        let enabled = match self.kind {
            QueueKind::Downloads => settings.downloads,
            QueueKind::Distill => settings.distill,
        };
        if !enabled {
            return Ok(Vec::new());
        }
        let maximum = if self.kind == QueueKind::Downloads {
            3
        } else {
            1
        };
        let mut attempt = self.attempt;
        let (jobs, runs) = store.update::<Data, _>(self.kind.key(), |data| {
            let mut free = maximum - self.active.len().min(maximum);
            let mut transcript = data.jobs.iter().any(|job| {
                job.kind == JobKind::Transcript && matches!(job.state, State::Running(_))
            });
            let work = data
                .jobs
                .iter()
                .filter(|job| matches!(job.state, State::Waiting | State::Running(_)))
                .map(|job| job.id)
                .collect::<Vec<_>>();
            let mut runs = Vec::new();
            for job in &mut data.jobs {
                if free == 0 {
                    break;
                }
                if !matches!(job.state, State::Waiting)
                    || (job.kind == JobKind::Transcript && transcript)
                {
                    continue;
                }
                transcript |= job.kind == JobKind::Transcript;
                free -= 1;
                attempt = attempt.checked_add(1).ok_or(StoreError::IdExhausted)?;
                job.state = State::Running(Progress::default());
                job.options = Options::capture(job.kind, settings);
                runs.push(Run {
                    job: job.clone(),
                    cancellation: Cancellation::default(),
                    attempt,
                });
            }
            Ok((work, runs))
        })?;
        self.attempt = attempt;
        self.batch.extend(jobs);
        for run in &runs {
            self.active
                .insert(run.job.id, (run.attempt, run.cancellation.clone()));
        }
        Ok(runs)
    }

    /// Records a worker's latest progress if its attempt is still current.
    pub fn progress(
        &self,
        store: &mut Store,
        run: &Run,
        progress: Progress,
    ) -> Result<(), StoreError> {
        if self.current(run) {
            store.update::<Data, _>(self.kind.key(), |data| {
                if let Some(job) = data.jobs.iter_mut().find(|job| job.id == run.job.id) {
                    job.state = State::Running(progress);
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Records an outcome, holds matching waiting jobs when needed and returns new notices, each
    /// with the file a click reveals: the saved file of a one-file summary, nothing otherwise.
    pub fn complete(
        &mut self,
        store: &mut Store,
        run: &Run,
        outcome: Outcome,
        now: i64,
    ) -> Result<Vec<(Notice, Option<PathBuf>)>, StoreError> {
        if !self.current(run) {
            return Ok(Vec::new());
        }
        let pending = store.update::<Data, _>(self.kind.key(), |data| {
            for job in &mut data.jobs {
                if job.id == run.job.id {
                    job.completed = (!matches!(outcome, Outcome::Hold(_))).then_some(now);
                    job.state = match &outcome {
                        Outcome::Saved(path) => State::Saved(path.clone()),
                        Outcome::Failed(error) => State::Failed(error.clone()),
                        Outcome::Hold(reason) => State::Held(Some(reason.clone())),
                        Outcome::Cancelled => State::Cancelled,
                    };
                } else if let Outcome::Hold(reason) = &outcome
                    && job.kind == run.job.kind
                    && matches!(job.state, State::Waiting)
                {
                    job.state = State::Held(Some(reason.clone()));
                }
            }
            prune(data, now);
            Ok(has_pending(data))
        })?;
        self.active.remove(&run.job.id);
        let mut notices = Vec::new();
        match outcome {
            Outcome::Saved(path) => self.saved.push(path),
            Outcome::Failed(error) | Outcome::Hold(error) => notices.push((
                Notice {
                    text: format!("{} · {error}", shorten(&run.job.title, 40)),
                    failure: true,
                },
                None,
            )),
            Outcome::Cancelled => notices.push((
                Notice {
                    text: "Cancelled".into(),
                    failure: false,
                },
                None,
            )),
        }
        if !pending {
            if let Some(path) = self.saved.first() {
                let (text, reveal) = if self.saved.len() == 1 {
                    let filename = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    (
                        format!("Saved {}", shorten(&filename, 40)),
                        Some(path.clone()),
                    )
                } else {
                    (format!("Saved {} items", self.saved.len()), None)
                };
                notices.push((
                    Notice {
                        text,
                        failure: false,
                    },
                    reveal,
                ));
            }
            self.batch.clear();
            self.saved.clear();
        }
        Ok(notices)
    }

    /// Interrupts running jobs and signals their workers while preserving waiting and held work.
    pub fn stop(&mut self, store: &mut Store, now: i64) -> Result<Option<Notice>, StoreError> {
        let stopped = store.update::<Data, _>(self.kind.key(), |data| {
            let mut stopped = has_pending(data);
            for job in &mut data.jobs {
                if matches!(job.state, State::Running(_)) {
                    job.state = State::Interrupted;
                    job.completed = Some(now);
                    stopped = true;
                }
            }
            Ok(stopped)
        });
        self.cancel_workers();
        Ok(stopped?.then(|| Notice {
            text: "Stopped".into(),
            failure: false,
        }))
    }

    /// Returns the oldest running job's activity and the batch count.
    pub fn activity(&self, store: &Store) -> Result<Option<Activity>, StoreError> {
        let jobs = self.list(store)?;
        let running = jobs.iter().find_map(|job| match &job.state {
            State::Running(progress) => Some((job.title.clone(), progress.clone())),
            _ => None,
        });
        let pending = jobs
            .iter()
            .filter(|job| matches!(job.state, State::Waiting | State::Running(_)))
            .count();
        if pending == 0 {
            return Ok(None);
        }
        let (title, progress) =
            running.unwrap_or_else(|| ("Downloading".into(), Progress::default()));
        let total = self.batch.len().max(pending);
        Ok(Some(Activity {
            title,
            progress,
            count: (total > 1).then_some((total + 1 - pending, total)),
        }))
    }

    /// Lists Distill rows and the exact failure IDs eligible for bulk actions.
    pub fn distill_list(&self, store: &Store) -> Result<DistillList, StoreError> {
        if self.kind != QueueKind::Distill {
            return Ok(DistillList::default());
        }
        let mut rows = self.list(store)?;
        let saved: HashMap<_, _> = rows
            .iter()
            .filter(|job| matches!(job.state, State::Saved(_)))
            .map(|job| (job.source.clone(), (job.completed, job.id)))
            .collect();
        // Only real failures fold under a later save and count for the bulk controls; cancelled
        // and interrupted rows stay (Tinycast/Features/Notchcast/Downloads/Model/
        // DistillQueueList.swift:32 and :63).
        let failure = |job: &Job| matches!(job.state, State::Failed(_));
        rows.retain(|job| {
            !failure(job)
                || !saved
                    .get(&job.source)
                    .is_some_and(|when| *when > (job.completed, job.id))
        });
        let failures = rows
            .iter()
            .filter(|job| failure(job))
            .map(|job| job.id)
            .collect();
        rows.sort_by_key(|job| {
            let bucket = if job.state.unfinished() {
                0
            } else if job.state.failed() {
                1
            } else {
                2
            };
            let newest = if bucket == 0 {
                (None, std::cmp::Reverse(JobId(0)))
            } else {
                (
                    job.completed.map(std::cmp::Reverse),
                    std::cmp::Reverse(job.id),
                )
            };
            (bucket, newest)
        });
        let mut errors = BTreeMap::<String, usize>::new();
        let mut model = false;
        for job in &rows {
            match &job.state {
                State::Failed(error) => *errors.entry(error.clone()).or_default() += 1,
                State::Held(Some(reason)) => model |= model_related(reason),
                _ => {}
            }
        }
        let common_failure = errors
            .into_iter()
            .filter(|(_, count)| *count >= 2)
            .max_by_key(|(_, count)| *count);
        model |= common_failure
            .as_ref()
            .is_some_and(|(reason, _)| model_related(reason));
        Ok(DistillList {
            pending_count: rows.iter().filter(|job| job.state.unfinished()).count(),
            rows,
            failures,
            common_failure,
            offer_dictation_settings: model,
        })
    }

    /// Retries eligible rows in arrival order at the tail and discards duplicate pending links.
    pub fn retry(&self, store: &mut Store, ids: &[JobId], now: i64) -> Result<usize, StoreError> {
        store.update::<Data, _>(self.kind.key(), |data| {
            let mut retry = Vec::new();
            data.jobs.retain(|job| {
                let selected = ids.contains(&job.id)
                    && (job.state.failed() || matches!(job.state, State::Held(Some(_))));
                if selected {
                    retry.push(job.clone());
                }
                !selected
            });
            let mut count = 0;
            for mut job in retry {
                if data.jobs.iter().any(|row| {
                    row.source == job.source && row.kind == job.kind && row.state.unfinished()
                }) {
                    continue;
                }
                job.state = State::Waiting;
                job.created = now;
                job.completed = None;
                data.jobs.push(job);
                count += 1;
            }
            Ok(count)
        })
    }

    /// Removes a Distill row, cancelling the worker if the row is running.
    pub fn remove(&mut self, store: &mut Store, id: JobId) -> Result<(), StoreError> {
        if self.kind == QueueKind::Distill {
            store.update::<Data, _>(self.kind.key(), |data| {
                data.jobs.retain(|job| job.id != id);
                Ok(())
            })?;
            if let Some((_, cancellation)) = self.active.remove(&id) {
                cancellation.cancel();
            }
            self.batch.remove(&id);
        }
        Ok(())
    }

    /// Removes only the displayed IDs that still represent failures.
    pub fn remove_failed(&self, store: &mut Store, ids: &[JobId]) -> Result<(), StoreError> {
        if self.kind == QueueKind::Distill {
            store.update::<Data, _>(self.kind.key(), |data| {
                data.jobs.retain(|job| {
                    !(matches!(job.state, State::Failed(_)) && ids.contains(&job.id))
                });
                Ok(())
            })?;
        }
        Ok(())
    }

    fn cancel_workers(&mut self) {
        for (_, cancellation) in std::mem::take(&mut self.active).into_values() {
            cancellation.cancel();
        }
        self.batch.clear();
        self.saved.clear();
    }

    fn current(&self, run: &Run) -> bool {
        self.active
            .get(&run.job.id)
            .is_some_and(|(attempt, _)| *attempt == run.attempt)
    }
}

#[cfg(feature = "storage")]
impl Drop for Queue {
    fn drop(&mut self) {
        self.cancel_workers();
    }
}

#[cfg(feature = "storage")]
fn has_pending(data: &Data) -> bool {
    data.jobs
        .iter()
        .any(|job| matches!(job.state, State::Waiting | State::Running(_)))
}

#[cfg(feature = "storage")]
fn prune(data: &mut Data, now: i64) {
    data.jobs.retain(|job| {
        job.completed
            .is_none_or(|done| now.saturating_sub(done) < RETAIN_SECONDS)
    });
}

#[cfg(feature = "storage")]
fn release(data: &mut Data, matches: impl Fn(&Job) -> bool) -> usize {
    let mut count = 0;
    for job in &mut data.jobs {
        if matches!(job.state, State::Held(_)) && matches(job) {
            job.state = State::Waiting;
            count += 1;
        }
    }
    count
}

#[cfg(feature = "storage")]
fn model_related(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    reason.contains("dictation")
        || reason.contains("speech model")
        || reason.contains("parakeet ultra")
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn link_detector_keeps_order_and_exact_case_without_credentials() {
        let input = "https://example.com/a. (HTTPS://Example.com/e) https://example.com/a http://user:pass@example.com/ ftp://example.com/z bare.example.net http:///missing";
        assert_eq!(
            links(input),
            ["https://example.com/a", "HTTPS://Example.com/e"]
        );
        assert!(links("custom:https://example.com/a").is_empty());
    }

    #[test]
    fn a_regular_retry_keeps_a_distinct_kind_at_the_same_url() {
        let mut store = Store::memory();
        let mut queue = Queue::open(&mut store, QueueKind::Downloads, 1).unwrap();
        let settings = Settings {
            downloads: true,
            ..Settings::default()
        };
        for kind in [JobKind::Video, JobKind::Audio] {
            queue
                .enqueue(&mut store, kind, "https://example.com/media", 1)
                .unwrap();
        }
        let runs = queue.start(&mut store, &settings).unwrap();
        queue
            .complete(
                &mut store,
                &runs[0],
                Outcome::Failed("Example failure".into()),
                2,
            )
            .unwrap();
        assert_eq!(queue.retry(&mut store, &[runs[0].job.id], 3).unwrap(), 1);
        let restarted = queue.start(&mut store, &settings).unwrap();
        assert_eq!(restarted[0].job.id, runs[0].job.id);
        assert_eq!(restarted[0].job.kind, JobKind::Video);
        assert!(
            queue
                .complete(&mut store, &runs[0], Outcome::Cancelled, 4)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_batch_summary_reveals_only_its_own_single_saved_file() {
        let settings = Settings {
            downloads: true,
            ..Settings::default()
        };
        for (outcomes, expected) in [
            (
                [
                    Outcome::Saved("a.mp4".into()),
                    Outcome::Failed("gone".into()),
                ],
                vec![("Example · gone", None), ("Saved a.mp4", Some("a.mp4"))],
            ),
            (
                [
                    Outcome::Saved("a.mp4".into()),
                    Outcome::Saved("b.mp4".into()),
                ],
                vec![("Saved 2 items", None)],
            ),
        ] {
            let mut store = Store::memory();
            let mut queue = Queue::open(&mut store, QueueKind::Downloads, 1).unwrap();
            queue
                .enqueue(&mut store, JobKind::Video, "https://a.com https://b.com", 1)
                .unwrap();
            let runs = queue.start(&mut store, &settings).unwrap();
            let mut notices = Vec::new();
            for (run, outcome) in runs.iter().zip(outcomes) {
                let mut run = run.clone();
                run.job.title = "Example".into();
                notices.extend(queue.complete(&mut store, &run, outcome, 2).unwrap());
            }
            let shown: Vec<_> = notices
                .iter()
                .map(|(notice, reveal)| {
                    (
                        notice.text.as_str(),
                        reveal.as_deref().and_then(Path::to_str),
                    )
                })
                .collect();
            assert_eq!(shown, expected);
        }
    }

    #[test]
    fn owns_three_regular_slots_and_only_one_transcript_slot() {
        let mut store = Store::memory();
        let mut queue = Queue::open(&mut store, QueueKind::Downloads, 1).unwrap();
        let settings = Settings {
            downloads: true,
            ..Settings::default()
        };
        queue
            .enqueue(
                &mut store,
                JobKind::Transcript,
                "https://a.com https://b.com",
                1,
            )
            .unwrap();
        queue
            .enqueue(&mut store, JobKind::Video, "https://a.com https://c.com", 1)
            .unwrap();
        assert_eq!(
            queue
                .enqueue(&mut store, JobKind::Video, "https://c.com", 1)
                .unwrap(),
            Enqueued::Duplicates
        );
        let runs = queue.start(&mut store, &settings).unwrap();
        assert_eq!(
            runs.iter().map(|run| run.job.kind).collect::<Vec<_>>(),
            [JobKind::Transcript, JobKind::Video, JobKind::Video]
        );
        assert!(queue.start(&mut store, &settings).unwrap().is_empty());
        queue
            .complete(
                &mut store,
                &runs[0],
                super::super::media::Error::Model.outcome(JobKind::Transcript),
                2,
            )
            .unwrap();
        assert!(queue.start(&mut store, &settings).unwrap().is_empty());
        queue
            .dispatch(
                &mut store,
                Builtin::Transcript,
                &settings,
                || panic!("held items use no clipboard"),
                3,
            )
            .unwrap();
        let first = queue.start(&mut store, &settings).unwrap();
        assert_eq!(first[0].job.source, "https://a.com");
        queue.stop(&mut store, 4).unwrap();
        assert!(first[0].cancellation.is_cancelled());
        assert!(
            queue
                .complete(
                    &mut store,
                    &first[0],
                    Outcome::Saved(PathBuf::from("late.txt")),
                    5
                )
                .unwrap()
                .is_empty()
        );
        drop(queue);
        let mut new = Queue::open(&mut store, QueueKind::Downloads, 6).unwrap();
        let next = new.start(&mut store, &settings).unwrap();
        assert_eq!(next[0].job.source, "https://b.com");
        assert_eq!(new.list(&store).unwrap()[0].state, State::Interrupted);
    }

    #[test]
    fn adding_to_distill_counts_every_held_link() {
        let mut store = Store::memory();
        let mut queue = Queue::open(&mut store, QueueKind::Distill, 1).unwrap();
        let settings = Settings::default();
        let mut add = |links: &str| {
            queue
                .dispatch(
                    &mut store,
                    Builtin::AddToDistill,
                    &settings,
                    || Some(links.into()),
                    1,
                )
                .unwrap()
                .map(|notice| notice.text)
        };
        assert_eq!(
            add("https://a.com https://b.com https://c.com").as_deref(),
            Some("Waiting for Distill: 3")
        );
        assert_eq!(
            add("https://d.com").as_deref(),
            Some("Waiting for Distill: 4")
        );
        queue.release_distill(&mut store).unwrap();
        let empty = queue
            .dispatch(&mut store, Builtin::RunDistill, &settings, || None, 2)
            .unwrap()
            .expect("an empty run says so");
        assert_eq!(empty.text, "No Links Waiting for Distill");
        assert!(empty.failure);
    }

    #[test]
    fn distill_keeps_cancelled_rows_out_of_the_failure_controls() {
        let mut store = Store::memory();
        let mut queue = Queue::open(&mut store, QueueKind::Distill, 1).unwrap();
        let settings = Settings::default();
        let mut finish = |queue: &mut Queue, store: &mut Store, link: &str, outcome, now| {
            queue.enqueue(store, JobKind::Distill, link, now).unwrap();
            queue.release_distill(store).unwrap();
            let runs = queue.start(store, &settings).unwrap();
            queue.complete(store, &runs[0], outcome, now).unwrap();
            runs[0].job.id
        };
        let cancelled = finish(
            &mut queue,
            &mut store,
            "https://a.com",
            Outcome::Cancelled,
            2,
        );
        let failed = finish(
            &mut queue,
            &mut store,
            "https://b.com",
            Outcome::Failed("gone".into()),
            3,
        );
        finish(
            &mut queue,
            &mut store,
            "https://a.com",
            Outcome::Saved("a.md".into()),
            4,
        );
        let list = queue.distill_list(&store).unwrap();
        assert_eq!(list.failures, [failed]);
        assert!(list.rows.iter().any(|job| job.id == cancelled));
        queue
            .remove_failed(&mut store, &[cancelled, failed])
            .unwrap();
        let left: Vec<_> = queue
            .list(&store)
            .unwrap()
            .iter()
            .map(|job| job.id)
            .collect();
        assert!(left.contains(&cancelled) && !left.contains(&failed));
    }

    #[test]
    fn distill_projects_failures_and_retries_only_rows_still_failed() {
        let mut store = Store::memory();
        let mut queue = Queue::open(&mut store, QueueKind::Distill, 1).unwrap();
        let settings = Settings::default();
        queue
            .enqueue(
                &mut store,
                JobKind::Distill,
                "https://a.com https://b.com",
                1,
            )
            .unwrap();
        assert!(queue.start(&mut store, &settings).unwrap().is_empty());
        queue.release_distill(&mut store).unwrap();
        for now in [2, 3] {
            let runs = queue.start(&mut store, &settings).unwrap();
            assert_eq!(runs.len(), 1);
            queue
                .complete(
                    &mut store,
                    &runs[0],
                    Outcome::Failed("speech model failed".into()),
                    now,
                )
                .unwrap();
        }
        let failed = queue.distill_list(&store).unwrap();
        assert_eq!(
            failed.common_failure,
            Some(("speech model failed".into(), 2))
        );
        assert!(failed.offer_dictation_settings);
        queue.retry(&mut store, &failed.failures[..1], 4).unwrap();
        queue.remove_failed(&mut store, &failed.failures).unwrap();
        let runs = queue.start(&mut store, &settings).unwrap();
        assert_eq!(runs[0].job.source, "https://a.com");
        let notices = queue
            .complete(
                &mut store,
                &runs[0],
                Outcome::Saved(Path::new("clip.txt").into()),
                5,
            )
            .unwrap();
        assert_eq!(notices[0].0.text, "Saved clip.txt");
        assert_eq!(notices[0].1.as_deref(), Some(Path::new("clip.txt")));
        assert_eq!(queue.distill_list(&store).unwrap().rows.len(), 1);
        drop(queue);
        let recovered = Queue::open(&mut store, QueueKind::Distill, 5 + RETAIN_SECONDS).unwrap();
        assert!(recovered.list(&store).unwrap().is_empty());
    }

    #[test]
    fn a_corrupt_payload_is_saved_and_announced_once() {
        let mut store = Store::memory();
        store.write("downloads", &"invalid").unwrap();
        let mut queue = Queue::open(&mut store, QueueKind::Downloads, 0).unwrap();
        assert!(queue.list(&store).unwrap().is_empty());
        assert!(queue.take_recovery_notice().unwrap().failure);
        assert!(queue.take_recovery_notice().is_none());
        assert_eq!(
            store.read::<String>("downloads.bad").unwrap().as_deref(),
            Some("invalid")
        );
        drop(queue);
        store.write("downloads", &"invalid again").unwrap();
        Queue::open(&mut store, QueueKind::Downloads, 0).unwrap();
        for (name, payload) in [
            ("downloads.bad", "invalid again"),
            ("downloads.bad.1", "invalid"),
        ] {
            assert_eq!(
                store.read::<String>(name).unwrap().as_deref(),
                Some(payload)
            );
        }
    }
}
