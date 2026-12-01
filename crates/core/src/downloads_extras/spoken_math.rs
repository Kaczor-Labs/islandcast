// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcSpokenMath.swift
// and CalcRounding.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

use super::calculator::{card, collapse, copy_number, display, measured, number, text};
use super::expression::{Token, math};
use super::inline::{Calculation, Value};
use super::worded::{binary, operands, scalar, value};

pub(super) fn evaluate(tokens: &[Token], query: &str) -> Option<Calculation> {
    rounded(tokens, query)
        .or_else(|| fraction(tokens, query))
        .or_else(|| remainder(tokens, query))
        .or_else(|| prime(tokens, query))
        .or_else(|| clamp(tokens, query))
        .or_else(|| root(tokens, query))
        .or_else(|| proportion(tokens, query))
        .or_else(|| arrangements(tokens, query))
        .or_else(|| logarithm(tokens, query))
        .or_else(|| multiplier(tokens, query))
}

fn answer(query: &str, badge: &str, result: Value) -> Option<Calculation> {
    Some(card(collapse(query), "Expression", badge, result))
}

fn first_match<'a>(tokens: &'a [Token], patterns: &[&str]) -> Option<Vec<&'a [Token]>> {
    patterns
        .iter()
        .find_map(|pattern| operands(tokens, pattern))
}

fn remainder(tokens: &[Token], query: &str) -> Option<Calculation> {
    let parts = operands(tokens, "remainder of _ / _")?;
    let result = scalar(parts[0])? % scalar(parts[1])?;
    result
        .is_finite()
        .then(|| card(collapse(query), "Expression", "Remainder", number(result)))
}

fn prime(tokens: &[Token], query: &str) -> Option<Calculation> {
    let parts = first_match(
        tokens,
        &[
            "is _ a prime number",
            "is _ a prime",
            "is _ prime",
            "is prime _",
        ],
    )?;
    let candidate = scalar(parts[0])?;
    if !(0.0..=9_007_199_254_740_992.0).contains(&candidate) || candidate.fract() != 0.0 {
        return None;
    }
    answer(
        query,
        "Prime Number",
        text(is_prime(candidate as u64).to_string(), false),
    )
}

fn is_prime(n: u64) -> bool {
    const BASES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
    if n < 2 {
        return false;
    }
    if let Some(base) = BASES.into_iter().find(|base| n.is_multiple_of(*base)) {
        return n == base;
    }
    let twos = (n - 1).trailing_zeros();
    let odd = (n - 1) >> twos;
    let multiply = |a, b| ((u128::from(a) * u128::from(b)) % u128::from(n)) as u64;
    'witnesses: for base in BASES {
        let (mut base, mut exponent, mut value) = (base % n, odd, 1);
        while exponent != 0 {
            if exponent & 1 == 1 {
                value = multiply(value, base)
            }
            base = multiply(base, base);
            exponent >>= 1;
        }
        if value == 1 || value == n - 1 {
            continue;
        }
        for _ in 1..twos {
            value = multiply(value, value);
            if value == n - 1 {
                continue 'witnesses;
            }
        }
        return false;
    }
    true
}

fn clamp(tokens: &[Token], query: &str) -> Option<Calculation> {
    let parts =
        first_match(tokens, &["clamp _ between _ and _", "clamp _ from _ to _"]).or_else(|| {
            let [lead, rest @ ..] = tokens else {
                return None;
            };
            (lead.word() == Some("clamp")
                && rest.len() == 3
                && rest.iter().all(|token| token.number().is_some()))
            .then(|| rest.iter().map(std::slice::from_ref).collect())
        })?;
    if value(&binary(parts[2], '-', parts[1]), None)?.amount < 0.0 {
        return None;
    }
    let max = Token::Word("max".into());
    let min = Token::Word("min".into());
    let expression = [
        &[max, Token::Op('(')][..],
        parts[1],
        &[Token::Comma, min, Token::Op('(')],
        parts[0],
        &[Token::Comma],
        parts[2],
        &[Token::Op(')'), Token::Op(')')],
    ]
    .concat();
    let clamped = value(&expression, None)?;
    answer(query, "Clamped", measured(&clamped))
}

fn root(tokens: &[Token], query: &str) -> Option<Calculation> {
    let parts = operands(tokens, "_ root of _")?;
    let degree = scalar(parts[0])?;
    if degree < 2.0 || degree.fract() != 0.0 {
        return None;
    }
    answer(
        query,
        "Root",
        number(math("root", &[scalar(parts[1])?, degree])?),
    )
}

fn proportion(tokens: &[Token], query: &str) -> Option<Calculation> {
    let missing_third = [
        "_ is to _ as what is to _",
        "_ to _ as what to _",
        "_ to _ is what to _",
    ];
    let missing_fourth = [
        "_ is to _ as _ is to what",
        "_ to _ as _ to what",
        "_ to _ is _ to what",
    ];
    let (a, b, factor) = if let Some(parts) = first_match(tokens, &missing_third) {
        (parts[0], parts[1], parts[2])
    } else {
        let parts = first_match(tokens, &missing_fourth)?;
        (parts[1], parts[0], parts[2])
    };
    let product = binary(&binary(a, '*', factor), '/', b);
    answer(query, "Proportion", measured(&value(&product, None)?))
}

