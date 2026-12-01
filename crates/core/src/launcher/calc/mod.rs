// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcEngine.swift, with the tests from Tests/CalcTests.swift
// that this route answers. AGPL-3.0-or-later.
//
// Changed in the port: only arithmetic is ported: numbers, operators, functions, constants,
// comparisons, number bases and the half-typed expression. The source tries these first and they
// are not ported, so their queries get no card here: text functions, named moments, worded
// questions, dates, times and time zones, science, bill splitting, number forms, units, currency,
// percent, rounding, finance, growth, spoken math, statistics, rates, substances, pixel density
// and pitch phrases. The number format is always English; the source's setting that follows the
// system's separators is not ported.

//! The answer card the search field shows for arithmetic.

mod format;
mod math;
pub mod number_format;
mod parser;
mod quantity;
pub mod syntax;
mod token;

#[cfg(test)]
mod tests;

use token::{NumberBase, Operator, Token};

/// One evaluated query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalcResult {
    /// Normalized echo of what was evaluated, shown on the card's left side ("3×3").
    pub expression: String,
    /// Optional word-name pills beneath each side.
    pub source_badge: Option<String>,
    pub target_badge: Option<String>,
    pub payload: Payload,
    /// False when the copy text, typed back as a query, is not this answer: booleans.
    pub can_chain: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    /// `display` is grouped ("1,234,567"); `copy_text` is the same answer, ungrouped.
    Value { display: String, copy_text: String },
    /// A friendly error. No ported route produces one; the card still knows how to show it.
    Error(String),
}

impl Payload {
    fn number(value: f64) -> Self {
        let text = format::copy_text(value);
        Self::Value {
            display: format::grouped(&text),
            copy_text: text,
        }
    }
}

impl CalcResult {
    /// True only for a copyable value; an error card has no primary action and no actions menu.
    pub fn is_actionable(&self) -> bool {
        matches!(self.payload, Payload::Value { .. })
    }

    fn arithmetic(expression: String, value: f64) -> Self {
        Self {
            expression,
            source_badge: Some("Expression".to_owned()),
            target_badge: Some("Result".to_owned()),
            payload: Payload::number(value),
            can_chain: true,
        }
    }

    fn with_expression(self, expression: String) -> Self {
        Self { expression, ..self }
    }
}

/// The card for a query, or `None` when the query is not a calculation.
pub fn evaluate(raw: &str) -> Option<CalcResult> {
    let query = without_question_mark(raw.trim());
    if query.is_empty() || query.chars().count() > 256 {
        return None;
    }
    if let Some(answer) = solve(query) {
        return Some(answer);
    }
    if !query.contains('(') {
        return None;
    }
    let inlined = phrases_in_brackets(query);
    let answer = wrapped_quantity(inlined.as_deref().unwrap_or(query))
        .or_else(|| inlined.as_deref().and_then(solve))?;
    Some(answer.with_expression(format::expression(query)))
}

/// `(2)` alone is a calculation, where a bare `2` is an app search.
fn wrapped_quantity(text: &str) -> Option<CalcResult> {
    if !(text.starts_with('(') && text.ends_with(')') && text.bytes().any(|b| b.is_ascii_digit())) {
        return None;
    }
    let tokens = token::tokenize(text)?;
    quantity::evaluate(&tokens, text, true).filter(CalcResult::is_actionable)
}

fn solve(query: &str) -> Option<CalcResult> {
    // A lone word is a named moment in the source, never arithmetic.
    if query.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let tokens = token::tokenize(query).filter(|tokens| !tokens.is_empty())?;

    if let Some(partial) = partial_result(&tokens, query) {
        return Some(partial);
    }

    // A lone literal reads as an app search, so no card, except a radix one ("0xff").
    if let [only] = tokens.as_slice() {
        return match only {
            Token::IntLiteral(value, base) if *base != NumberBase::Decimal => Some(CalcResult {
                expression: query.to_owned(),
                source_badge: Some(base.name().to_owned()),
                target_badge: Some("Decimal".to_owned()),
                payload: Payload::Value {
                    display: format::grouped(&value.to_string()),
                    copy_text: value.to_string(),
                },
                can_chain: true,
            }),
            Token::CompactNumber(value) => Some(CalcResult::arithmetic(query.to_owned(), *value)),
            _ => None,
        };
    }

    base_conversion(&tokens, query).or_else(|| quantity::evaluate(&tokens, query, false))
}

