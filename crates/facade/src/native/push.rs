use std::time::Duration;

use core_rules::ipc::{self, Board, Item};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(super) struct Input {
    now_ms: u64,
    frame: Option<String>,
    dismiss: Option<String>,
}

#[derive(Default)]
pub(super) struct Push(Board);

impl Push {
    pub(super) fn update(&mut self, input: Input) -> Value {
        let now = Duration::from_millis(input.now_ms);
        if let Some(frame) = input.frame {
            match ipc::decode(frame.as_bytes()) {
                Ok(event) => {
                    self.0.apply(event, now);
                }
                Err(error) => return json!({ "error": error.to_string() }),
            }
        }
        if let Some(id) = input.dismiss {
            self.0.dismiss(&id);
        }
        self.0.expire(now);
        let entries: Vec<_> = self.0.entries().map(|entry| match &entry.item {
            Item::Notice { title, detail, tone } => json!({
                "id": entry.id, "title": title, "detail": detail, "tone": tone
            }),
            Item::Progress { title, fraction, detail } => json!({
                "id": entry.id, "title": title, "detail": detail, "fraction": fraction
            }),
            Item::Alert { title, detail, tone, source, target_url } => json!({
                "id": entry.id, "title": title, "detail": detail, "tone": tone, "source": source,
                "url": target_url.as_deref().and_then(ipc::openable_url)
            }),
        }).collect();
        json!({ "entries": entries, "badge": self.0.badge().map(|badge| badge.label()),
            "expiry_ms": self.0.next_expiry().map(|expiry| expiry.as_millis()) })
    }
}