fn arrangements(tokens: &[Token], query: &str) -> Option<Calculation> {
    let patterns = [
        ("_ combinations of _", true, true),
        ("_ combination of _", true, true),
        ("_ permutations of _", false, true),
        ("_ permutation of _", false, true),
        ("_ choose _", true, false),
        ("_ combination _", true, false),
        ("_ permutation _", false, false),
    ];
    let (parts, choose, reverse) = patterns
        .iter()
        .find_map(|&(rule, choose, reverse)| Some((operands(tokens, rule)?, choose, reverse)))?;
    let n = scalar(parts[usize::from(reverse)])?;
    let k = scalar(parts[usize::from(!reverse)])?;
    if n.fract() != 0.0 || k.fract() != 0.0 || k < 0.0 || n < k || n > 1e15 {
        return None;
    }
    let mut result = 1.0;
    let steps = if choose { k.min(n - k) } else { k } as u64;
    for step in 0..steps {
        result *= n - step as f64;
        if choose {
            result /= (step + 1) as f64
        }
        if !result.is_finite() {
            return None;
        }
    }
    if choose {
        result = result.round()
    }
    answer(
        query,
        if choose {
            "Combinations"
        } else {
            "Permutations"
        },
        number(result),
    )
}

fn logarithm(tokens: &[Token], query: &str) -> Option<Calculation> {
    let value_first = [
        "logarithm _ base _",
        "logarithm of _ to base _",
        "logarithm of _ with base _",
        "_ is _ ^ what",
        "_ is _ to what power",
    ];
    let base_first = [
        "logarithm base _ of _",
        "log base _ of _",
        "logarithm _ of _",
        "_ to what power is _",
        "_ to what ^ is _",
        "_ with what power is _",
        "_ with what ^ is _",
    ];
    let result = value_first
        .into_iter()
        .map(|pattern| (pattern, 0))
        .chain(base_first.into_iter().map(|pattern| (pattern, 1)))
        .find_map(|(pattern, first)| {
            let parts = operands(tokens, pattern)?;
            math("log", &[scalar(parts[first])?, scalar(parts[1 - first])?])
        })?;
    answer(query, "Logarithm", number(result))
}

fn multiplier(tokens: &[Token], query: &str) -> Option<Calculation> {
    for lead in ["as multiplier", "as a multiplier", "is what multiplier"] {
        for (relation, scale, shift) in [("of", 1.0, 0.0), ("on", 1.0, -1.0), ("off", -1.0, 1.0)] {
            if let Some(parts) = operands(tokens, &format!("_ {lead} {relation} _"))
                && let Some(ratio) = scalar(&binary(parts[0], '/', parts[1]))
            {
                return multiplier_card(query, ratio * scale + shift);
            }
        }
        if let Some(parts) = operands(tokens, &format!("_ to _ {lead}"))
            && let Some(ratio) = scalar(&binary(parts[1], '/', parts[0]))
        {
            return multiplier_card(query, ratio);
        }
    }
    None
}

