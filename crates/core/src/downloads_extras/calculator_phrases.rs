// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcPitch.swift,
// CalcPixelDensity.swift, CalcStatistics.swift, CalcSubstance.swift and CalcScience.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{collections::BTreeMap, sync::LazyLock};

use super::calculator::{card, collapse, copy_number, display, measured, solve, text};
use super::expression::{Quantity, Token, conversion, unit_named};
use super::inline::{Calculation, Environment, Rates, Value};
use super::worded::{binary, value};

const STATISTICS: &[(&str, &str, &str)] = &[
    ("average of", "average", "Average"),
    ("avg of", "average", "Average"),
    ("mean of", "average", "Average"),
    ("midpoint between", "average", "Average"),
    ("midpoint of", "average", "Average"),
    ("halfway between", "average", "Average"),
    ("sum of", "sum", "Sum"),
    ("total of", "sum", "Sum"),
    ("min of", "min", "Minimum"),
    ("smaller of", "min", "Minimum"),
    ("lesser of", "min", "Minimum"),
    ("max of", "max", "Maximum"),
    ("larger of", "max", "Maximum"),
    ("greater of", "max", "Maximum"),
    ("median of", "median", "Median"),
    ("count of", "count", "Count"),
    ("standard deviation of", "stddev", "Standard Deviation"),
    ("std dev of", "stddev", "Standard Deviation"),
    ("stddev of", "stddev", "Standard Deviation"),
    ("gcd of", "gcd", "Result"),
    ("gcf of", "gcd", "Result"),
    ("greatest common divisor of", "gcd", "Result"),
    ("greatest common factor of", "gcd", "Result"),
    ("lcm of", "lcm", "Result"),
    ("lowest common multiple of", "lcm", "Result"),
    ("least common multiple of", "lcm", "Result"),
];

const INGREDIENTS: &[(&str, f64)] = &[
    ("water", 236.5882365),
    ("milk", 244.0),
    ("buttermilk", 245.0),
    ("heavy cream", 238.0),
    ("cream", 238.0),
    ("sour cream", 230.0),
    ("yogurt", 245.0),
    ("yoghurt", 245.0),
    ("cream cheese", 232.0),
    ("flour", 125.0),
    ("all purpose flour", 125.0),
    ("bread flour", 137.0),
    ("whole wheat flour", 120.0),
    ("sugar", 200.0),
    ("granulated sugar", 200.0),
    ("white sugar", 200.0),
    ("brown sugar", 220.0),
    ("powdered sugar", 120.0),
    ("icing sugar", 120.0),
    ("butter", 227.0),
    ("honey", 339.0),
    ("maple syrup", 315.0),
    ("molasses", 337.0),
    ("corn syrup", 328.0),
    ("oil", 218.0),
    ("vegetable oil", 218.0),
    ("olive oil", 216.0),
    ("coconut oil", 218.0),
    ("shortening", 205.0),
    ("lard", 205.0),
    ("salt", 292.0),
    ("baking soda", 220.8),
    ("baking powder", 220.8),
    ("cocoa", 86.0),
    ("cocoa powder", 86.0),
    ("cornstarch", 128.0),
    ("oats", 81.0),
    ("rolled oats", 81.0),
    ("rice", 185.0),
    ("white rice", 185.0),
    ("brown rice", 190.0),
    ("quinoa", 170.0),
    ("lentils", 192.0),
    ("peanut butter", 258.0),
    ("chocolate chips", 168.0),
    ("raisins", 145.0),
    ("almonds", 143.0),
    ("walnuts", 117.0),
    ("shredded cheese", 113.0),
    ("parmesan", 100.0),
    ("mayonnaise", 220.0),
    ("ketchup", 240.0),
];

