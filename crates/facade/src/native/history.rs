use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use core_rules::clipboard::{
    Board, BoardError, BoardItem, BoardWrite, CaptureEnvironment, Content, EntryId, FileKind,
    Flavor, Format, History, HistoryAction, HistoryDelivery, HistoryEffect, HistoryTarget, OcrJob,
    OcrQueue, OcrResult, OcrSource, PasteAction, TypeFilter, WriteOrigin,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(super) struct Input {
    now: i64,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Baseline {
        version_at_end: i64,
    },
    Capture {
        board: HostBoard,
    },
    Search {
        query: String,
        #[serde(default)]
        files: bool,
    },
    Reuse {
        id: EntryId,
        board: HostBoard,
        target: Option<i32>,
        action: Option<Action>,
    },
    Settings {
        enabled: Option<bool>,
        indexed: Option<bool>,
        clean_links: Option<bool>,
    },
    SecretBegin,
    SecretEnd {
        version_at_end: i64,
        secret: Option<String>,
    },
    Checkpoint,
    OcrNext {
        idle_ms: u64,
    },
    OcrFinish {
        ticket: u64,
        text: Option<String>,
        failed: bool,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Paste,
    Copy,
    Plain,
    KeepOpen,
    Reveal,
    Open,
    CopyPath,
}

#[derive(Default)]
pub(super) struct Session {
    store: Option<History>,
    ocr: OcrQueue,
    job: Option<(u64, OcrJob)>,
    ticket: u64,
    paused: bool,
}

impl Session {
    pub(super) fn recent_text(&self) -> Vec<String> {
        self.store
            .as_ref()
            .and_then(|store| store.recent_text_for_expansion().ok())
            .unwrap_or_default()
    }

    pub(super) fn update(&mut self, input: Input, data: &Path) -> Value {
        self.apply(input, data)
            .unwrap_or_else(|error| json!({"error": error.to_string()}))
    }

    fn apply(
        &mut self,
        input: Input,
        data: &Path,
    ) -> Result<Value, core_rules::clipboard::HistoryError> {
        let now = input.now;
        let history = match &mut self.store {
            Some(history) => history,
            slot => slot.insert(History::open(&core_rules::clipboard::folder(data), now)?),
        };
        let environment = CaptureEnvironment {
            volatile_roots: vec![
                std::env::temp_dir(),
                PathBuf::from("/tmp"),
                PathBuf::from("/private/tmp"),
            ],
            containers: data
                .parent()
                .and_then(Path::parent)
                .map(|library| library.join("Containers")),
        };
        Ok(match input.event {
            Event::Baseline { version_at_end } => {
                if !self.paused {
                    history.capture().start(&HostBoard::at(version_at_end));
                }
                Value::Null
            }
            Event::Capture { mut board } => {
                if let Some(mut image) = history.poll(&mut board, &environment, now)? {
                    let png = std::mem::take(&mut image.bytes);
                    history.finish_image(image, png, now)?;
                }
                json!({"write": board.output, "ocr_at": self.ocr.next_deadline(history, now)})
            }
            Event::Search { query, files } => {
                let found = history.search(
                    &query,
                    if files {
                        TypeFilter::File
                    } else {
                        TypeFilter::All
                    },
                )?;
                let rows: Vec<_> = found.entries.iter().take(500).map(|entry| {
                    let category = match entry.content { Content::Text(_) => "text", Content::File(_) => "file", Content::Image(_) => "image" };
                    json!({"id": entry.id, "title": entry.excerpt(), "subtitle": entry.source, "category": category})
                }).collect();
                json!({"rows": rows})
            }
            Event::Reuse {
                id,
                mut board,
                target,
                action,
            } => {
                let action = match action {
                    None => HistoryAction::Reuse(history.settings().default_action),
                    Some(Action::Paste) => HistoryAction::Reuse(PasteAction::Paste),
                    Some(Action::Copy) => HistoryAction::Reuse(PasteAction::Copy),
                    Some(Action::Plain) => HistoryAction::Reuse(PasteAction::PlainText),
                    Some(Action::KeepOpen) => HistoryAction::PasteKeepingOpen,
                    Some(Action::Reveal) => HistoryAction::Reveal,
                    Some(Action::Open) => HistoryAction::Open,
                    Some(Action::CopyPath) => HistoryAction::CopyPath,
                };
                let target = target.map_or(HistoryTarget::Session, HistoryTarget::App);
                let effect = history.run(id, action, target, (&mut board, &environment), now)?;
                match effect {
                    HistoryEffect::Close => json!({"write": board.output, "close": true}),
                    HistoryEffect::KeepOpen => json!({"write": board.output}),
                    HistoryEffect::Paste(delivery) => {
                        let (close, delay) = match delivery {
                            HistoryDelivery::ActivateAndPaste { delay, .. } => (true, delay),
                            HistoryDelivery::PasteWithoutActivation { delay, .. } => (false, delay),
                        };
                        json!({"write": board.output, "close": close, "delay_ms": delay.as_millis()})
                    }
                    HistoryEffect::Open(path) => json!({"open": path, "close": true}),
                    HistoryEffect::Reveal(path) => json!({"reveal": path, "close": true}),
                    HistoryEffect::MissingFile => json!({"error": "The original file is missing."}),
                    HistoryEffect::MissingImage => {
                        json!({"error": "The clipboard image is missing."})
                    }
                    _ => json!({"error": "Clipboard item is unavailable."}),
                }
            }
            Event::Settings {
                enabled,
                indexed,
                clean_links,
            } => {
                let mut settings = history.settings().clone();
                if let Some(enabled) = enabled {
                    settings.history_enabled = enabled;
                }
                if let Some(indexed) = indexed {
                    settings.index_text = indexed;
                }
                if let Some(clean_links) = clean_links {
                    let feature = core_rules::clipboard::Switch::CleanCopiedLinks;
                    if clean_links {
                        settings.switches.insert(feature);
                    } else {
                        settings.switches.remove(&feature);
                    }
                }
                if enabled.is_some() || indexed.is_some() || clean_links.is_some() {
                    history.set_settings(settings, now)?;
                }
                let settings = history.settings();
                json!({"enabled": settings.history_enabled, "indexed": settings.index_text,
                    "clean_links": settings.switches.contains(&core_rules::clipboard::Switch::CleanCopiedLinks),
                    "ocr_at": self.ocr.next_deadline(history, now)})
            }
            Event::SecretBegin => {
                self.paused = true;
                history.begin_secret_prompt();
                self.ocr.cancel();
                self.job = None;
                json!({"paused": true})
            }
            Event::SecretEnd {
                version_at_end,
                secret,
            } => {
                self.paused = false;
                let checkpoint = history.end_secret_prompt(
                    &HostBoard::at(version_at_end),
                    secret.as_deref().filter(|s| !s.is_empty()),
                )?;
                json!({"paused": false, "checkpoint": checkpoint, "ocr_at": self.ocr.next_deadline(history, now)})
            }
            Event::Checkpoint => json!({"checkpoint": history.retry_secret_checkpoint()?,
                "retry_limit": core_rules::clipboard::SECRET_CHECKPOINT_RETRIES,
                "retry_ms": core_rules::clipboard::HISTORY_INTERVAL.as_millis()}),
            Event::OcrNext { idle_ms } => {
                if let Some(job) =
                    self.ocr
                        .next(history, now, Duration::from_millis(idle_ms), file_kind)?
                {
                    self.ticket = self.ticket.wrapping_add(1);
                    let response = json!({"ticket": self.ticket, "path": job.source.path(),
                        "pdf": matches!(job.source, OcrSource::Pdf(_)), "deadline": job.deadline});
                    self.job = Some((self.ticket, job));
                    response
                } else {
                    json!({"ocr_at": self.ocr.next_deadline(history, now)})
                }
            }
            Event::OcrFinish {
                ticket,
                text,
                failed,
            } => {
                if self
                    .job
                    .as_ref()
                    .is_some_and(|(current, _)| *current == ticket)
                    && let Some((_, job)) = self.job.take()
                {
                    let result = if failed {
                        OcrResult::Failed
                    } else {
                        text.map_or(OcrResult::NoText, OcrResult::Text)
                    };
                    self.ocr.finish(history, job, result, now)?;
                }
                json!({"ocr_at": self.ocr.next_deadline(history, now)})
            }
        })
    }
}

fn file_kind(path: &Path) -> FileKind {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => FileKind::Pdf,
        "png" | "jpeg" | "jpg" | "heic" | "heif" | "tiff" | "tif" | "gif" | "webp" | "bmp" => {
            FileKind::Image
        }
        _ => FileKind::Other,
    }
}

#[derive(Default, Deserialize)]
struct HostBoard {
    version: i64,
    source: Option<String>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    items: Vec<Vec<HostFlavor>>,
    png: Option<PathBuf>,
    #[serde(skip)]
    output: Value,
}

#[derive(Deserialize)]
struct HostFlavor {
    name: String,
    text: Option<String>,
}

impl HostBoard {
    fn at(version: i64) -> Self {
        Self {
            version,
            ..Self::default()
        }
    }
}

impl Board for HostBoard {
    fn version(&self) -> i64 {
        self.version
    }
    fn privacy_marked(&self) -> bool {
        self.private
    }
    fn items(&self) -> Vec<BoardItem> {
        self.items
            .iter()
            .map(|item| BoardItem {
                flavors: item
                    .iter()
                    .map(|flavor| Flavor {
                        name: flavor.name.clone(),
                        format: match flavor.name.as_str() {
                            "public.utf8-plain-text" => Format::PlainText,
                            "public.url" => Format::Url,
                            "public.url-name" => Format::UrlTitle,
                            "public.file-url" => Format::FileUrl,
                            "com.apple.pasteboard.promised-file-url"
                            | "com.apple.NSFilePromiseItemMetaData" => Format::FilePromise,
                            "public.png" if self.png.is_some() => Format::Png,
                            "public.png" | "public.tiff" | "public.image" => Format::Image,
                            "com.adobe.pdf" => Format::Pdf,
                            "public.rtf" => Format::Rtf,
                            "com.apple.flat-rtfd" => Format::Rtfd,
                            "public.html" => Format::Html,
                            "org.nspasteboard.AutoGeneratedType" | "org.nspasteboard.source" => {
                                Format::OtherUndeclared
                            }
                            _ => Format::OtherDeclared,
                        },
                    })
                    .collect(),
            })
            .collect()
    }
    fn text(&self, index: usize, flavor: &Flavor) -> Option<String> {
        self.items
            .get(index)?
            .iter()
            .find(|field| field.name == flavor.name)?
            .text
            .clone()
    }
    fn data(&self, _: usize, flavor: &Flavor) -> Option<Vec<u8>> {
        if flavor.format != Format::Png {
            return None;
        }
        let path = self.png.as_ref()?;
        let attributes = path.metadata().ok()?;
        if !attributes.is_file() || attributes.len() > core_rules::clipboard::OCR_MAX_FILE_BYTES {
            return None;
        }
        std::fs::read(path).ok()
    }
    fn rich_text(&self, index: usize, flavor: &Flavor, limit: Option<usize>) -> Option<String> {
        self.text(index, flavor)
            .filter(|text| limit.is_none_or(|limit| text.len() <= limit))
    }
    fn write(&mut self, value: &BoardWrite, origin: WriteOrigin) -> Result<i64, BoardError> {
        self.output = match value {
            BoardWrite::Text(text) => json!({"text": text}),
            BoardWrite::File(path) => json!({"file": path}),
            BoardWrite::Image { path, .. } => json!({"image": path}),
            BoardWrite::Link {
                url,
                url_flavor,
                title,
            } => json!({"text": url, "url": url_flavor, "title": title}),
            BoardWrite::Restore(_) => return Err(BoardError::Write),
        };
        self.output["internal"] = json!(origin == WriteOrigin::Internal);
        Ok(self.version)
    }
    fn source(&self) -> Option<String> {
        self.source.clone()
    }
    fn media_filename(&self, name: &str) -> bool {
        matches!(file_kind(Path::new(name)), FileKind::Pdf | FileKind::Image)
    }
}
