// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcEngine.swift,
// CalcQuantity.swift and CalcFormatter.swift, commit 91ae75c93fda0e51fc14ce1ae7631f0f94dbfcf8,
// and CalcQuestion.swift, CalcNumberForm.swift and CalcMixedUnits.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::sync::LazyLock;

use regex::Regex;

use super::expression::{self, Parser, Quantity, Token};
use super::inline::{Calculation, Environment, NumberFormat, Rates, Value, numeric_display};
use super::units::{self, Unit};

const MAX_EVALUATE_DEPTH: usize = 8;

pub(super) fn evaluate(
    query: &str,
    env: &Environment,
    rates: Option<&Rates>,
) -> Option<Calculation> {
    evaluate_depth(query, env, rates, 0)
}

fn evaluate_depth(
    query: &str,
    env: &Environment,
    rates: Option<&Rates>,
    depth: usize,
) -> Option<Calculation> {
    if depth >= MAX_EVALUATE_DEPTH {
        return None;
    }
    let lower = query.to_lowercase();
    for lead in [
        "what is ",
        "what's ",
        "whats ",
        "how much is ",
        "calculate ",
        "compute ",
        "evaluate ",
    ] {
        // The asked remainder goes through the whole evaluator again, quoted text included
        // (Tinycast/Features/Calculator/Model/CalcEngine.swift:124 and :85).
        if lower.starts_with(lead) {
            let asked = query[lead.len()..].trim_start();
            if let Some(answer) = super::inline::text_card(asked)
                .or_else(|| evaluate_depth(asked, env, rates, depth + 1))
            {
                return Some(answer);
            }
        }
    }
    if let Some(answer) =
        super::dates::evaluate(query, env).or_else(|| super::zones::evaluate(query, env))
    {
        return Some(answer);
    }
    if let Some(answer) = super::worded::split(query, env.region.as_deref(), rates) {
        return Some(answer);
    }
    if let Some(answer) = super::calculator_phrases::science(query, env, rates) {
        return Some(answer);
    }
    let pace = pace_in_minutes(query);
    let parsed = expression::tokenize(&pace);
    if let Some(tokens) = parsed.as_deref() {
        let converted_question = question(tokens);
        let tokens = converted_question.as_deref().unwrap_or(tokens);
        if let Some(answer) = solve(tokens, query, env.region.as_deref(), rates, false) {
            return Some(answer);
        }
        let mut prefix = tokens;
        while let Some((Token::Op(op @ ('+' | '-' | '*' | '/' | '^')), shorter)) =
            prefix.split_last()
        {
            if let Some(mut answer) = solve(shorter, query, env.region.as_deref(), rates, true) {
                if expression::conversion(shorter).is_some() {
                    answer.expression = echo(query);
                } else if answer.expression != echo(query)
                    || shorter.len() > 1
                        && shorter
                            .iter()
                            .any(|token| matches!(token, Token::Op('+' | '-' | '*' | '/' | '^')))
                {
                    if answer.expression == echo(query) {
                        answer.expression = spaced_echo(shorter);
                    }
                    answer.expression.push(' ');
                    answer.expression.push(pretty_op(*op));
                }
                return Some(answer);
            }
            prefix = shorter;
        }
        if let Some(answer) = super::worded::percentages(tokens, query, rates)
            .or_else(|| super::worded::growth(tokens, query))
            .or_else(|| super::rate_phrases::evaluate(tokens, query))
            .or_else(|| super::spoken_math::evaluate(tokens, query))
            .or_else(|| super::calculator_phrases::evaluate(tokens, query))
        {
            return Some(answer);
        }
    }
    if let Some(prefix) = query.strip_suffix(['+', '-', '*', '/', '^', '×', '÷'])
        && let Some(mut answer) = super::dates::evaluate(prefix.trim_end(), env)
    {
        answer.expression = echo(query);
        return Some(answer);
    }
    if query.contains('(')
        && let Some(evaluated) = inline_phrases(query, env, rates, depth + 1)
        && let Some(mut answer) = evaluate_depth(&evaluated, env, rates, depth + 1)
    {
        answer.expression = echo(query);
        return Some(answer);
    }
    None
}

