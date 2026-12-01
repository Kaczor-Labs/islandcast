// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcEngine.swift,
// commit 91ae75c93fda0e51fc14ce1ae7631f0f94dbfcf8, AGPL-3.0-or-later.
// Color input from Tinycast, Tinycast/Features/Clipboard/Model/ColorValue.swift,
// commit 57e29b4909535f49af12ecfab5d324f618936ac3, AGPL-3.0-or-later.

//! Root-search answers and the calculator's local history and rates.

use std::collections::BTreeMap;

use chrono::{DateTime, Days, Utc};
use csscolorparser_new::Color;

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
    pub value: Value,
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

/// The numeric formatting convention selected in General settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NumberFormat {
    #[default]
    English,
    DecimalComma,
}

/// Clock and regional inputs captured by the platform for one search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub unix_seconds: i64,
    pub time_zone: String,
    pub region: Option<String>,
    pub twelve_hour_clock: bool,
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

/// Evaluates one root query with an injected clock and locally cached rates.
pub fn calculate(query: &str, env: &Environment, rates: Option<&Rates>) -> Option<Calculation> {
    let query = query.trim().trim_end_matches('?').trim_end();
    if query.is_empty() || query.chars().count() > 256 || Swatch::parse(query).is_some() {
        return None;
    }
    let lower = query.to_lowercase();
    let value = if let Some((value, chainable)) = text_transform(query) {
        result(value, chainable, env)
    } else if let Some(value) = date(&lower, env) {
        result(value, false, env)
    } else if let Some(value) = currency(query, env, rates) {
        value
    } else if let Some(value) = super::calculator_phrases::evaluate(
        query
            .strip_prefix("what is ")
            .or_else(|| query.strip_prefix("calculate "))
            .unwrap_or(query),
        env,
    ) {
        value
    } else {
        let query = query
            .strip_prefix("what is ")
            .or_else(|| query.strip_prefix("calculate "))
            .unwrap_or(query);
        if !query.bytes().any(|byte| byte.is_ascii_digit())
            && !query.contains(" to ")
            && !query.contains(" in ")
        {
            return None;
        }
        let query = match env.numbers {
            NumberFormat::English => query.to_owned(),
            NumberFormat::DecimalComma => query.replace(',', ".").replace(';', ","),
        };
        let trimmed = query
            .trim_end_matches(['+', '-', '*', '/', '^', '×', '÷'])
            .trim();
        if trimmed.parse::<f64>().is_ok() {
            return None;
        }
        let query = trimmed
            .replace('×', "*")
            .replace('÷', "/")
            .replace('−', "-");
        match evaluate_fend(&query) {
            Ok(answer) if !answer.is_empty() => result(answer, true, env),
            Err(error)
                if (query.contains(" to ") || query.contains(" in "))
                    && query.bytes().any(|b| b.is_ascii_digit()) =>
            {
                Value::Error(error)
            }
            Err(error) if error.to_ascii_lowercase().contains("division by zero") => {
                Value::Error(error)
            }
            _ => return None,
        }
    };
    Some(Calculation {
        expression: query.split_whitespace().collect::<Vec<_>>().join(" "),
        value,
    })
}

pub(super) fn run_calculator(query: &str, _env: &Environment) -> Option<String> {
    evaluate_fend(query).ok().filter(|value| !value.is_empty())
}

fn evaluate_fend(query: &str) -> Result<String, String> {
    let mut context = fend_core::Context::new();
    let budget = Budget::default();
    fend_core::evaluate_with_interrupt(query, &mut context, &budget).map(|answer| {
        answer
            .get_main_result()
            .trim_start_matches("approx. ")
            .to_owned()
    })
}

#[derive(Default)]
struct Budget(std::sync::atomic::AtomicU32);
impl fend_core::Interrupt for Budget {
    fn should_interrupt(&self) -> bool {
        let current = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        current >= 100_000
    }
}

pub(super) fn result(copy: String, chainable: bool, env: &Environment) -> Value {
    let display = if copy.parse::<f64>().is_ok() {
        numeric_display(&copy, env.numbers)
    } else {
        copy.clone()
    };
    let copy = if env.numbers == NumberFormat::DecimalComma && copy.parse::<f64>().is_ok() {
        copy.replace('.', ",")
    } else {
        copy
    };
    Value::Answer {
        display,
        copy,
        chainable,
    }
}