fn phrases_in_brackets(query: &str) -> Option<String> {
    let mut text = query.to_owned();
    let mut from = 0;
    let mut changed = false;
    while let Some(close) = text[from..].find(')').map(|offset| from + offset) {
        let replacement = text[..close].rfind('(').and_then(|open| {
            let inner = &text[open + 1..close];
            if !is_phrase(inner) {
                return None;
            }
            let result = evaluate(inner)?;
            let Payload::Value { copy_text, .. } = &result.payload else {
                return None;
            };
            if !(result.can_chain || is_span(copy_text)) {
                return None;
            }
            let answer = copy_text.replace(',', "");
            Some((
                open,
                match answer.strip_prefix('-') {
                    Some(magnitude) => format!("-({magnitude})"),
                    None => answer,
                },
            ))
        });
        let Some((open, answer)) = replacement else {
            from = close + 1;
            continue;
        };
        text.replace_range(open..=close, &format!("({answer})"));
        from = open + answer.len() + 2;
        changed = true;
    }
    changed.then_some(text)
}

/// Not a lone quantity (`2m`) nor a half-typed `2 +`.
fn is_phrase(inner: &str) -> bool {
    let Some(tokens) = token::tokenize(inner) else {
        return true;
    };
    !matches!(tokens.last(), Some(Token::Op(_))) && tokens.len() > 2
}

fn is_span(copy: &str) -> bool {
    copy.split(' ')
        .next_back()
        .is_some_and(|unit| ["day", "days", "wk", "hr", "min", "s"].contains(&unit))
}

fn without_question_mark(text: &str) -> &str {
    match text.strip_suffix('?') {
        Some(rest) => rest.trim_matches(|character: char| character.is_whitespace()),
        None => text,
    }
}

// Partial expressions

/// A trailing operator keeps the last complete prefix on the card while the user still types.
fn partial_result(tokens: &[Token], query: &str) -> Option<CalcResult> {
    let (trailing, prefix) = tokens.split_last()?;
    let operator_text = partial_operator_text(trailing)?;
    if prefix.is_empty() {
        return None;
    }
    if let [only] = prefix
        && let Some(value) = parser::number_value(only)
    {
        return Some(CalcResult::arithmetic(format::expression(query), value));
    }

    let prefix_query = token_query(prefix);
    if let Some(quantity) = quantity::evaluate(prefix, &prefix_query, true) {
        let expression = format!("{} {operator_text}", quantity.expression);
        return Some(quantity.with_expression(expression));
    }
    if let Some(complete) = evaluate(&prefix_query) {
        return Some(complete.with_expression(format::expression(query)));
    }
    let value = parser::scalar(prefix)?;
    Some(CalcResult::arithmetic(format::expression(query), value))
}

fn partial_operator_text(token: &Token) -> Option<String> {
    let Token::Op(op) = token else {
        return None;
    };
    match op {
        Operator::Multiply => Some("×".to_owned()),
        Operator::Divide => Some("÷".to_owned()),
        Operator::Add | Operator::Subtract | Operator::Power => Some(op.symbol().to_string()),
        _ => None,
    }
}

fn token_query(tokens: &[Token]) -> String {
    let parts: Vec<String> = tokens
        .iter()
        .map(|token| match token {
            Token::Number(value) | Token::CompactNumber(value) => number_text(*value),
            // Keep the radix prefix so `0xff -` still reports a hex source, not a decimal one.
            Token::IntLiteral(value, base) => {
                format!("{}{}", base.prefix(), in_radix(*value, base.radix(), false))
            }
            Token::Ident(name) => name.clone(),
            Token::Op(op) => op.text(),
            Token::Arrow => "->".to_owned(),
            Token::Comma => ",".to_owned(),
        })
        .collect();
    parts.join(" ")
}

