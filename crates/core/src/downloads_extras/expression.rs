// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcExpressionParser.swift
// and CalcTokenizer.swift, commit 91ae75c93fda0e51fc14ce1ae7631f0f94dbfcf8,
// and CalcMath.swift, commit 6bf543fc6e2d7b4ef00726fcc4c492e471d116e6, AGPL-3.0-or-later.

use std::f64::consts::{E, PI, TAU};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::inline::Rates;
use super::{currencies, units};
use units::{Dimension, Unit};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Token {
    Number(f64, bool),
    Integer(u64, u32),
    Word(String),
    Op(char),
    Comma,
}

impl Token {
    pub(super) fn number(&self) -> Option<f64> {
        match self {
            Self::Number(value, _) => Some(*value),
            Self::Integer(value, _) => Some(*value as f64),
            _ => None,
        }
    }

    pub(super) fn word(&self) -> Option<&str> {
        if let Self::Word(word) = self {
            Some(word)
        } else {
            None
        }
    }

    pub(super) fn connector(&self) -> bool {
        self.word().is_some_and(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "to" | "in" | "as" | "->"
            )
        })
    }

    fn ends_operand(&self) -> bool {
        match self {
            Self::Number(..) | Self::Integer(..) | Self::Op(')' | '!' | '%') => true,
            Self::Word(word) => {
                !matches!(word.as_str(), "to" | "in" | "of" | "mod" | "power" | "and")
            }
            _ => false,
        }
    }
}

pub(super) fn tokenize(input: &str) -> Option<Vec<Token>> {
    let input: String = input.nfc().collect();
    let mut tokens = Vec::<Token>::new();
    let mut rest = input.as_str();
    let mut prior = None;
    let mut depth = 0;
    let mut function_depth = None;
    while let Some(ch) = rest.chars().next() {
        let next = &rest[ch.len_utf8()..];
        let operand = tokens.last().is_some_and(Token::ends_operand);
        let (token, tail) = if ch.is_whitespace() {
            prior = Some(ch);
            rest = next;
            continue;
        } else if let Some((number, tail)) =
            read_number(rest, function_depth.is_some(), tokens.last())
        {
            (number?, tail)
        } else if matches!(ch, 'x' | 'X')
            && operand
            && prior.is_some_and(|p: char| !p.is_alphabetic())
            && !next
                .get(..2)
                .is_some_and(|tail| tail.eq_ignore_ascii_case("or"))
            && currencies::lookup(letters(rest)).is_none()
            && !next
                .trim_start()
                .starts_with([')', '!', '%', '^', '/', ',', '=', '*', '×', '÷', '−', '→'])
            && (!next.is_empty() || prior.is_some_and(char::is_whitespace))
        {
            (Token::Op('*'), next)
        } else if ch.is_alphabetic() || matches!(ch, '°' | 'º') {
            let head = letters(rest);
            let name = word(rest);
            let tail = &rest[name.len()..];
            let lower = name.to_lowercase();
            if name.len() > head.len()
                && !head.is_empty()
                && units::lookup(name).is_none()
                && units::lookup(head).is_none()
                && currencies::lookup(head).is_some()
                && name[head.len()..].starts_with(|ch: char| ch.is_ascii_digit())
            {
                (Token::Word(head.to_lowercase()), &rest[head.len()..])
            } else if operand && let Some((op, tail)) = spoken_operator(&lower, tail) {
                if op == '²' || op == '³' {
                    tokens.push(Token::Op('^'));
                    (
                        Token::Number(if op == '²' { 2.0 } else { 3.0 }, false),
                        tail,
                    )
                } else {
                    (Token::Op(op), tail)
                }
            } else if let Some((compound, tail)) = compound_alias(name, tail) {
                (Token::Word(compound), tail)
            } else {
                let name = name.replace('²', "2").replace('³', "3");
                let name = if matches!(lower.as_str(), "squared" | "cubed")
                    && tail.trim_start().starts_with("root")
                {
                    lower.trim_end_matches('d').to_owned()
                } else {
                    name
                };
                (Token::Word(name), tail)
            }
        } else if let Some(code) = currencies::lookup(&ch.to_string()) {
            (Token::Word(code.0.to_owned()), next)
        } else if let Some(unit) =
            length_mark(ch).filter(|_| prior.is_some_and(|p| p.is_ascii_digit()))
        {
            (Token::Word(unit.into()), next)
        } else {
            if ch == '(' {
                if function_depth.is_none()
                    && tokens
                        .last()
                        .and_then(Token::word)
                        .is_some_and(|name| is_function(&name.to_lowercase()))
                {
                    function_depth = Some(depth);
                }
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if function_depth == Some(depth) {
                    function_depth = None;
                }
            }
            match rest.as_bytes() {
                [b'*', b'*', ..] => (Token::Op('^'), &rest[2..]),
                [b'<', b'<', ..] => (Token::Op('«'), &rest[2..]),
                [b'>', b'>', ..] => (Token::Op('»'), &rest[2..]),
                [b'=', b'=', ..] => (Token::Op('≡'), &rest[2..]),
                [b'!', b'=', ..] => (Token::Op('≠'), &rest[2..]),
                [b'<', b'=', ..] => (Token::Op('≤'), &rest[2..]),
                [b'>', b'=', ..] => (Token::Op('≥'), &rest[2..]),
                [b'-', b'>', ..] => (Token::Word("->".into()), &rest[2..]),
                _ => match ch {
                    '→' => (Token::Word("->".into()), next),
                    '−' => (Token::Op('-'), next),
                    '×' | '·' => (Token::Op('*'), next),
                    '÷' => (Token::Op('/'), next),
                    ',' => (Token::Comma, next),
                    '%' if matches!(
                        tokens.last(),
                        Some(Token::Number(..) | Token::Integer(..) | Token::Op(')'))
                    ) && prior.is_some_and(char::is_whitespace)
                        && next.trim_start().starts_with(|c: char| c.is_ascii_digit())
                        && !operand_has_percent(next) =>
                    {
                        (Token::Word("mod".into()), next)
                    }
                    '+' | '-' | '*' | '/' | '^' | '!' | '%' | '&' | '|' | '~' | '<' | '>' | '≤'
                    | '≥' | '≠' | '⊻' | '(' | ')' => (Token::Op(ch), next),
                    '=' if next.is_empty() => break,
                    _ => return None,
                },
            }
        };
        prior = rest[..rest.len() - tail.len()].chars().next_back();
        rest = tail;
        tokens.push(token);
    }
    Some(tokens)
}