fn inline_phrases(
    query: &str,
    env: &Environment,
    rates: Option<&Rates>,
    depth: usize,
) -> Option<String> {
    if depth >= MAX_EVALUATE_DEPTH {
        return None;
    }
    let mut rewritten = query.to_owned();
    let mut from = 0;
    let mut modified = false;
    while let Some(end) = rewritten[from..].find(')').map(|end| end + from) {
        let Some(start) = rewritten[..end].rfind('(') else {
            break;
        };
        let inner = &rewritten[start + 1..end];
        let attempt = expression::tokenize(inner).is_none_or(|tokens| {
            tokens.len() > 2
                && !matches!(tokens.last(), Some(Token::Op('+' | '-' | '*' | '/' | '^')))
        });
        if attempt
            && let Some(answer) = evaluate_depth(inner, env, rates, depth)
            && let Value::Answer {
                copy, chainable, ..
            } = answer.value
            && (chainable
                || copy
                    .split_whitespace()
                    .last()
                    .is_some_and(|unit| matches!(unit, "day" | "days" | "wk" | "hr" | "min" | "s")))
        {
            let copy = copy.replace(',', "");
            let number = if let Some(negative) = copy.strip_prefix('-') {
                format!("(-({negative}))")
            } else {
                format!("({copy})")
            };
            if number != rewritten[start..=end] {
                from = start + number.len();
                rewritten.replace_range(start..=end, &number);
                modified = true;
            } else {
                from = end + 1;
            }
        } else {
            from = end + 1;
        }
    }
    modified.then_some(rewritten)
}

