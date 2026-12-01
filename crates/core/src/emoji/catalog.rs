// Ported from Tinycast, Tinycast/Features/Emoji/Model/EmojiCatalog.swift and Tinycast/Features/Emoji/Service/EmojiIndex.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::search::{SearchText, normalize_query, rank};
use super::{Category, Tone, Usage};

/// English and the native keyword packs available for language matching.
pub const KEYWORD_LANGUAGES: [&str; 9] =
    ["en", "de", "es", "fr", "ja", "ko", "pt", "ru", "zh-Hans"];

/// One catalog entry, identified by its base glyph across skin tones.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    glyph: &'static str,
    name: &'static str,
    category: Category,
    supports_tone: bool,
}

impl Entry {
    /// Base glyph and the persistent identity used for pins and usage.
    #[must_use]
    pub const fn glyph(&self) -> &'static str {
        self.glyph
    }

    /// English short name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Category the entry appears in while browsing.
    #[must_use]
    pub const fn category(&self) -> Category {
        self.category
    }

    /// Whether this entry responds to a tone preference.
    #[must_use]
    pub const fn supports_tone(&self) -> bool {
        self.supports_tone
    }

    /// The displayed and delivered glyph for the selected skin tone.
    #[must_use]
    pub fn display(&self, tone: Tone) -> Cow<'static, str> {
        let modifier = match tone {
            Tone::Default => return Cow::Borrowed(self.glyph),
            Tone::Light => '🏻',
            Tone::MediumLight => '🏼',
            Tone::Medium => '🏽',
            Tone::MediumDark => '🏾',
            Tone::Dark => '🏿',
        };
        if !self.supports_tone {
            return Cow::Borrowed(self.glyph);
        }
        let toned = self
            .glyph
            .chars()
            .filter(|&character| character != '\u{fe0f}')
            .chain(std::iter::once(modifier))
            .collect();
        Cow::Owned(toned)
    }
}

/// Bundled entries and their pre-folded search fields.
#[derive(Debug)]
pub struct Catalog {
    entries: Vec<Entry>,
    by_glyph: HashMap<&'static str, usize>,
    search_text: Vec<SearchText>,
}

impl Catalog {
    /// Builds the offline index for English and the selected keyword pack identifiers.
    #[must_use]
    pub fn load(languages: &[String]) -> Self {
        let mut seen = HashSet::new();
        let packs = languages
            .iter()
            .map(String::as_str)
            .filter(|&language| seen.insert(language))
            .filter_map(keyword_pack);
        Self::parse(include_str!("data/emoji.txt"), packs)
    }

    pub(super) fn parse(data: &'static str, packs: impl Iterator<Item = &'static str>) -> Self {
        let mut localized = HashMap::<&str, Vec<&str>>::new();
        for pack in packs {
            for line in data_lines(pack) {
                if let Some((glyph, keywords)) = line.split_once('|') {
                    localized.entry(glyph).or_default().push(keywords);
                }
            }
        }
        let mut catalog = Self {
            entries: Vec::new(),
            by_glyph: HashMap::new(),
            search_text: Vec::new(),
        };
        for line in data_lines(data) {
            let mut fields = line.splitn(5, '|');
            let (Some(glyph), Some(name), Some(category), Some(tone), Some(keywords)) = (
                fields.next(),
                fields.next(),
                fields.next().and_then(category),
                fields.next(),
                fields.next(),
            ) else {
                continue;
            };
            let additional = localized.get(glyph).into_iter().flatten().copied();
            let text = std::iter::once(keywords)
                .chain(additional)
                .filter(|keywords| !keywords.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            catalog
                .by_glyph
                .entry(glyph)
                .or_insert(catalog.entries.len());
            catalog.entries.push(Entry {
                glyph,
                name,
                category,
                supports_tone: tone == "1",
            });
            catalog.search_text.push(SearchText::new(name, &text));
        }
        catalog
    }

    /// Lists all catalog entries in their stable order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Looks up a base glyph for use in the picker.
    #[must_use]
    pub fn entry(&self, glyph: &str) -> Option<&Entry> {
        self.by_glyph.get(glyph).map(|&index| &self.entries[index])
    }

    /// Ranks text matches and returns at most 320 entries in rank order.
    #[must_use]
    pub fn search(&self, query: &str, usage: &[Usage]) -> Vec<&Entry> {
        rank(
            &normalize_query(query),
            &self.search_text,
            &self.entries,
            usage,
            320,
        )
    }
}

fn data_lines(data: &str) -> impl Iterator<Item = &str> {
    data.lines()
        .filter(|line| !line.is_empty() && !line.starts_with("# "))
}

fn category(code: &str) -> Option<Category> {
    Some(match code {
        "sp" => Category::SmileysAndPeople,
        "an" => Category::AnimalsAndNature,
        "fd" => Category::FoodAndDrink,
        "ac" => Category::Activity,
        "tp" => Category::TravelAndPlaces,
        "ob" => Category::Objects,
        "sy" => Category::Symbols,
        "fl" => Category::Flags,
        "xa" => Category::Arrows,
        "xc" => Category::Currency,
        "xm" => Category::Math,
        "xs" => Category::ShapesAndPunctuation,
        "xj" => Category::CjkSymbols,
        "xk" => Category::KeysAndTechnical,
        _ => return None,
    })
}

fn keyword_pack(language: &str) -> Option<&'static str> {
    Some(match language {
        "de" => include_str!("data/de.txt"),
        "es" => include_str!("data/es.txt"),
        "fr" => include_str!("data/fr.txt"),
        "ja" => include_str!("data/ja.txt"),
        "ko" => include_str!("data/ko.txt"),
        "pt" => include_str!("data/pt.txt"),
        "ru" => include_str!("data/ru.txt"),
        "zh-Hans" => include_str!("data/zh-Hans.txt"),
        _ => return None,
    })
}
