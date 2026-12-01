// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcFormatter.swift. AGPL-3.0-or-later.
//
// Changed in the port: C's `%.10g` is written out here, since Rust has no such format. The money,
// feet-and-inches and timespan forms belong to units and currency, which are not ported.

//! Hand-rolled, locale-independent number formatting, so every locale renders identically.

use super::math::MAX_EXACT_INTEGER;

/// The query as the card echoes it: blanks collapsed, `*` and `/` as `×` and `÷`.
pub fn expression(query: &str) -> String {
    let mut output = String::with_capacity(query.len());
    let mut pending_space = false;
    for character in query.chars() {
        if is_blank(character) {
            pending_space = !output.is_empty();
            continue;
        }
        if pending_space {
            output.push(' ');
        }
        pending_space = false;
        output.push(match character {
            '*' => '×',
            '/' => '÷',
            other => other,
        });
    }
    output
}

pub fn is_blank(character: char) -> bool {
    if character.is_ascii() {
        character == ' ' || ('\t'..='\r').contains(&character)
    } else {
        character.is_whitespace()
    }
}

/// Rounded to at most 10 significant digits, with no grouping: what lands on the pasteboard.
pub fn copy_text(value: f64) -> String {
    // Past 2^53 the precision is genuinely gone, so exponent form is the honest answer there.
    if value.round() == value && value.abs() <= MAX_EXACT_INTEGER {
        // The cast also turns -0 into 0.
        return (value as i64).to_string();
    }
    ten_significant_digits(value)
}

/// C's `%.10g`.
fn ten_significant_digits(value: f64) -> String {
    const PRECISION: i32 = 10;
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_owned();
    }
    let scientific = format!("{:.*e}", (PRECISION - 1) as usize, value);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("Rust writes an exponent in `e` form");
    let exponent: i32 = exponent.parse().expect("the exponent is an integer");
    let trimmed = |digits: &str| -> String {
        if digits.contains('.') {
            digits
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        } else {
            digits.to_owned()
        }
    };
    if exponent < -4 || exponent >= PRECISION {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{}e{sign}{:02}", trimmed(mantissa), exponent.abs());
    }
    let decimals = usize::try_from(PRECISION - 1 - exponent).unwrap_or(0);
    trimmed(&format!("{value:.decimals$}"))
}

/// Inserts `,` every three integer digits. Exponent-form strings pass through untouched.
pub fn grouped(text: &str) -> String {
    let bytes = text.as_bytes();
    if bytes.contains(&b'e') || bytes.contains(&b'E') {
        return text.to_owned();
    }
    let sign_count = usize::from(bytes.first() == Some(&b'-'));
    let integer = bytes.iter().take_while(|&&byte| byte != b'.').count();
    if integer - sign_count <= 3 {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len() + integer / 3);
    for (index, character) in text.char_indices() {
        if index > sign_count && index < integer && (integer - index) % 3 == 0 {
            output.push(',');
        }
        output.push(character);
    }
    output
}
