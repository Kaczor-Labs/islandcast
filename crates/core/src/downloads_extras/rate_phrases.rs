// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcRatePhrases.swift
// and CalcFinance.swift, commit ea30b309809b1337a7716c4239a28a119d831fc5,
// AGPL-3.0-or-later.

use super::calculator::{card, collapse, copy_number, display, measured, text, timespan};
use super::expression::{Token, unit_named};
use super::inline::{Calculation, Value};
use super::worded::{binary, operands, scalar, value};

pub(super) fn evaluate(tokens: &[Token], query: &str) -> Option<Calculation> {
    finance(tokens, query)
        .or_else(|| transfer(tokens, query))
        .or_else(|| playback(tokens, query))
        .or_else(|| per_unit(tokens, query))
        .or_else(|| accrued(tokens, query))
}

fn transfer(tokens: &[Token], query: &str) -> Option<Calculation> {
    let (verb, rest) = tokens.split_first()?;
    if !matches!(
        verb.word(),
        Some(
            "download"
                | "downloading"
                | "upload"
                | "uploading"
                | "transfer"
                | "transferring"
                | "send"
                | "sending"
        )
    ) {
        return None;
    }
    let parts = operands(rest, "_ at _")?;
    let duration = value(&binary(parts[0], '/', parts[1]), None)?;
    let seconds = duration.amount * duration.unit.filter(|unit| unit.category == "time")?.factor;
    (seconds.is_finite() && seconds >= 0.0).then(|| {
        card(
            collapse(query),
            "Expression",
            "Duration",
            text(timespan(seconds), true),
        )
    })
}

fn playback(tokens: &[Token], query: &str) -> Option<Calculation> {
    let at = tokens
        .iter()
        .rposition(|token| token.word() == Some("at"))?;
    let mut speed = &tokens[at + 1..];
    if speed.last().and_then(Token::word) == Some("speed") {
        speed = &speed[..speed.len() - 1]
    }
    let [factor, multiplication] = speed else {
        return None;
    };
    let factor = factor.number().filter(|factor| *factor > 0.0)?;
    if multiplication.word() != Some("x") && *multiplication != Token::Op('*') {
        return None;
    }
    let mut head = &tokens[..at];
    let saved = head
        .get(..2)
        .is_some_and(|pair| pair[0].word() == Some("time") && pair[1].word() == Some("saved"));
    if saved {
        head = &head[2..];
        if matches!(head.first().and_then(Token::word), Some("for" | "on")) {
            head = &head[1..]
        }
    }
    let mut duration = value(head, None)?;
    if duration.unit.as_ref()?.category != "time" {
        return None;
    }
    duration.amount *= if saved {
        1.0 - factor.recip()
    } else {
        factor.recip()
    };
    // A tiny speed overflows the duration; no card then
    // (Tinycast/Features/Calculator/Model/CalcRatePhrases.swift:76).
    if !duration.amount.is_finite() {
        return None;
    }
    Some(card(
        collapse(query),
        "Expression",
        if saved { "Time Saved" } else { "Duration" },
        measured(&duration),
    ))
}

fn per_unit(tokens: &[Token], query: &str) -> Option<Calculation> {
    let parts = ["_ is what / _", "_ is how much / _", "_ as / _"]
        .into_iter()
        .find_map(|pattern| operands(tokens, pattern))?;
    let [target] = parts[1] else { return None };
    let unit = unit_named(target.word()?).filter(|unit| unit.category == "time")?;
    let rate = value(parts[0], None)?;
    if rate.unit?.dimension?.time() >= 0.0 {
        return None;
    }
    let amount = value(
        &binary(parts[0], '*', &[Token::Number(1.0, false), target.clone()]),
        None,
    )?;
    let Value::Answer { display, copy, .. } = measured(&amount) else {
        return None;
    };
    Some(
        card(
            collapse(query),
            "Expression",
            "Rate",
            Value::Answer {
                display: format!("{display}/{}", unit.symbol),
                copy: format!("{copy}/{}", unit.symbol),
                chainable: false,
            },
        )
        .with_currency(amount.unit.is_some_and(|unit| unit.category == "currency")),
    )
}

fn accrued(tokens: &[Token], query: &str) -> Option<Calculation> {
    let parts = operands(tokens, "_ for _")?;
    let rate = value(parts[0], None)?;
    if rate.unit?.dimension?.time() >= 0.0 || value(parts[1], None)?.unit?.category != "time" {
        return None;
    }
    let amount = value(&binary(parts[0], '*', parts[1]), None)?;
    Some(
        card(collapse(query), "Expression", "Total", measured(&amount))
            .with_currency(amount.unit.is_some_and(|unit| unit.category == "currency")),
    )
}

fn years(tokens: &[Token]) -> Option<f64> {
    let duration = value(tokens, None)?;
    let unit = duration.unit.filter(|unit| unit.category == "time")?;
    Some(duration.amount * unit.factor / unit_named("yr")?.factor)
}

