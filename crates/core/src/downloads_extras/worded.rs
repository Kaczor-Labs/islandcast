// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcPercent.swift,
// CalcSplit.swift and CalcGrowth.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

use super::calculator::{card, collapse, copy_number, display, measured, solve, text};
use super::expression::{Parser, Quantity, Token, conversion, unit_expression, unit_named};
use super::inline::{Calculation, Rates, Value};

pub(super) fn percentages(
    tokens: &[Token],
    query: &str,
    rates: Option<&Rates>,
) -> Option<Calculation> {
    let clean = without_comment(tokens);
    if let Some((value, title)) = adjusted(&clean)
        .or_else(|| proportion(&clean))
        .or_else(|| taxed(&clean))
    {
        return Some(quantity_card(query, title, &value));
    }
    if let Some((percent, title)) =
        percentage(&clean, rates).or_else(|| proportion_percent(&clean, rates))
    {
        if percent.is_finite() {
            return Some(card(
                collapse(query),
                "Expression",
                title,
                Value::Answer {
                    display: format!("{}%", display(percent)),
                    copy: format!("{}%", copy_number(percent)),
                    chainable: true,
                },
            ));
        }
        return None;
    }
    let parts = operands(&clean, "ratio of _ to _")?;
    let a = scalar(parts[0])?;
    let b = scalar(parts[1])?;
    if a.fract() != 0.0 || b.fract() != 0.0 || a.abs() > 1e15 || b.abs() > 1e15 {
        return None;
    }
    let (mut divisor, mut next) = (a.abs(), b.abs());
    while next > 0.0 {
        (divisor, next) = (next, divisor % next);
    }
    if divisor == 0.0 {
        return None;
    }
    Some(card(
        collapse(query),
        "Expression",
        "Ratio",
        text(
            format!("{} : {}", display(a / divisor), display(b / divisor)),
            false,
        ),
    ))
}

fn without_comment(tokens: &[Token]) -> Vec<Token> {
    let mut tokens = tokens.to_vec();
    if let Some(index) = tokens.windows(2).position(|pair| {
        matches!(pair[0].word(), Some("sales")) && matches!(pair[1].word(), Some("tax"))
    }) {
        tokens.remove(index);
    }
    if let Some(index) = tokens.iter().position(|token| *token == Token::Op('%'))
        && let Some(next) = tokens
            .get(index + 1)
            .and_then(Token::word)
            .map(str::to_lowercase)
        && let Some(relation) = tokens
            .get(index + 2)
            .and_then(Token::word)
            .map(str::to_lowercase)
        && !matches!(
            next.as_str(),
            "tip"
                | "of"
                | "on"
                | "off"
                | "is"
                | "what"
                | "with"
                | "change"
                | "increase"
                | "decrease"
                | "after"
        )
        && unit_named(&next).is_none()
        && !(matches!(next.as_str(), "tax" | "vat" | "gst") && relation == "in")
        && matches!(relation.as_str(), "of" | "on" | "off" | "in")
    {
        tokens.remove(index + 1);
    }
    tokens
}

#[derive(Clone, Copy)]
enum Adjustment {
    Share,
    Discount,
    Increase,
    Original,
    OriginalDiscount,
    OriginalIncrease,
    IncludedTax,
}

