use std::{collections::HashSet, path::Path};

use core_rules::ai_usage::{self, Account, Cache, Error, Pace, Report, Store, Uuid, Window};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(in crate::native) struct Input {
    now: i64,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Open,
    Close,
    Refresh,
    Complete {
        id: Uuid,
        report: Option<Report>,
        error: Option<String>,
    },
}

#[derive(Default)]
pub(in crate::native) struct Usage {
    accounts: Vec<Account>,
    cache: Cache,
    visible: bool,
    load_error: bool,
}

impl Usage {
    pub(in crate::native) fn update(&mut self, input: Input, data: Option<&Path>) -> Value {
        let store = data.map(Store::new);
        let mut due = Vec::new();
        match input.event {
            Event::Open => {
                if let Some(store) = &store {
                    match store.load_accounts() {
                        Ok(accounts) => {
                            self.load_error &= accounts.is_empty();
                            self.accounts = accounts;
                        }
                        Err(_) => {
                            self.accounts.clear();
                            self.load_error = true;
                        }
                    }
                    self.cache = store.load_cache();
                }
                self.visible = true;
                let ids: HashSet<_> = self
                    .cache
                    .due(&self.accounts, input.now)
                    .into_iter()
                    .collect();
                due = self
                    .accounts
                    .iter()
                    .filter(|account| ids.contains(&account.id))
                    .collect();
            }
            Event::Close => self.visible = false,
            Event::Refresh if self.visible => due = self.accounts.iter().collect(),
            Event::Complete { id, report, error }
                if self.visible && self.accounts.iter().any(|account| account.id == id) =>
            {
                self.cache.record(
                    id,
                    report.ok_or_else(|| {
                        Error::Other(error.unwrap_or_else(|| "Usage unavailable".to_owned()))
                    }),
                    input.now,
                );
                if let Some(store) = store {
                    let _ = store.save_cache(&self.cache);
                }
            }
            _ => {}
        }
        let cards: Vec<_> = ai_usage::ordered(&self.accounts).into_iter().map(|account| {
            let entry = self.cache.entries.get(&account.id);
            let report = entry.and_then(|entry| entry.report.as_ref());
            let windows: Vec<_> = report.into_iter().flat_map(|report| &report.windows)
                .map(|window| window_value(window, input.now)).collect();
            json!({ "id": account.id, "label": account.label, "provider": account.provider.title(),
                "plan": report.and_then(|report| report.plan.as_deref()), "windows": windows,
                "error": entry.and_then(|entry| entry.error.as_deref()) })
        }).collect();
        json!({ "cards": cards, "due": due, "load_error": self.load_error })
    }
}

fn window_value(window: &Window, now: i64) -> Value {
    let pace = match ai_usage::pace(window, now) {
        Pace::Exhausted => Some("Used up".to_owned()),
        Pace::Steady => Some("On pace".to_owned()),
        Pace::Ahead { runs_out_at } => Some(format!(
            "Out in {}",
            ai_usage::countdown(runs_out_at.saturating_sub(now))
        )),
        Pace::Unknown => None,
    };
    json!({
        "label": window.label, "remaining_percent": window.remaining_percent.clamp(0.0, 100.0),
        "reset": window.resets_at.map(|reset| ai_usage::countdown(reset.saturating_sub(now))),
        "pace": pace,
    })
}
