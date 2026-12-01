// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcExpressionParser.swift and CalcValue.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: every value is a plain number. The unit and currency tables are not ported,
// so the branches that give a value a dimension, combine dimensions or convert between them are
// left out, and with them the error messages only they produce. A trailing `to <word>` is still
// read as a conversion target, so such a query stays without an answer as it does in the source
// when the word names no unit.

//! Reads the tokens of one expression into its value.

use super::math;
use super::token::{Operator, Token};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub amount: f64,
    pub is_percent: bool,
    pub is_boolean: bool,
}

impl Value {
    fn number(amount: f64) -> Self {
        Self {
            amount,
            is_percent: false,
            is_boolean: false,
        }
    }

    pub fn effective(&self) -> f64 {
        if self.is_percent {
            self.amount / 100.0
        } else {
            self.amount
        }
    }
}

/// The value of a complete expression, unless it is a comparison.
pub fn scalar(tokens: &[Token]) -> Option<f64> {
    let value = Parser::new(tokens).parse()?;
    (!value.is_boolean).then(|| value.effective())
}

pub struct Parser<'tokens> {
    tokens: &'tokens [Token],
    position: usize,
    pub operation_count: usize,
}

struct BinaryOp {
    op: Operator,
    binding_power: u8,
    right_binding_power: u8,
    consumes_token: bool,
}

const UNARY_BINDING_POWER: u8 = 25;

impl<'tokens> Parser<'tokens> {
    pub fn new(tokens: &'tokens [Token]) -> Self {
        Self {
            tokens,
            position: 0,
            operation_count: 0,
        }
    }

