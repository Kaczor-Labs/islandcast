// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcEngine.swift,
// commit 91ae75c93fda0e51fc14ce1ae7631f0f94dbfcf8, AGPL-3.0-or-later.
// Text and history from Tinycast, Tinycast/Features/Calculator/Model/CalcText.swift
// and Tinycast/Features/Calculator/UI/CalculatorCoordinator.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Color input from Tinycast, Tinycast/Features/Clipboard/Model/ColorValue.swift,
// commit 57e29b4909535f49af12ecfab5d324f618936ac3, AGPL-3.0-or-later.

//! Root-search answers and the calculator's local history and rates.

use std::{collections::BTreeMap, sync::Arc};

use csscolorparser::Color;

#[cfg(feature = "storage")]
use super::{Store, StoreError};

#[cfg(feature = "storage")]
const HISTORY: &str = "calculator-history";
#[cfg(feature = "storage")]
const RATES: &str = "calculator-rates";
#[cfg(feature = "storage")]
const HISTORY_LIMIT: usize = 200;

/// A calculator result with distinct presentation, copy and chaining values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calculation {
    pub expression: String,
    pub source_badge: Option<String>,
    pub target_badge: Option<String>,
    pub value: Value,
    pub is_currency: bool,
}

/// The possible payloads in a calculator card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Answer {
        display: String,
        copy: String,
        chainable: bool,
    },
    Error(String),
}

pub use super::number_format::NumberFormat;

/// Localized calendar names, in calendar month and Sunday-first weekday order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarNames {
    pub months: [String; 12],
    pub short_months: [String; 12],
    pub weekdays: [String; 7],
    pub short_weekdays: [String; 7],
}

/// Regional week numbering, with Sunday numbered 0 through Saturday numbered 6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeekRules {
    first_weekday: u32,
    minimum_days: u32,
}

impl WeekRules {
    /// Returns week rules for a valid first weekday and a minimum of 1 through 7 days.
    pub fn new(first_weekday: u32, minimum_days: u32) -> Option<Self> {
        (first_weekday < 7 && (1..=7).contains(&minimum_days)).then_some(Self {
            first_weekday,
            minimum_days,
        })
    }

    pub(super) fn days_since_start(self, weekday: chrono::Weekday) -> u32 {
        (weekday.num_days_from_sunday() + 7 - self.first_weekday) % 7
    }

    pub(super) fn days_in_first_week(self) -> u32 {
        self.minimum_days
    }
}

impl Default for WeekRules {
    fn default() -> Self {
        Self {
            first_weekday: 0,
            minimum_days: 1,
        }
    }
}

/// Clock and regional inputs captured by the platform for one search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub unix_seconds: i64,
    pub time_zone: String,
    /// ISO currency associated with the current locale.
    pub region: Option<String>,
    pub twelve_hour_clock: bool,
    /// Optional localized morning and afternoon labels.
    pub meridiem: Option<[String; 2]>,
    pub calendar_names: Option<Arc<CalendarNames>>,
    pub week_rules: WeekRules,
    pub numbers: NumberFormat,
}

/// A calculator card or a parsed CSS swatch in root search.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Calculator(Calculation),
    Swatch(Swatch),
}

/// Picks the calculator first, then a color, for unpinned root queries.
pub fn answer(query: &str, env: &Environment, rates: Option<&Rates>) -> Option<Answer> {
    calculate(query, env, rates)
        .map(Answer::Calculator)
        .or_else(|| Swatch::parse(query).map(Answer::Swatch))
}

/// Reads input using the active number format and returns canonical wording for history.
pub fn calculate(query: &str, env: &Environment, rates: Option<&Rates>) -> Option<Calculation> {
    use unicode_segmentation::UnicodeSegmentation;

    let query = query.trim();
    let query = query.strip_suffix('?').unwrap_or(query).trim_end();
    if query.is_empty() || query.graphemes(true).count() > 256 || Swatch::parse(query).is_some() {
        return None;
    }
    if let Some(card) = text_card(query) {
        return Some(card);
    }
    let canonical = env.numbers.canonical(query)?;
    let canonical_env = Environment {
        numbers: NumberFormat::ENGLISH,
        ..env.clone()
    };
    super::calculator::evaluate(&canonical, &canonical_env, rates)
}

