// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcQuantity.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the route a plain number takes. Units, currency, timespans and mixed
// units are not ported, so their results and messages are left out.

//! Turns the tokens of an arithmetic expression into its card.

use super::format;
use super::math;
use super::parser::{Parser, conversion_target};
use super::token::{Operator, Token};
use super::{CalcResult, Payload};

/// `preserve_standalone` keeps a lone operand from earning a card, for a half-typed expression.
pub fn evaluate(tokens: &[Token], query: &str, preserve_standalone: bool) -> Option<CalcResult> {
    if let [Token::IntLiteral(..)] = tokens {
        return None;
    }
    let target = conversion_target(tokens, 0, tokens.len());
    let expression_tokens = target.map_or(tokens, |(start, _)| &tokens[..start]);

    let mut parser = Parser::new(expression_tokens);
    let value = parser.parse()?;
    if target.is_some() {
        return None;
    }
    if value.is_boolean {
        let text = if value.amount == 0.0 { "false" } else { "true" };
        return Some(CalcResult {
            expression: expression_text(expression_tokens),
            source_badge: Some("Expression".to_owned()),
            target_badge: Some("Boolean".to_owned()),
            payload: Payload::Value {
                display: text.to_owned(),
                copy_text: text.to_owned(),
            },
            can_chain: false,
        });
    }
    if !(parser.operation_count > 0 || (!preserve_standalone && tokens.len() > 1)) {
        return None;
    }
    Some(CalcResult::arithmetic(
        format::expression(query),
        value.effective(),
    ))
}

/// Normalized echo for the card's left column: symbols and pretty glyphs.
fn expression_text(tokens: &[Token]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(tokens.len());
    let mut attach_next = true;
    for (index, token) in tokens.iter().enumerate() {
        let (piece, attached) = match token {
            Token::Number(value) | Token::CompactNumber(value) => {
                (format::copy_text(*value), false)
            }
            Token::IntLiteral(value, _) => (value.to_string(), false),
            Token::Ident(name) => (name.clone(), false),
            Token::Op(Operator::Open) => ("(".to_owned(), false),
            Token::Op(Operator::Close) => (")".to_owned(), true),
            Token::Op(Operator::Percent) => ("%".to_owned(), true),
            Token::Op(Operator::Factorial) => ("!".to_owned(), true),
            Token::Op(Operator::Multiply) => ("×".to_owned(), false),
            Token::Op(Operator::Divide) => ("÷".to_owned(), false),
            Token::Op(op) => (op.text(), false),
            Token::Arrow => ("→".to_owned(), false),
            Token::Comma => (",".to_owned(), true),
        };
        match parts.last_mut() {
            Some(last) if attach_next || attached => last.push_str(&piece),
            _ => parts.push(piece),
        }
        attach_next = match token {
            Token::Ident(name) => {
                tokens.get(index + 1) == Some(&Token::Op(Operator::Open)) && math::is_function(name)
            }
            Token::Op(Operator::Open) => true,
            Token::Op(Operator::Subtract | Operator::Add) => is_sign(index, tokens),
            _ => false,
        };
    }
    parts.join(" ")
}

/// True when `+`/`-` negates the operand that follows rather than joining two of them.
fn is_sign(index: usize, tokens: &[Token]) -> bool {
    let Some(previous) = index.checked_sub(1).map(|index| &tokens[index]) else {
        return true;
    };
    match previous {
        Token::Op(previous) => !matches!(
            previous,
            Operator::Close | Operator::Percent | Operator::Factorial
        ),
        // A word operator (`of`, `mod`, `sqrt`) introduces an operand, so the sign belongs to it.
        Token::Ident(name) => math::constant(name).is_none(),
        _ => false,
    }
}
