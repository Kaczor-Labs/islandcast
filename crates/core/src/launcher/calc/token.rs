// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcToken.swift, CalcOperator.swift, CalcNumberBase.swift and
// CalcTokenizer.swift. AGPL-3.0-or-later.
//
// Changed in the port: the unit and currency tables are not ported, so every branch that asks them
// is left out: unit fractions (`1/2 cup`), length marks, currency signs and magnitudes, compound
// units and the Kelvin reading of `k`. A word the tables would have named stays a plain word, and
// the parser then finds no calculation in it.

//! Splits a query into the calculator's tokens.

use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

use super::math;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
    Factorial,
    Percent,
    Open,
    Close,
    BitAnd,
    BitOr,
    BitNot,
    BitXor,
    ShiftLeft,
    ShiftRight,
    Equal,
    NotEqual,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
}

impl Operator {
    /// The operator one typed character names.
    fn typed(character: char) -> Option<Self> {
        Some(match character {
            '+' => Self::Add,
            '(' => Self::Open,
            ')' => Self::Close,
            '!' => Self::Factorial,
            '%' => Self::Percent,
            '^' => Self::Power,
            '&' => Self::BitAnd,
            '|' => Self::BitOr,
            '~' => Self::BitNot,
            '<' => Self::Less,
            '>' => Self::Greater,
            '≤' => Self::LessEqual,
            '≥' => Self::GreaterEqual,
            '≠' => Self::NotEqual,
            '⊻' => Self::BitXor,
            _ => return None,
        })
    }

    pub fn symbol(self) -> char {
        match self {
            Self::Add => '+',
            Self::Subtract => '-',
            Self::Multiply => '*',
            Self::Divide => '/',
            Self::Power => '^',
            Self::Factorial => '!',
            Self::Percent => '%',
            Self::Open => '(',
            Self::Close => ')',
            Self::BitAnd => '&',
            Self::BitOr => '|',
            Self::BitNot => '~',
            Self::BitXor => '⊻',
            Self::ShiftLeft => '«',
            Self::ShiftRight => '»',
            Self::Equal => '≡',
            Self::NotEqual => '≠',
            Self::Less => '<',
            Self::Greater => '>',
            Self::LessEqual => '≤',
            Self::GreaterEqual => '≥',
        }
    }

    pub fn binding_power(self) -> Option<u8> {
        match self {
            Self::Equal
            | Self::NotEqual
            | Self::Less
            | Self::Greater
            | Self::LessEqual
            | Self::GreaterEqual => Some(2),
            Self::BitOr => Some(5),
            Self::BitXor => Some(6),
            Self::BitAnd => Some(7),
            Self::ShiftLeft | Self::ShiftRight => Some(8),
            Self::Add | Self::Subtract => Some(10),
            Self::Multiply | Self::Divide => Some(20),
            Self::Power => Some(30),
            _ => None,
        }
    }