impl Calculation {
    /// Renders the canonical answer in the active numeric convention.
    pub fn localized(&self, format: NumberFormat) -> Self {
        let value = match &self.value {
            Value::Answer {
                display,
                copy,
                chainable,
            } => Value::Answer {
                display: format.localized(display),
                copy: format.localized(copy),
                chainable: *chainable,
            },
            Value::Error(_) => self.value.clone(),
        };
        Self {
            expression: format.localized_expression(&self.expression),
            value,
            ..self.clone()
        }
    }

    pub(super) fn with_currency(mut self, is_currency: bool) -> Self {
        self.is_currency = is_currency;
        self
    }

    pub(super) fn currency(self) -> Self {
        self.with_currency(true)
    }
}

pub(super) fn numeric_display(number: &str, format: NumberFormat) -> String {
    if number.contains(['e', 'E']) {
        return format.localized(number);
    }
    let (whole, fractional) = number
        .split_once('.')
        .map_or((number, None), |(whole, frac)| (whole, Some(frac)));
    let (sign, whole) = whole
        .strip_prefix('-')
        .map_or(("", whole), |whole| ("-", whole));
    let mut result = sign.to_owned();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    if let Some(fractional) = fractional {
        result.push('.');
        result.push_str(fractional);
    }
    format.localized(&result)
}

/// The card for a transform of quoted text, such as `length of "abc"`.
pub(super) fn text_card(query: &str) -> Option<Calculation> {
    let (value, target) = text_transform(query)?;
    Some(super::calculator::card(query, "Text", target, value))
}

fn text_transform(query: &str) -> Option<(Value, &'static str)> {
    use unicode_segmentation::UnicodeSegmentation;

    let open = query.find(['"', '“', '”'])?;
    let close = query.rfind(['"', '“', '”'])?;
    if open == close {
        return None;
    }
    let quote_end = |index| index + query[index..].chars().next().map_or(0, char::len_utf8);
    let value = &query[quote_end(open)..close];
    let before = query[..open]
        .trim()
        .trim_end_matches('(')
        .trim()
        .to_lowercase();
    let after = query[quote_end(close)..]
        .trim()
        .trim_end_matches(')')
        .trim()
        .to_lowercase();
    let words = if before.is_empty() {
        let (connector, words) = after.split_once(' ')?;
        if !matches!(connector, "to" | "in" | "as") {
            return None;
        }
        words
    } else {
        if !after.is_empty() {
            return None;
        }
        before
            .strip_suffix(" of")
            .or_else(|| before.strip_suffix(" in"))
            .unwrap_or(&before)
    };
    let text = match words {
        "length" | "len" | "count" | "character count" | "characters" | "chars" | "letters"
        | "count characters" => {
            return Some((
                super::calculator::number(value.graphemes(true).count() as f64),
                "Characters",
            ));
        }
        "word count" | "words" | "count words" => {
            return Some((
                super::calculator::number(value.split_whitespace().count() as f64),
                "Words",
            ));
        }
        "uppercase" | "upper case" | "upper" | "caps" => value.to_uppercase(),
        "lowercase" | "lower case" | "lower" => value.to_lowercase(),
        "reverse" | "reversed" => value.graphemes(true).rev().collect(),
        "trim" | "trimmed" => value.trim().into(),
        // Each word's first letter up and the rest down, keeping the text's own spacing, as
        // Foundation's `capitalized` does (Tinycast/Features/Calculator/Model/CalcText.swift:54).
        "capitalize" | "capitalized" | "title case" => {
            let mut starts_word = true;
            value
                .chars()
                .flat_map(|ch| {
                    let first = std::mem::replace(&mut starts_word, ch.is_whitespace());
                    if first {
                        ch.to_uppercase().collect::<Vec<_>>()
                    } else {
                        ch.to_lowercase().collect()
                    }
                })
                .collect()
        }
        _ => {
            let words: Vec<_> = words.split_whitespace().collect();
            let [side @ ("first" | "last"), count, kind] = words.as_slice() else {
                return None;
            };
            let count = count.parse::<usize>().ok()?;
            if matches!(*kind, "word" | "words") {
                let items: Vec<_> = value.split_whitespace().collect();
                if *side == "first" {
                    items[..count.min(items.len())].join(" ")
                } else {
                    items[items.len().saturating_sub(count)..].join(" ")
                }
            } else if matches!(
                *kind,
                "characters" | "character" | "chars" | "char" | "letters"
            ) {
                let skip = if *side == "first" {
                    0
                } else {
                    value.graphemes(true).count().saturating_sub(count)
                };
                value.graphemes(true).skip(skip).take(count).collect()
            } else {
                return None;
            }
        }
    };
    (!text.is_empty()).then(|| (super::calculator::text(text, false), "Result"))
}

