// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcNumberFormat.swift,
// commit e61ba33c0668e0ba4c8a3cec828298fa29069af3, AGPL-3.0-or-later.

/// Numeric separators and group widths used by the calculator.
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
    /// Fixed calculator syntax used by the English setting and by history.
    pub const ENGLISH: Self = Self {
        decimal: '.',
        grouping: Some(','),
        primary: 3,
        secondary: 3,
    };

    /// Decimal-comma formatting with three-digit groups separated by dots.
    pub const DECIMAL_COMMA: Self = Self {
        decimal: ',',
        grouping: Some('.'),
        primary: 3,
        secondary: 3,
    };

    /// Builds the calculator convention from system number formatter settings.
    pub fn from_separators(
        decimal: &str,
        grouping: Option<&str>,
        primary: usize,
        secondary: usize,
    ) -> Option<Self> {
        let decimal = match decimal {
            "." => '.',
            "," => ',',
            _ => return None,
        };
        let grouping = grouping.and_then(|separator| {
            let mut chars = separator.chars();
            let ch = chars.next()?;
            (chars.next().is_none()
                && ch != decimal
                && matches!(
                    ch,
                    '.' | ',' | '\'' | '’' | '\u{a0}' | '\u{202f}' | '\u{2009}'
                ))
            .then_some(ch)
        });
        let (primary, secondary) =
            if decimal == '.' && grouping == Some(',') && (1..=3).contains(&primary) {
                (
                    primary,
                    if (1..=3).contains(&secondary) {
                        secondary
                    } else {
                        primary
                    },
                )
            } else {
                (3, 3)
            };
        Some(Self {
            decimal,
            grouping,
            primary,
            secondary,
        })
    }

    /// Converts the query to English syntax, rejecting ambiguous number runs.
    pub fn canonical(self, query: &str) -> Option<String> {
        if self.decimal == '.' && self.grouping == Some(',') {
            return Some(query.to_owned());
        }
        let chars: Vec<_> = query.chars().collect();
        let mut output = String::with_capacity(query.len());
        let mut start = 0;
        while let Some(&ch) = chars.get(start) {
            if ch == ';' && self.decimal == ',' {
                output.push_str(", ");
                start += 1;
                continue;
            }
            if !starts_number(&chars, start, self.decimal) {
                output.push(ch);
                start += 1;
                continue;
            }
            let end = number_end(&chars, start, self.decimal, self.grouping);
            let run = &chars[start..end];
            if clock_fragment(&chars, start, end) || day_month(&chars, start, end) {
                output.extend(run);
            } else {
                let parts: Vec<_> = run.split(|ch| *ch == self.decimal).collect();
                let groups: Vec<_> = parts[0].split(|ch| Some(*ch) == self.grouping).collect();
                let dotted = self.decimal == '.'
                    && parts.len() > 2
                    && !run.iter().any(|ch| Some(*ch) == self.grouping)
                    || self.grouping == Some('.')
                        && parts.len() == 1
                        && groups.len() > 2
                        && !valid_grouping(&groups);
                if dotted {
                    output.extend(run);
                } else {
                    if parts.len() > 2
                        || parts
                            .get(1)
                            .is_some_and(|part| part.iter().any(|ch| Some(*ch) == self.grouping))
                        || !valid_grouping(&groups)
                    {
                        return None;
                    }
                    output.extend(groups.into_iter().flatten());
                    if let Some(fraction) = parts.get(1) {
                        output.push('.');
                        output.extend(*fraction);
                    }
                }
            }
            start = end;
        }
        Some(output)
    }

    /// Localizes numeric spans in a result or stored history value.
    pub fn localized(self, text: &str) -> String {
        self.rewrite(text, false)
    }

    /// Localizes an expression and its canonical argument separators.
    pub fn localized_expression(self, text: &str) -> String {
        self.rewrite(text, true)
    }

    fn rewrite(self, text: &str, expression: bool) -> String {
        if self == Self::ENGLISH {
            return text.to_owned();
        }
        let chars: Vec<_> = text.chars().collect();
        let mut output = String::with_capacity(text.len());
        let mut index = 0;
        let mut depth = 0;
        let mut function_depth = None;
        while let Some(&ch) = chars.get(index) {
            if !starts_number(&chars, index, '.') {
                if ch == '(' {
                    let name = preceding_word(&chars, index, char::is_alphanumeric);
                    let name = name.trim_start_matches(|c: char| c.is_ascii_digit());
                    if function_depth.is_none()
                        && super::expression::is_function(&name.to_lowercase())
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
                output.push(if expression && self.decimal == ',' && ch == ',' {
                    ';'
                } else {
                    ch
                });
                index += 1;
                continue;
            }
            let end = number_end(&chars, index, '.', function_depth.is_none().then_some(','));
            let run = &chars[index..end];
            let parts: Vec<_> = run.split(|ch| *ch == '.').collect();
            let groups: Vec<_> = parts[0].split(|ch| *ch == ',').collect();
            if clock_fragment(&chars, index, end)
                || day_month(&chars, index, end)
                || parts.len() > 2
                || parts.get(1).is_some_and(|part| part.contains(&','))
                || !valid_grouping(&groups)
            {
                output.extend(run);
            } else {
                let digits: Vec<_> = groups
                    .iter()
                    .flat_map(|group| group.iter())
                    .copied()
                    .collect();
                for (offset, ch) in digits.iter().enumerate() {
                    let remaining = digits.len() - offset;
                    if let Some(separator) = self.grouping
                        && groups.len() > 1
                        && offset > 0
                        && remaining >= self.primary
                        && (remaining - self.primary).is_multiple_of(self.secondary)
                    {
                        output.push(separator);
                    }
                    output.push(*ch);
                }
                if let Some(fraction) = parts.get(1) {
                    output.push(self.decimal);
                    output.extend(*fraction);
                }
            }
            index = end;
        }
        output
    }
}