pub(super) fn numeric_display(number: &str, format: NumberFormat) -> String {
    if number.contains(['e', 'E']) {
        return number.into();
    }
    let (whole, fractional) = number
        .split_once('.')
        .map_or((number, None), |(whole, frac)| (whole, Some(frac)));
    let (sign, whole) = whole
        .strip_prefix('-')
        .map_or(("", whole), |whole| ("-", whole));
    let (separator, decimal) = match format {
        NumberFormat::English => (',', '.'),
        NumberFormat::DecimalComma => ('.', ','),
    };
    let mut result = sign.to_owned();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            result.push(separator);
        }
        result.push(digit);
    }
    if let Some(fractional) = fractional {
        result.push(decimal);
        result.push_str(fractional);
    }
    result
}

fn text_transform(query: &str) -> Option<(String, bool)> {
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
            return Some((value.chars().count().to_string(), true));
        }
        "word count" | "words" | "count words" => {
            return Some((value.split_whitespace().count().to_string(), true));
        }
        "uppercase" | "upper case" | "upper" | "caps" => value.to_uppercase(),
        "lowercase" | "lower case" | "lower" => value.to_lowercase(),
        "reverse" | "reversed" => value.chars().rev().collect(),
        "trim" | "trimmed" => value.trim().into(),
        "capitalize" | "capitalized" | "title case" => value
            .split_whitespace()
            .map(|word| {
                let lower = word.to_lowercase();
                let mut letters = lower.chars();
                letters
                    .next()
                    .map(|first| format!("{}{}", first.to_uppercase(), letters.as_str()))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" "),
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
                    value.chars().count().saturating_sub(count)
                };
                value.chars().skip(skip).take(count).collect()
            } else {
                return None;
            }
        }
    };
    (!text.is_empty()).then_some((text, false))
}

fn date(query: &str, env: &Environment) -> Option<String> {
    let utc = DateTime::<Utc>::from_timestamp(env.unix_seconds, 0)?;
    let zone = env
        .time_zone
        .parse::<chrono_tz::Tz>()
        .unwrap_or(chrono_tz::UTC);
    let local = utc.with_timezone(&zone);
    let time = if env.twelve_hour_clock {
        "%-I:%M %p"
    } else {
        "%H:%M"
    };
    match query {
        "now" => Some(local.format(time).to_string()),
        "today" => Some(local.format("%A, %B %-d, %Y").to_string()),
        "tomorrow" => Some(
            local
                .date_naive()
                .checked_add_days(Days::new(1))?
                .format("%A, %B %-d, %Y")
                .to_string(),
        ),
        "yesterday" => Some(
            local
                .date_naive()
                .checked_sub_days(Days::new(1))?
                .format("%A, %B %-d, %Y")
                .to_string(),
        ),
        query if query.starts_with("time in ") => {
            let city = query.strip_prefix("time in ")?;
            let requested = chrono_tz::TZ_VARIANTS.iter().find(|zone| {
                zone.name()
                    .replace('_', " ")
                    .rsplit('/')
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case(city))
                    || zone.name().eq_ignore_ascii_case(city)
            })?;
            Some(utc.with_timezone(requested).format(time).to_string())
        }
        _ => None,
    }
}

/// A locally cached table normalized to units per base currency.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Rates {
    pub as_of: i64,
    pub per_base: BTreeMap<String, f64>,
}