/// A locally cached table normalized to units per base currency.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Rates {
    pub as_of: i64,
    pub per_base: BTreeMap<String, f64>,
}

/// The calculator's rate refresh schedule, driven by app-supplied Unix seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateSchedule {
    completed_at: Option<i64>,
    retry_at: Option<i64>,
}

impl RateSchedule {
    /// Wait after a successful complete snapshot.
    pub const REFRESH_SECONDS: i64 = 24 * 3600;
    /// Wait after an automatic attempt without a complete snapshot.
    pub const RETRY_SECONDS: i64 = 30 * 60;

    /// A legacy fiat-only cache answers while the app immediately requests a complete snapshot.
    pub fn from_cache(cache: Option<&Rates>) -> Self {
        Self {
            completed_at: cache
                .filter(|rates| {
                    Rates::crypto_codes()
                        .iter()
                        .any(|code| rates.rate(code).is_some())
                })
                .map(|rates| rates.as_of),
            retry_at: None,
        }
    }

    /// The delay before the next automatic fetch. A future stamp waits at most one interval.
    pub fn delay(self, now: i64) -> std::time::Duration {
        let age = self
            .completed_at
            .map_or(Self::REFRESH_SECONDS, |at| now.saturating_sub(at));
        let fresh = Self::REFRESH_SECONDS - age.clamp(0, Self::REFRESH_SECONDS);
        let retry = self.retry_at.map_or(0, |at| at.saturating_sub(now).max(0));
        std::time::Duration::from_secs(fresh.max(retry) as u64)
    }

    /// Records a full result from either the automatic or manual refresh.
    pub fn completed(&mut self, snapshot: &Rates) {
        self.completed_at = Some(snapshot.as_of);
        self.retry_at = None;
    }

    /// A partial or failed automatic fetch leaves the last complete stamp intact.
    pub fn retry_after_attempt(&mut self, now: i64) {
        self.retry_at = Some(now.saturating_add(Self::RETRY_SECONDS));
    }
}

impl Rates {
    /// The listed tickers for the coin feed, in feed request order.
    pub fn crypto_codes() -> &'static [&'static str] {
        super::currencies::CRYPTO_CODES
    }

    /// Rates are quoted in units per base. Satoshi uses the Bitcoin quote.
    pub fn rate(&self, code: &str) -> Option<f64> {
        if code == "SATS" {
            return self.rate("BTC").map(|rate| rate * 100_000_000.0);
        }
        self.per_base
            .get(code)
            .copied()
            .filter(|rate| rate.is_finite() && *rate > 0.0)
    }

    /// Combines the fiat and optional crypto responses into one units-per-base table.
    pub fn from_feeds(fiat: &[u8], crypto: Option<&[u8]>, now: i64) -> Option<(Self, bool)> {
        #[derive(serde::Deserialize)]
        struct Fiat {
            success: bool,
            source: String,
            quotes: BTreeMap<String, f64>,
        }
        #[derive(serde::Deserialize)]
        struct Crypto {
            success: bool,
            target: String,
            rates: BTreeMap<String, f64>,
        }
        let fiat: Fiat = serde_json::from_slice(fiat).ok()?;
        if !fiat.success
            || fiat.source.len() != 3
            || !fiat.source.bytes().all(|b| b.is_ascii_uppercase())
        {
            return None;
        }
        let usable = |value: f64| value > 0.0 && value.is_finite();
        let mut per_base: BTreeMap<_, _> = fiat
            .quotes
            .into_iter()
            .filter_map(|(pair, rate)| {
                let code = pair.strip_prefix(&fiat.source)?;
                (code.len() == 3 && usable(rate)).then(|| (code.to_owned(), rate))
            })
            .collect();
        if per_base.is_empty() {
            return None;
        }
        per_base.insert(fiat.source.clone(), 1.0);
        let mut complete = false;
        if let Some(crypto) =
            crypto.and_then(|payload| serde_json::from_slice::<Crypto>(payload).ok())
            && crypto.success
            && crypto.target == fiat.source
        {
            for (code, price) in crypto.rates {
                if Self::crypto_codes().contains(&code.as_str())
                    && usable(price)
                    && usable(1.0 / price)
                {
                    per_base.insert(code, 1.0 / price);
                    complete = true;
                }
            }
        }
        Some((
            Self {
                as_of: now,
                per_base,
            },
            complete,
        ))
    }

    #[cfg(feature = "storage")]
    /// Reads the last complete exchange-rate table.
    pub fn load(store: &Store) -> Result<Option<Self>, StoreError> {
        store.read(RATES)
    }

    #[cfg(feature = "storage")]
    /// Replaces the cached exchange-rate table after a refresh succeeds.
    pub fn save(&self, store: &Store) -> Result<(), StoreError> {
        store.write(RATES, self)
    }
}