const SCIENCE: &[(&str, &str)] = &[
    ("speed of light", "299792458 m/s"),
    ("light speed", "299792458 m/s"),
    ("speed of sound", "343 m/s"),
    ("standard gravity", "9.80665 m/s2"),
    ("gravity", "9.80665 m/s2"),
    ("gravitational constant", "6.6743e-11 m³/(kg·s²)"),
    ("planck constant", "6.62607015e-34 J*s"),
    ("planck's constant", "6.62607015e-34 J*s"),
    ("boltzmann constant", "1.380649e-23 J/K"),
    ("avogadro constant", "6.02214076e23 /mol"),
    ("avogadro number", "6.02214076e23"),
    ("avogadro's number", "6.02214076e23"),
    ("gas constant", "8.314462618 J/(mol·K)"),
    ("elementary charge", "1.602176634e-19 coulomb"),
    ("electron mass", "9.1093837015e-31 kg"),
    ("proton mass", "1.67262192369e-27 kg"),
    ("neutron mass", "1.67492749804e-27 kg"),
    ("earth mass", "5.9722e24 kg"),
    ("mass of earth", "5.9722e24 kg"),
    ("earth radius", "6371 km"),
    ("radius of earth", "6371 km"),
    ("solar mass", "1.98847e30 kg"),
    ("mass of the sun", "1.98847e30 kg"),
    ("absolute zero", "-273.15 °C"),
];

fn molar_mass(formula: &str) -> Option<f64> {
    static ATOMS: LazyLock<BTreeMap<&str, f64>> = LazyLock::new(|| {
        const TABLE: &str = "H 1.008 He 4.0026 Li 6.94 Be 9.0122 B 10.81 C 12.011 N 14.007 O 15.999 F 18.998 Ne 20.18 Na 22.99 Mg 24.305 Al 26.982 Si 28.085 P 30.974 S 32.06 Cl 35.45 Ar 39.95 K 39.098 Ca 40.078 Sc 44.956 Ti 47.867 V 50.942 Cr 51.996 Mn 54.938 Fe 55.845 Co 58.933 Ni 58.693 Cu 63.546 Zn 65.38 Ga 69.723 Ge 72.63 As 74.922 Se 78.971 Br 79.904 Kr 83.798 Rb 85.468 Sr 87.62 Y 88.906 Zr 91.224 Nb 92.906 Mo 95.95 Tc 98 Ru 101.07 Rh 102.91 Pd 106.42 Ag 107.87 Cd 112.41 In 114.82 Sn 118.71 Sb 121.76 Te 127.6 I 126.9 Xe 131.29 Cs 132.91 Ba 137.33 La 138.91 Ce 140.12 Pr 140.91 Nd 144.24 Pm 145 Sm 150.36 Eu 151.96 Gd 157.25 Tb 158.93 Dy 162.5 Ho 164.93 Er 167.26 Tm 168.93 Yb 173.05 Lu 174.97 Hf 178.49 Ta 180.95 W 183.84 Re 186.21 Os 190.23 Ir 192.22 Pt 195.08 Au 196.97 Hg 200.59 Tl 204.38 Pb 207.2 Bi 208.98 Po 209 At 210 Rn 222 Fr 223 Ra 226 Ac 227 Th 232.04 Pa 231.04 U 238.03 Np 237 Pu 244 Am 243 Cm 247 Bk 247 Cf 251 Es 252 Fm 257 Md 258 No 259 Lr 266";
        TABLE
            .split_whitespace()
            .collect::<Vec<_>>()
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|[element, mass]| Some((*element, mass.parse().ok()?)))
            .collect()
    });
    let formula = formula.trim();
    if formula.is_empty() || formula.len() > 64 {
        return None;
    }
    let uppercase;
    let formula = if formula.bytes().any(|byte| byte.is_ascii_uppercase()) {
        formula
    } else {
        if !formula.bytes().any(|byte| byte.is_ascii_digit()) {
            return None;
        }
        uppercase = capitalize_formula(formula, &ATOMS)?;
        &uppercase
    };
    let mut sum = 0.0;
    for part in formula.split(['·', '*', '•', '.']) {
        let mut bytes = part.as_bytes().iter().copied().peekable();
        let multiplier = count(&mut bytes)?;
        let mass = formula_group(&mut bytes, 0, &ATOMS)?;
        if bytes.next().is_some() || mass <= 0.0 {
            return None;
        }
        sum += mass * f64::from(multiplier);
    }
    Some((sum * 1000.0).round() / 1000.0)
}

fn count(bytes: &mut std::iter::Peekable<impl Iterator<Item = u8>>) -> Option<u32> {
    let mut number = 0u32;
    while let Some(digit) = bytes.next_if(u8::is_ascii_digit) {
        number = number
            .checked_mul(10)?
            .checked_add(u32::from(digit - b'0'))?;
        if number == 0 {
            return None;
        }
    }
    Some(number.max(1))
}