fn letters(text: &str) -> &str {
    let end = text
        .find(|ch: char| !ch.is_alphabetic())
        .unwrap_or(text.len());
    &text[..end]
}

fn word(text: &str) -> &str {
    let end = text
        .find(|ch: char| {
            !ch.is_alphabetic()
                && !ch.is_ascii_digit()
                && !is_combining_mark(ch)
                && !matches!(ch, '°' | 'º' | '²' | '³')
        })
        .unwrap_or(text.len());
    &text[..end]
}

fn length_mark(ch: char) -> Option<&'static str> {
    match ch {
        '"' | '″' | '”' => Some("inch"),
        '\'' | '′' | '’' => Some("ft"),
        _ => None,
    }
}

fn compound_alias<'a>(head: &str, rest: &'a str) -> Option<(String, &'a str)> {
    let (separator, right) = if let Some(tail) = rest.strip_prefix('/') {
        ("/", tail.trim_start())
    } else if rest.starts_with(char::is_whitespace) {
        (" ", rest.trim_start())
    } else {
        return None;
    };
    let end = word(right).len();
    if end == 0 {
        return None;
    }
    let alias = format!("{head}{separator}{}", &right[..end])
        .replace('²', "2")
        .replace('³', "3");
    units::lookup(&alias).map(|_| (alias, &right[end..]))
}

fn spoken_operator<'a>(name: &str, rest: &'a str) -> Option<(char, &'a str)> {
    let after = |prefix: &str| {
        let tail = rest.trim_start().get(..prefix.len())?;
        let rem = &rest.trim_start()[tail.len()..];
        (tail.eq_ignore_ascii_case(prefix) && !rem.starts_with(char::is_alphabetic)).then_some(rem)
    };
    Some(match name {
        "per" if after("cent").is_some() => ('%', after("cent")?),
        "per" => ('/', rest),
        "percent" | "percentage" => ('%', rest),
        "plus" => ('+', rest),
        "minus" => ('-', rest),
        "times" => ('*', rest),
        "squared" if !rest.trim_start().starts_with("root") => ('²', rest),
        "cubed" if !rest.trim_start().starts_with("root") => ('³', rest),
        "divided" => ('/', after("by")?),
        "multiplied" => ('*', after("by")?),
        "exponent" => ('^', rest),
        "raised" => ('^', after("to the power of").or_else(|| after("to"))?),
        "to" => (
            '^',
            after("the power of").or_else(|| {
                after("the")
                    .filter(|tail| tail.trim_start().starts_with(|c: char| c.is_ascii_digit()))
            })?,
        ),
        _ => return None,
    })
}