/// An action on the selected calculator result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Copy,
    Chain,
    CopyExpression,
}

/// A successfully accepted calculator history row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct HistoryEntry {
    pub expression: String,
    pub result: String,
}

impl HistoryEntry {
    /// The answer without grouping commas, the form a copy pastes
    /// (Tinycast/Features/Calculator/Service/CalculatorHistoryStore.swift:10).
    pub fn copy_text(&self) -> String {
        self.result.replace(',', "")
    }

    /// Whether a history search typed in `format` finds this row. History is stored canonical,
    /// so the query is read in the same spelling and also meets the ungrouped answer
    /// (Tinycast/Features/Calculator/UI/CalculatorHistoryScreen.swift:25 and
    /// CalculatorHistoryStore.swift:82).
    pub fn matches(&self, query: &str, format: NumberFormat) -> bool {
        let query = query.trim();
        if query.is_empty() {
            return true;
        }
        let query = format
            .canonical(query)
            .unwrap_or_else(|| query.to_owned())
            .to_lowercase();
        [&self.expression, &self.result, &self.copy_text()]
            .iter()
            .any(|field| field.to_lowercase().contains(&query))
    }
}

impl Calculation {
    /// Returns localized copy text or a new query for the requested action.
    pub fn action_text(&self, action: Action, format: NumberFormat) -> Option<String> {
        let Value::Answer {
            copy, chainable, ..
        } = &self.value
        else {
            return None;
        };
        if action == Action::Chain && !chainable {
            return None;
        }
        let copy = format.localized(copy);
        Some(if action == Action::CopyExpression {
            format!("{} = {copy}", format.localized_expression(&self.expression))
        } else {
            copy
        })
    }
}

#[cfg(feature = "storage")]
impl Calculation {
    /// Records a copy or chain with English clipboard wording.
    pub fn accept(&self, store: &mut Store, action: Action) -> Result<Option<String>, StoreError> {
        self.accept_with_format(store, action, NumberFormat::ENGLISH)
    }

    /// Records canonical history and returns localized text for copying or chaining.
    pub fn accept_with_format(
        &self,
        store: &mut Store,
        action: Action,
        format: NumberFormat,
    ) -> Result<Option<String>, StoreError> {
        let (Some(text), Value::Answer { display, .. }) =
            (self.action_text(action, format), &self.value)
        else {
            return Ok(None);
        };
        let row = HistoryEntry {
            expression: self.expression.clone(),
            result: display.clone(),
        };
        record_history(store, row)?;
        Ok(Some(text))
    }
}

/// Records an accepted calculator result using its canonical display values.
///
/// # Errors
/// Returns a storage error if the history cannot be updated.
#[cfg(feature = "storage")]
pub fn record_history(store: &mut Store, row: HistoryEntry) -> Result<(), StoreError> {
    store.update::<Vec<HistoryEntry>, _>(HISTORY, |entries| {
        if entries.first() != Some(&row) {
            entries.insert(0, row);
            entries.truncate(HISTORY_LIMIT);
        }
        Ok(())
    })
}

#[cfg(feature = "storage")]
/// Returns up to 200 accepted calculator results, newest first.
pub fn history(store: &Store) -> Result<Vec<HistoryEntry>, StoreError> {
    Ok(store.read(HISTORY)?.unwrap_or_default())
}

/// A validated CSS color with normalized sRGB channels.
#[derive(Clone, Debug, PartialEq)]
pub struct Swatch(Color);

