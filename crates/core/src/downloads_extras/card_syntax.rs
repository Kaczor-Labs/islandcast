// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/UI/CalculatorCardView.swift (`CalcSyntax`). AGPL-3.0-or-later.
//
// Changed in the port: the source returns coloured text; here the dimmed byte ranges are returned
// and the view colours them.

//! Which parts of a card's text join its values, so the values read first.

use std::ops::Range;

/// Words only, never a unit: `min` and `in` are also units, so they are matched by position.
const CONNECTORS: [&str; 31] = [
    "to", "of", "off", "on", "as", "from", "ago", "at", "tip", "ratio", "average", "avg", "mean",
    "sum", "total", "round", "nearest", "and", "is", "what", "the", "next", "last", "+", "-", "×",
    "÷", "^", "→", "->", "mod",
];

/// The byte ranges of `text` to dim: whole joining words, and brackets inside any other word.
pub fn dimmed(text: &str) -> Vec<Range<usize>> {
    let words: Vec<&str> = text.split(' ').collect();
    let mut ranges = Vec::new();
    let mut start = 0;
    for (index, word) in words.iter().enumerate() {
        if is_connector(word, index, &words) {
            ranges.push(start..start + word.len());
        } else {
            ranges.extend(
                word.match_indices(['(', ')'])
                    .map(|(offset, _)| start + offset..start + offset + 1),
            );
        }
        start += word.len() + 1;
    }
    ranges
}

/// `in` joins two units and follows one; in `10 in in cm` only the second joins.
fn is_connector(word: &str, index: usize, words: &[&str]) -> bool {
    let lowered = word.to_lowercase();
    if lowered != "in" {
        return CONNECTORS.contains(&lowered.as_str());
    }
    index > 0
        && words
            .get(index + 1)
            .is_some_and(|next| next.to_lowercase() != "in")
}

#[cfg(test)]
mod tests {
    use super::dimmed;

    #[test]
    fn operators_and_brackets_are_dimmed_and_values_are_not() {
        assert_eq!(dimmed("2 × (3 + 4)"), [2..4, 5..6, 8..9, 11..12]);
        assert_eq!(dimmed("10 in in cm"), vec![6..8]);
        assert_eq!(dimmed("min(1, 2)"), [3..4, 8..9]);
    }
}