fn formula_group(
    bytes: &mut std::iter::Peekable<impl Iterator<Item = u8>>,
    depth: usize,
    atoms: &BTreeMap<&str, f64>,
) -> Option<f64> {
    if depth > 12 {
        return None;
    }
    let mut mass = 0.0;
    while let Some(next) = bytes.next_if(|next| *next != b')' && *next != b']') {
        let weight = match next {
            b'(' | b'[' => {
                let mass = formula_group(bytes, depth + 1, atoms)?;
                let close = if next == b'(' { b')' } else { b']' };
                if bytes.next()? != close || mass <= 0.0 {
                    return None;
                }
                mass
            }
            b'A'..=b'Z' => {
                let mut name = String::from(char::from(next));
                if let Some(letter) = bytes.next_if(u8::is_ascii_lowercase) {
                    name.push(char::from(letter));
                }
                *atoms.get(name.as_str())?
            }
            _ => return None,
        };
        mass += weight * f64::from(count(bytes)?);
    }
    Some(mass)
}

fn capitalize_formula(formula: &str, atoms: &BTreeMap<&str, f64>) -> Option<String> {
    let mut result = String::new();
    let mut start = 0;
    for (end, ch) in formula
        .char_indices()
        .chain(std::iter::once((formula.len(), ' ')))
    {
        if ch.is_ascii_alphabetic() {
            continue;
        }
        if end > start {
            let run = &formula[start..end];
            let mut readings = vec![None; run.len() + 1];
            let mut counts = vec![0_u8; run.len() + 1];
            readings[run.len()] = Some(String::new());
            counts[run.len()] = 1;
            for at in (0..run.len()).rev() {
                for length in 1..=2.min(run.len() - at) {
                    let end = at + length;
                    let name = title(&run[at..end]);
                    if atoms.contains_key(name.as_str())
                        && let Some(tail) = &readings[end]
                    {
                        readings[at] = Some(format!("{name}{tail}"));
                        counts[at] = (counts[at] + counts[end]).min(2);
                    }
                }
            }
            if counts[0] != 1 {
                return None;
            }
            result.push_str(readings[0].as_deref()?);
        }
        if end != formula.len() {
            result.push(ch)
        }
        start = end + ch.len_utf8();
    }
    Some(result)
}

