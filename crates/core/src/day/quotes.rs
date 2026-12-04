//! Market quotes from Yahoo Finance's chart endpoint, which needs no key.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;

use super::Error;

pub const SYMBOL_LIMIT: usize = 8;
const SYMBOL_LENGTH: usize = 16;
/// Everything but letters, digits, `.` and `-` is escaped in the path.
const PATH: &AsciiSet = &NON_ALPHANUMERIC.remove(b'.').remove(b'-');

/// The symbols typed in Settings: split on commas, semicolons and spaces, upper-cased, each
/// once, and at most eight. A symbol with other characters than `A-Z 0-9 . - = ^`, or with no
/// letter or digit, is skipped.
pub fn symbols_from_text(text: &str) -> Vec<String> {
    let mut symbols: Vec<String> = Vec::new();
    for word in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let symbol = word.to_ascii_uppercase();
        if is_symbol(&symbol) && !symbols.contains(&symbol) {
            symbols.push(symbol);
            if symbols.len() == SYMBOL_LIMIT {
                break;
            }
        }
    }
    symbols
}

/// Needs a letter or digit, so `.` and `..` can never climb out of the chart path.
fn is_symbol(symbol: &str) -> bool {
    symbol.len() <= SYMBOL_LENGTH
        && symbol.bytes().any(|b| b.is_ascii_alphanumeric())
        && symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-=^".contains(&b))
}

/// `None` for anything [`symbols_from_text`] would skip.
pub fn quote_url(symbol: &str) -> Option<String> {
    is_symbol(&symbol.to_ascii_uppercase()).then(|| {
        format!(
            "https://query1.finance.yahoo.com/v8/finance/chart/{}?interval=1d&range=1d",
            utf8_percent_encode(symbol, PATH)
        )
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub symbol: String,
    pub price: f64,
    /// Since the previous close; `None` when the reply has no way to tell.
    pub change_percent: Option<f64>,
    pub decimals: usize,
}

impl Quote {
    pub fn price_str(&self) -> String {
        format!("{:.*}", self.decimals, self.price)
    }

    pub fn change_str(&self) -> String {
        change_str(self.change_percent)
    }
}

/// `▲ 0.25%`, `▼ 0.12%`, `0.00%`, or `–` when unknown.
pub fn change_str(percent: Option<f64>) -> String {
    let Some(percent) = percent else {
        return "–".into();
    };
    let rounded = (percent * 100.0).round() / 100.0;
    if !rounded.is_finite() {
        "–".into()
    } else if rounded > 0.0 {
        format!("▲ {rounded:.2}%")
    } else if rounded < 0.0 {
        format!("▼ {:.2}%", -rounded)
    } else {
        "0.00%".into()
    }
}

#[derive(Deserialize)]
struct Reply {
    chart: Chart,
}

#[derive(Deserialize)]
struct Chart {
    result: Option<Vec<Series>>,
}

#[derive(Deserialize)]
struct Series {
    meta: Meta,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    symbol: String,
    regular_market_price: Option<f64>,
    regular_market_change_percent: Option<f64>,
    chart_previous_close: Option<f64>,
    price_hint: Option<f64>,
}

/// The quote for `expected`; a reply about another symbol is refused.
pub fn parse_quote(body: &[u8], expected: &str) -> Result<Quote, Error> {
    let reply: Reply = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let meta = reply
        .chart
        .result
        .and_then(|series| series.into_iter().next())
        .ok_or(Error::NotFound)?
        .meta;
    if !meta.symbol.eq_ignore_ascii_case(expected) {
        return Err(Error::Malformed);
    }
    let price = meta
        .regular_market_price
        .filter(|price| price.is_finite() && *price > 0.0)
        .ok_or(Error::Malformed)?;
    let change_percent = meta
        .regular_market_change_percent
        .filter(|percent| percent.is_finite())
        .or_else(|| {
            meta.chart_previous_close
                .filter(|close| close.is_finite() && *close > 0.0)
                .map(|close| (price - close) / close * 100.0)
                .filter(|percent| percent.is_finite())
        });
    Ok(Quote {
        symbol: expected.to_ascii_uppercase(),
        price,
        change_percent,
        decimals: meta
            .price_hint
            .filter(|hint| hint.is_finite())
            .map_or(2, |hint| hint.clamp(0.0, 6.0) as usize),
    })
}