fn read_number<'a>(
    text: &'a str,
    in_call: bool,
    previous: Option<&Token>,
) -> Option<(Option<Token>, &'a str)> {
    static FRACTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:([0-9]{1,15})\s+)?([0-9]{1,15})/([0-9]{1,15})")
            .expect("built-in fraction pattern")
    });
    static GROUPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[0-9]+(?:,[0-9]+)*(?:\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?")
            .expect("built-in number pattern")
    });
    static UNGROUPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?")
            .expect("built-in number pattern")
    });
    if !text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if let Some(prefix) = text.as_bytes().get(..2) {
        let radix = match prefix {
            b"0x" | b"0X" => 16,
            b"0b" | b"0B" => 2,
            b"0o" | b"0O" => 8,
            _ => 0,
        };
        if radix != 0 {
            let digits = text[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
            if let Ok(value) = u64::from_str_radix(&text[2..2 + digits], radix) {
                return Some((Some(Token::Integer(value, radix)), &text[2 + digits..]));
            }
        }
    }
    if let Some(parts) = FRACTION.captures(text) {
        let tail = &text[parts.get(0)?.end()..];
        let name = word(tail.trim_start());
        if tail.chars().next().and_then(length_mark).is_some()
            || units::lookup(name).is_some()
            || !name.is_empty() && compound_alias(name, &tail.trim_start()[name.len()..]).is_some()
        {
            let numerator: f64 = parts[2].parse().ok()?;
            let denominator: f64 = parts[3].parse().ok()?;
            let whole: f64 = parts.get(1).map_or("0", |m| m.as_str()).parse().ok()?;
            if denominator != 0.0 {
                return Some((
                    Some(Token::Number(whole + numerator / denominator, false)),
                    tail,
                ));
            }
        }
    }
    let pattern = if in_call { &*UNGROUPED } else { &*GROUPED };
    let captures = pattern.captures(text)?;
    let number = captures.get(0)?.as_str();
    let value = number.replace(',', "").parse::<f64>().ok()?;
    let rest = &text[number.len()..];
    let word = letters(rest.trim_start());
    let attached = letters(rest);
    let scale = match word.to_ascii_lowercase().as_str() {
        "thousand" => Some(1e3),
        "million" => Some(1e6),
        "billion" => Some(1e9),
        "trillion" => Some(1e12),
        "quadrillion" => Some(1e15),
        _ => None,
    }
    .filter(|_| !rest.trim_start()[word.len()..].starts_with(char::is_alphanumeric));
    let currency_first = previous
        .and_then(Token::word)
        .and_then(currencies::lookup)
        .is_some();
    let temperature = |after: &str| {
        ["to", "in", "->", "→"].into_iter().any(|connector| {
            after
                .trim_start()
                .strip_prefix(connector)
                .and_then(|target| units::lookup(target.trim()))
                .is_some_and(|unit| unit.category == "temperature")
        })
    };
    let (value, compact, tail) = if let Some(scale) = scale {
        (value * scale, true, &rest.trim_start()[word.len()..])
    } else if rest.starts_with(['k', 'K'])
        && !temperature(&rest[1..])
        && (attached.len() == 1 || currencies::lookup(&attached[1..]).is_some())
    {
        (value * 1e3, true, &rest[1..])
    } else if currency_first && matches!(attached, "m" | "M" | "b" | "B" | "bn" | "t" | "T" | "tn")
    {
        let scale = match attached {
            "m" | "M" => 1e6,
            "b" | "B" | "bn" => 1e9,
            _ => 1e12,
        };
        (value * scale, true, &rest[attached.len()..])
    } else {
        (value, captures.get(1).is_some(), rest)
    };
    Some((
        value.is_finite().then_some(Token::Number(value, compact)),
        tail,
    ))
}

#[derive(Clone, Debug)]
pub(super) struct Quantity {
    pub(super) amount: f64,
    pub(super) unit: Option<Unit>,
    pub(super) boolean: bool,
    percent: bool,
    fuel_ratio: bool,
}

impl Quantity {
    fn scalar(amount: f64) -> Self {
        Self {
            amount,
            unit: None,
            percent: false,
            boolean: false,
            fuel_ratio: false,
        }
    }

    pub(super) fn with_unit(amount: f64, unit: Unit) -> Self {
        Self {
            unit: Some(unit),
            ..Self::scalar(amount)
        }
    }

    pub(super) fn is_percent(&self) -> bool {
        self.percent
    }

    pub(super) fn effective(&self) -> f64 {
        if self.percent {
            self.amount / 100.0
        } else {
            self.amount
        }
    }
}

#[derive(Default)]
pub(super) struct Parser<'a> {
    pub(super) rates: Option<&'a Rates>,
    pub(super) operations: usize,
    pub(super) used_dimension: bool,
    pub(super) issue: Option<String>,
    pub(super) currency_codes: Vec<&'static str>,
    /// A currency per unit, such as `usd/gal`, that is shown as written and needs no rate.
    pub(super) currency_compound: bool,
}

