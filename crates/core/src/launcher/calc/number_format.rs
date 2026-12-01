// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcNumberFormat.swift and Tests/CalcTests.swift.
// AGPL-3.0-or-later.

use std::ops::Range;

use super::{CalcResult, Payload, math};

/// The syntax the calculator reads and how its result is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberFormat {
    decimal: char,
    grouping: Option<char>,
    primary: usize,
    secondary: usize,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self::ENGLISH
    }
}

impl NumberFormat {
    pub const ENGLISH: Self = Self {
        decimal: '.',
        grouping: Some(','),
        primary: 3,
        secondary: 3,
    };

    /// Unsupported decimal separators fall back to English. Only English separators can
    /// read variable group widths back, so other formats always group in threes.
    pub fn from_region(decimal: &str, grouping: &str, primary: usize, secondary: usize) -> Self {
        let decimal = match decimal {
            "," => ',',
            "." => '.',
            _ => return Self::ENGLISH,
        };
        let grouping = match grouping {
            "," => Some(','),
            "." => Some('.'),
            "'" => Some('\''),
            "’" => Some('’'),
            "\u{a0}" => Some('\u{a0}'),
            "\u{202f}" => Some('\u{202f}'),
            "\u{2009}" => Some('\u{2009}'),
            _ => None,
        }
        .filter(|separator| *separator != decimal);
        let english = decimal == '.' && grouping == Some(',');
        let valid_primary = english && (1..=3).contains(&primary);
        let primary = if valid_primary { primary } else { 3 };
        let secondary = if valid_primary && (1..=3).contains(&secondary) {
            secondary
        } else {
            primary
        };
        Self {
            decimal,
            grouping,
            primary,
            secondary,
        }
    }

    /// The card for a localized query, with both display and copy text in the same format.
    pub fn evaluate(self, query: &str) -> Option<CalcResult> {
        if self == Self::ENGLISH {
            return super::evaluate(query);
        }
        if query.trim().chars().count() > 256 {
            return None;
        }
        let query = self.canonical(query)?;
        let mut result = super::evaluate(&query)?;
        result.expression = self.rewrite(&result.expression, true);
        if let Payload::Value { display, copy_text } = &mut result.payload {
            *display = self.localized(display);
            *copy_text = self.localized(copy_text);
        }
        Some(result)
    }

    /// Localizes a canonical answer, leaving non-numeric text alone.
    pub fn localized(self, text: &str) -> String {
        if self == Self::ENGLISH {
            return text.to_owned();
        }
        self.rewrite(text, false)
    }

    fn canonical(self, query: &str) -> Option<String> {
        if self.decimal == '.' && self.grouping == Some(',') {
            return Some(query.to_owned());
        }
        let chars: Vec<_> = query.chars().collect();
        let mut output = String::new();
        let mut index = 0;
        while let Some(&c) = chars.get(index) {
            if self.decimal == ',' && c == ';' {
                // A space keeps the canonical comma out of an adjacent number.
                output.push_str(", ");
                index += 1;
            } else if starts_number(&chars, index, self.decimal) {
                let end = number_end(&chars, index, self.decimal, self.grouping);
                let run = &chars[index..end];
                if is_clock_or_date(&chars, index..end) {
                    output.extend(run);
                } else {
                    self.canonical_number(run, &mut output)?;
                }
                index = end;
            } else {
                output.push(c);
                index += 1;
            }
        }
        Some(output)
    }

    fn canonical_number(self, run: &[char], output: &mut String) -> Option<()> {
        let mut parts = run.split(|&c| c == self.decimal);
        let integer = parts.next()?;
        let fraction = parts.next();
        let is_group = |c: &char| Some(*c) == self.grouping;
        if parts.next().is_some() {
            if self.decimal == ',' || run.iter().any(is_group) {
                return None;
            }
            output.extend(run);
            return Some(());
        }
        if fraction.is_some_and(|part| part.iter().any(is_group)) {
            return None;
        }
        let groups: Vec<_> = integer.split(is_group).collect();
        if groups.len() > 1 && !valid_grouping(&groups) {
            // Dotted calendar dates use the same dot as this region's grouping separator.
            if self.grouping == Some('.') && fraction.is_none() && groups.len() > 2 {
                output.extend(run);
                return Some(());
            }
            return None;
        }
        output.extend(groups.into_iter().flatten());
        if let Some(fraction) = fraction {
            output.push('.');
            output.extend(fraction);
        }
        Some(())
    }

    fn rewrite(self, text: &str, expression: bool) -> String {
        let chars: Vec<_> = text.chars().collect();
        let mut output = String::new();
        let mut depth = 0_i32;
        let mut function_depth = None;
        let mut index = 0;
        while let Some(&c) = chars.get(index) {
            if starts_number(&chars, index, '.') {
                let grouping = function_depth.is_none().then_some(',');
                let end = number_end(&chars, index, '.', grouping);
                if is_clock_or_date(&chars, index..end)
                    || !self.localized_number(&chars[index..end], &mut output)
                {
                    output.extend(&chars[index..end]);
                }
                index = end;
                continue;
            }

            if c == '(' {
                if function_depth.is_none() && names_function(&chars[..index]) {
                    function_depth = Some(depth);
                }
                depth += 1;
            } else if c == ')' {
                depth -= 1;
                if function_depth == Some(depth) {
                    function_depth = None;
                }
            }
            output.push(if expression && self.decimal == ',' && c == ',' {
                ';'
            } else {
                c
            });
            index += 1;
        }
        output
    }