/// A notation offered by the color card's copy menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorFormat {
    Hex,
    HexWithAlpha,
    Rgba,
    Hsl,
    HslWithAlpha,
    Oklch,
}

impl Swatch {
    /// Recognizes the supported hex and functional CSS color literals within input limits.
    pub fn parse(query: &str) -> Option<Self> {
        if query.len() > 2048 {
            return None;
        }
        let input = query.trim();
        if input.len() > 64 {
            return None;
        }
        if let Some(digits) = input.strip_prefix('#') {
            if !matches!(digits.len(), 3 | 4 | 6 | 8)
                || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return None;
            }
        } else {
            let name = input.split_once('(')?.0.trim().to_ascii_lowercase();
            if !matches!(name.as_str(), "rgb" | "rgba" | "hsl" | "hsla" | "oklch") {
                return None;
            }
        }
        csscolorparser::parse(input).ok().map(Self)
    }

    /// Returns color channels in RGBA order for the swatch surface.
    pub fn rgba(&self) -> [u8; 4] {
        self.0.to_rgba8()
    }

    /// Lists the color formats applicable to this value.
    pub fn formats(&self) -> impl Iterator<Item = ColorFormat> + '_ {
        [
            ColorFormat::Hex,
            ColorFormat::HexWithAlpha,
            ColorFormat::Rgba,
            ColorFormat::Hsl,
            ColorFormat::HslWithAlpha,
            ColorFormat::Oklch,
        ]
        .into_iter()
        .filter(|format| {
            self.has_alpha()
                || !matches!(
                    format,
                    ColorFormat::HexWithAlpha | ColorFormat::HslWithAlpha
                )
        })
    }

    /// Every notation states 8 bits, so alpha that rounds back to opaque is opaque
    /// (Tinycast/Features/Clipboard/Model/ColorValue.swift:24).
    fn has_alpha(&self) -> bool {
        (self.0.a * 255.0).round() < 255.0
    }

    /// Copies the shortest hex notation preserving alpha.
    pub fn primary(&self) -> String {
        self.format(if self.has_alpha() {
            ColorFormat::HexWithAlpha
        } else {
            ColorFormat::Hex
        })
    }

    /// Formats the swatch in the requested CSS notation.
    pub fn format(&self, format: ColorFormat) -> String {
        let [red, green, blue, alpha] = self.rgba();
        let alpha_text = decimal(self.0.a, 1000.0);
        match format {
            ColorFormat::Hex => format!("#{red:02X}{green:02X}{blue:02X}"),
            ColorFormat::HexWithAlpha => format!("#{red:02X}{green:02X}{blue:02X}{alpha:02X}"),
            ColorFormat::Rgba => format!("rgba({red}, {green}, {blue}, {alpha_text})"),
            ColorFormat::Hsl | ColorFormat::HslWithAlpha => {
                let [h, s, l, _] = self.0.to_hsla();
                let alpha = if format == ColorFormat::HslWithAlpha {
                    format!(", {alpha_text}")
                } else {
                    String::new()
                };
                format!(
                    "hsl({}deg, {}%, {}%{alpha})",
                    decimal(h, 10.0),
                    decimal(s * 100.0, 10.0),
                    decimal(l * 100.0, 10.0)
                )
            }
            ColorFormat::Oklch => {
                let [l, c, h, _] = self.0.to_oklcha();
                let alpha = if self.0.a < 1.0 {
                    format!(" / {alpha_text}")
                } else {
                    String::new()
                };
                format!(
                    "oklch({}% {} {}deg{alpha})",
                    decimal(l * 100.0, 10.0),
                    decimal(c, 1000.0),
                    decimal(h.to_degrees().rem_euclid(360.0), 10.0)
                )
            }
        }
    }
}