impl Parser<'_> {
    pub(super) fn parse(&mut self, tokens: &[Token]) -> Option<Quantity> {
        let mut cursor = 0;
        let result = self.expression(tokens, &mut cursor, 0)?;
        (cursor == tokens.len() && result.effective().is_finite()).then_some(result)
    }

    fn scope(&mut self, tokens: &[Token]) -> Option<Quantity> {
        if let Some((source, target)) = conversion(tokens)
            && let Some(target) = unit_expression(target)
        {
            let value = unit_expression(source)
                .map(|unit| Quantity::with_unit(1.0, unit))
                .or_else(|| self.parse(source))?;
            self.operations += 1;
            return self.convert(value, target);
        }
        self.parse(tokens)
    }

    fn expression(
        &mut self,
        tokens: &[Token],
        cursor: &mut usize,
        minimum: u8,
    ) -> Option<Quantity> {
        let mut left = self.operand(tokens, cursor)?;
        while let Some(token) = tokens.get(*cursor) {
            if minimum <= 15
                && token.connector()
                && let Some((target, end)) = unit_prefix(tokens, *cursor + 1)
                && let Some(Token::Op(next)) = tokens.get(end)
                && precedence(*next).is_some()
            {
                *cursor = end;
                self.operations += 1;
                left = self.convert(left, target)?;
                continue;
            }
            let (op, implicit, power) = match token {
                Token::Op(op) if precedence(*op).is_some() => (*op, false, precedence(*op)?),
                Token::Word(word) if word.eq_ignore_ascii_case("mod") => ('%', false, 20),
                Token::Word(word) if word.eq_ignore_ascii_case("power") => ('^', false, 30),
                Token::Word(word) if word.eq_ignore_ascii_case("xor") => ('⊻', false, 6),
                Token::Word(word) if word.eq_ignore_ascii_case("of") => ('*', false, 20),
                Token::Op('(') => ('*', true, 20),
                Token::Word(word)
                    if constant(&word.to_lowercase()).is_some()
                        || is_function(&word.to_lowercase())
                        || matches!(word.to_lowercase().as_str(), "square" | "cube" | "root") =>
                {
                    ('*', true, 20)
                }
                Token::Number(..) | Token::Integer(..) if left.unit.is_some() => ('+', true, 24),
                Token::Word(word)
                    if left.unit.is_some()
                        && currencies::lookup(word).is_some()
                        && tokens.get(*cursor + 1).and_then(Token::number).is_some() =>
                {
                    ('+', true, 24)
                }
                _ => break,
            };
            if power < minimum {
                break;
            }
            *cursor += usize::from(!implicit);
            let right = self.expression(tokens, cursor, power + u8::from(op != '^'))?;
            left = self.apply(op, left, right, implicit)?;
            self.operations += 1;
        }
        Some(left)
    }

    fn operand(&mut self, tokens: &[Token], cursor: &mut usize) -> Option<Quantity> {
        let start = *cursor;
        let token = tokens.get(start)?;
        *cursor += 1;
        let mut quantity = match token {
            Token::Number(value, _) => Quantity::scalar(*value),
            Token::Integer(value, _) => Quantity::scalar(*value as f64),
            Token::Op(op @ ('+' | '-' | '~')) => {
                let mut value = self.expression(tokens, cursor, 25)?;
                if value.boolean {
                    return None;
                }
                self.operations += 1;
                match op {
                    '-' => {
                        value.amount = -value.effective();
                        value.percent = false;
                    }
                    '~' if value.unit.is_none() => {
                        value = Quantity::scalar(bitwise('~', value.effective(), 0.0)?)
                    }
                    '~' => return None,
                    _ => (),
                }
                value
            }
            Token::Op('(') => {
                let end = bracket(tokens, *cursor, false)?;
                let result = self.scope(&tokens[*cursor..end])?;
                *cursor = end + 1;
                result
            }
            Token::Word(word) => {
                let name = word.to_lowercase();
                if let Some(value) = constant(&name) {
                    Quantity::scalar(value)
                } else if matches!(name.as_str(), "square" | "cube")
                    && word_at(tokens, *cursor, "root")
                {
                    *cursor += 1 + usize::from(word_at(tokens, *cursor + 1, "of"));
                    self.operations += 1;
                    power(
                        self.operand(tokens, cursor)?,
                        if name == "square" { 0.5 } else { 1.0 / 3.0 },
                    )?
                } else if name == "root" && !matches!(tokens.get(*cursor), Some(Token::Op('('))) {
                    let degree = tokens.get(*cursor)?.number()?;
                    if degree < 2.0 || degree.fract() != 0.0 || !word_at(tokens, *cursor + 1, "of")
                    {
                        return None;
                    }
                    *cursor += 2;
                    self.operations += 1;
                    power(self.operand(tokens, cursor)?, 1.0 / degree)?
                } else if is_function(&name) {
                    self.function(&name, tokens, cursor)?
                } else if start > 0
                    && tokens.get(start - 1) == Some(&Token::Op('/'))
                    && let Some(unit) = units::lookup(word)
                {
                    self.record(&unit);
                    Quantity::with_unit(1.0, unit)
                } else {
                    let unit = unit_named(word)?;
                    if unit.category != "currency" {
                        return None;
                    }
                    let value = tokens.get(*cursor)?.number()?;
                    *cursor += 1;
                    self.record(&unit);
                    Quantity::with_unit(value, unit)
                }
            }
            _ => return None,
        };
        while let Some(token) = tokens.get(*cursor) {
            match token {
                Token::Word(word)
                    if quantity.unit.is_none() && !quantity.percent && !quantity.boolean =>
                {
                    let Some(unit) = unit_named(word) else { break };
                    self.record(&unit);
                    quantity.unit = Some(unit);
                    *cursor += 1;
                }
                Token::Op(op @ ('*' | '/'))
                    if quantity.unit.is_some()
                        && tokens.get(*cursor + 1).and_then(Token::word).is_some() =>
                {
                    let Some((right, end)) = unit_factor(tokens, *cursor + 1) else {
                        break;
                    };
                    if tokens.get(end).and_then(Token::number).is_some() {
                        break;
                    }
                    let Some(unit) = quantity.unit.as_ref()?.combine(&right, *op == '/') else {
                        break;
                    };
                    self.record(&unit);
                    self.currency_compound |= unit.currency.is_some();
                    if unit.dimension == Some(Dimension::default()) {
                        quantity.amount *= unit.factor;
                        quantity.unit = None;
                        self.operations += 1;
                    } else {
                        quantity.unit = Some(unit);
                    }
                    *cursor = end;
                }
                Token::Op('%')
                    if quantity.unit.is_none() && !quantity.boolean && !quantity.percent =>
                {
                    quantity.percent = true;
                    self.operations += 1;
                    *cursor += 1;
                }
                Token::Op('!')
                    if quantity.unit.is_none() && !quantity.boolean && !quantity.percent =>
                {
                    let number = quantity.amount;
                    if !(0.0..=170.0).contains(&number) || number.fract() != 0.0 {
                        return None;
                    }
                    quantity.amount = (2..=number as u32).map(f64::from).product();
                    self.operations += 1;
                    *cursor += 1;
                }
                _ => break,
            }
        }
        Some(quantity)
    }

    fn function(&mut self, name: &str, tokens: &[Token], cursor: &mut usize) -> Option<Quantity> {
        self.operations += 1;
        if tokens.get(*cursor) == Some(&Token::Op('(')) && multi_function(name) {
            *cursor += 1;
            let mut values = Vec::new();
            loop {
                let end = bracket(tokens, *cursor, true)?;
                values.push(self.scope(&tokens[*cursor..end])?);
                *cursor = end + 1;
                if tokens[end] == Token::Op(')') {
                    break;
                }
            }
            let first = values.first()?;
            let keeps_unit = matches!(
                name,
                "hypot"
                    | "round"
                    | "min"
                    | "max"
                    | "sum"
                    | "avg"
                    | "mean"
                    | "average"
                    | "median"
                    | "stddev"
                    | "stdev"
            );
            let mut numbers = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                numbers.push(if keeps_unit && !(name == "round" && index == 1) {
                    self.comparable(value, first)?
                } else if value.unit.is_none() && !value.boolean {
                    value.effective()
                } else {
                    return None;
                });
            }
            return Some(Quantity {
                amount: math(name, &numbers)?,
                unit: keeps_unit.then(|| first.unit.clone()).flatten(),
                boolean: false,
                percent: false,
                fuel_ratio: false,
            });
        }
        let argument = self.operand(tokens, cursor)?;
        if argument.boolean {
            return None;
        }
        if name == "log" && word_at(tokens, *cursor, "base") {
            *cursor += 1;
            let base = self.operand(tokens, cursor)?;
            if argument.unit.is_some() || base.unit.is_some() || base.boolean {
                return None;
            }
            return Some(Quantity::scalar(math(
                name,
                &[argument.effective(), base.effective()],
            )?));
        }
        let Some(unit) = &argument.unit else {
            return Some(Quantity::scalar(math(name, &[argument.effective()])?));
        };
        match name {
            "sin" | "cos" | "tan" | "cot" | "sec" | "csc" if unit.category == "angle" => Some(
                Quantity::scalar(math(name, &[argument.amount * unit.factor])?),
            ),
            "sqrt" => power(argument, 0.5),
            "cbrt" => power(argument, 1.0 / 3.0),
            "abs" | "floor" | "ceil" | "round" | "trunc" => Some(Quantity {
                amount: math(name, &[argument.amount])?,
                ..argument
            }),
            _ => None,
        }
    }

    fn apply(
        &mut self,
        op: char,
        left: Quantity,
        right: Quantity,
        implicit: bool,
    ) -> Option<Quantity> {
        if left.boolean || right.boolean {
            return None;
        }
        let a = left.effective();
        let b = right.effective();
        let scalar = || left.unit.is_none() && right.unit.is_none();
        let result = match op {
            '≡' | '≠' | '<' | '>' | '≤' | '≥' => {
                let b = self.comparable(&right, &left)?;
                let result = match op {
                    '≡' => a == b,
                    '≠' => a != b,
                    '<' => a < b,
                    '>' => a > b,
                    '≤' => a <= b,
                    _ => a >= b,
                };
                Quantity {
                    boolean: true,
                    ..Quantity::scalar(if result { 1.0 } else { 0.0 })
                }
            }
            '&' | '|' | '⊻' | '«' | '»' if scalar() => Quantity::scalar(bitwise(op, a, b)?),
            '%' if scalar() => Quantity::scalar(a % b),
            '^' if right.unit.is_none() => return power(left, b),
            '+' | '-' => {
                let sign = if op == '+' { 1.0 } else { -1.0 };
                if right.percent {
                    Quantity {
                        amount: a * (1.0 + sign * b),
                        percent: false,
                        ..left
                    }
                } else if let (Some(lhs), Some(rhs)) = (&left.unit, &right.unit) {
                    if !lhs.compatible(rhs) {
                        let verb = if op == '+' { "add" } else { "subtract" };
                        return self.fail(format!(
                            "Cannot {verb} {} and {}.",
                            units::label(lhs.category),
                            units::label(rhs.category)
                        ));
                    }
                    if lhs.category == "temperature" && lhs.symbol != rhs.symbol {
                        return self.fail("Cannot combine temperatures with different units.");
                    }
                    if implicit {
                        Quantity::with_unit(
                            a + sign * self.convert_amount(b, rhs, lhs)?,
                            lhs.clone(),
                        )
                    } else {
                        Quantity::with_unit(
                            self.convert_amount(a, lhs, rhs)? + sign * b,
                            rhs.clone(),
                        )
                    }
                } else {
                    if implicit {
                        return None;
                    }
                    Quantity {
                        unit: left.unit.or(right.unit),
                        ..Quantity::scalar(a + sign * b)
                    }
                }
            }
            '*' | '/' => {
                let divide = op == '/';
                if divide && b == 0.0 {
                    return None;
                }
                match (left.unit, right.unit) {
                    (Some(lhs), Some(rhs)) => {
                        if divide
                            && lhs.compatible(&rhs)
                            && lhs.currency.is_some() == rhs.currency.is_some()
                        {
                            if lhs.category == "temperature" {
                                return self
                                    .fail("Division of temperature values is not supported.");
                            }
                            let denominator = self.convert_amount(b, &rhs, &lhs)?;
                            Quantity::scalar(a / denominator)
                        } else {
                            let fuel_ratio = divide
                                && matches!(
                                    (lhs.category, rhs.category),
                                    ("volume", "length") | ("length", "volume")
                                );
                            let Some(candidate) = lhs.combine(&rhs, divide) else {
                                let verb = if divide { "Division" } else { "Multiplication" };
                                return self.fail(format!(
                                    "{verb} of these unit values is not supported."
                                ));
                            };
                            let dimension = candidate.dimension?;
                            let base = if divide {
                                None
                            } else {
                                units::accrued(&lhs, &rhs)
                            };
                            let chosen = base
                                .or_else(|| {
                                    candidate
                                        .currency
                                        .filter(|_| dimension.currency().abs() == 1.0)
                                        .and_then(|code| {
                                            let money = unit_named(code)?;
                                            (money.dimension == Some(dimension)).then_some(money)
                                        })
                                })
                                .or_else(|| units::base(dimension))
                                .unwrap_or_else(|| candidate.clone());
                            if dimension == Dimension::default() {
                                Quantity::scalar(
                                    (if divide { a / b } else { a * b }) * candidate.factor,
                                )
                            } else {
                                Quantity {
                                    fuel_ratio,
                                    ..Quantity::with_unit(
                                        (if divide { a / b } else { a * b }) * candidate.factor
                                            / chosen.factor,
                                        chosen,
                                    )
                                }
                            }
                        }
                    }
                    (None, Some(rhs)) if divide => {
                        let inverse = rhs.raised(-1.0)?;
                        let chosen =
                            units::base(inverse.dimension?).unwrap_or_else(|| inverse.clone());
                        Quantity::with_unit(a / b * inverse.factor / chosen.factor, chosen)
                    }
                    (lhs, rhs) => Quantity {
                        unit: lhs.or(rhs),
                        ..Quantity::scalar(if divide { a / b } else { a * b })
                    },
                }
            }
            _ => return None,
        };
        result.amount.is_finite().then_some(result)
    }

    pub(super) fn convert(&mut self, value: Quantity, target: Unit) -> Option<Quantity> {
        let from = value.unit.as_ref()?;
        let amount = if value.fuel_ratio
            && matches!(target.category, "fuelEconomy" | "fuelConsumption")
            && from
                .dimension
                .zip(target.dimension)
                .is_some_and(|(from, to)| from.combined(to, 1.0) == Dimension::default())
        {
            let amount = 1.0 / (value.effective() * from.factor) / target.factor;
            if !amount.is_finite() {
                return None;
            }
            amount
        } else {
            self.convert_amount(value.effective(), from, &target)?
        };
        Some(Quantity::with_unit(amount, target))
    }

    fn convert_amount(&mut self, amount: f64, from: &Unit, to: &Unit) -> Option<f64> {
        let angle_distance = std::f64::consts::PI / (1852.0 * 10_800.0);
        let output = if from.category == "angle" && to.symbol == "nmi" {
            amount * from.factor / angle_distance / to.factor
        } else if from.symbol == "nmi" && to.category == "angle" {
            amount * from.factor * angle_distance / to.factor
        } else if reciprocal(from, to) {
            1.0 / (amount * from.factor) / to.factor
        } else {
            if !from.compatible(to) {
                return self.fail(format!(
                    "Cannot convert {} to {}.",
                    units::label(from.category),
                    units::label(to.category)
                ));
            }
            let rate = if let (Some(from_code), Some(to_code)) = (from.currency, to.currency) {
                if from_code == to_code {
                    1.0
                } else {
                    let from_rate = self.rate(from_code)?;
                    let to_rate = self.rate(to_code)?;
                    (to_rate / from_rate).powf(from.dimension?.currency())
                }
            } else {
                1.0
            };
            (amount * from.factor + from.offset - to.offset) / to.factor * rate
        };
        output.is_finite().then_some(
            if from.category == "temperature" && output.abs() < f64::EPSILON {
                0.0
            } else {
                output
            },
        )
    }

    pub(super) fn rate(&mut self, code: &'static str) -> Option<f64> {
        let Some(rates) = self.rates else {
            return self.fail("Exchange rates unavailable — check your connection.");
        };
        rates
            .rate(code)
            .or_else(|| self.fail(format!("No exchange rate for {code}.")))
    }

    fn record(&mut self, unit: &Unit) {
        self.used_dimension = true;
        if let Some(code) = unit.currency
            && !self.currency_codes.contains(&code)
        {
            self.currency_codes.push(code);
        }
    }

    fn comparable(&mut self, value: &Quantity, reference: &Quantity) -> Option<f64> {
        if value.boolean || reference.boolean {
            return None;
        }
        match (&value.unit, &reference.unit) {
            (None, None) => Some(value.effective()),
            (Some(from), Some(to)) if from.compatible(to) => {
                self.convert_amount(value.effective(), from, to)
            }
            _ => self.fail("Cannot compare values with different dimensions."),
        }
    }

    fn fail<T>(&mut self, message: impl Into<String>) -> Option<T> {
        self.issue = Some(message.into());
        None
    }
}