fn title(lower: &str) -> String {
    lower
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |ch| {
                format!("{}{}", ch.to_uppercase(), chars.as_str())
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn science(
    query: &str,
    env: &Environment,
    rates: Option<&Rates>,
) -> Option<Calculation> {
    let lower = query.to_lowercase();
    let formula = [
        "molar mass of ",
        "molar mass ",
        "molecular weight of ",
        "molecular mass of ",
    ]
    .into_iter()
    .find(|lead| lower.starts_with(lead))
    .map(|lead| &query[lead.len()..])
    .or_else(|| {
        lower
            .ends_with(" molar mass")
            .then(|| &query[..query.len() - " molar mass".len()])
    });
    if let Some(formula) = formula {
        let amount = molar_mass(formula)?;
        return Some(card(
            query,
            formula.trim(),
            "Molar Mass",
            Value::Answer {
                display: format!("{} g/mol", display(amount)),
                copy: format!("{} g/mol", copy_number(amount)),
                chainable: false,
            },
        ));
    }
    for &(phrase, literal) in SCIENCE {
        if let Some((index, _)) = lower.match_indices(phrase).find(|(index, matched)| {
            !lower[..*index]
                .chars()
                .next_back()
                .is_some_and(char::is_alphabetic)
                && !lower[*index + matched.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphabetic)
        }) {
            // A Unicode case mapping can change byte offsets. These literals only have ASCII names.
            let prefix = query.get(..index)?;
            let suffix = query.get(index + phrase.len()..)?;
            if matches!(
                format!("{prefix}{suffix}")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "" | "the"
            ) {
                let (amount, unit) = literal.split_once(' ').unwrap_or((literal, ""));
                let amount = amount.parse::<f64>().ok()?;
                let suffix = if unit.is_empty() {
                    String::new()
                } else {
                    format!(" {unit}")
                };
                return Some(card(
                    query,
                    title(phrase),
                    "Value",
                    Value::Answer {
                        display: format!("{}{suffix}", display(amount)),
                        copy: format!("{}{suffix}", copy_number(amount)),
                        chainable: true,
                    },
                ));
            }
            let rewritten = format!("{prefix}{literal}{suffix}");
            let mut result = super::calculator::evaluate(&rewritten, env, rates)?;
            if matches!(result.value, Value::Error(_)) {
                return None;
            }
            result.expression = query.to_owned();
            result.source_badge = Some(title(phrase));
            return Some(result);
        }
    }
    None
}

pub(super) fn evaluate(tokens: &[Token], query: &str) -> Option<Calculation> {
    statistics(tokens,query)
        .or_else(|| substance(tokens,query))
        .or_else(|| pixels(tokens,query))
        .or_else(|| pitch(tokens,query))
        .or_else(|| {
            let (left,right) = conversion(tokens)?;
            if !matches!(right,[Token::Word(word)] if matches!(word.as_str(),"percent" | "percentage")) { return None }
            let percent = super::worded::scalar(left)? * 100.0;
            Some(card(collapse(query),"Expression","Percentage",Value::Answer {
                display:format!("{}%",display(percent)),copy:format!("{}%",copy_number(percent)),chainable:true,
            }))
        })
}

fn statistics(tokens: &[Token], query: &str) -> Option<Calculation> {
    for &(prefix, function, badge) in STATISTICS {
        let count = prefix.split_whitespace().count();
        let Some(head) = tokens.get(..count) else {
            continue;
        };
        if !head
            .iter()
            .zip(prefix.split_whitespace())
            .all(|(token, word)| token.word() == Some(word))
        {
            continue;
        }
        let mut call = vec![Token::Word(function.into()), Token::Op('(')];
        let mut depth = 0;
        let mut items = 1;
        for token in &tokens[count..] {
            if *token == Token::Op('(') {
                depth += 1
            }
            if *token == Token::Op(')') {
                depth -= 1
            }
            if depth == 0 && (*token == Token::Comma || token.word() == Some("and")) {
                items += 1;
                call.push(Token::Comma);
            } else {
                call.push(token.clone())
            }
        }
        if items < 2 {
            return None;
        }
        call.push(Token::Op(')'));
        let result = value(&call, None)?;
        return Some(
            card(collapse(query), "Expression", badge, measured(&result))
                .with_currency(result.unit.is_some_and(|unit| unit.category == "currency")),
        );
    }
    None
}

fn substance(tokens: &[Token], query: &str) -> Option<Calculation> {
    const CUP_MILLILITERS: f64 = 236.5882365;
    let mut density_tokens = None;
    if tokens.len() > 2 && tokens[0].word() == Some("density") && tokens[1].word() == Some("of") {
        density_tokens = Some(&tokens[2..]);
    } else if let Some((tail, head)) = tokens.split_last()
        && tail.word() == Some("density")
    {
        density_tokens = Some(head);
    }
    let name = |tokens: &[Token]| {
        tokens
            .iter()
            .map(Token::word)
            .collect::<Option<Vec<_>>>()
            .map(|words| words.join(" "))
    };
    if let Some(tokens) = density_tokens {
        let name = name(tokens)?;
        let grams = INGREDIENTS
            .iter()
            .find(|(ingredient, _)| *ingredient == name)?
            .1;
        let output = display(grams / CUP_MILLILITERS);
        return Some(card(
            query,
            title(&name),
            "Density",
            text(format!("{output} g/cm³"), false),
        ));
    }
    let (left, right) = conversion(tokens)?;
    let [unit] = right else { return None };
    let unit = unit_named(unit.word()?)?;
    for length in (1..=left.len().saturating_sub(1).min(3)).rev() {
        let (prefix, tail) = left.split_at(left.len() - length);
        let Some(ingredient) = name(tail) else {
            continue;
        };
        let Some((_, grams)) = INGREDIENTS.iter().find(|(word, _)| *word == ingredient) else {
            continue;
        };
        let prefix = if prefix.last().and_then(Token::word) == Some("of") {
            &prefix[..prefix.len() - 1]
        } else {
            prefix
        };
        let source = value(prefix, None)?;
        let from = source.unit?;
        let amount = source.amount;
        let grams_per_ml = grams / CUP_MILLILITERS;
        let converted = match (from.category, unit.category) {
            ("volume", "weight") => amount * from.factor * 1000.0 * grams_per_ml / unit.factor,
            ("weight", "volume") => amount * from.factor / (1000.0 * grams_per_ml * unit.factor),
            ("weight", "weight") | ("volume", "volume") => amount * from.factor / unit.factor,
            _ => return None,
        };
        if !converted.is_finite() {
            return None;
        }
        return Some(card(
            format!("{} {} {ingredient}", display(amount), from.symbol),
            title(&ingredient),
            unit.name.clone(),
            measured(&Quantity::with_unit(converted, unit)),
        ));
    }
    None
}

fn pixels(tokens: &[Token], query: &str) -> Option<Calculation> {
    let at = tokens
        .iter()
        .rposition(|token| matches!(token.word(), Some("at" | "with")))?;
    let (left, right) = (&tokens[..at], &tokens[at + 1..]);
    if let Some((amount, unit)) = conversion(left)
        && unit.len() == 1
    {
        let density = value(right, None)?;
        let source = value(amount, None)?;
        if density.unit?.category != "pixelDensity" {
            return None;
        }
        let op = match source.unit?.category {
            "pixels" => '/',
            "length" => '*',
            _ => return None,
        };
        let expression = [
            binary(amount, op, right),
            vec![left[amount.len()].clone(), unit[0].clone()],
        ]
        .concat();
        return solve(&expression, query, None, None, false);
    }
    let [key, of, size @ ..] = left else {
        return None;
    };
    if !matches!(key.word(), Some("ppi" | "density")) || of.word() != Some("of") {
        return None;
    }
    let [width, multiply, height] = right else {
        return None;
    };
    if *multiply != Token::Op('*') && multiply.word() != Some("x") {
        return None;
    }
    let size = if matches!(
        size.last().and_then(Token::word),
        Some("display" | "screen" | "monitor" | "device")
    ) {
        &size[..size.len() - 1]
    } else {
        size
    };
    let diagonal = value(size, None)?;
    let inches = match diagonal.unit {
        None => diagonal.amount,
        Some(unit) if unit.category == "length" => {
            diagonal.amount * unit.factor / unit_named("in")?.factor
        }
        _ => return None,
    };
    let density = width.number()?.hypot(height.number()?) / inches;
    if inches <= 0.0 || !density.is_finite() {
        return None;
    }
    let unit = unit_named("ppi")?;
    Some(card(
        collapse(query),
        "Expression",
        unit.name.clone(),
        measured(&Quantity::with_unit(density, unit)),
    ))
}

fn pitch(tokens: &[Token], query: &str) -> Option<Calculation> {
    let (left, right) = conversion(tokens)?;
    let [target] = right else { return None };
    let target = target.word()?;
    if matches!(target, "pitch" | "note") {
        let frequency = value(left, None)?;
        let unit = frequency.unit.filter(|unit| unit.category == "frequency")?;
        let hz = frequency.amount * unit.factor;
        let midi = (69.0 + 12.0 * (hz / 440.0).log2()).round();
        if !(0.0..=127.0).contains(&midi) {
            return None;
        }
        let notes = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let midi = midi as usize;
        let pitch = format!("{}{}", notes[midi % 12], (midi / 12) as i32 - 1);
        return Some(card(
            collapse(query),
            "Expression",
            "Pitch",
            text(pitch, false),
        ));
    }
    let [note] = left else { return None };
    let name = note.word()?.to_lowercase();
    let mut chars = name.chars();
    let mut step = match chars.next()? {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let mut rest = chars.as_str();
    if let Some(tail) = rest.strip_prefix('b').filter(|tail| !tail.is_empty()) {
        rest = tail;
        step -= 1;
    }
    let octave = rest
        .parse::<i32>()
        .ok()
        .filter(|octave| (-1..=9).contains(octave))?;
    let midi = (octave + 1) * 12 + step;
    if !(0..=127).contains(&midi) {
        return None;
    }
    let unit = unit_named(target).filter(|unit| unit.category == "frequency")?;
    let amount = 440.0 * 2.0_f64.powf(f64::from(midi - 69) / 12.0) / unit.factor;
    Some(card(
        collapse(query),
        "Expression",
        unit.name.clone(),
        measured(&Quantity::with_unit(amount, unit)),
    ))
}