/// A number as Swift describes it: a whole one that fits 64 bits plainly, any other in its
/// shortest form, which turns to an exponent below 0.0001 and above 2^63.
fn number_text(value: f64) -> String {
    const INT_LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_owned();
    }
    if value.fract() == 0.0 && (-INT_LIMIT..INT_LIMIT).contains(&value) {
        return (value as i64).to_string();
    }
    if (1e-4..INT_LIMIT).contains(&value.abs()) {
        return value.to_string();
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("Rust writes an exponent in `e` form");
    let exponent: i32 = exponent.parse().expect("the exponent is an integer");
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.abs())
}

fn in_radix(mut value: u64, radix: u32, uppercase: bool) -> String {
    let radix = u64::from(radix);
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(value % radix).expect("a digit is below the radix");
        let character = char::from_digit(digit, 36).expect("the radix is at most 36");
        digits.push(if uppercase {
            character.to_ascii_uppercase()
        } else {
            character
        });
        value /= radix;
        if value == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

// Number bases

/// `255 to hex`, `2*128 to hex`: an expression on the left.
fn base_conversion(tokens: &[Token], query: &str) -> Option<CalcResult> {
    let target = radix_target(tokens)?;
    let value_tokens = &tokens[..target.start];
    let literal_text = query
        .split(format::is_blank)
        .find(|part| !part.is_empty())
        .unwrap_or(query);
    let whole = |value: f64| {
        (value >= 0.0 && value.round() == value && value <= math::MAX_EXACT_INTEGER)
            .then_some(value as u64)
    };
    let (source, source_badge, source_text) = match value_tokens {
        [Token::IntLiteral(value, base)] => (*value, base.name(), literal_text.to_owned()),
        [only] if parser::number_value(only).and_then(whole).is_some() => (
            parser::number_value(only).and_then(whole)?,
            "Decimal",
            literal_text.to_owned(),
        ),
        _ => {
            let source = parser::scalar(value_tokens).and_then(whole)?;
            (source, "Decimal", format::grouped(&source.to_string()))
        }
    };
    let output = if target.radix == 10 {
        format::grouped(&source.to_string())
    } else {
        format!("{}{}", target.prefix, in_radix(source, target.radix, true))
    };
    Some(CalcResult {
        expression: source_text,
        source_badge: Some(source_badge.to_owned()),
        target_badge: Some(target.name),
        payload: Payload::Value {
            copy_text: output.replace(',', ""),
            display: output,
        },
        can_chain: true,
    })
}

struct RadixTarget {
    start: usize,
    radix: u32,
    prefix: &'static str,
    name: String,
}

fn radix_target(tokens: &[Token]) -> Option<RadixTarget> {
    let count = tokens.len();
    let named = |start, base: NumberBase| RadixTarget {
        start,
        radix: base.radix(),
        prefix: base.prefix(),
        name: base.name().to_owned(),
    };
    if count >= 3
        && tokens[count - 2].is_connector()
        && let Token::Ident(name) = &tokens[count - 1]
        && let Some(base) = NumberBase::named(name)
    {
        return Some(named(count - 2, base));
    }
    if !(count >= 4 && tokens[count - 3].is_connector() && tokens[count - 2].is_ident("base")) {
        return None;
    }
    let radix = parser::number_value(&tokens[count - 1])
        .filter(|radix| radix.fract() == 0.0 && (2.0..=36.0).contains(radix))?
        as u32;
    Some(match NumberBase::of_radix(radix) {
        Some(base) => named(count - 3, base),
        None => RadixTarget {
            start: count - 3,
            radix,
            prefix: "",
            name: format!("Base {radix}"),
        },
    })
}