    /// False leaves the output untouched when the run isn't one canonical number.
    fn localized_number(self, run: &[char], output: &mut String) -> bool {
        let mut parts = run.split(|&c| c == '.');
        let Some(integer) = parts.next() else {
            return false;
        };
        let fraction = parts.next();
        if parts.next().is_some() || fraction.is_some_and(|part| part.contains(&',')) {
            return false;
        }
        let groups: Vec<_> = integer.split(|&c| c == ',').collect();
        let grouped = groups.len() > 1;
        if grouped && !valid_grouping(&groups) {
            return false;
        }
        let digits: Vec<_> = groups.into_iter().flatten().copied().collect();
        if let Some(separator) = self.grouping.filter(|_| grouped) {
            for (index, c) in digits.iter().enumerate() {
                let remaining = digits.len() - index;
                if index > 0
                    && remaining >= self.primary
                    && (remaining - self.primary).is_multiple_of(self.secondary)
                {
                    output.push(separator);
                }
                output.push(*c);
            }
        } else {
            output.extend(digits);
        }
        if let Some(fraction) = fraction {
            output.push(self.decimal);
            output.extend(fraction);
        }
        true
    }
}

fn starts_number(chars: &[char], index: usize, decimal: char) -> bool {
    chars[index].is_ascii_digit()
        || (chars[index] == decimal
            && chars.get(index + 1).is_some_and(char::is_ascii_digit)
            && (index == 0 || !chars[index - 1].is_ascii_digit()))
}

fn number_end(chars: &[char], start: usize, decimal: char, grouping: Option<char>) -> usize {
    let mut end = start;
    while let Some(&c) = chars.get(end) {
        if c.is_ascii_digit() {
            end += 1;
        } else if c == decimal || Some(c) == grouping {
            let next = end + 1;
            if chars.get(next).is_some_and(char::is_ascii_digit)
                || (c == decimal && next == chars.len() && end > start)
            {
                end = next;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    end
}

fn valid_grouping(groups: &[&[char]]) -> bool {
    groups.split_first().is_some_and(|(first, rest)| {
        (1..=3).contains(&first.len()) && rest.iter().all(|part| part.len() == 3)
    })
}

fn is_clock_or_date(chars: &[char], run: Range<usize>) -> bool {
    if (run.start > 0 && chars[run.start - 1] == ':') || chars.get(run.end) == Some(&':') {
        return true;
    }
    let before = &chars[..run.start];
    let word = last_word(before, char::is_alphabetic);
    if !matches!(
        word.to_lowercase().as_str(),
        "until" | "till" | "til" | "since"
    ) {
        return false;
    }
    let date = &chars[run];
    let date = date.strip_suffix(&['.']).unwrap_or(date);
    let groups: Vec<_> = date.split(|&c| c == '.').collect();
    matches!(groups.as_slice(), [day, month] if (1..=2).contains(&day.len()) && (1..=2).contains(&month.len()))
}

fn names_function(chars: &[char]) -> bool {
    let name = last_word(chars, |c| c.is_alphabetic() || c.is_ascii_digit());
    math::is_function(
        &name
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .to_lowercase(),
    )
}

fn last_word(chars: &[char], contains: impl Fn(char) -> bool) -> String {
    let end = chars
        .iter()
        .rposition(|c| !c.is_whitespace())
        .map_or(0, |index| index + 1);
    let start = chars[..end]
        .iter()
        .rposition(|&c| !contains(c))
        .map_or(0, |index| index + 1);
    chars[start..end].iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_comma_reads_grouping_functions_and_partial_expressions() {
        let italian = NumberFormat::from_region(",", ".", 3, 0);
        for (query, expected) in [
            ("2,3 + 1,5", "3,8"),
            ("1.234,56 + 0,44", "1.235"),
            ("2^20", "1.048.576"),
            (",5 + 1", "1,5"),
            ("1,5e3", "1.500"),
            ("2,5k", "2.500"),
            ("max(2,5; 3)", "3"),
            ("max(2,5;3,5)", "3,5"),
            ("round(3,14159; 2)", "3,14"),
            ("max(2, 3)", "3"),
            ("1 + 2,", "3"),
            ("2,5 +", "2,5"),
        ] {
            let result = italian.evaluate(query).unwrap_or_else(|| panic!("{query}"));
            assert!(
                matches!(result.payload, Payload::Value { display, .. } if display == expected),
                "{query}"
            );
        }
        for query in ["1,2,3", "1.5 + 1", "1.23,4 + 1", "12.34 * 2", "1.2345 + 1"] {
            assert!(italian.evaluate(query).is_none(), "{query}");
        }
        let result = italian.evaluate("max(2,5;3,5)").unwrap();
        assert_eq!(result.expression, "max(2,5; 3,5)");
        assert!(matches!(result.payload, Payload::Value { copy_text, .. } if copy_text == "3,5"));
    }

    #[test]
    fn regional_samples_and_unsupported_separators() {
        const SAMPLE: &str = "1,234,567.89";
        for (format, expected) in [
            (
                NumberFormat::from_region(",", "\u{202f}", 3, 0),
                "1\u{202f}234\u{202f}567,89",
            ),
            (NumberFormat::from_region(".", "’", 3, 0), "1’234’567.89"),
            (NumberFormat::from_region(".", ",", 3, 2), "12,34,567.89"),
            (NumberFormat::from_region(",", "", 3, 0), "1234567,89"),
            (NumberFormat::from_region("٫", "٬", 3, 0), SAMPLE),
        ] {
            assert_eq!(format.localized(SAMPLE), expected);
        }
    }
}