pub(super) fn solve(
    tokens: &[Token],
    query: &str,
    region: Option<&str>,
    rates: Option<&Rates>,
    partial: bool,
) -> Option<Calculation> {
    if let [Token::Integer(value, base)] = tokens {
        return Some(card(
            query,
            base_name(*base),
            "Decimal",
            radix_value(*value, 10),
        ));
    }
    let mut parser = Parser {
        rates,
        ..Parser::default()
    };
    if let Some((left, right)) = expression::conversion(tokens) {
        if let Some(answer) = convert(left, right, query, &mut parser) {
            return Some(answer);
        }
        if let Some(message) = parser.issue.take() {
            return Some(error(query, message));
        }
        parser = Parser {
            rates,
            ..Parser::default()
        };
    }
    if tokens.len() > 2
        && let Some((last, left)) = tokens.split_last()
        && let Some((code, name)) = last.word().and_then(super::currencies::lookup)
        && let Some(value) = simple_source(left, true)
    {
        return conversion(value, Unit::money(code, name), query, &mut parser, true)
            .or_else(|| parser.issue.take().map(|message| error(query, message)));
    }
    if let [Token::Word(left), Token::Word(right)] = tokens
        && let (Some(from), Some(to)) =
            (expression::unit_named(left), expression::unit_named(right))
        && from.category == to.category
        && from.category != "currency"
    {
        return conversion(first_amount(1.0, from), to, query, &mut parser, true)
            .or_else(|| parser.issue.take().map(|message| error(query, message)));
    }
    let quantity = match parser.parse(tokens) {
        Some(quantity) => quantity,
        None => return parser.issue.take().map(|message| error(query, message)),
    };
    if quantity.boolean {
        return Some(card(
            quantity_echo(tokens),
            "Expression",
            "Boolean",
            text(
                if quantity.amount == 0.0 {
                    "false"
                } else {
                    "true"
                }
                .into(),
                false,
            ),
        ));
    }
    // A currency compound marks the rates as used without needing one
    // (Tinycast/Features/Calculator/Model/CalcExpressionParser.swift:401, CalcQuantity.swift:40).
    for code in parser.currency_codes.clone() {
        if !parser.currency_compound && parser.rate(code).is_none() {
            return parser.issue.take().map(|message| error(query, message));
        }
    }
    if let Some(unit) = &quantity.unit {
        let is_bare = standalone(tokens, &parser);
        if partial && is_bare {
            return Some(card(
                format!("{} {}", display(quantity.amount), unit.symbol),
                "Expression",
                unit.name.clone(),
                measured(&quantity),
            ));
        }
        if is_bare && unit.category == "currency" {
            let code = unit.currency?;
            let label = format!("{} {code}", display(quantity.amount));
            if let Some((region, _)) = region.and_then(super::currencies::lookup) {
                let target = if region == code {
                    if code == "USD" { "EUR" } else { "USD" }
                } else {
                    region
                };
                if let Some(target) = expression::unit_named(target)
                    && let Some(converted) =
                        conversion(quantity.clone(), target, query, &mut parser, true)
                {
                    return Some(converted);
                }
            }
            return Some(
                card(label, "Expression", unit.name.clone(), measured(&quantity)).currency(),
            );
        }
        if is_bare && !query.starts_with('(') && !query.eq_ignore_ascii_case("k") {
            if matches!(tokens.last().and_then(Token::word), Some("k")) {
                return None;
            }
            let target = units::lookup(units::automatic(&unit.symbol)?)?;
            let from = unit.clone();
            let converted = parser.convert(quantity, target.clone())?;
            let value = if from.symbol == "m" {
                text(feet_inches(converted.amount), true)
            } else {
                measured(&converted)
            };
            return Some(card(
                format!(
                    "{} {}",
                    display(
                        (converted.amount * target.factor + target.offset - from.offset)
                            / from.factor
                    ),
                    from.symbol
                ),
                from.name,
                target.name,
                value,
            ));
        }
        if let Some(code) = unit.currency
            && unit.category == "compound"
            && parser.operations == 0
            && let Some((regional, _)) = region.and_then(super::currencies::lookup)
            && let Some((_, suffix)) = unit.symbol.split_once('/')
            && unit.symbol.starts_with(code)
        {
            let target = if regional == code {
                if code == "USD" { "EUR" } else { "USD" }
            } else {
                regional
            };
            if let Some(target_unit) = expression::tokenize(&format!("{target}/{suffix}"))
                .as_deref()
                .and_then(expression::unit_expression)
                && let Some(converted) = parser.convert(quantity.clone(), target_unit)
            {
                return Some(card(
                    quantity_echo(tokens),
                    "Expression",
                    "Compound Units",
                    measured(&converted),
                ));
            }
        }
        return Some(
            card(
                quantity_echo(tokens),
                "Expression",
                unit.name.clone(),
                measured(&quantity),
            )
            .with_currency(unit.category == "currency"),
        );
    }
    if tokens.len() == 1 && !partial && !matches!(tokens[0], Token::Number(_, true)) {
        return None;
    }
    let label = if parser.used_dimension {
        quantity_echo(tokens)
    } else {
        echo(query)
    };
    Some(card(
        label,
        "Expression",
        "Result",
        number(quantity.effective()),
    ))
}

fn standalone(tokens: &[Token], parser: &Parser<'_>) -> bool {
    parser.operations == 0
        && tokens
            .iter()
            .all(|token| !matches!(token, Token::Op('*' | '/')))
        && !matches!(tokens.first(), Some(Token::Op('(')))
}