fn adjusted(tokens: &[Token]) -> Option<(Quantity, &'static str)> {
    use Adjustment::*;
    const RULES: &[(&str, &str, usize, Adjustment)] = &[
        ("_ % tip on _", "Tip", 1, Share),
        ("_ % tip of _", "Tip", 1, Share),
        ("_ % off of _", "Discounted", 1, Discount),
        ("_ % off _", "Discounted", 1, Discount),
        ("take _ % off _", "Discounted", 1, Discount),
        ("_ % of _", "Result", 1, Share),
        ("_ % from _", "Result", 1, Share),
        ("_ % on _", "Increased", 1, Increase),
        ("_ is _ % of what", "Total", 0, Original),
        ("_ is _ % off what", "Total", 0, OriginalDiscount),
        ("_ is _ % on what", "Total", 0, OriginalIncrease),
        ("_ % of what is _", "Total", 1, Original),
        ("_ % off what is _", "Total", 1, OriginalDiscount),
        ("_ % on what is _", "Total", 1, OriginalIncrease),
        ("_ % tax in _", "Tax", 1, IncludedTax),
        ("_ % vat in _", "Tax", 1, IncludedTax),
        ("_ % gst in _", "Tax", 1, IncludedTax),
        ("_ % increase from _", "Increased", 1, Increase),
        ("_ % increase on _", "Increased", 1, Increase),
        ("_ % increase of _", "Increased", 1, Increase),
        ("_ % decrease from _", "Decreased", 1, Discount),
        ("_ % decrease on _", "Decreased", 1, Discount),
        ("_ % decrease of _", "Decreased", 1, Discount),
    ];
    RULES
        .iter()
        .find_map(|&(rule, title, amount_index, adjustment)| {
            let parts = operands(tokens, rule)?;
            let mut amount = value(parts[amount_index], None)?;
            if amount.is_percent() {
                return None;
            }
            let ratio = scalar(parts[1 - amount_index])? / 100.0;
            amount.amount *= match adjustment {
                Share => ratio,
                Discount => 1.0 - ratio,
                Increase => 1.0 + ratio,
                Original => ratio.recip(),
                OriginalDiscount => (1.0 - ratio).recip(),
                OriginalIncrease => (1.0 + ratio).recip(),
                IncludedTax => ratio / (1.0 + ratio),
            };
            amount.amount.is_finite().then_some((amount, title))
        })
}

fn taxed(tokens: &[Token]) -> Option<(Quantity, &'static str)> {
    let (tax, rest) = tokens.split_last()?;
    if !matches!(tax.word(), Some("tax" | "vat" | "gst"))
        || !matches!(rest.last(), Some(Token::Op('%')))
    {
        return None;
    }
    let value = value(rest, None)?;
    (!value.is_percent()).then_some((value, "Total"))
}

#[derive(Clone, Copy)]
enum Ratio {
    Share,
    Discount,
    Increase,
    ReverseIncrease,
    Together,
    After,
    Number,
}

fn percentage(tokens: &[Token], rates: Option<&Rates>) -> Option<(f64, &'static str)> {
    use Ratio::*;
    const RULES: &[(&str, Ratio)] = &[
        ("_ as % of _", Share),
        ("_ as a % of _", Share),
        ("_ is what % of _", Share),
        ("_ is what % off _", Discount),
        ("_ is what % on _", Increase),
        ("_ to _ is what %", ReverseIncrease),
        ("_ to _ as %", ReverseIncrease),
        ("what % is _ of _", Share),
        ("_ is % of _", Share),
        ("_ is what % with _", Together),
        ("_ as % with _", Together),
        ("_ out of _", Share),
        ("_ as discount off _", Discount),
        ("_ is what discount off _", Discount),
        ("% change from _ to _", ReverseIncrease),
        ("% increase from _ to _", ReverseIncrease),
        ("% decrease from _ to _", ReverseIncrease),
        ("what % change is _ to _", ReverseIncrease),
        ("_ as % after adding _", After),
        ("_ as % after _", After),
        ("_ is what % after adding _", After),
        ("_ is what % after _", After),
        ("_ as %", Number),
        ("_ is what %", Number),
        ("_ is what % _", Share),
        ("_ as % _", Share),
    ];
    RULES.iter().find_map(|&(rule, operation)| {
        let parts = operands(tokens, rule)?;
        let percent = match operation {
            Share => ratio(parts[0], parts[1], rates)? * 100.0,
            Discount => 100.0 - ratio(parts[0], parts[1], rates)? * 100.0,
            Increase => ratio(parts[0], parts[1], rates)? * 100.0 - 100.0,
            ReverseIncrease => ratio(parts[1], parts[0], rates)? * 100.0 - 100.0,
            Together => ratio(parts[0], &binary(parts[0], '+', parts[1]), rates)? * 100.0,
            After => ratio(parts[1], &binary(parts[0], '-', parts[1]), rates)? * 100.0,
            Number => scalar(parts[0])? * 100.0,
        };
        let badge = if matches!(operation, Discount | Increase | ReverseIncrease | After) {
            "Percent Change"
        } else {
            "Percentage"
        };
        percent.is_finite().then_some((percent, badge))
    })
}

