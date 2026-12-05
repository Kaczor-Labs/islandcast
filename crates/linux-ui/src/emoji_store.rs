use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use islandcast_core::emoji::{Catalog, Library, Tone, Usage};
use serde_json::{Value, json};

use crate::settings_store::atomic_write_private;

const MAX_USAGE: usize = 128;

pub struct EmojiState {
    path: PathBuf,
    catalog: Catalog,
    pub library: Library,
    pub tone: Tone,
}

impl EmojiState {
    pub fn open(path: PathBuf) -> Self {
        let catalog = Catalog::load(&["en".to_owned(), "pl".to_owned()]);
        let mut state = Self {
            path,
            catalog,
            library: Library::default(),
            tone: Tone::Default,
        };
        state.load();
        state
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn record_use(&mut self, glyph: &str, now_unix: i64) {
        if let Some(existing) = self.library.usage.iter_mut().find(|u| u.glyph == glyph) {
            existing.count = existing.count.saturating_add(1);
            existing.last_used = now_unix;
        } else {
            self.library.usage.push(Usage {
                glyph: glyph.to_owned(),
                count: 1,
                last_used: now_unix,
            });
        }
        self.library.usage.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.last_used.cmp(&a.last_used))
        });
        self.library.usage.truncate(MAX_USAGE);
        let _ = self.save();
    }

    pub fn toggle_pin(&mut self, glyph: &str) -> bool {
        if let Some(pos) = self.library.pins.iter().position(|g| g == glyph) {
            self.library.pins.remove(pos);
            let _ = self.save();
            false
        } else {
            self.library.pins.insert(0, glyph.to_owned());
            self.library.pins.truncate(64);
            let _ = self.save();
            true
        }
    }

    pub fn is_pinned(&self, glyph: &str) -> bool {
        self.library.pins.iter().any(|g| g == glyph)
    }

    pub fn set_tone(&mut self, tone: Tone) {
        self.tone = tone;
        let _ = self.save();
    }

    fn load(&mut self) {
        let Ok(text) = fs::read_to_string(&self.path) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if let Some(tone_idx) = value.get("tone").and_then(Value::as_u64) {
            self.tone = tone_from_u8(tone_idx as u8);
        }
        if let Some(pins) = value.get("pins").and_then(Value::as_array) {
            self.library.pins = pins
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .take(64)
                .collect();
        }
        if let Some(usage) = value.get("usage").and_then(Value::as_array) {
            self.library.usage = usage
                .iter()
                .filter_map(|u| {
                    let obj = u.as_object()?;
                    Some(Usage {
                        glyph: obj.get("glyph")?.as_str()?.to_owned(),
                        count: obj.get("count")?.as_u64()? as i64,
                        last_used: obj.get("last_used")?.as_i64()?,
                    })
                })
                .take(MAX_USAGE)
                .collect();
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let usage: Vec<Value> = self
            .library
            .usage
            .iter()
            .map(|u| {
                json!({
                    "glyph": u.glyph,
                    "count": u.count,
                    "last_used": u.last_used,
                })
            })
            .collect();
        let body = serde_json::to_vec_pretty(&json!({
            "version": 1,
            "tone": self.tone as u8,
            "pins": self.library.pins,
            "usage": usage,
        }))
        .map_err(|err| io::Error::other(err.to_string()))?;
        atomic_write_private(&self.path, &body)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub fn tone_from_u8(code: u8) -> Tone {
    match code {
        1 => Tone::Light,
        2 => Tone::MediumLight,
        3 => Tone::Medium,
        4 => Tone::MediumDark,
        5 => Tone::Dark,
        _ => Tone::Default,
    }
}

pub const ALL_TONES: [Tone; 6] = [
    Tone::Default,
    Tone::Light,
    Tone::MediumLight,
    Tone::Medium,
    Tone::MediumDark,
    Tone::Dark,
];

#[cfg(test)]
mod tests {
    use super::*;
    use islandcast_core::emoji::{Columns, Filter, Results, results};

    #[test]
    fn emoji_state_loads_catalog_searches_and_persists_recents_and_tone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("emoji.json");
        let mut state = EmojiState::open(path.clone());
        assert!(!state.catalog().entries().is_empty());

        let fire = results(
            Some(state.catalog()),
            "fire",
            Filter::All,
            Columns::Eight,
            &state.library,
        );
        let Results::Sections(sections) = fire else {
            panic!("expected fire search sections");
        };
        assert!(!sections[0].entries.is_empty());

        let none = results(
            Some(state.catalog()),
            "zzzxxyy_no_emoji",
            Filter::All,
            Columns::Eight,
            &state.library,
        );
        assert_eq!(none, Results::Empty);

        state.record_use("🔥", 1000);
        state.toggle_pin("🚀");
        state.set_tone(Tone::Medium);

        let reloaded = EmojiState::open(path);
        assert_eq!(reloaded.tone, Tone::Medium);
        assert!(reloaded.is_pinned("🚀"));
        assert_eq!(reloaded.library.usage.len(), 1);
        assert_eq!(reloaded.library.usage[0].glyph, "🔥");
    }
}