    pub fn text(self) -> String {
        match self {
            Self::Equal => "==".to_owned(),
            Self::ShiftLeft => "<<".to_owned(),
            Self::ShiftRight => ">>".to_owned(),
            Self::BitXor => "xor".to_owned(),
            _ => self.symbol().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberBase {
    Binary,
    Octal,
    Decimal,
    Hexadecimal,
}

impl NumberBase {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "bin" | "binary" => Some(Self::Binary),
            "oct" | "octal" => Some(Self::Octal),
            "dec" | "decimal" => Some(Self::Decimal),
            "hex" | "hexadecimal" => Some(Self::Hexadecimal),
            _ => None,
        }
    }

    pub fn of_radix(radix: u32) -> Option<Self> {
        match radix {
            2 => Some(Self::Binary),
            8 => Some(Self::Octal),
            10 => Some(Self::Decimal),
            16 => Some(Self::Hexadecimal),
            _ => None,
        }
    }

    pub fn radix(self) -> u32 {
        match self {
            Self::Binary => 2,
            Self::Octal => 8,
            Self::Decimal => 10,
            Self::Hexadecimal => 16,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Binary => "Binary",
            Self::Octal => "Octal",
            Self::Decimal => "Decimal",
            Self::Hexadecimal => "Hexadecimal",
        }
    }

    pub fn prefix(self) -> &'static str {
        match self {
            Self::Binary => "0b",
            Self::Octal => "0o",
            Self::Decimal => "",
            Self::Hexadecimal => "0x",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Number(f64),
    /// Shorthand (`10k`, `1e5`, `2 million`), kept distinct so a lone one still earns a card.
    CompactNumber(f64),
    /// Radix-prefixed integer literal (0xff / 0b1010 / 0o777), kept exact for base conversion.
    IntLiteral(u64, NumberBase),
    Ident(String),
    Op(Operator),
    /// `->` or `→`.
    Arrow,
    Comma,
}

impl Token {
    pub fn is_ident(&self, name: &str) -> bool {
        matches!(self, Self::Ident(ident) if ident == name)
    }

    /// `to`, `in`, `as` and the arrow, which name what an answer is converted to.
    pub fn is_connector(&self) -> bool {
        match self {
            Self::Arrow => true,
            Self::Ident(name) => matches!(name.as_str(), "to" | "in" | "as"),
            _ => false,
        }
    }
}

/// `None` on any character that can't be calculator input: "not a calculation", not an error.
pub fn tokenize(input: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = input.chars().collect();
    let count = chars.len();
    let mut tokens: Vec<Token> = Vec::with_capacity(count / 2 + 1);
    let mut i = 0;
    let mut depth: i64 = 0;
    let mut function_depth: Option<i64> = None;
    let is_digit_at = |index: usize| chars.get(index).is_some_and(char::is_ascii_digit);

    while i < count {
        let ch = chars[i];
        if is_whitespace(ch) {
            i += 1;
            continue;
        }

        // Radix literals need ≥1 digit after the prefix, else "0" is a plain number.
        if ch == '0'
            && i + 2 < count
            && let Some(base) = literal_base(chars[i + 1])
        {
            let start = i + 2;
            let mut end = start;
            while end < count && chars[end].is_ascii_hexdigit() {
                end += 1;
            }
            let digits: String = chars[start..end].iter().collect();
            if end > start
                && let Ok(value) = u64::from_str_radix(&digits, base.radix())
            {
                tokens.push(Token::IntLiteral(value, base));
                i = end;
                continue;
            }
        }

        if ch.is_ascii_digit() || (ch == '.' && is_digit_at(i + 1)) {
            let mut text = String::new();
            let mut seen_dot = false;
            while i < count {
                let c = chars[i];
                if c.is_ascii_digit() {
                    text.push(c);
                } else if c == ',' && function_depth.is_none() && is_digit_at(i + 1) {
                    // A grouping comma.
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    text.push(c);
                } else {
                    break;
                }
                i += 1;
            }
            // Only while the exponent hugs the mantissa: a spaced `2 e` stays 2 × e.
            let mut is_shorthand = false;
            if i < count && matches!(chars[i], 'e' | 'E') {
                let mut digits = i + 1;
                if digits < count && matches!(chars[digits], '+' | '-') {
                    digits += 1;
                }
                let mut end = digits;
                while is_digit_at(end) {
                    end += 1;
                }
                if end > digits {
                    text.extend(&chars[i..end]);
                    i = end;
                    is_shorthand = true;
                }
            }
            // An overflowing literal ("1e400") isn't calculator input, so no card.
            let value = text.parse::<f64>().ok().filter(|value| value.is_finite())?;
            // Attached `k` is ×1,000; `10kg` stays a number and a word.
            if i < count && matches!(chars[i], 'k' | 'K') && is_compact_suffix(&chars, i) {
                let scaled = value * 1_000.0;
                if !scaled.is_finite() {
                    return None;
                }
                tokens.push(Token::CompactNumber(scaled));
                i += 1;
            } else if let Some((scale, end)) = magnitude_word(&chars, i) {
                let scaled = value * scale;
                if !scaled.is_finite() {
                    return None;
                }
                tokens.push(Token::CompactNumber(scaled));
                i = end;
            } else if is_shorthand {
                tokens.push(Token::CompactNumber(value));
            } else {
                tokens.push(Token::Number(value));
            }
            continue;
        }

        if matches!(ch, 'x' | 'X') && is_multiplication_x(&chars, i, tokens.last()) {
            tokens.push(Token::Op(Operator::Multiply));
            i += 1;
            continue;
        }

        if is_letter(ch) || ch == '°' {
            let start = i;
            while i < count && is_letter(chars[i]) {
                i += 1;
            }
            let mut text: String = chars[start..i].iter().collect();
            while i < count {
                let c = chars[i];
                if is_letter(c) || is_combining_mark(c) || c == '°' || c.is_ascii_digit() {
                    text.push(c);
                } else if c == '²' {
                    text.push('2');
                } else if c == '³' {
                    text.push('3');
                } else {
                    break;
                }
                i += 1;
            }
            let lowered = text.to_lowercase();
            if tokens.last().is_some_and(ends_operand)
                && may_be_word_operator(&text)
                && let Some((word, end)) = word_operator(&lowered, &chars, i)
            {
                tokens.extend(word);
                i = end;
                continue;
            }
            if let Some(head) = spoken_root_head(&lowered)
                && following_words(&["root"], &chars, i).is_some()
            {
                tokens.push(Token::Ident(head.to_owned()));
                continue;
            }
            tokens.push(Token::Ident(lowered));
            continue;
        }

        if ch == '*' && chars.get(i + 1) == Some(&'*') {
            tokens.push(Token::Op(Operator::Power));
            i += 2;
            continue;
        }

        if let Some(&next) = chars.get(i + 1) {
            let combined = match (ch, next) {
                ('<', '<') => Some(Operator::ShiftLeft),
                ('>', '>') => Some(Operator::ShiftRight),
                ('=', '=') => Some(Operator::Equal),
                ('!', '=') => Some(Operator::NotEqual),
                ('<', '=') => Some(Operator::LessEqual),
                ('>', '=') => Some(Operator::GreaterEqual),
                _ => None,
            };
            if let Some(op) = combined {
                tokens.push(Token::Op(op));
                i += 2;
                continue;
            }
        }
        if ch == '(' {
            if function_depth.is_none()
                && let Some(Token::Ident(name)) = tokens.last()
                && math::is_function(name)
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
        match ch {
            '%' if is_spaced_remainder(&chars, i, tokens.last()) => {
                tokens.push(Token::Ident("mod".to_owned()));
            }
            '+' | '(' | ')' | '!' | '%' | '^' | '&' | '|' | '~' | '<' | '>' | '≤' | '≥' | '≠'
            | '⊻' => tokens.push(Token::Op(Operator::typed(ch)?)),
            ',' => tokens.push(Token::Comma),
            '*' | '×' => tokens.push(Token::Op(Operator::Multiply)),
            '/' | '÷' => tokens.push(Token::Op(Operator::Divide)),
            '−' => tokens.push(Token::Op(Operator::Subtract)),
            '-' => {
                if chars.get(i + 1) == Some(&'>') {
                    tokens.push(Token::Arrow);
                    i += 1;
                } else {
                    tokens.push(Token::Op(Operator::Subtract));
                }
            }
            '→' => tokens.push(Token::Arrow),
            // Tolerate a trailing "=" ("2+2="); anywhere else it's not calculator input.
            '=' if i == count - 1 => {}
            _ => return None,
        }
        i += 1;
    }
    Some(tokens)
}

fn literal_base(prefix: char) -> Option<NumberBase> {
    match prefix {
        'x' | 'X' => Some(NumberBase::Hexadecimal),
        'b' | 'B' => Some(NumberBase::Binary),
        'o' | 'O' => Some(NumberBase::Octal),
        _ => None,
    }
}

fn is_multiplication_x(chars: &[char], index: usize, previous: Option<&Token>) -> bool {
    if index == 0 || is_letter(chars[index - 1]) || !previous.is_some_and(ends_operand) {
        return false;
    }
    let mut end = index + 1;
    while end < chars.len() && is_letter(chars[end]) {
        end += 1;
    }
    if end > index + 1 {
        let name: String = chars[index..end].iter().collect();
        if name.to_lowercase() == "xor" {
            return false;
        }
    }
    let attached = !is_whitespace(chars[index - 1]);
    let mut next = index + 1;
    while next < chars.len() && is_whitespace(chars[next]) {
        next += 1;
    }
    let Some(&following) = chars.get(next) else {
        return !attached;
    };
    !matches!(
        following,
        ')' | '!' | '%' | '^' | '/' | ',' | '=' | '*' | '×' | '÷' | '−' | '→'
    )
}

/// Every spoken operator is two to ten letters and starts with one of these.
fn may_be_word_operator(text: &str) -> bool {
    (2..=10).contains(&text.len())
        && text
            .bytes()
            .next()
            .is_some_and(|first| b"pmtdscrePMTDSCRE".contains(&first))
}

fn spoken_root_head(word: &str) -> Option<&'static str> {
    match word {
        "squared" => Some("square"),
        "cubed" => Some("cube"),
        _ => None,
    }
}

fn word_operator(word: &str, chars: &[char], index: usize) -> Option<(Vec<Token>, usize)> {
    let attached = chars
        .get(index)
        .is_some_and(|&next| is_number(next) || is_combining_mark(next));
    if attached {
        return None;
    }
    let op = |operator| vec![Token::Op(operator)];
    match word {
        "per" => Some(match following_words(&["cent"], chars, index) {
            Some(end) => (op(Operator::Percent), end),
            None => (op(Operator::Divide), index),
        }),
        "percent" | "percentage" => Some((op(Operator::Percent), index)),
        "exponent" => Some((op(Operator::Power), index)),
        "raised" => {
            let end = following_words(&["to"], chars, index)?;
            let end = following_words(&["the", "power", "of"], chars, end).unwrap_or(end);
            Some((op(Operator::Power), end))
        }
        "plus" => Some((op(Operator::Add), index)),
        "minus" => Some((op(Operator::Subtract), index)),
        "times" => Some((op(Operator::Multiply), index)),
        "squared" => Some((vec![Token::Op(Operator::Power), Token::Number(2.0)], index)),
        "cubed" => Some((vec![Token::Op(Operator::Power), Token::Number(3.0)], index)),
        "divided" | "multiplied" => {
            let end = following_words(&["by"], chars, index)?;
            let operator = if word == "divided" {
                Operator::Divide
            } else {
                Operator::Multiply
            };
            Some((op(operator), end))
        }
        "to" => {
            if let Some(end) = following_words(&["the", "power", "of"], chars, index) {
                return Some((op(Operator::Power), end));
            }
            // `3 to the 9`: only a digit after `the`, so `to the nearest 10` keeps rounding.
            let end = following_words(&["the"], chars, index)?;
            let spaced = chars.get(end).is_some_and(|&next| is_whitespace(next));
            let digit_follows = spaced
                && chars[end + 1..]
                    .iter()
                    .find(|&&next| !is_whitespace(next))
                    .is_some_and(|&next| is_number(next));
            digit_follows.then(|| (op(Operator::Power), end))
        }
        _ => None,
    }
}

fn following_words(expected: &[&str], chars: &[char], index: usize) -> Option<usize> {
    let mut end = index;
    for word in expected {
        let mut start = end;
        while start < chars.len() && is_whitespace(chars[start]) {
            start += 1;
        }
        end = start;
        while end < chars.len() && is_letter(chars[end]) {
            end += 1;
        }
        let found: String = chars[start..end].iter().collect();
        if found.to_lowercase() != *word {
            return None;
        }
    }
    Some(end)
}

/// A percent hugs its number, so only `12 % 5` is a remainder; `12% 5` and `12 % 5%` stay percents.
fn is_spaced_remainder(chars: &[char], index: usize, previous: Option<&Token>) -> bool {
    if index == 0 || !is_whitespace(chars[index - 1]) {
        return false;
    }
    if !matches!(
        previous,
        Some(
            Token::Number(_)
                | Token::CompactNumber(_)
                | Token::IntLiteral(..)
                | Token::Op(Operator::Close)
        )
    ) {
        return false;
    }
    let count = chars.len();
    let mut next = index + 1;
    while next < count && is_whitespace(chars[next]) {
        next += 1;
    }
    if !(next < count && chars[next].is_ascii_digit()) {
        return false;
    }
    while next < count && (chars[next].is_ascii_digit() || chars[next] == '.') {
        next += 1;
    }
    while next < count && is_whitespace(chars[next]) {
        next += 1;
    }
    next == count || chars[next] != '%'
}

fn ends_operand(token: &Token) -> bool {
    match token {
        Token::Number(_) | Token::CompactNumber(_) | Token::IntLiteral(..) => true,
        Token::Op(op) => matches!(
            op,
            Operator::Close | Operator::Factorial | Operator::Percent
        ),
        Token::Ident(name) => {
            !matches!(name.as_str(), "to" | "in" | "of" | "mod" | "power" | "and")
        }
        Token::Arrow | Token::Comma => false,
    }
}

/// The scale of a whole magnitude word following a literal (`13 million`), and where it ends.
/// Short scale only: the engine reads canonical English, where a billion is 10⁹.
fn magnitude_word(chars: &[char], index: usize) -> Option<(f64, usize)> {
    let mut start = index;
    while start < chars.len() && is_whitespace(chars[start]) {
        start += 1;
    }
    let mut end = start;
    while end < chars.len() && is_letter(chars[end]) {
        end += 1;
    }
    if end == start {
        return None;
    }
    if chars
        .get(end)
        .is_some_and(|&next| is_number(next) || is_combining_mark(next))
    {
        return None;
    }
    let word: String = chars[start..end].iter().collect();
    let scale = match word.to_lowercase().as_str() {
        "thousand" => 1e3,
        "million" => 1e6,
        "billion" => 1e9,
        "trillion" => 1e12,
        "quadrillion" => 1e15,
        _ => return None,
    };
    Some((scale, end))
}

/// Whether the `k` at `index` is a thousands suffix rather than the head of a word.
fn is_compact_suffix(chars: &[char], index: usize) -> bool {
    chars.get(index + 1).is_none_or(|&next| !is_letter(next))
}

fn is_letter(scalar: char) -> bool {
    if scalar.is_ascii() {
        return scalar.is_ascii_alphabetic();
    }
    matches!(
        scalar.general_category_group(),
        GeneralCategoryGroup::Letter | GeneralCategoryGroup::Mark
    )
}

fn is_whitespace(scalar: char) -> bool {
    if scalar.is_ascii() {
        scalar == ' ' || ('\t'..='\r').contains(&scalar)
    } else {
        scalar.is_whitespace()
    }
}

fn is_number(scalar: char) -> bool {
    if scalar.is_ascii() {
        scalar.is_ascii_digit()
    } else {
        scalar.is_numeric()
    }
}

fn is_combining_mark(scalar: char) -> bool {
    matches!(
        scalar.general_category(),
        GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark
    )
}