fn proportion_parts(
    tokens: &[Token],
    percent: bool,
) -> Option<(Vec<Token>, Vec<Token>, Vec<Token>)> {
    let clean: Vec<_> = tokens
        .iter()
        .enumerate()
        .filter(|(index, token)| {
            **token != Token::Comma && !(*index == 0 && token.word() == Some("if"))
        })
        .map(|(_, token)| token.clone())
        .collect();
    let (a, b) = if percent {
        ("_ is _ % what is _ %", "_ % is _ what is _ %")
    } else {
        ("_ is _ % what is _", "_ % is _ what is _")
    };
    if let Some(parts) = operands(&clean, a) {
        return Some((parts[0].to_vec(), parts[1].to_vec(), parts[2].to_vec()));
    }
    let parts = operands(&clean, b)?;
    Some((parts[1].to_vec(), parts[0].to_vec(), parts[2].to_vec()))
}

fn proportion(tokens: &[Token]) -> Option<(Quantity, &'static str)> {
    let (known, fraction, asked) = proportion_parts(tokens, true)?;
    let mut amount = value(&known, None)?;
    if amount.is_percent() {
        return None;
    }
    amount.amount *= scalar(&asked)? / scalar(&fraction)?;
    amount.amount.is_finite().then_some((amount, "Proportion"))
}

fn proportion_percent(tokens: &[Token], rates: Option<&Rates>) -> Option<(f64, &'static str)> {
    let (known, fraction, asked) = proportion_parts(tokens, false)?;
    Some((
        ratio(&asked, &known, rates)? * scalar(&fraction)?,
        "Percentage",
    ))
}

