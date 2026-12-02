use std::path::Path;

use core_rules::emoji::{Action, Catalog, Paste, Store};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(super) struct Input {
    #[serde(default)]
    languages: Vec<String>,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Search {
        query: String,
    },
    Deliver {
        glyph: String,
        now: i64,
        action: Option<Delivery>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Delivery {
    Copy,
    Paste,
    KeepOpen,
}

#[derive(Default)]
pub(super) struct Picker {
    catalog: Option<Catalog>,
    store: Option<Store>,
}

impl Picker {
    pub(super) fn update(&mut self, input: Input, data: &Path) -> Value {
        self.apply(input, data)
            .unwrap_or_else(|error| json!({"error": error.to_string()}))
    }

    fn apply(&mut self, input: Input, data: &Path) -> Result<Value, core_rules::emoji::StoreError> {
        let catalog = self
            .catalog
            .get_or_insert_with(|| Catalog::load(&input.languages));
        let store = match &mut self.store {
            Some(store) => store,
            slot => slot.insert(Store::open(data)?),
        };
        let tone = store.preferences()?.tone;
        Ok(match input.event {
            Event::Search { query } => {
                let library = store.library()?;
                let row = |entry: &core_rules::emoji::Entry, section: Option<&str>| json!({"id": entry.glyph(), "title": entry.name(), "glyph": entry.display(tone), "section": section});
                let rows = if query.trim().is_empty() {
                    library
                        .pins
                        .iter()
                        .filter_map(|glyph| catalog.entry(glyph))
                        .map(|entry| row(entry, Some("Pinned")))
                        .chain(
                            library
                                .usage
                                .iter()
                                .take(16)
                                .filter_map(|usage| catalog.entry(&usage.glyph))
                                .map(|entry| row(entry, Some("Frequently Used"))),
                        )
                        .chain(
                            catalog
                                .entries()
                                .iter()
                                .map(|entry| row(entry, Some(entry.category().title()))),
                        )
                        .collect::<Vec<_>>()
                } else {
                    catalog
                        .search(&query, &library.usage)
                        .into_iter()
                        .map(|entry| row(entry, None))
                        .collect()
                };
                json!({"rows": rows})
            }
            Event::Deliver { glyph, now, action } => {
                let action = match action.unwrap_or(Delivery::Paste) {
                    Delivery::Copy => Action::Copy,
                    Delivery::Paste => Action::Paste(Paste::Close),
                    Delivery::KeepOpen => Action::Paste(Paste::KeepOpen),
                };
                store.run(catalog.entry(&glyph), tone, action, now, |action, text| {
                    let delay = match action {
                        Action::Copy => None,
                        Action::Paste(paste) => Some(paste.delay().as_millis()),
                    };
                    Ok::<_, core_rules::emoji::StoreError>(json!({"text": text, "close": action.closes_picker(), "delay_ms": delay}))
                })?.unwrap_or(Value::Null)
            }
        })
    }
}