/// Whether the number after a spaced `%` carries its own `%`, which makes the first one a
/// percent too: `12 % 5%` (Tinycast/Features/Calculator/Model/CalcTokenizer.swift:366).
fn operand_has_percent(after: &str) -> bool {
    after
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
        .trim_start()
        .starts_with('%')
}

pub(super) fn reciprocal(from: &Unit, to: &Unit) -> bool {
    let inverse = from
        .dimension
        .zip(to.dimension)
        .is_some_and(|(lhs, rhs)| lhs.combined(rhs, 1.0) == Dimension::default());
    let fuel = |unit: &Unit| matches!(unit.category, "fuelEconomy" | "fuelConsumption");
    let pace = |unit: &Unit| {
        unit.dimension
            == units::lookup("m/s")
                .and_then(|speed| speed.dimension)
                .map(|dim| dim.raised(-1.0))
    };
    inverse
        && (fuel(from) && fuel(to)
            || from.category == "speed" && pace(to)
            || to.category == "speed" && pace(from))
}

fn power(value: Quantity, exponent: f64) -> Option<Quantity> {
    let base = value.effective();
    let root = 1.0 / exponent;
    let amount = if base < 0.0 && root.fract() == 0.0 && root % 2.0 != 0.0 {
        -(-base).powf(exponent)
    } else {
        base.powf(exponent)
    };
    if !amount.is_finite() {
        return None;
    }
    if let Some(unit) = value.unit {
        let raised = unit.raised(exponent)?;
        let dim = raised.dimension?;
        if dim == Dimension::default() {
            return Some(Quantity::scalar(amount * raised.factor));
        }
        let choice = units::base(dim).unwrap_or_else(|| raised.clone());
        return Some(Quantity::with_unit(
            amount * raised.factor / choice.factor,
            choice,
        ));
    }
    Some(Quantity::scalar(amount))
}