fn decimal(value: f32, scale: f32) -> String {
    ((value * scale).round() / scale).to_string()
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;

    fn environment() -> Environment {
        Environment {
            unix_seconds: 0,
            time_zone: "Europe/Warsaw".into(),
            region: Some("PL".into()),
            twelve_hour_clock: false,
            meridiem: None,
            calendar_names: None,
            week_rules: WeekRules::default(),
            numbers: NumberFormat::ENGLISH,
        }
    }

    #[test]
    fn handles_calculator_and_color_without_claiming_ordinary_search() {
        let env = environment();
        assert!(answer("ordinary launcher text", &env, None).is_none());
        assert!(answer("123", &env, None).is_none());
        let Answer::Swatch(swatch) = answer("#12a8", &env, None).unwrap() else {
            panic!("expected a swatch");
        };
        assert_eq!(swatch.primary(), "#1122AA88");
        assert!(
            swatch
                .formats()
                .any(|format| format == ColorFormat::HslWithAlpha)
        );
        assert!(Swatch::parse("oklch(50% 0.1 40)").is_some());
        let nearly_opaque = Swatch::parse("rgba(10, 20, 30, 0.999)").unwrap();
        assert_eq!(nearly_opaque.primary(), "#0A141E");
        assert!(
            !nearly_opaque
                .formats()
                .any(|format| format == ColorFormat::HexWithAlpha)
        );
        assert!(Swatch::parse("red").is_none());
        let value = calculate("12*4.5", &env, None).unwrap();
        let mut store = Store::memory();
        assert_eq!(
            value
                .accept(&mut store, Action::CopyExpression)
                .unwrap()
                .as_deref(),
            Some("12×4.5 = 54")
        );
        assert_eq!(history(&store).unwrap()[0].result, "54");
    }

    #[test]
    fn history_keeps_one_row_per_repeated_copy_and_copies_without_grouping() {
        let env = environment();
        let mut store = Store::memory();
        for query in ["12345*1", "12345*1", "2+2", "12345*1"] {
            calculate(query, &env, None)
                .unwrap()
                .accept(&mut store, Action::Copy)
                .unwrap();
        }
        let rows = history(&store).unwrap();
        let results: Vec<_> = rows.iter().map(|row| row.result.as_str()).collect();
        assert_eq!(results, ["12,345", "4", "12,345"]);
        assert_eq!(rows[0].copy_text(), "12345");
    }

    #[test]
    fn history_search_reads_the_query_in_the_active_format() {
        let row = HistoryEntry {
            expression: "12345.5*1".into(),
            result: "12,345.5".into(),
        };
        let other = HistoryEntry {
            expression: "617.25*20".into(),
            result: "12,345".into(),
        };
        let german = NumberFormat::DECIMAL_COMMA;
        for (query, format, expected) in [
            ("", NumberFormat::ENGLISH, true),
            ("12345", NumberFormat::ENGLISH, true),
            ("12,345.5", NumberFormat::ENGLISH, true),
            ("12.345,5", german, true),
            ("99", NumberFormat::ENGLISH, false),
        ] {
            assert_eq!(row.matches(query, format), expected, "{query}");
        }
        assert!(other.matches("12345", NumberFormat::ENGLISH));
    }

    #[test]
    fn recognizes_specialized_calculator_phrases() {
        let env = environment();
        for (query, expected) in [
            ("20 percent of 50", "10"),
            ("average of 10, 20 and 30", "20"),
            ("gcd of 12 and 18", "6"),
            ("440 hz to pitch", "A4"),
            ("3/8 as percent", "37.5%"),
            ("1 cup of flour in grams", "125 g"),
            ("molar mass of H2O", "18.015 g/mol"),
            ("3000 px to inches at 300 ppi", "10 in"),
            ("$2,000 after 5 years at 4%", "2433.31 USD"),
        ] {
            let value =
                calculate(query, &env, None).unwrap_or_else(|| panic!("no answer for {query}"));
            assert!(
                matches!(value.value, Value::Answer { ref copy, .. } if copy == expected),
                "{query}: {value:?}"
            );
        }
    }

    #[test]
    fn distinguishes_explicit_epoch_units_from_inferred_milliseconds() {
        let env = environment();
        for (query, expected) in [
            ("unix 100000000000 to unix", "100000000000"),
            ("unix 1500 ms to unix ms", "1500"),
            ("timestamp 1500 milliseconds to unix ms", "1500"),
        ] {
            let card =
                calculate(query, &env, None).unwrap_or_else(|| panic!("no answer for {query}"));
            assert!(
                matches!(card.value, Value::Answer { ref copy, .. } if copy == expected),
                "{query}: {card:?}"
            );
        }
        let bare = calculate("100000000000 to date", &env, None).unwrap();
        let explicit = calculate("unix 100000000000 ms", &env, None).unwrap();
        assert_eq!(bare.value, explicit.value);
        assert!(calculate("unix 8210266876799999", &env, None).is_none());
    }

    #[test]
    fn explicit_epoch_units_hold_across_the_inferred_milliseconds_threshold() {
        use chrono::{DateTime, SecondsFormat, Utc};

        fn old_epoch_heuristic(number: i64, milliseconds: bool) -> Option<DateTime<Utc>> {
            if milliseconds || number.unsigned_abs() >= 100_000_000_000 {
                DateTime::from_timestamp_millis(number)
            } else {
                DateTime::from_timestamp(number, 0)
            }
        }

        let env = Environment {
            time_zone: "UTC".into(),
            ..environment()
        };
        let copy = |query: &str| match calculate(query, &env, None)
            .unwrap_or_else(|| panic!("no answer for {query}"))
            .value
        {
            Value::Answer { copy, .. } => copy,
            other => panic!("{query}: {other:?}"),
        };
        let mut old_mismatches = Vec::new();
        for (number, bare_is_millis) in [
            (1_500, false),
            (10_000_000_000, false),
            (99_999_999_999, false),
            (100_000_000_000, true),
            (100_000_000_001, true),
            (200_000_000_000, true),
        ] {
            let expected_seconds = DateTime::from_timestamp(number, 0).unwrap();
            let expected_millis = DateTime::from_timestamp_millis(number).unwrap();
            let text = number.to_string();
            for (source, target) in [
                (format!("unix {number}"), "unix"),
                (format!("{number} unix"), "unix"),
                (format!("timestamp {number}"), "unix s"),
                (format!("unix {number} seconds"), "unix"),
                (format!("{number} timestamp s"), "unix seconds"),
            ] {
                assert_eq!(
                    copy(&format!("{source} to iso")),
                    expected_seconds.to_rfc3339_opts(SecondsFormat::Secs, false),
                    "{source}"
                );
                assert_eq!(copy(&format!("{source} to {target}")), text, "{source}");
            }
            for (source, target) in [
                (format!("unix ms {number}"), "unix ms"),
                (format!("unix {number} ms"), "unix ms"),
                (format!("{number} timestamp milliseconds"), "timestamp ms"),
            ] {
                assert_eq!(
                    copy(&format!("{source} to iso")),
                    expected_millis.to_rfc3339_opts(SecondsFormat::Secs, false),
                    "{source}"
                );
                assert_eq!(copy(&format!("{source} to {target}")), text, "{source}");
            }
            let expected_bare = if bare_is_millis {
                expected_millis
            } else {
                expected_seconds
            }
            .to_rfc3339_opts(SecondsFormat::Secs, true);
            assert_eq!(
                copy(&format!("{number} to date")),
                copy(&format!("{expected_bare} to date")),
                "{number}"
            );
            for (milliseconds, expected) in [(false, expected_seconds), (true, expected_millis)] {
                if old_epoch_heuristic(number, milliseconds) != Some(expected) {
                    old_mismatches.push((number, milliseconds));
                }
            }
        }
        assert_eq!(
            old_mismatches,
            [
                (100_000_000_000, false),
                (100_000_000_001, false),
                (200_000_000_000, false),
            ],
            "the old heuristic must misread explicit seconds as milliseconds"
        );
    }

    #[test]
    fn combines_fiat_and_crypto_and_has_structured_missing_rate() {
        let fiat = br#"{"success":true,"source":"USD","quotes":{"USDEUR":0.8}}"#;
        let crypto = br#"{"success":true,"target":"USD","rates":{"BTC":40000}}"#;
        let (rates, full) = Rates::from_feeds(fiat, Some(crypto), 1).unwrap();
        assert!(full);
        let env = environment();
        let value = calculate("1 BTC to EUR", &env, Some(&rates)).unwrap();
        assert!(matches!(value.value, Value::Answer { ref copy, .. } if copy == "32000.00 EUR"));
        assert!(matches!(
            calculate("1 EUR to USD", &env, None).unwrap().value,
            Value::Error(_)
        ));
        assert!(
            matches!(calculate("now", &env, None).unwrap().value, Value::Answer { ref copy, chainable: false, .. } if copy == "1 January at 01:00")
        );
        assert!(
            matches!(calculate("words in “two words”", &env, None).unwrap().value, Value::Answer { ref copy, .. } if copy == "2")
        );
    }
}