fn convert(
    left: &[Token],
    right: &[Token],
    query: &str,
    parser: &mut Parser<'_>,
) -> Option<Calculation> {
    let target: String = right
        .iter()
        .map(|token| match token {
            Token::Op(ch) => ch.to_string(),
            Token::Number(value, _) => value.to_string(),
            _ => token.word().unwrap_or("").to_lowercase(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    let unit_target = expression::unit_expression(right);
    if unit_target.is_none()
        && parse_base(&target).is_none()
        && pair(&target).is_none()
        && !matches!(
            target.as_str(),
            "timespan"
                | "duration"
                | "sci"
                | "scientific"
                | "scientific notation"
                | "sci not"
                | "dms"
                | "hms"
                | "lap time"
                | "laptime"
                | "multiplier"
                | "multiple"
                | "plain number"
                | "number"
                | "num"
        )
    {
        return None;
    }
    let simple = unit_target.as_ref().and_then(|to| {
        let amount = simple_source(left, to.category == "currency")?;
        let source = amount.unit.as_ref()?;
        (left.len() <= 2 || source.category == to.category || to.category == "currency")
            .then_some(amount)
    });
    let quantity = if let Some(amount) = simple {
        amount
    } else if let Some(unit) = expression::unit_expression(left) {
        first_amount(1.0, unit)
    } else {
        parser.parse(left)?
    };
    if let Some(base) = parse_base(&target)
        && quantity.unit.is_none()
        && !quantity.boolean
    {
        let (amount, source) = if let [Token::Integer(value, base)] = left {
            (*value, base_name(*base))
        } else {
            let amount = quantity.effective();
            if !(0.0..=9_007_199_254_740_992.0).contains(&amount) || amount.fract() != 0.0 {
                return None;
            }
            (amount as u64, "Decimal".into())
        };
        let expression = if left.len() == 1 {
            query.split_whitespace().next().unwrap_or(query).into()
        } else {
            display(amount as f64)
        };
        return Some(card(
            expression,
            source,
            base_name(base),
            radix_value(amount, base),
        ));
    }
    if let Some(answer) = number_form(&quantity, &target, query) {
        return Some(answer);
    }
    if matches!(target.as_str(), "timespan" | "duration") {
        let unit = quantity
            .unit
            .as_ref()
            .filter(|unit| unit.category == "time")?;
        let source = if standalone(left, parser) {
            unit.name.as_str()
        } else {
            "Expression"
        };
        return Some(card(
            quantity_echo(left),
            source,
            "Timespan",
            text(timespan(quantity.amount * unit.factor), true),
        ));
    }
    if let Some((larger, smaller)) = pair(&target) {
        let unit = quantity
            .unit
            .as_ref()
            .filter(|unit| unit.category == larger.category)?;
        let source = if standalone(left, parser) {
            unit.name.as_str()
        } else {
            "Expression"
        };
        let badge = if unit.category == "time" {
            "Timespan".into()
        } else {
            format!("{} and {}", larger.name, smaller.name)
        };
        let amount = quantity.amount * unit.factor / smaller.factor;
        return Some(card(
            quantity_echo(left),
            source,
            badge,
            text(mixed(amount, &larger, &smaller)?, true),
        ));
    }
    let to = unit_target?;
    let simple = standalone(left, parser) && right.len() == 1 && left.len() <= 3;
    conversion(
        quantity,
        to,
        if simple {
            query.to_owned()
        } else {
            quantity_echo(left)
        },
        parser,
        simple,
    )
}

fn simple_source(tokens: &[Token], money: bool) -> Option<Quantity> {
    let named = |token: &Token| {
        let name = token.word()?;
        if money {
            super::currencies::lookup(name).map(|(code, name)| Unit::money(code, name))
        } else {
            units::lookup(name)
        }
    };
    if let Some((last, left)) = tokens.split_last()
        && let Some(unit) = named(last)
        && let Some(amount) = if left.is_empty() {
            Some(1.0)
        } else {
            super::worded::scalar(left)
        }
    {
        return Some(first_amount(amount, unit));
    }
    let (first, rest) = tokens.split_first()?;
    let unit = named(first)?;
    (money && rest.len() == 1).then_some(first_amount(super::worded::scalar(rest)?, unit))
}

fn conversion(
    quantity: Quantity,
    to: Unit,
    query: impl Into<String>,
    parser: &mut Parser<'_>,
    simple: bool,
) -> Option<Calculation> {
    let from = quantity.unit.as_ref()?.clone();
    // Named units convert only within their category, apart from reciprocal and arc pairs
    // (Tinycast/Features/Calculator/Model/CalcUnits.swift:77-84).
    if simple
        && from.category != to.category
        && from.category != "compound"
        && to.category != "compound"
        && !expression::reciprocal(&from, &to)
        && !(from.category == "angle" && to.symbol == "nmi"
            || from.symbol == "nmi" && to.category == "angle")
    {
        let message = format!(
            "Cannot convert {} to {}.",
            units::label(from.category),
            units::label(to.category)
        );
        parser.issue = Some(message);
        return None;
    }
    if from.category == "currency" && to.category == "currency" {
        parser.rate(from.currency?)?;
        parser.rate(to.currency?)?;
    }
    let expression = if simple {
        format!("{} {}", display(quantity.amount), from.symbol)
    } else {
        query.into()
    };
    let answer = parser.convert(quantity, to.clone())?;
    Some(
        card(
            expression,
            if simple {
                from.name.as_str()
            } else {
                "Expression"
            },
            to.name,
            measured(&answer),
        )
        .with_currency(to.category == "currency"),
    )
}

fn first_amount(amount: f64, unit: Unit) -> Quantity {
    Quantity::with_unit(amount, unit)
}

pub(super) fn measured(quantity: &Quantity) -> Value {
    let Some(unit) = &quantity.unit else {
        return number(quantity.effective());
    };
    let clean = copy_number(quantity.amount);
    let (shown, copy) = if unit.category == "currency" {
        let raw = money(quantity.amount);
        (numeric_display(&raw, NumberFormat::ENGLISH), raw)
    } else {
        (numeric_display(&clean, NumberFormat::ENGLISH), clean)
    };
    let separator = if unit.category == "pixels" { "" } else { " " };
    Value::Answer {
        display: format!("{shown} {}", unit.symbol),
        copy: format!("{copy}{separator}{}", unit.symbol),
        chainable: true,
    }
}

fn pair(target: &str) -> Option<(Unit, Unit)> {
    let names: Vec<_> = target
        .split_whitespace()
        .filter(|name| !matches!(*name, "and" | "&"))
        .collect();
    let [a, b] = names.as_slice() else {
        return None;
    };
    let (a, b) = (units::lookup(a)?, units::lookup(b)?);
    if a.category != b.category
        || a.factor == b.factor
        || matches!(a.category, "temperature" | "compound")
    {
        return None;
    }
    Some(if a.factor > b.factor { (a, b) } else { (b, a) })
}

fn mixed(amount: f64, larger: &Unit, smaller: &Unit) -> Option<String> {
    if !amount.is_finite() {
        return None;
    }
    let ratio = larger.factor / smaller.factor;
    let total = if smaller.category == "time" {
        amount.abs().round()
    } else {
        amount.abs()
    };
    let mut whole = (total / ratio).floor();
    let mut rest = total - whole * ratio;
    if rest < ratio * 1e-10 {
        rest = 0.0
    }
    if copy_number(rest).parse::<f64>().ok()? >= ratio {
        whole += 1.0;
        rest = 0.0;
    }
    let mut pieces = Vec::new();
    if whole > 0.0 {
        pieces.push(format!("{} {}", display(whole), larger.symbol))
    }
    if rest > 0.0 || pieces.is_empty() {
        pieces.push(format!("{} {}", display(rest), smaller.symbol))
    }
    Some(format!(
        "{}{}",
        if amount < 0.0 { "-" } else { "" },
        pieces.join(" ")
    ))
}

fn feet_inches(feet: f64) -> String {
    let abs = feet.abs();
    let whole = abs.floor();
    let inches = display((abs - whole) * 12.0);
    let inch_label = if inches == "1" { "inch" } else { "inches" };
    let sign = if feet < 0.0 { "-" } else { "" };
    if whole == 0.0 {
        format!("{sign}{inches} {inch_label}")
    } else {
        let foot_label = if whole == 1.0 { "foot" } else { "feet" };
        format!(
            "{sign}{} {foot_label} {inches} {inch_label}",
            display(whole)
        )
    }
}

pub(super) fn timespan(seconds: f64) -> String {
    let mut total = seconds.abs().round();
    let mut parts = Vec::new();
    for (size, symbol) in [
        (604_800.0, "wk"),
        (86_400.0, "day"),
        (3600.0, "hr"),
        (60.0, "min"),
        (1.0, "s"),
    ] {
        if total >= size {
            let value = (total / size).floor();
            total -= value * size;
            parts.push(format!(
                "{} {symbol}",
                numeric_display(&format!("{value:.0}"), NumberFormat::ENGLISH)
            ));
        }
    }
    if parts.is_empty() {
        format!("{} s", display(seconds))
    } else {
        format!(
            "{}{}",
            if seconds < 0.0 { "-" } else { "" },
            parts.join(" ")
        )
    }
}

fn number_form(quantity: &Quantity, target: &str, query: &str) -> Option<Calculation> {
    let amount = quantity.effective();
    let (badge, value) = match target {
        "sci" | "scientific" | "scientific notation" | "sci not" if quantity.unit.is_none() => {
            let (mantissa, exponent) = scientific_parts(amount)?;
            ("Scientific", text(format!("{mantissa}e{exponent}"), true))
        }
        "multiplier" | "multiple" if quantity.unit.is_none() => {
            return super::spoken_math::multiplier_card(query, amount);
        }
        "plain number" | "number" | "num" if quantity.unit.is_none() => ("Result", number(amount)),
        "dms" => {
            let degrees = match &quantity.unit {
                None => amount,
                Some(unit) if unit.category == "angle" => {
                    amount * unit.factor * 180.0 / std::f64::consts::PI
                }
                _ => return None,
            };
            (
                "Degrees, Minutes, Seconds",
                text(sexagesimal(degrees, ["° ", "′ ", "″"]), false),
            )
        }
        "hms" | "lap time" | "laptime" => {
            let unit = quantity
                .unit
                .as_ref()
                .filter(|unit| unit.category == "time")?;
            let seconds = amount * unit.factor;
            if target == "hms" {
                (
                    "Hours, Minutes, Seconds",
                    text(sexagesimal(seconds / 3600.0, ["h ", "m ", "s"]), false),
                )
            } else {
                if !(0.0..=i64::MAX as f64).contains(&seconds) {
                    return None;
                }
                let rounded = (seconds * 1000.0).round();
                let whole = (rounded / 1000.0) as i64;
                let frac = (rounded % 1000.0) as i64;
                let fraction = format!("{frac:03}");
                let tail = if frac > 0 {
                    format!(".{}", fraction.trim_end_matches('0'))
                } else {
                    String::new()
                };
                (
                    "Lap Time",
                    text(
                        format!(
                            "{:02}:{:02}:{:02}{tail}",
                            whole / 3600,
                            whole / 60 % 60,
                            whole % 60
                        ),
                        false,
                    ),
                )
            }
        }
        _ => return None,
    };
    Some(card(collapse(query), "Expression", badge, value))
}

fn sexagesimal(value: f64, marks: [&str; 3]) -> String {
    let ticks = (value.abs() * 360_000.0).round();
    let whole = (ticks / 360_000.0).floor();
    let minutes = (ticks / 6000.0 % 60.0).floor();
    let seconds = ticks % 6000.0 / 100.0;
    let [a, b, c] = marks;
    format!(
        "{}{}{a}{minutes}{b}{}{c}",
        if value < 0.0 { "-" } else { "" },
        display(whole),
        display(seconds)
    )
}

fn parse_base(target: &str) -> Option<u32> {
    Some(match target {
        "bin" | "binary" => 2,
        "oct" | "octal" => 8,
        "dec" | "decimal" => 10,
        "hex" | "hexadecimal" => 16,
        _ => target
            .strip_prefix("base ")?
            .parse::<u32>()
            .ok()
            .filter(|base| (2..=36).contains(base))?,
    })
}

fn base_name(base: u32) -> String {
    match base {
        2 => "Binary".into(),
        8 => "Octal".into(),
        10 => "Decimal".into(),
        16 => "Hexadecimal".into(),
        base => format!("Base {base}"),
    }
}

fn radix_value(mut value: u64, base: u32) -> Value {
    if base == 10 {
        let copy = value.to_string();
        return Value::Answer {
            display: numeric_display(&copy, NumberFormat::ENGLISH),
            copy,
            chainable: true,
        };
    }
    let prefix = match base {
        2 => "0b",
        8 => "0o",
        16 => "0x",
        _ => "",
    };
    let mut digits = Vec::new();
    let base = u64::from(base);
    loop {
        digits.push(b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"[(value % base) as usize] as char);
        value /= base;
        if value == 0 {
            break;
        }
    }
    text(
        format!("{prefix}{}", digits.into_iter().rev().collect::<String>()),
        true,
    )
}

fn question(tokens: &[Token]) -> Option<Vec<Token>> {
    let lead = tokens.first()?.word().unwrap_or("").to_lowercase();
    let rest = &tokens[1..];
    if lead == "convert" {
        let rest: Vec<_> = rest
            .iter()
            .map(|token| {
                if token
                    .word()
                    .is_some_and(|word| word.eq_ignore_ascii_case("into"))
                {
                    Token::Word("to".into())
                } else {
                    token.clone()
                }
            })
            .collect();
        // Only a conversion or a currency pair follows `convert`; `convert 2+2` stays a search
        // (Tinycast/Features/Calculator/Model/CalcQuestion.swift:29).
        let currency = |token: &Token| {
            token
                .word()
                .and_then(expression::unit_named)
                .is_some_and(|unit| unit.currency.is_some())
        };
        let pair = rest.len() >= 3 && rest[rest.len() - 2..].iter().all(currency);
        return (tokens.len() >= 3 && (rest.iter().any(Token::connector) || pair)).then_some(rest);
    }
    if matches!(lead.as_str(), "exchange" | "rate") {
        let remaining = if lead == "exchange" {
            rest.strip_prefix(&[Token::Word("rate".into())])?
        } else {
            rest
        };
        let remaining = if matches!(
            remaining.first().and_then(Token::word),
            Some("for" | "from" | "of")
        ) {
            &remaining[1..]
        } else {
            remaining
        };
        if let [from, connector, to] = remaining
            && connector.connector()
            && [from, to]
                .iter()
                .all(|token| token.word().and_then(super::currencies::lookup).is_some())
        {
            return Some([&[Token::Number(1.0, false)], remaining].concat());
        }
    }
    let strip_words = |check: &Token| !matches!(check.word(), Some("is" | "are"));
    let clean: Vec<_> =
        if lead == "how" && matches!(rest.first().and_then(Token::word), Some("many" | "much")) {
            rest[1..]
                .iter()
                .filter(|token| strip_words(token))
                .cloned()
                .collect()
        } else {
            tokens.to_vec()
        };
    if let [target, connector, source @ ..] = clean.as_slice()
        && target.word().and_then(expression::unit_named).is_some()
        && (connector.word() == Some("in") || connector == &Token::Op('/'))
    {
        let mut source = source.to_vec();
        let first = source.first_mut()?;
        if matches!(first.word(), Some("a" | "an" | "one")) {
            *first = Token::Number(1.0, false)
        }
        if !matches!(first, Token::Number(..) | Token::Op('(')) {
            return None;
        }
        return Some([source, vec![Token::Word("to".into()), target.clone()]].concat());
    }
    for pattern in [
        &["is", "what", "in"][..],
        &["is", "what", "as"],
        &["is", "how", "many"],
        &["is", "how", "much", "in"],
    ] {
        if let Some(index) = tokens.windows(pattern.len()).position(|window| {
            window
                .iter()
                .zip(pattern)
                .all(|(token, word)| token.word() == Some(word))
        }) && index > 0
            && index + pattern.len() < tokens.len()
        {
            return Some(
                [
                    &tokens[..index],
                    &[Token::Word("to".into())],
                    &tokens[index + pattern.len()..],
                ]
                .concat(),
            );
        }
    }
    None
}

fn pace_in_minutes(query: &str) -> std::borrow::Cow<'_, str> {
    static PACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b([0-9]{1,2}):([0-5][0-9])(\s*min\s*/)").expect("built-in pace pattern")
    });
    if !query.contains(':') || !query.contains('/') {
        return query.into();
    }
    PACE.replace(query, |m: &regex::Captures<'_>| {
        let minutes = m[1].parse::<f64>().unwrap_or_default();
        let seconds = m[2].parse::<f64>().unwrap_or_default();
        format!("{}{}", copy_number(minutes + seconds / 60.0), &m[3])
    })
}