impl Rates {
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
                if usable(price) && usable(1.0 / price) {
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
    /// Reads the last manually refreshed exchange-rate table.
    pub fn load(store: &Store) -> Result<Option<Self>, StoreError> {
        store.read(RATES)
    }

    #[cfg(feature = "storage")]
    /// Replaces the cached exchange-rate table after a refresh succeeds.
    pub fn save(&self, store: &Store) -> Result<(), StoreError> {
        store.write(RATES, self)
    }
}

fn currency(query: &str, env: &Environment, rates: Option<&Rates>) -> Option<Value> {
    let words: Vec<_> = query.split_whitespace().collect();
    let (&amount, &from, &to) = match words.as_slice() {
        [amount, from, "to" | "in", to] | [amount, from, to] => (amount, from, to),
        _ => return None,
    };
    let code = |raw: &str| match raw.to_ascii_lowercase().as_str() {
        "bitcoin" => "BTC".into(),
        "ethereum" | "ether" => "ETH".into(),
        "satoshi" | "satoshis" | "sat" => "SATS".into(),
        "euro" | "euros" | "€" => "EUR".into(),
        "£" => "GBP".into(),
        "$" | "dollar" | "dollars" => match env.region.as_deref() {
            Some("CA") => "CAD".into(),
            Some("AU") => "AUD".into(),
            Some("NZ") => "NZD".into(),
            _ => "USD".into(),
        },
        _ => raw.to_ascii_uppercase(),
    };
    let from = code(from);
    let to = code(to);
    let known = |code: &str| {
        [
            "USD", "EUR", "PLN", "GBP", "JPY", "CHF", "AUD", "CAD", "CNY", "BTC", "ETH", "SATS",
        ]
        .contains(&code)
            || rates.is_some_and(|rates| rates.per_base.contains_key(code))
    };
    if !known(&from) || !known(&to) {
        return None;
    }
    let amount = match env.numbers {
        NumberFormat::English => amount.parse::<f64>(),
        NumberFormat::DecimalComma => amount.replace(',', ".").parse(),
    }
    .ok()?;
    let rate = |code: &str| {
        let rates = rates?;
        let value = if code == "SATS" {
            rates.per_base.get("BTC")? * 100_000_000.0
        } else {
            *rates.per_base.get(code)?
        };
        (value.is_finite() && value > 0.0).then_some(value)
    };
    let Some((from_rate, to_rate)) = rate(&from).zip(rate(&to)) else {
        return Some(Value::Error(format!(
            "Exchange rate unavailable for {from} to {to}"
        )));
    };
    let amount = amount * to_rate / from_rate;
    if !amount.is_finite() {
        return Some(Value::Error("Amount is out of range".into()));
    }
    let precision = if matches!(to.as_str(), "BTC" | "ETH") {
        8
    } else {
        2
    };
    let number = format!("{amount:.precision$}");
    let display = format!("{} {to}", numeric_display(&number, env.numbers));
    let copy = if env.numbers == NumberFormat::DecimalComma {
        number.replace('.', ",")
    } else {
        number
    };
    Some(Value::Answer {
        display,
        copy: format!("{copy} {to}"),
        chainable: true,
    })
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

#[cfg(feature = "storage")]
impl Calculation {
    /// Records a copy or chain and returns the text for the caller's action.
    pub fn accept(&self, store: &mut Store, action: Action) -> Result<Option<String>, StoreError> {
        let Value::Answer {
            copy, chainable, ..
        } = &self.value
        else {
            return Ok(None);
        };
        if action == Action::Chain && !chainable {
            return Ok(None);
        }
        let row = HistoryEntry {
            expression: self.expression.clone(),
            result: copy.clone(),
        };
        store.update::<Vec<HistoryEntry>, _>(HISTORY, |entries| {
            entries.insert(0, row);
            entries.truncate(HISTORY_LIMIT);
            Ok(())
        })?;
        Ok(Some(if action == Action::CopyExpression {
            format!("{} = {copy}", self.expression)
        } else {
            copy.clone()
        }))
    }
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
        csscolorparser_new::parse(input).ok().map(Self)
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
            self.0.a < 1.0
                || !matches!(
                    format,
                    ColorFormat::HexWithAlpha | ColorFormat::HslWithAlpha
                )
        })
    }

    /// Copies the shortest hex notation preserving alpha.
    pub fn primary(&self) -> String {
        self.format(if self.0.a < 1.0 {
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
            numbers: NumberFormat::English,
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
        assert!(Swatch::parse("red").is_none());
        let value = calculate("12*4.5", &env, None).unwrap();
        let mut store = Store::memory();
        assert_eq!(
            value
                .accept(&mut store, Action::CopyExpression)
                .unwrap()
                .as_deref(),
            Some("12*4.5 = 54")
        );
        assert_eq!(history(&store).unwrap()[0].result, "54");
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
            matches!(calculate("now", &env, None).unwrap().value, Value::Answer { ref copy, chainable: false, .. } if copy == "01:00")
        );
        assert!(
            matches!(calculate("words in “two words”", &env, None).unwrap().value, Value::Answer { ref copy, .. } if copy == "2")
        );
    }
}