fn word_at(tokens: &[Token], index: usize, expected: &str) -> bool {
    tokens
        .get(index)
        .and_then(Token::word)
        .is_some_and(|word| word.eq_ignore_ascii_case(expected))
}

fn bracket(tokens: &[Token], start: usize, allow_comma: bool) -> Option<usize> {
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token {
            Token::Op('(') => depth += 1,
            Token::Op(')') if depth == 0 => return Some(index),
            Token::Op(')') => depth -= 1,
            Token::Comma if depth == 0 && allow_comma => return Some(index),
            _ => (),
        }
    }
    None
}

pub(super) fn conversion(tokens: &[Token]) -> Option<(&[Token], &[Token])> {
    let mut depth = 0;
    let mut candidate = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Op('(') => depth += 1,
            Token::Op(')') => depth -= 1,
            _ if token.connector() && depth == 0 && index > 0 && index + 1 < tokens.len() => {
                candidate = Some((&tokens[..index], &tokens[index + 1..]));
            }
            _ => (),
        }
    }
    candidate
}

pub(super) fn unit_named(word: &str) -> Option<Unit> {
    units::lookup(word)
        .or_else(|| currencies::lookup(word).map(|(code, name)| Unit::money(code, name)))
}

pub(super) fn unit_expression(tokens: &[Token]) -> Option<Unit> {
    let (unit, end) = unit_prefix(tokens, 0)?;
    (end == tokens.len()).then_some(unit)
}