    fn current(&self) -> Option<&'tokens Token> {
        self.tokens.get(self.position)
    }

    fn next_is(&self, offset: usize, token: &Token) -> bool {
        self.tokens.get(self.position + offset) == Some(token)
    }

    fn next_is_ident(&self, offset: usize, name: &str) -> bool {
        self.tokens
            .get(self.position + offset)
            .is_some_and(|token| token.is_ident(name))
    }

    pub fn parse(&mut self) -> Option<Value> {
        let value = self.parse_expression(0)?;
        (self.position == self.tokens.len() && value.effective().is_finite()).then_some(value)
    }

    fn parse_expression(&mut self, min_binding_power: u8) -> Option<Value> {
        let mut left = self.parse_operand()?;
        if !left.effective().is_finite() {
            return None;
        }
        loop {
            let Some(binary) = self
                .peek_binary()
                .filter(|binary| binary.binding_power >= min_binding_power)
            else {
                return Some(left);
            };
            if binary.consumes_token {
                self.position += 1;
            }
            self.operation_count += 1;
            let right = self.parse_expression(binary.right_binding_power)?;
            left = apply(binary.op, left, right).filter(|value| value.effective().is_finite())?;
        }
    }

    fn peek_binary(&self) -> Option<BinaryOp> {
        let implicit = BinaryOp {
            op: Operator::Multiply,
            binding_power: 20,
            right_binding_power: 21,
            consumes_token: false,
        };
        let word = |op, binding_power, right_binding_power| BinaryOp {
            op,
            binding_power,
            right_binding_power,
            consumes_token: true,
        };
        match self.current()? {
            Token::Op(op) => {
                if let Some(power) = op.binding_power() {
                    let right = power + u8::from(*op != Operator::Power);
                    Some(word(*op, power, right))
                } else {
                    (*op == Operator::Open).then_some(implicit)
                }
            }
            Token::Ident(name) => match name.as_str() {
                "mod" => Some(word(Operator::Percent, 20, 21)),
                "power" => Some(word(Operator::Power, 30, 30)),
                "xor" => Some(word(Operator::BitXor, 6, 7)),
                "of" => Some(word(Operator::Multiply, 20, 21)),
                _ => (math::constant(name).is_some()
                    || math::is_function(name)
                    || (matches!(name.as_str(), "square" | "cube")
                        && self.next_is_ident(1, "root")))
                .then_some(implicit),
            },
            _ => None,
        }
    }

    fn parse_operand(&mut self) -> Option<Value> {
        let mut value = self.parse_prefix()?;
        loop {
            match self.current() {
                Some(Token::Op(Operator::Percent)) => {
                    if value.is_percent || value.is_boolean {
                        return None;
                    }
                    value.is_percent = true;
                    self.position += 1;
                }
                Some(Token::Op(Operator::Factorial)) => {
                    if value.is_percent || value.is_boolean {
                        return None;
                    }
                    value.amount = math::factorial(value.amount)?;
                    self.position += 1;
                }
                _ => return Some(value),
            }
        }
    }

    fn parse_prefix(&mut self) -> Option<Value> {
        match self.current()? {
            Token::Number(value) | Token::CompactNumber(value) => {
                self.position += 1;
                Some(Value::number(*value))
            }
            Token::IntLiteral(value, _) => {
                self.position += 1;
                Some(Value::number(*value as f64))
            }
            Token::Op(Operator::BitNot) => {
                self.position += 1;
                let value = self.unary_operand()?;
                let result = math::bitwise(Operator::BitNot, value.effective(), 0.0)?;
                Some(Value::number(result))
            }
            Token::Op(Operator::Subtract) => {
                self.position += 1;
                let value = self.unary_operand()?;
                Some(Value::number(-value.effective()))
            }
            Token::Op(Operator::Add) => {
                self.position += 1;
                self.unary_operand()
            }
            Token::Op(Operator::Open) => self.parse_grouped(),
            Token::Ident(name) => self.parse_word(name),
            _ => None,
        }
    }

    fn unary_operand(&mut self) -> Option<Value> {
        self.parse_expression(UNARY_BINDING_POWER)
            .filter(|value| !value.is_boolean)
    }

    fn parse_word(&mut self, name: &str) -> Option<Value> {
        if matches!(name, "square" | "cube") && self.next_is_ident(1, "root") {
            self.position += 2;
            if self.next_is_ident(0, "of") {
                self.position += 1;
            }
            let value = self.parse_operand().filter(|value| !value.is_boolean)?;
            self.operation_count += 1;
            return root(value, if name == "square" { 2.0 } else { 3.0 });
        }
        if name == "root"
            && let Some(degree) = self.tokens.get(self.position + 1).and_then(number_value)
            && self.next_is_ident(2, "of")
        {
            self.position += 3;
            if !(degree >= 2.0 && degree.round() == degree) {
                return None;
            }
            let value = self.parse_operand().filter(|value| !value.is_boolean)?;
            self.operation_count += 1;
            return root(value, degree);
        }
        if let Some(constant) = math::constant(name) {
            self.position += 1;
            return Some(Value::number(constant));
        }
        if math::takes_multiple_arguments(name) && self.next_is(1, &Token::Op(Operator::Open)) {
            return self.parse_function(name);
        }
        let function = math::function(name)?;
        self.position += 1;
        let argument = self.parse_operand().filter(|value| !value.is_boolean)?;
        self.operation_count += 1;
        if name == "log" && self.next_is_ident(0, "base") {
            self.position += 1;
            let base = self.parse_operand().filter(|value| !value.is_boolean)?;
            return finite(math::evaluate(
                "log",
                &[argument.effective(), base.effective()],
            )?);
        }
        finite(function(argument.effective()))
    }

    fn parse_function(&mut self, name: &str) -> Option<Value> {
        self.position += 2;
        let mut amounts = Vec::new();
        loop {
            let end = self.argument_end()?;
            let value = self.parse_scope(end).filter(|value| !value.is_boolean)?;
            amounts.push(value.effective());
            self.position = end + 1;
            if self.tokens[end] == Token::Op(Operator::Close) {
                break;
            }
        }
        self.operation_count += 1;
        math::evaluate(name, &amounts).map(Value::number)
    }

    fn parse_grouped(&mut self) -> Option<Value> {
        let close = self.matching_parenthesis()?;
        self.position += 1;
        let value = self.parse_scope(close)?;
        self.position = close + 1;
        Some(value)
    }

    /// A group or argument is its own conversion scope, and a plain number converts to nothing.
    fn parse_scope(&mut self, end: usize) -> Option<Value> {
        if conversion_target(self.tokens, self.position, end).is_some() {
            return None;
        }
        let value = self.parse_expression(0)?;
        (self.position == end).then_some(value)
    }

    fn argument_end(&self) -> Option<usize> {
        let mut depth = 0;
        for (index, token) in self.tokens.iter().enumerate().skip(self.position) {
            match token {
                Token::Op(Operator::Open) => depth += 1,
                Token::Op(Operator::Close) => {
                    if depth == 0 {
                        return Some(index);
                    }
                    depth -= 1;
                }
                Token::Comma if depth == 0 => return Some(index),
                _ => {}
            }
        }
        None
    }

    fn matching_parenthesis(&self) -> Option<usize> {
        let mut depth = 0;
        for (index, token) in self.tokens.iter().enumerate().skip(self.position) {
            match token {
                Token::Op(Operator::Open) => depth += 1,
                Token::Op(Operator::Close) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

/// Where a trailing `to <word>` starts between `start` and `end`, and the word.
pub fn conversion_target(tokens: &[Token], start: usize, end: usize) -> Option<(usize, &str)> {
    let mut depth = 0;
    for index in start..end {
        match &tokens[index] {
            Token::Op(Operator::Open) => depth += 1,
            Token::Op(Operator::Close) => depth -= 1,
            _ => {}
        }
        if depth == 0
            && index + 2 == end
            && tokens[index].is_connector()
            && let Token::Ident(name) = &tokens[index + 1]
        {
            return Some((index, name));
        }
    }
    None
}

pub fn number_value(token: &Token) -> Option<f64> {
    match token {
        Token::Number(value) | Token::CompactNumber(value) => Some(*value),
        _ => None,
    }
}

fn finite(amount: f64) -> Option<Value> {
    amount.is_finite().then(|| Value::number(amount))
}

fn apply(op: Operator, left: Value, right: Value) -> Option<Value> {
    if left.is_boolean || right.is_boolean {
        return None;
    }
    let (lhs, rhs) = (left.effective(), right.effective());
    let boolean = |result: bool| {
        Some(Value {
            amount: f64::from(u8::from(result)),
            is_percent: false,
            is_boolean: true,
        })
    };
    match op {
        Operator::Equal => boolean(lhs == rhs),
        Operator::NotEqual => boolean(lhs != rhs),
        Operator::Less => boolean(lhs < rhs),
        Operator::Greater => boolean(lhs > rhs),
        Operator::LessEqual => boolean(lhs <= rhs),
        Operator::GreaterEqual => boolean(lhs >= rhs),
        Operator::Percent => Some(Value::number(lhs % rhs)),
        Operator::BitAnd
        | Operator::BitOr
        | Operator::BitXor
        | Operator::ShiftLeft
        | Operator::ShiftRight => math::bitwise(op, lhs, rhs).map(Value::number),
        Operator::Add | Operator::Subtract => {
            let direction = if op == Operator::Add { 1.0 } else { -1.0 };
            Some(Value::number(if right.is_percent {
                lhs * (1.0 + direction * right.amount / 100.0)
            } else {
                lhs + direction * rhs
            }))
        }
        Operator::Multiply => Some(Value::number(lhs * rhs)),
        Operator::Divide => {
            if rhs == 0.0 {
                return None;
            }
            finite(lhs / rhs)
        }
        Operator::Power => finite(lhs.powf(rhs)),
        _ => None,
    }
}

/// Odd roots keep the sign, so `cube root of -8` is `-2` rather than no answer.
fn root(value: Value, degree: f64) -> Option<Value> {
    let effective = value.effective();
    if degree % 2.0 == 1.0 && effective < 0.0 {
        finite(-(-effective).powf(1.0 / degree))
    } else {
        finite(effective.powf(1.0 / degree))
    }
}