pub(super) fn card(
    expression: impl Into<String>,
    source: impl Into<String>,
    target: impl Into<String>,
    value: Value,
) -> Calculation {
    Calculation {
        expression: expression.into(),
        source_badge: Some(source.into()),
        target_badge: Some(target.into()),
        value,
        is_currency: false,
    }
}

fn error(query: &str, message: String) -> Calculation {
    Calculation {
        expression: query.to_owned(),
        source_badge: None,
        target_badge: None,
        value: Value::Error(message),
        is_currency: false,
    }
}

pub(super) fn text(copy: String, chainable: bool) -> Value {
    Value::Answer {
        display: copy.clone(),
        copy,
        chainable,
    }
}

pub(super) fn number(value: f64) -> Value {
    let copy = copy_number(value);
    Value::Answer {
        display: numeric_display(&copy, NumberFormat::ENGLISH),
        copy,
        chainable: true,
    }
}

pub(super) fn display(value: f64) -> String {
    numeric_display(&copy_number(value), NumberFormat::ENGLISH)
}

pub(super) fn collapse(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn pretty_op(op: char) -> char {
    match op {
        '*' => '×',
        '/' => '÷',
        _ => op,
    }
}

fn echo(query: &str) -> String {
    collapse(query).chars().map(pretty_op).collect()
}

fn spaced_echo(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| match token {
            Token::Number(value, _) => value.to_string(),
            Token::Integer(value, _) => value.to_string(),
            Token::Word(word) => word.clone(),
            Token::Op(op) => pretty_op(*op).to_string(),
            Token::Comma => ",".into(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn quantity_echo(tokens: &[Token]) -> String {
    let mut parts = Vec::<String>::new();
    let mut attached = true;
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        let mut add = |value: String, attach: bool| {
            if let Some(previous) = parts.last_mut().filter(|_| attached || attach) {
                previous.push_str(&value);
            } else {
                parts.push(value);
            }
            attached = false;
        };
        if let Some((word, amount)) = token
            .word()
            .zip(tokens.get(index + 1).and_then(Token::number))
            && units::lookup(word).is_none()
            && let Some((code, _)) = super::currencies::lookup(word)
        {
            add(copy_number(amount), false);
            add(code.into(), false);
            index += 2;
            continue;
        }
        let piece = match token {
            Token::Number(value, _) => copy_number(*value),
            Token::Integer(value, _) => value.to_string(),
            Token::Word(word) => {
                expression::unit_named(word).map_or_else(|| word.to_lowercase(), |unit| unit.symbol)
            }
            Token::Op(op) => match op {
                '≡' => "==".into(),
                '«' => "<<".into(),
                '»' => ">>".into(),
                '⊻' => "xor".into(),
                _ => pretty_op(*op).to_string(),
            },
            Token::Comma => ",".into(),
        };
        add(
            piece,
            matches!(token, Token::Op(')' | '%' | '!') | Token::Comma),
        );
        attached = matches!(token, Token::Op('('))
            || token.word().is_some_and(|word| {
                expression::is_function(&word.to_lowercase())
                    && tokens.get(index + 1) == Some(&Token::Op('('))
            })
            || matches!(token, Token::Op('-' | '+'))
                && (index == 0
                    || matches!(
                        &tokens[index - 1],
                        Token::Op('(' | '+' | '-' | '*' | '/' | '^') | Token::Comma
                    )
                    || matches!(tokens[index - 1].word(), Some("of")));
        index += 1;
    }
    parts.join(" ")
}

fn scientific_parts(value: f64) -> Option<(String, i32)> {
    if !value.is_finite() {
        return None;
    }
    let full = format!("{value:.9e}");
    let (mantissa, exponent) = full.split_once('e')?;
    let exponent = exponent.parse().ok()?;
    Some((
        mantissa.trim_end_matches('0').trim_end_matches('.').into(),
        exponent,
    ))
}

pub(super) fn copy_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0 {
        return format!("{value:.0}");
    }
    let Some((mantissa, exponent)) = scientific_parts(value) else {
        return value.to_string();
    };
    if !(-4..10).contains(&exponent) {
        return format!(
            "{mantissa}e{}{abs:02}",
            if exponent < 0 { '-' } else { '+' },
            abs = exponent.abs()
        );
    }
    let digits = (9 - exponent) as usize;
    format!("{value:.digits$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn money(amount: f64) -> String {
    let magnitude = amount.abs();
    if magnitude < 1e-9 {
        return "0.00".into();
    }
    if magnitude >= 0.01 {
        return format!("{amount:.2}");
    }
    let digits = (3.0 - magnitude.log10().floor()) as usize;
    format!("{amount:.digits$}")
        .trim_end_matches('0')
        .to_owned()
}