fn unit_prefix(tokens: &[Token], mut index: usize) -> Option<(Unit, usize)> {
    let (mut unit, end) = unit_factor(tokens, index)?;
    index = end;
    while let Some(Token::Op(op @ ('*' | '/'))) = tokens.get(index) {
        let Some((right, next)) = unit_factor(tokens, index + 1) else {
            break;
        };
        unit = unit.combine(&right, *op == '/')?;
        index = next;
    }
    Some((unit, index))
}

fn unit_factor(tokens: &[Token], mut index: usize) -> Option<(Unit, usize)> {
    let mut unit;
    if tokens.get(index) == Some(&Token::Op('(')) {
        let (inner, end) = unit_prefix(tokens, index + 1)?;
        if tokens.get(end) != Some(&Token::Op(')')) {
            return None;
        }
        unit = inner;
        index = end + 1;
    } else {
        unit = unit_named(tokens.get(index)?.word()?)?;
        index += 1;
    }
    if tokens.get(index) == Some(&Token::Op('^')) {
        index += 1;
        let negative = tokens.get(index) == Some(&Token::Op('-'));
        index += usize::from(negative);
        let exponent = tokens.get(index)?.number()?;
        if exponent > 16.0 {
            return None;
        }
        unit = unit.raised(if negative { -exponent } else { exponent })?;
        index += 1;
    }
    Some((unit, index))
}

