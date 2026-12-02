use std::{
    cell::RefCell,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    time::Duration,
};

use core_rules::text_items::{
    Enabled,
    placeholders::{
        Argument, Arguments, DatePart, DateRequest, DynamicValues, Expansion, TextContext,
    },
    quicklinks::{self, Quicklinks},
    snippets::{self, KeywordBuffer, Snippets},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(super) struct Input {
    #[serde(flatten)]
    event: Event,
}

impl Input {
    pub(super) fn reads_history(&self) -> bool {
        matches!(self.event, Event::PlaceholderHistory)
    }
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    PlaceholderHistory,
    RootCatalogue,
    Quicklinks {
        query: String,
    },
    QuicklinkSettings {
        enabled: Option<bool>,
    },
    QuicklinkSave {
        name: String,
        link: String,
    },
    QuicklinkOpen {
        id: String,
        home: PathBuf,
        #[serde(flatten)]
        expansion: ExpansionInput,
        default_handler: Option<bool>,
        selection_tried: Option<bool>,
    },
    QuicklinkImport {
        path: PathBuf,
    },
    QuicklinkExport {
        path: PathBuf,
    },
    Snippets {
        query: String,
    },
    SnippetSettings {
        enabled: Option<bool>,
        folder: Option<PathBuf>,
    },
    SnippetEdit {
        id: String,
    },
    SnippetSave {
        name: String,
        keyword: Option<String>,
        body: String,
        revision: Option<u64>,
    },
    SnippetExpand {
        id: String,
        #[serde(flatten)]
        expansion: ExpansionInput,
    },
    SnippetPlan {
        text: String,
        cursor: Option<usize>,
        field: String,
        start: usize,
        end: usize,
        trigger: Option<String>,
    },
    SnippetKeywords,
    SnippetInput {
        text: Option<String>,
        action: Option<KeywordAction>,
        now_ms: u64,
    },
    SnippetPromptFinished,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum KeywordAction {
    Reset,
    Delete,
    Ignore,
}

#[derive(Default, Deserialize)]
struct ExpansionInput {
    clipboard: Option<String>,
    history_ticket: Option<u64>,
    selection: Option<String>,
    #[serde(default)]
    arguments: Arguments,
    #[serde(default)]
    dates: Vec<String>,
    #[serde(default)]
    uuids: Vec<String>,
}

#[derive(Default)]
pub(super) struct Items {
    edited_snippet: Option<(u64, snippets::Snippet)>,
    revision: u64,
    keywords: KeywordBuffer,
    history: Vec<String>,
    history_ticket: u64,
}

impl Items {
    pub(super) fn update(&mut self, input: Input, data: &Path, history: Vec<String>) -> Value {
        self.apply(input.event, data, history)
            .unwrap_or_else(|error| json!({"error": error.to_string()}))
    }

    fn apply(
        &mut self,
        event: Event,
        data: &Path,
        history: Vec<String>,
    ) -> Result<Value, Box<dyn std::error::Error>> {
        let history_for = |ticket| {
            if ticket == Some(self.history_ticket) {
                self.history.as_slice()
            } else {
                &[]
            }
        };
        Ok(match event {
            Event::PlaceholderHistory => {
                self.history = history;
                self.history_ticket = self.history_ticket.wrapping_add(1);
                json!({"ticket": self.history_ticket})
            }
            Event::RootCatalogue => {
                let links = Quicklinks::open(data)?;
                let quicklinks: Vec<_> = links.root_entries()?.into_iter().map(|row|
                    json!({"id": row.id.as_str(), "title": row.draft.name, "subtitle": row.draft.link,
                        "symbol": row.draft.icon})
                ).collect();
                let (preferences, library) = snippet_library(data)?;
                let snippets = if preferences.enabled && preferences.show_in_launcher {
                    library.list()?.records.into_iter().filter(|row| row.draft.enabled)
                        .map(|row| json!({"id": row.id.path(), "title": row.draft.name, "subtitle": row.draft.keyword,
                            "symbol": "curlybraces"})).collect()
                } else {
                    Vec::new()
                };
                json!({"quicklinks": quicklinks, "snippets": snippets})
            }

            Event::Quicklinks { query } => {
                let links = Quicklinks::open(data)?;
                let rows: Vec<_> = links.browse(&query)?.iter().map(|row|
                    json!({"id": row.id.as_str(), "title": row.draft.name, "subtitle": row.draft.link,
                        "section": row.pinned_at.map(|_| "Pinned"), "symbol": row.draft.icon})
                ).collect();
                json!({"rows": rows})
            }
            Event::QuicklinkSettings { enabled } => {
                let links = Quicklinks::open(data)?;
                let mut settings = links.preferences()?;
                if let Some(enabled) = enabled {
                    settings.enabled = enabled;
                    links.set_preferences(settings)?;
                }
                json!({"enabled": settings.enabled})
            }
            Event::QuicklinkSave { name, link } => {
                let mut links = Quicklinks::open(data)?;
                let row = links.create(
                    &quicklinks::Draft {
                        name,
                        link,
                        ..Default::default()
                    },
                    now_ms(),
                )?;
                json!({"id": row.id.as_str()})
            }
            Event::QuicklinkOpen {
                id,
                home,
                expansion,
                default_handler,
                selection_tried,
            } => {
                let mut links = Quicklinks::open(data)?;
                let row = links
                    .list()?
                    .into_iter()
                    .find(|row| row.id.as_str() == id)
                    .ok_or(quicklinks::Error::Deleted)?;
                let captured = history_for(expansion.history_ticket);
                let (context, clock, arguments) = expansion.into_context(captured);
                let template = row.template();
                let fields = template.arguments();
                let attempt = quicklinks::Attempt {
                    source: quicklinks::Source::Browser,
                    handler: if default_handler == Some(true) {
                        quicklinks::Handler::SystemDefault
                    } else {
                        quicklinks::Handler::Configured
                    },
                    arguments: &arguments,
                    context: &context,
                    home: &home,
                };
                let result = if selection_tried == Some(true) {
                    quicklinks::request_open_after_selection(&mut links, &row.id, &attempt, &clock)
                } else {
                    quicklinks::request_open(&mut links, &row.id, &attempt, &clock)
                };
                if let Some(requests) = clock.requests() {
                    return Ok(requests);
                }
                match result? {
                    quicklinks::Launch::Arguments { .. } => json!({"fields": fields_value(fields)}),
                    quicklinks::Launch::SelectionRequired => json!({"selection_required": true}),
                    quicklinks::Launch::Internal(route) => json!({"route": route}),
                    quicklinks::Launch::Open(open) => match open.destination {
                        quicklinks::Destination::Path(path) if path.exists() => {
                            json!({"file": path, "handler": open.bundle_id})
                        }
                        quicklinks::Destination::Path(_) => {
                            json!({"error": "The original file is missing."})
                        }
                        quicklinks::Destination::Web(url)
                        | quicklinks::Destination::Network(url)
                        | quicklinks::Destination::DeepLink(url) => {
                            json!({"url": url, "handler": open.bundle_id})
                        }
                    },
                }
            }
            Event::QuicklinkImport { path } => {
                let mut bytes = Vec::new();
                const MAX_BYTES: u64 = 16 * 1024 * 1024;
                if !fs::metadata(&path)?.is_file() {
                    return Ok(json!({"error": "Choose a regular JSON file."}));
                }
                let file = fs::File::open(path)?;
                if !file.metadata()?.is_file() {
                    return Ok(json!({"error": "Choose a regular JSON file."}));
                }
                file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_BYTES {
                    return Ok(json!({"error": "The quicklinks file exceeds 16 MB."}));
                }
                let report = Quicklinks::open(data)?.import_json(&bytes, now_ms())?;
                let invalid: Vec<_> = report
                    .invalid
                    .iter()
                    .map(|row| json!({"index": row.index, "reason": row.reason}))
                    .collect();
                json!({"imported": report.imported, "duplicates": report.duplicates, "invalid": invalid})
            }
            Event::QuicklinkExport { path } => {
                Quicklinks::open(data)?.export_to(&path)?;
                json!({"exported": true})
            }
            Event::SnippetSettings { enabled, folder } => {
                let mut preferences = snippets::Preferences::load(data)?;
                if enabled.is_some() || folder.is_some() {
                    if let Some(enabled) = enabled {
                        preferences.enabled = enabled;
                    }
                    if let Some(folder) = folder {
                        preferences.folder = Some(folder);
                    }
                    preferences.save(data)?;
                }
                json!({"enabled": preferences.enabled, "folder": preferences.folder(data)})
            }
            Event::Snippets { query } => {
                let (preferences, library) = snippet_library(data)?;
                let snapshot = library.list()?;
                let rows: Vec<_> = snapshot.search(&query).filter(|row| row.draft.enabled)
                    .map(|row| json!({"id": row.id.path(), "title": row.draft.name, "subtitle": row.draft.keyword,
                        "section": row.draft.pinned.then_some("Pinned")})).collect();
                json!({"rows": rows, "copy_by_default": preferences.copy_by_default, "issues": snapshot.issues.len()})
            }
            Event::SnippetEdit { id } => {
                let (_, library) = snippet_library(data)?;
                let row = library
                    .list()?
                    .records
                    .into_iter()
                    .find(|row| row.id.path() == Path::new(&id))
                    .ok_or(snippets::Error::Deleted)?;
                self.revision = self.revision.wrapping_add(1);
                let result = json!({"revision": self.revision, "name": row.draft.name, "keyword": row.draft.keyword, "body": row.draft.body});
                self.edited_snippet = Some((self.revision, row));
                result
            }
            Event::SnippetSave {
                name,
                keyword,
                body,
                revision,
            } => {
                let (_, library) = snippet_library(data)?;
                let row = if let Some(revision) = revision {
                    let Some((_, original)) = self
                        .edited_snippet
                        .as_ref()
                        .filter(|(token, _)| *token == revision)
                    else {
                        return Ok(json!({"error": "The snippet editor has expired."}));
                    };
                    let draft = snippets::Draft {
                        name,
                        keyword,
                        body,
                        ..original.draft.clone()
                    };
                    let saved = library.edit(original, &draft)?;
                    self.edited_snippet = None;
                    saved
                } else {
                    library.create(&snippets::Draft {
                        name,
                        keyword,
                        body,
                        ..Default::default()
                    })?
                };
                json!({"id": row.id.path()})
            }
            Event::SnippetExpand { id, expansion } => {
                let (_, library) = snippet_library(data)?;
                let snapshot = library.list()?;
                let row = snapshot
                    .records
                    .iter()
                    .find(|row| row.id.path() == Path::new(&id))
                    .ok_or(snippets::Error::Deleted)?;
                let captured = history_for(expansion.history_ticket);
                let (context, clock, arguments) = expansion.into_context(captured);
                let prepared = snapshot.prepare(&row.id, context, &clock)?;
                let missing = prepared.missing_arguments(&arguments);
                if !missing.is_empty() {
                    return Ok(json!({"fields": fields_value(missing)}));
                }
                let result = prepared.run(&arguments);
                if let Some(requests) = clock.requests() {
                    return Ok(requests);
                }
                match result {
                    Ok(expansion) => {
                        json!({"text": expansion.text, "cursor": expansion.cursor, "confirm": prepared.confirm})
                    }
                    Err(missing) => json!({"fields": fields_value(missing)}),
                }
            }
            Event::SnippetPlan {
                text,
                cursor,
                field,
                start,
                end,
                trigger,
            } => {
                let insertion = trigger
                    .as_deref()
                    .map_or(snippets::Insertion::Explicit, snippets::Insertion::Keyword);
                let replacement = snippets::plan(
                    snippets::Field {
                        text: field,
                        selected: start..end,
                    },
                    &Expansion { text, cursor },
                    insertion,
                )?;
                replacement.map_or_else(
                    || json!({"wait": true}),
                    |plan| {
                        json!({
                            "start": plan.range.start, "end": plan.range.end, "text": plan.inserted,
                            "value": plan.after.text, "caret": plan.after.selected.start,
                        })
                    },
                )
            }
            Event::SnippetKeywords => {
                let (preferences, library) = snippet_library(data)?;
                self.keywords.update(
                    &library.list()?,
                    if preferences.enabled {
                        Enabled::On
                    } else {
                        Enabled::Off
                    },
                );
                json!({"enabled": preferences.enabled, "folder": library.folder()})
            }
            Event::SnippetInput {
                text,
                action,
                now_ms,
            } => {
                let input = match action {
                    Some(KeywordAction::Reset) => snippets::Input::Reset,
                    Some(KeywordAction::Delete) => snippets::Input::DeleteBackward,
                    Some(KeywordAction::Ignore) => snippets::Input::Ignore,
                    None => text
                        .as_deref()
                        .map_or(snippets::Input::Ignore, snippets::Input::Text),
                };
                let matched = self.keywords.input(input, Duration::from_millis(now_ms));
                matched
                    .filter(|matched| self.keywords.begin_prompt(matched))
                    .map_or(
                        Value::Null,
                        |matched| json!({"id": matched.id.path(), "trigger": matched.typed}),
                    )
            }
            Event::SnippetPromptFinished => {
                self.keywords.finish_prompt();
                Value::Null
            }
        })
    }
}

fn snippet_library(data: &Path) -> Result<(snippets::Preferences, Snippets), snippets::Error> {
    let preferences = snippets::Preferences::load(data)?;
    let library = Snippets::open(&preferences.folder(data))?;
    Ok((preferences, library))
}

fn fields_value(fields: Vec<Argument>) -> Vec<Value> {
    fields.into_iter().map(|field| json!({"name": field.name, "options": field.options, "default_value": field.default})).collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| {
            i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
        })
}

impl ExpansionInput {
    fn into_context(self, history: &[String]) -> (TextContext, Clock, Arguments) {
        (
            TextContext::new(self.clipboard, history, self.selection.unwrap_or_default()),
            Clock {
                dates: self.dates,
                uuids: self.uuids,
                ..Default::default()
            },
            self.arguments,
        )
    }
}

#[derive(Default)]
struct Clock {
    dates: Vec<String>,
    uuids: Vec<String>,
    date_requests: RefCell<Vec<Value>>,
    uuid_count: std::cell::Cell<usize>,
}

impl Clock {
    fn requests(&self) -> Option<Value> {
        let dates = self.date_requests.borrow();
        let uuid_count = self.uuid_count.get();
        (dates.len() > self.dates.len() || uuid_count > self.uuids.len())
            .then(|| json!({"date_requests": *dates, "uuid_count": uuid_count}))
    }
}

impl DynamicValues for Clock {
    fn format_date(&self, request: &DateRequest) -> String {
        let mut dates = self.date_requests.borrow_mut();
        let value = self.dates.get(dates.len()).cloned().unwrap_or_default();
        let part = match request.part {
            DatePart::Date => "date",
            DatePart::Time => "time",
            DatePart::DateTime => "date_time",
            DatePart::Weekday => "weekday",
        };
        let offsets: Vec<_> = request.offsets.iter().map(|offset|
            json!({"field": format!("{:?}", offset.field).to_ascii_lowercase(), "amount": offset.amount})).collect();
        dates.push(json!({"part": part, "format": request.format, "locale": request.locale, "offsets": offsets}));
        value
    }

    fn uuid(&self) -> String {
        let index = self.uuid_count.get();
        self.uuid_count.set(index + 1);
        self.uuids.get(index).cloned().unwrap_or_default()
    }
}

impl DynamicValues for &Clock {
    fn format_date(&self, request: &DateRequest) -> String {
        (*self).format_date(request)
    }
    fn uuid(&self) -> String {
        (*self).uuid()
    }
}