fn starts_number(chars: &[char], index: usize, decimal: char) -> bool {
    chars[index].is_ascii_digit()
        || chars[index] == decimal
            && chars.get(index + 1).is_some_and(char::is_ascii_digit)
            && (index == 0 || !chars[index - 1].is_ascii_digit())
}

fn number_end(chars: &[char], start: usize, decimal: char, grouping: Option<char>) -> usize {
    let mut end = start;
    while let Some(&ch) = chars.get(end) {
        if ch.is_ascii_digit()
            || (ch == decimal || Some(ch) == grouping)
                && (chars.get(end + 1).is_some_and(char::is_ascii_digit)
                    || ch == decimal && end + 1 == chars.len() && end > start)
        {
            end += 1;
        } else {
            break;
        }
    }
    end
}

fn valid_grouping(groups: &[&[char]]) -> bool {
    groups.len() == 1
        || (1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|group| group.len() == 3)
}

fn clock_fragment(chars: &[char], start: usize, end: usize) -> bool {
    start
        .checked_sub(1)
        .is_some_and(|index| chars[index] == ':')
        || chars.get(end) == Some(&':')
}

fn day_month(chars: &[char], start: usize, end: usize) -> bool {
    let run = chars[start..end]
        .strip_suffix(&['.'])
        .unwrap_or(&chars[start..end]);
    let parts: Vec<_> = run.split(|ch| *ch == '.').collect();
    parts.len() == 2
        && parts.iter().all(|part| (1..=2).contains(&part.len()))
        && matches!(
            preceding_word(chars, start, char::is_alphabetic)
                .to_lowercase()
                .as_str(),
            "until" | "till" | "til" | "since"
        )
}

fn preceding_word(chars: &[char], index: usize, is_word: impl Fn(char) -> bool) -> String {
    let end = chars[..index]
        .iter()
        .rposition(|ch| !ch.is_whitespace())
        .map_or(0, |i| i + 1);
    let start = chars[..end]
        .iter()
        .rposition(|ch| !is_word(*ch))
        .map_or(0, |i| i + 1);
    chars[start..end].iter().collect()
}