fn finance(mut tokens: &[Token], query: &str) -> Option<Calculation> {
    if let Some(result) = investment_return(tokens, query) {
        return Some(result);
    }
    if let Some(parts) = operands(tokens, "investment required for _ at _ %") {
        let rate = scalar(parts[1]).filter(|rate| *rate > 0.0)?;
        let mut amount = value(
            &binary(
                parts[0],
                '*',
                &[Token::Number(1.0, false), Token::Word("yr".into())],
            ),
            None,
        )?;
        amount.amount /= rate / 100.0;
        return finance_card(query, "Investment", &amount);
    }
    let mut mode = "Future Value";
    let leads = ["interest on", "present value of", "interest repayment on"];
    for (lead, badge) in leads
        .into_iter()
        .zip(["Interest", "Present Value", "Total Interest"])
    {
        if let Some(rest) = strip_words(tokens, lead) {
            mode = badge;
            tokens = rest;
            break;
        }
    }
    'frequency: for (kind, badges) in [
        ("monthly", ["Monthly Payment", "Monthly Interest"]),
        ("annual", ["Annual Payment", "Annual Interest"]),
        ("yearly", ["Annual Payment", "Annual Interest"]),
        ("total", ["Total Payment", "Total Interest"]),
    ] {
        for (ending, index) in [
            ("payment on", 0),
            ("payments on", 0),
            ("repayment on", 0),
            ("repayments on", 0),
            ("interest on", 1),
            ("interest repayment on", 1),
        ] {
            if let Some(rest) = strip_words(tokens, &format!("{kind} {ending}")) {
                mode = badges[index];
                tokens = rest;
                break 'frequency;
            }
        }
    }
    let periods = if let [.., marker, name] = tokens
        && matches!(marker.word(), Some("compounding" | "compounded"))
        && let Some(number) = name.word().and_then(compounding)
    {
        tokens = &tokens[..tokens.len() - 2];
        number
    } else {
        1.0
    };
    let normalized: Vec<_> = tokens
        .iter()
        .map(|token| {
            if matches!(token.word(), Some("after" | "over")) {
                Token::Word("for".into())
            } else {
                token.clone()
            }
        })
        .collect();
    let (principal, term, rate) = if let Some(parts) = operands(&normalized, "_ for _ at _ %") {
        (parts[0], parts[1], parts[2])
    } else {
        let parts = operands(&normalized, "_ at _ % for _")?;
        (parts[0], parts[2], parts[1])
    };
    let mut amount = value(principal, None)?;
    if amount.is_percent() {
        return None;
    }
    let years = years(term).filter(|years| *years > 0.0 && *years <= 1000.0)?;
    let rate = scalar(rate)? / 100.0;
    let factor = if matches!(mode, "Future Value" | "Present Value" | "Interest") {
        let growth = (1.0 + rate / periods).powf(periods * years);
        match mode {
            "Future Value" => growth,
            "Present Value" => growth.recip(),
            _ => growth - 1.0,
        }
    } else {
        let months = years * 12.0;
        let rate = rate / 12.0;
        let monthly = if rate == 0.0 {
            months.recip()
        } else {
            rate / (1.0 - (1.0 + rate).powf(-months))
        };
        let duration = if mode.starts_with("Monthly") {
            1.0
        } else if mode.starts_with("Annual") {
            12.0
        } else {
            months
        };
        if mode.ends_with("Interest") {
            (monthly * months - 1.0) * duration / months
        } else {
            monthly * duration
        }
    };
    amount.amount *= factor;
    finance_card(query, mode, &amount)
}

fn finance_card(
    query: &str,
    badge: &str,
    amount: &super::expression::Quantity,
) -> Option<Calculation> {
    amount.amount.is_finite().then(|| {
        card(collapse(query), "Expression", badge, measured(amount)).with_currency(
            amount
                .unit
                .as_ref()
                .is_some_and(|unit| unit.category == "currency"),
        )
    })
}

fn compounding(name: &str) -> Option<f64> {
    Some(match name {
        "daily" => 365.0,
        "weekly" => 52.0,
        "monthly" => 12.0,
        "quarterly" => 4.0,
        "yearly" | "annually" | "annual" | "annualized" => 1.0,
        _ => return None,
    })
}

fn strip_words<'a>(tokens: &'a [Token], query: &str) -> Option<&'a [Token]> {
    let count = query.split_whitespace().count();
    let head = tokens.get(..count)?;
    head.iter()
        .zip(query.split_whitespace())
        .all(|(token, word)| token.word() == Some(word))
        .then_some(&tokens[count..])
}

fn investment_return(mut tokens: &[Token], query: &str) -> Option<Calculation> {
    if let [head @ .., as_word, a, Token::Op('%')] = tokens
        && as_word.word() == Some("as")
        && a.word() == Some("a")
    {
        tokens = head;
    }
    if let [head @ .., as_word, Token::Op('%')] = tokens
        && as_word.word() == Some("as")
    {
        tokens = head;
    }
    let rate = if let Some(parts) = operands(tokens, "_ invested _ returned") {
        scalar(&binary(parts[1], '/', parts[0]))? - 1.0
    } else {
        let prefix = tokens.first()?.word()?;
        let periods = compounding(prefix)?;
        let tail = strip_words(&tokens[1..], "return on")?;
        let normalized: Vec<_> = tail
            .iter()
            .map(|token| {
                if token.word() == Some("over") {
                    Token::Word("after".into())
                } else {
                    token.clone()
                }
            })
            .collect();
        let parts = operands(&normalized, "_ invested _ returned after _")
            .or_else(|| operands(&normalized, "_ that grew to _ after _"))?;
        let gain = scalar(&binary(parts[1], '/', parts[0])).filter(|gain| *gain > 0.0)?;
        let years = years(parts[2]).filter(|years| *years > 0.0)?;
        gain.powf((years * periods).recip()) - 1.0
    } * 100.0;
    rate.is_finite().then(|| {
        card(
            collapse(query),
            "Expression",
            "Return",
            Value::Answer {
                display: format!("{}%", display(rate)),
                copy: format!("{}%", copy_number(rate)),
                chainable: true,
            },
        )
    })
}