pub(super) fn split(
    query: &str,
    region: Option<&str>,
    rates: Option<&Rates>,
) -> Option<Calculation> {
    if query.len() > 512 || !query.bytes().any(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let words: Vec<_> = query.split_whitespace().collect();
    let lower: Vec<_> = words.iter().map(|word| word.to_lowercase()).collect();
    let joiner = |word| matches!(word, "between" | "among" | "by" | "into" | "in");
    let headcount = |word| {
        matches!(
            word,
            "people" | "persons" | "person" | "ways" | "way" | "guests" | "friends" | "diners"
        )
    };
    let (amount, mut tail) = if lower.first().is_some_and(|word| word == "split") {
        let index = lower
            .iter()
            .enumerate()
            .skip(2)
            .find(|(_, word)| joiner(word.as_str()))?
            .0;
        (&words[1..index], &lower[index + 1..])
    } else if let Some(index) = lower
        .iter()
        .position(|word| matches!(word.as_str(), "split" | "between" | "among"))
    {
        let mut tail = &lower[index + 1..];
        if tail.first().is_some_and(|word| joiner(word)) {
            tail = &tail[1..]
        }
        (&words[..index], tail)
    } else if lower.len() >= 4
        && headcount(lower.last()?.as_str())
        && matches!(lower[lower.len() - 3].as_str(), "/" | "÷")
    {
        (&words[..words.len() - 3], &lower[lower.len() - 2..])
    } else {
        return None;
    };
    if tail.last().is_some_and(|word| headcount(word)) {
        tail = &tail[..tail.len() - 1]
    }
    let [count] = tail else { return None };
    let count = count
        .parse::<u32>()
        .ok()
        .filter(|count| (1..=10_000).contains(count))?;
    let tokens = super::expression::tokenize(&amount.join(" "))?;
    if let Some((mut value, _)) = adjusted(&without_comment(&tokens)) {
        value.amount /= f64::from(count);
        return Some(quantity_card(query, "Per Person", &value));
    }
    let (left, right) = conversion(&tokens)
        .map_or((tokens.as_slice(), &[][..]), |(left, right)| {
            (left, &tokens[left.len()..left.len() + right.len() + 1])
        });
    let divided = [
        &[Token::Op('(')][..],
        left,
        &[
            Token::Op(')'),
            Token::Op('/'),
            Token::Number(f64::from(count), false),
        ],
        right,
    ]
    .concat();
    let mut answer = solve(&divided, query, region, rates, true)?;
    if !matches!(
        answer.value,
        Value::Answer {
            chainable: true,
            ..
        }
    ) {
        return None;
    }
    answer.expression = collapse(query);
    answer.target_badge = Some("Per Person".into());
    Some(answer)
}

pub(super) fn growth(tokens: &[Token], query: &str) -> Option<Calculation> {
    for modifier in ["", " growth", " decay"] {
        let compound = format!("_ after _ at _ %{modifier} every _");
        if let Some(parts) = operands(tokens, &compound)
            && let Some(mut amount) = value(parts[0], None)
            && !amount.is_percent()
            && let Some(percent) = scalar(parts[2])
            && let Some(periods) = ratio(parts[1], parts[3], None)
            && periods >= 0.0
        {
            amount.amount *= (1.0 + signed_rate(percent, modifier)).powf(periods);
            if amount.amount.is_finite() {
                return Some(quantity_card(query, "Future Value", &amount));
            }
        }
        if let [Token::Word(lead), start, tail @ ..] = tokens
            && start.word() == Some("from")
            && (lead == "time" || unit_named(lead).is_some_and(|unit| unit.category == "time"))
        {
            let rule = format!("_ to _ at _ %{modifier} every _");
            if let Some(parts) = operands(tail, &rule) {
                let rate = signed_rate(scalar(parts[2])?, modifier);
                let growth = ratio(parts[1], parts[0], None)?;
                if rate <= -1.0 || rate == 0.0 || growth <= 0.0 {
                    return None;
                }
                return duration(query, lead, growth.ln() / rate.ln_1p(), parts[3]);
            }
            if modifier.is_empty()
                && let Some(parts) = operands(tail, "_ to _ at _ every _")
            {
                return duration(
                    query,
                    lead,
                    ratio(&binary(parts[1], '-', parts[0]), parts[2], None)?,
                    parts[3],
                );
            }
        }
    }
    for (name, sign) in [("growth", 1.0), ("decay", -1.0)] {
        let rule = format!("{name} every _ from _ to _ over _");
        if let Some(parts) = operands(tokens, &rule) {
            let change = ratio(parts[2], parts[1], None)?;
            let periods = ratio(parts[3], parts[0], None)?;
            if change <= 0.0 || periods <= 0.0 {
                return None;
            }
            let result = (change.powf(periods.recip()) - 1.0) * sign * 100.0;
            return result.is_finite().then(|| {
                card(
                    collapse(query),
                    "Expression",
                    "Growth Rate",
                    Value::Answer {
                        display: format!("{}%", display(result)),
                        copy: format!("{}%", copy_number(result)),
                        chainable: true,
                    },
                )
            });
        }
    }
    None
}

fn signed_rate(percent: f64, modifier: &str) -> f64 {
    match modifier {
        " growth" => percent.abs() / 100.0,
        " decay" => -percent.abs() / 100.0,
        _ => percent / 100.0,
    }
}

fn duration(query: &str, lead: &str, periods: f64, tokens: &[Token]) -> Option<Calculation> {
    if !periods.is_finite() || periods < 0.0 {
        return None;
    }
    let mut period = grouped_value(tokens, None)?;
    if period.unit.as_ref()?.category != "time" {
        return None;
    }
    period.amount *= periods;
    if lead != "time" {
        period = Parser::default().convert(period, unit_named(lead)?)?;
    }
    Some(quantity_card(query, "Duration", &period))
}

fn quantity_card(query: &str, title: &str, amount: &Quantity) -> Calculation {
    card(collapse(query), "Expression", title, measured(amount)).with_currency(
        amount
            .unit
            .as_ref()
            .is_some_and(|unit| unit.category == "currency"),
    )
}

pub(super) fn value(tokens: &[Token], rates: Option<&Rates>) -> Option<Quantity> {
    Parser {
        rates,
        ..Parser::default()
    }
    .parse(tokens)
    .filter(|value| !value.boolean)
}

pub(super) fn scalar(tokens: &[Token]) -> Option<f64> {
    let number = value(tokens, None)?;
    number.unit.is_none().then(|| number.effective())
}

fn grouped_value(tokens: &[Token], rates: Option<&Rates>) -> Option<Quantity> {
    unit_expression(tokens)
        .map(|unit| Quantity::with_unit(1.0, unit))
        .or_else(|| value(tokens, rates))
}

pub(super) fn binary(a: &[Token], op: char, b: &[Token]) -> Vec<Token> {
    [
        &[Token::Op('(')][..],
        a,
        &[Token::Op(')'), Token::Op(op), Token::Op('(')],
        b,
        &[Token::Op(')')],
    ]
    .concat()
}

fn ratio(a: &[Token], b: &[Token], rates: Option<&Rates>) -> Option<f64> {
    let literal = |tokens: &[Token]| {
        grouped_value(tokens, rates).map(|q| {
            let mut token = vec![Token::Number(q.effective(), false)];
            if let Some(unit) = q.unit
                && let Some(mut units) = super::expression::tokenize(&unit.symbol)
            {
                token.append(&mut units);
            }
            token
        })
    };
    let b = if unit_expression(b).is_some() {
        literal(b)?
    } else {
        b.to_vec()
    };
    let a = if unit_expression(a).is_some() {
        literal(a)?
    } else {
        a.to_vec()
    };
    let ratio = value(&binary(&a, '/', &b), rates)?;
    ratio.unit.is_none().then(|| ratio.effective())
}

/// Fixed words and operator tokens match whole tokens; `_` takes one complete operand.
pub(super) fn operands<'a>(tokens: &'a [Token], pattern: &str) -> Option<Vec<&'a [Token]>> {
    let pattern: Vec<_> = pattern.split_whitespace().collect();
    let mut output = Vec::new();
    let mut offset = 0;
    for (index, word) in pattern.iter().enumerate() {
        if *word != "_" {
            if !matches_token(tokens.get(offset)?, word) {
                return None;
            }
            offset += 1;
            continue;
        }
        let end = if let Some(next) = pattern.get(index + 1) {
            let mut depth = 0;
            (offset..tokens.len()).find(|&cursor| {
                let token = &tokens[cursor];
                if *token == Token::Op('(') {
                    depth += 1
                } else if *token == Token::Op(')') {
                    depth -= 1
                }
                depth == 0 && cursor > offset && matches_token(token, next)
            })?
        } else {
            tokens.len()
        };
        if end <= offset {
            return None;
        }
        output.push(&tokens[offset..end]);
        offset = end;
    }
    (offset == tokens.len()).then_some(output)
}

fn matches_token(token: &Token, expected: &str) -> bool {
    match token {
        Token::Op(op) => {
            expected.len() == op.len_utf8() && expected.starts_with(*op)
                || matches!(
                    (op, expected),
                    ('/', "per") | ('*', "times") | ('-', "minus") | ('+', "plus")
                )
        }
        Token::Word(word) => word.eq_ignore_ascii_case(expected),
        _ => false,
    }
}