fn precedence(op: char) -> Option<u8> {
    Some(match op {
        '≡' | '≠' | '<' | '>' | '≤' | '≥' => 2,
        '|' => 5,
        '⊻' => 6,
        '&' => 7,
        '«' | '»' => 8,
        '+' | '-' => 10,
        '*' | '/' => 20,
        '^' => 30,
        _ => return None,
    })
}

fn integer(value: f64) -> Option<i64> {
    (value.abs() < 9_007_199_254_740_992.0 && value.fract() == 0.0).then_some(value as i64)
}

fn bitwise(op: char, lhs: f64, rhs: f64) -> Option<f64> {
    let a = integer(lhs)?;
    let b = integer(rhs)?;
    let shifted = |value: i64, left| {
        let shift = u32::try_from(b).ok()?;
        if left {
            let result = value.checked_shl(shift)?;
            (result >> shift == value).then_some(result)
        } else {
            value.checked_shr(shift)
        }
    };
    let result = match op {
        '&' => a & b,
        '|' => a | b,
        '⊻' => a ^ b,
        '~' => !a,
        '«' => shifted(a, true)?,
        '»' => shifted(a, false)?,
        _ => return None,
    };
    integer(result as f64).map(|value| value as f64)
}

fn constant(name: &str) -> Option<f64> {
    Some(match name {
        "pi" | "π" => PI,
        "e" => E,
        "tau" | "τ" => TAU,
        "phi" => (1.0 + 5.0_f64.sqrt()) / 2.0,
        "half" => 0.5,
        _ => return None,
    })
}

fn unary_function(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "sqrt" => f64::sqrt,
        "cbrt" => f64::cbrt,
        "log" => f64::log10,
        "log2" => f64::log2,
        "ln" => f64::ln,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "cot" => |x| 1.0 / x.tan(),
        "sec" => |x| 1.0 / x.cos(),
        "csc" => |x| 1.0 / x.sin(),
        "asin" | "arcsin" => f64::asin,
        "acos" | "arccos" => f64::acos,
        "atan" | "arctan" => f64::atan,
        "sinh" => f64::sinh,
        "cosh" => f64::cosh,
        "tanh" => f64::tanh,
        "asinh" => f64::asinh,
        "acosh" => f64::acosh,
        "atanh" => f64::atanh,
        "exp" => f64::exp,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "trunc" => f64::trunc,
        "sign" => |x| if x == 0.0 { 0.0 } else { x.signum() },
        _ => return None,
    })
}

fn multi_function(name: &str) -> bool {
    matches!(
        name,
        "hypot"
            | "round"
            | "log"
            | "gcd"
            | "lcm"
            | "atan2"
            | "pow"
            | "root"
            | "fmod"
            | "min"
            | "max"
            | "sum"
            | "avg"
            | "mean"
            | "average"
            | "median"
            | "count"
            | "stddev"
            | "stdev"
    )
}

pub(super) fn is_function(name: &str) -> bool {
    multi_function(name) || unary_function(name).is_some()
}

pub(super) fn math(name: &str, values: &[f64]) -> Option<f64> {
    let first = *values.first()?;
    if values.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let mean = || {
        values
            .iter()
            .map(|value| value / values.len() as f64)
            .sum::<f64>()
    };
    let result = match name {
        "min" => values.iter().copied().fold(first, f64::min),
        "max" => values.iter().copied().fold(first, f64::max),
        "sum" => values.iter().sum(),
        "avg" | "mean" | "average" => mean(),
        "median" => {
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            let mid = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[mid - 1] + sorted[mid]) / 2.0
            } else {
                sorted[mid]
            }
        }
        "count" => values.len() as f64,
        "stddev" | "stdev" if values.len() >= 2 => {
            let mean = mean();
            (values
                .iter()
                .map(|value| (value - mean).powi(2))
                .sum::<f64>()
                / (values.len() - 1) as f64)
                .sqrt()
        }
        "hypot" => values.iter().copied().fold(0.0, f64::hypot),
        "gcd" | "lcm" => {
            let mut result = if name == "gcd" { 0 } else { 1_i64 };
            for &value in values {
                let value = integer(value)?.abs();
                let (mut a, mut b) = (result, value);
                while b != 0 {
                    (a, b) = (b, a % b)
                }
                result = if name == "gcd" {
                    a
                } else if a == 0 {
                    0
                } else {
                    (result / a).checked_mul(value)?
                };
            }
            integer(result as f64)? as f64
        }
        _ => match values {
            [value] => unary_function(name)?(*value),
            &[a, b] => match name {
                "round" if b.fract() == 0.0 && b.abs() <= 308.0 => {
                    let factor = 10.0_f64.powf(b);
                    if (a * factor).is_finite() {
                        (a * factor).round() / factor
                    } else {
                        a
                    }
                }
                "log" if a > 0.0 && b > 0.0 && b != 1.0 => a.log(b),
                "atan2" => a.atan2(b),
                "pow" => a.powf(b),
                "fmod" => a % b,
                "root" if b != 0.0 => power(Quantity::scalar(a), 1.0 / b)?.amount,
                _ => return None,
            },
            _ => return None,
        },
    };
    result.is_finite().then_some(result)
}