pub(super) fn multiplier_card(query: &str, value: f64) -> Option<Calculation> {
    answer(
        query,
        "Multiplier",
        Value::Answer {
            display: format!("{}x", display(value)),
            copy: format!("{}x", copy_number(value)),
            chainable: false,
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Up,
    Down,
}

fn direction(tokens: &mut &[Token]) -> Option<Direction> {
    let (head, rest) = tokens.split_first()?;
    let value = match head.word()? {
        "up" => Direction::Up,
        "down" => Direction::Down,
        _ => return None,
    };
    *tokens = rest;
    Some(value)
}

fn rounded(mut tokens: &[Token], query: &str) -> Option<Calculation> {
    let leading = tokens.first()?.word() == Some("round");
    let mut rule = None;
    if leading {
        tokens = &tokens[1..];
        rule = direction(&mut tokens);
    }
    let end = tokens.iter().position(|token| match token.word() {
        Some("rounded" | "to") => true,
        Some("up" | "down") => leading,
        _ => false,
    })?;
    let mut amount = value(&tokens[..end], None)?;
    if amount.is_percent() {
        return None;
    }
    let named = tokens[end].word() == Some("rounded");
    let mut tail = &tokens[end + usize::from(named)..];
    if named || leading && tail.first().and_then(Token::word) != Some("to") {
        if rule.is_some() {
            return None;
        }
        rule = direction(&mut tail);
    }
    let precision = if tail.is_empty() {
        if rule.is_none() && !named {
            return None;
        }
        Precision::Step(1.0)
    } else {
        let (to, tail) = tail.split_first()?;
        if to.word() != Some("to") {
            return None;
        }
        precision(tail, &mut rule)?
    };
    let round = |scaled: f64| match rule {
        Some(Direction::Up) => scaled.ceil(),
        Some(Direction::Down) => scaled.floor(),
        None => scaled.round(),
    };
    amount.amount = match precision {
        Precision::Step(step) => round(amount.amount / step) * step,
        // Multiplying by a power of ten keeps ties exact: `1.15 * 10` is 11.5, `1.15 / 0.1` is not.
        Precision::Decimals(places) => {
            let scale = 10.0_f64.powi(places);
            round(amount.amount * scale) / scale
        }
    };
    if !amount.amount.is_finite() {
        return None;
    }
    answer(query, "Rounded", measured(&amount))
}

/// A rounding target: a step such as `nearest 5`, or a number of decimal places such as `2 dp`.
enum Precision {
    Step(f64),
    Decimals(i32),
}

fn precision(mut tokens: &[Token], rule: &mut Option<Direction>) -> Option<Precision> {
    if tokens.first().and_then(Token::word) == Some("the") {
        tokens = &tokens[1..]
    }
    let (head, tail) = tokens.split_first()?;
    match head.word() {
        Some("nearest") => (),
        Some(word @ ("next" | "last")) => {
            let implied = if word == "next" {
                Direction::Up
            } else {
                Direction::Down
            };
            if rule.is_some_and(|existing| existing != implied) {
                return None;
            }
            *rule = Some(implied);
        }
        _ => {
            if rule.is_some()
                && let Some(step) = scalar(tokens).filter(|step| *step > 0.0)
            {
                return Some(Precision::Step(step));
            }
            let places = head.number()?;
            if !(0.0..=15.0).contains(&places) || places.fract() != 0.0 {
                return None;
            }
            let listed: Vec<_> = tail.iter().map(Token::word).collect::<Option<_>>()?;
            if !matches!(
                listed.as_slice(),
                ["dp" | "digit" | "digits" | "decimal" | "decimals" | "places"]
                    | ["decimal", "places" | "place" | "point" | "points"]
            ) {
                return None;
            }
            return Some(Precision::Decimals(places as i32));
        }
    }
    if let [word] = tail
        && let Some(word) = word.word()
    {
        return Some(Precision::Step(match word {
            "ten" => 10.0,
            "hundred" => 100.0,
            "thousand" => 1000.0,
            "million" => 1e6,
            "half" => 0.5,
            "third" => 1.0 / 3.0,
            "quarter" => 0.25,
            "tenth" => 0.1,
            "hundredth" => 0.01,
            "thousandth" => 0.001,
            _ => return None,
        }));
    }
    if let [number, suffix] = tail
        && matches!(suffix.word(), Some("st" | "nd" | "rd" | "th"))
    {
        return number
            .number()
            .filter(|value| *value >= 2.0)
            .map(|value| Precision::Step(value.recip()));
    }
    scalar(tail).filter(|step| *step > 0.0).map(Precision::Step)
}

fn fraction(tokens: &[Token], query: &str) -> Option<Calculation> {
    let (operand, target) = super::expression::conversion(tokens)?;
    let words: Vec<_> = target.iter().map(Token::word).collect::<Option<_>>()?;
    let mixed = match words.as_slice() {
        ["fraction" | "frac" | "improper"]
        | ["a" | "improper", "fraction"]
        | ["an", "improper", "fraction"] => false,
        ["mixed"] | ["mixed", "number" | "fraction"] | ["a", "mixed", "number" | "fraction"] => {
            true
        }
        _ => return None,
    };
    let value = scalar(operand)?;
    let (numerator, denominator) = simplest_fraction(value)?;
    let written = if denominator == 1 {
        numerator.to_string()
    } else if mixed && numerator.abs() > denominator {
        let sign = if numerator < 0 { "-" } else { "" };
        format!(
            "{sign}{} {}/{denominator}",
            numerator.abs() / denominator,
            numerator.abs() % denominator
        )
    } else {
        format!("{numerator}/{denominator}")
    };
    answer(query, "Fraction", text(written, true))
}

fn simplest_fraction(value: f64) -> Option<(i64, i64)> {
    if !value.is_finite() || value.abs() >= 1e9 {
        return None;
    }
    let target = value.abs();
    let (mut previous_numerator, mut numerator) = (0.0, 1.0);
    let (mut previous_denominator, mut denominator) = (1.0, 0.0);
    let mut rest = target;
    for _ in 0..32 {
        let whole = rest.floor();
        (previous_numerator, numerator) = (numerator, whole * numerator + previous_numerator);
        (previous_denominator, denominator) =
            (denominator, whole * denominator + previous_denominator);
        if denominator > 10000.0 {
            return None;
        }
        if (numerator / denominator - target).abs() <= 1e-9 * target.max(1.0) {
            let sign = if value < 0.0 { -1 } else { 1 };
            return Some((sign * numerator as i64, denominator as i64));
        }
        rest = (rest - whole).recip();
        if !rest.is_finite() {
            return None;
        }
    }
    None
}
