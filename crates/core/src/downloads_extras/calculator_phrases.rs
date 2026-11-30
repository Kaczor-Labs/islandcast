// Ported from Tinycast, Tinycast/Features/Calculator/Model/CalcPitch.swift,
// CalcPixelDensity.swift, CalcStatistics.swift, CalcFinance.swift and CalcSubstance.swift,
// commit 6bf543fc6e2d7b4ef00726fcc4c492e471d116e6, AGPL-3.0-or-later.
// Scientific values from Tinycast, Tinycast/Features/Calculator/Model/CalcScience.swift,
// commit 91ae75c93fda0e51fc14ce1ae7631f0f94dbfcf8, AGPL-3.0-or-later.

//! Specialized calculator phrases applied before generic unit and arithmetic evaluation.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use super::inline::{Environment, NumberFormat, Value, numeric_display, result, run_calculator};

pub(super) fn evaluate(query: &str, env: &Environment) -> Option<Value> {
    let lower = query.to_lowercase();
    let number = |value: &str| scalar(value, env);
    let convert = || {
        let (source, target) = lower
            .rsplit_once(" to ")
            .or_else(|| lower.rsplit_once(" in "))
            .or_else(|| lower.rsplit_once(" as "))?;
        radix(source, target)
            .map(|answer| result(answer, true, env))
            .or_else(|| pitch(source, target, env))
            .or_else(|| pixels(source, target, env))
            .or_else(|| ingredient(source, target, env))
            .or_else(|| {
                let value = number(source)?;
                match target {
                    "%" | "a %" | "percent" | "percentage" => {
                        quantity(value * 100.0, "%", true, env)
                    }
                    "sci" | "scientific" | "scientific notation" => {
                        Some(result(format!("{value:e}"), true, env))
                    }
                    _ => None,
                }
            })
    };
    percentages(&lower, env)
        .or_else(|| statistics(&lower, env))
        .or_else(|| finance(&lower, env))
        .or_else(|| science(query, env))
        .or_else(convert)
        .or_else(|| {
            let (left, op, right) = [
                (" multiplied by ", "*"),
                (" divided by ", "/"),
                (" raised to the power of ", "^"),
                (" raised to ", "^"),
                (" exponent ", "^"),
                (" plus ", "+"),
                (" minus ", "-"),
            ]
            .into_iter()
            .find_map(|(phrase, op)| {
                lower
                    .split_once(phrase)
                    .map(|(left, right)| (left, op, right))
            })?;
            run_calculator(&format!("{left}{op}{right}"), env)
                .map(|answer| result(answer, true, env))
        })
}

fn scalar(query: &str, env: &Environment) -> Option<f64> {
    let query = match env.numbers {
        NumberFormat::English => query.trim().replace(',', ""),
        NumberFormat::DecimalComma => query.trim().replace('.', "").replace(',', "."),
    };
    let value = query
        .parse::<f64>()
        .ok()
        .or_else(|| run_calculator(&query, env)?.parse::<f64>().ok())?;
    value.is_finite().then_some(value)
}

fn quantity(amount: f64, suffix: &str, chainable: bool, env: &Environment) -> Option<Value> {
    if !amount.is_finite() {
        return None;
    }
    let raw = if amount != 0.0 && !(0.000_001..1e12).contains(&amount.abs()) {
        format!("{amount:.9e}")
    } else {
        format!("{amount:.10}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    };
    let display = numeric_display(&raw, env.numbers);
    let copy = if env.numbers == NumberFormat::DecimalComma {
        raw.replace('.', ",")
    } else {
        raw
    };
    Some(Value::Answer {
        display: format!("{display}{suffix}"),
        copy: format!("{copy}{suffix}"),
        chainable,
    })
}

fn percentages(query: &str, env: &Environment) -> Option<Value> {
    let query = query.replace(" per cent ", "% ").replace(" percent ", "% ");
    if let Some(value) = query.strip_prefix("half of ") {
        return quantity(scalar(value, env)? / 2.0, "", true, env);
    }
    let (left, rest) = query.split_once('%')?;
    let (relation, right) = rest.trim().split_once(' ')?;
    let left = scalar(left, env)? / 100.0;
    let right = scalar(right, env)?;
    let answer = match relation {
        "of" => left * right,
        "on" => right * (1.0 + left),
        "off" => right * (1.0 - left),
        _ => return None,
    };
    quantity(answer, "", true, env)
}

fn statistics(query: &str, env: &Environment) -> Option<Value> {
    let (name, values) = query
        .split_once(" of ")
        .or_else(|| query.split_once(" between "))?;
    if !matches!(
        name,
        "average"
            | "avg"
            | "mean"
            | "midpoint"
            | "halfway"
            | "sum"
            | "total"
            | "min"
            | "smaller"
            | "lesser"
            | "max"
            | "larger"
            | "greater"
            | "median"
            | "count"
            | "standard deviation"
            | "std dev"
            | "stddev"
            | "gcd"
            | "gcf"
            | "lcm"
    ) {
        return None;
    }
    let separator = if env.numbers == NumberFormat::English {
        ','
    } else {
        ';'
    };
    let list = values.replace(" and ", &separator.to_string());
    let mut values: Vec<_> = list
        .split(separator)
        .filter(|item| !item.trim().is_empty())
        .map(|item| scalar(item, env))
        .collect::<Option<_>>()?;
    if values.len() < 2 {
        return None;
    }
    let count = values.len() as f64;
    let sum: f64 = values.iter().sum();
    let average = sum / count;
    values.sort_by(f64::total_cmp);
    let answer = match name {
        "average" | "avg" | "mean" | "midpoint" | "halfway" => average,
        "sum" | "total" => sum,
        "min" | "smaller" | "lesser" => *values.first()?,
        "max" | "larger" | "greater" => *values.last()?,
        "median" => {
            let middle = values.len() / 2;
            if values.len().is_multiple_of(2) {
                (values[middle - 1] + values[middle]) / 2.0
            } else {
                values[middle]
            }
        }
        "count" => count,
        "standard deviation" | "std dev" | "stddev" => (values
            .iter()
            .map(|value| (value - average).powi(2))
            .sum::<f64>()
            / count)
            .sqrt(),
        "gcd" | "gcf" | "lcm" => {
            let numbers = values
                .into_iter()
                .map(|value| {
                    (value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0)
                        .then(|| value.abs() as u64)
                })
                .collect::<Option<Vec<_>>>()?;
            let first = *numbers.first()?;
            numbers.into_iter().skip(1).try_fold(first, |a, b| {
                let divisor = gcd(a, b);
                if name != "lcm" {
                    Some(divisor)
                } else {
                    a.checked_div(divisor).unwrap_or(0).checked_mul(b)
                }
            })? as f64
        }
        _ => return None,
    };
    quantity(answer, "", true, env)
}

fn gcd(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

fn radix(input: &str, target: &str) -> Option<String> {
    let (negative, input) = input
        .trim()
        .strip_prefix('-')
        .map_or((false, input.trim()), |value| (true, value));
    let prefixes = [("0x", 16), ("0b", 2), ("0o", 8)];
    let (digits, base) = prefixes
        .iter()
        .find_map(|(prefix, base)| input.strip_prefix(prefix).map(|rest| (rest, *base)))
        .unwrap_or((input, 10));
    let value = u64::from_str_radix(digits, base).ok()?;
    let body = match target {
        "hex" | "hexadecimal" => format!("0x{value:X}"),
        "bin" | "binary" => format!("0b{value:b}"),
        "oct" | "octal" => format!("0o{value:o}"),
        "dec" | "decimal" => value.to_string(),
        _ => return None,
    };
    Some(if negative { format!("-{body}") } else { body })
}

fn pitch(input: &str, target: &str, env: &Environment) -> Option<Value> {
    let names = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let frequency = |unit| match unit {
        "hz" | "hertz" => Some((1.0, " Hz")),
        "khz" => Some((1000.0, " kHz")),
        _ => None,
    };
    if matches!(target, "pitch" | "note") {
        let (amount, unit) = input.rsplit_once(' ')?;
        let hz = scalar(amount, env)? * frequency(unit)?.0;
        let midi = (69.0 + 12.0 * (hz / 440.0).log2()).round();
        if !(0.0..=127.0).contains(&midi) {
            return None;
        }
        let midi = midi as i64;
        return Some(result(
            format!("{}{}", names[midi as usize % 12], midi / 12 - 1),
            false,
            env,
        ));
    }
    let (factor, suffix) = frequency(target)?;
    let semitone = match input.as_bytes().first()? {
        b'c' => 0,
        b'd' => 2,
        b'e' => 4,
        b'f' => 5,
        b'g' => 7,
        b'a' => 9,
        b'b' => 11,
        _ => return None,
    };
    let rest = input.get(1..)?;
    let (offset, rest) = if let Some(rest) = rest.strip_prefix('b') {
        (-1, rest)
    } else if let Some(rest) = rest.strip_prefix('#') {
        (1, rest)
    } else {
        (0, rest)
    };
    let octave: i32 = rest.parse().ok()?;
    if !(-1..=9).contains(&octave) {
        return None;
    }
    let midi = (octave + 1) * 12 + semitone + offset;
    if !(0..=127).contains(&midi) {
        return None;
    }
    quantity(
        440.0 * 2.0f64.powf(f64::from(midi - 69) / 12.0) / factor,
        suffix,
        true,
        env,
    )
}

fn pixels(input: &str, target: &str, env: &Environment) -> Option<Value> {
    let (amount, unit) = input.trim().rsplit_once(' ')?;
    if let Some((target, ppi)) = target
        .split_once(" at ")
        .or_else(|| target.split_once(" with "))
    {
        let amount = scalar(amount, env)?;
        let density = scalar(ppi.trim().strip_suffix("ppi")?, env)?;
        if density <= 0.0 {
            return None;
        }
        let inch = |unit| match unit {
            "in" | "inch" | "inches" => Some((1.0, " in")),
            "cm" => Some((2.54, " cm")),
            "mm" => Some((25.4, " mm")),
            _ => None,
        };
        return if matches!(unit, "px" | "pixels") {
            let (factor, suffix) = inch(target)?;
            quantity(amount / density * factor, suffix, true, env)
        } else if matches!(target, "px" | "pixels") {
            quantity(amount / inch(unit)?.0 * density, "px", true, env)
        } else {
            None
        };
    }
    let css = |unit| match unit {
        "px" => Some((1.0, "px")),
        "pt" => Some((96.0 / 72.0, "pt")),
        "rem" | "em" => Some((16.0, if unit == "rem" { "rem" } else { "em" })),
        _ => None,
    };
    if unit == "pt" && target != "px" {
        return None;
    }
    let (from, _) = css(unit)?;
    let (to, suffix) = css(target)?;
    quantity(scalar(amount, env)? * from / to, suffix, true, env)
}

fn finance(query: &str, env: &Environment) -> Option<Value> {
    static GROWTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:(interest on) )?([\d.,$]+) (?:after|for) ([\d.,]+) (years?|months?) at ([\d.,]+)%(?: compounding (monthly|quarterly|daily))?$"
    ).expect("compound interest pattern is valid")
    });
    static LOAN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(monthly|total) payment on ([\d.,$]+) over ([\d.,]+) (years?|months?) at ([\d.,]+)%$"
    ).expect("amortization pattern is valid")
    });
    let money = |value: f64, principal: &str| {
        if principal.starts_with('$') {
            let raw = format!("{value:.2}");
            let currency = match env.region.as_deref() {
                Some("CA") => "CAD",
                Some("AU") => "AUD",
                _ => "USD",
            };
            let display = numeric_display(&raw, env.numbers);
            let copy = if env.numbers == NumberFormat::DecimalComma {
                raw.replace('.', ",")
            } else {
                raw
            };
            Some(Value::Answer {
                display: format!("{display} {currency}"),
                copy: format!("{copy} {currency}"),
                chainable: true,
            })
        } else {
            quantity(value, "", true, env)
        }
    };
    let duration = |amount, unit: &str| {
        let amount = scalar(amount, env)?;
        (amount > 0.0).then(|| {
            if unit.starts_with("month") {
                amount / 12.0
            } else {
                amount
            }
        })
    };
    if let Some(captures) = GROWTH.captures(query) {
        let principal = scalar(captures[2].trim_start_matches('$'), env)?;
        let years = duration(&captures[3], &captures[4])?;
        let rate = scalar(&captures[5], env)? / 100.0;
        let compound = match captures.get(6).map(|value| value.as_str()) {
            Some("monthly") => 12.0,
            Some("quarterly") => 4.0,
            Some("daily") => 365.0,
            _ => 1.0,
        };
        let value = principal * (1.0 + rate / compound).powf(years * compound);
        return money(
            if captures.get(1).is_some() {
                value - principal
            } else {
                value
            },
            &captures[2],
        );
    }
    let captures = LOAN.captures(query)?;
    let principal = scalar(captures[2].trim_start_matches('$'), env)?;
    let months = duration(&captures[3], &captures[4])? * 12.0;
    let rate = scalar(&captures[5], env)? / 1200.0;
    let payment = if rate == 0.0 {
        principal / months
    } else {
        principal * rate / (1.0 - (1.0 + rate).powf(-months))
    };
    money(
        if &captures[1] == "total" {
            payment * months
        } else {
            payment
        },
        &captures[2],
    )
}

fn ingredient(input: &str, target: &str, env: &Environment) -> Option<Value> {
    const DENSITIES: &[(&str, f64)] = &[
        ("all purpose flour", 125.0),
        ("whole wheat flour", 120.0),
        ("bread flour", 137.0),
        ("brown sugar", 220.0),
        ("powdered sugar", 120.0),
        ("olive oil", 216.0),
        ("peanut butter", 258.0),
        ("flour", 125.0),
        ("sugar", 200.0),
        ("butter", 227.0),
        ("milk", 244.0),
        ("water", 236.5882365),
        ("honey", 339.0),
        ("salt", 292.0),
        ("oats", 81.0),
    ];
    let (source, grams_per_cup) = DENSITIES.iter().find_map(|(ingredient, grams)| {
        let source = input.strip_suffix(ingredient)?.strip_suffix(' ')?;
        Some((source.strip_suffix(" of").unwrap_or(source), *grams))
    })?;
    let (amount, unit) = source.rsplit_once(' ')?;
    let amount = scalar(amount, env)?;
    let volume = |unit| match unit {
        "cup" | "cups" => Some((1.0, " cup")),
        "ml" => Some((1.0 / 236.5882365, " mL")),
        "l" | "liters" => Some((1000.0 / 236.5882365, " L")),
        _ => None,
    };
    let mass = |unit| match unit {
        "g" | "gram" | "grams" => Some((1.0, " g")),
        "kg" => Some((1000.0, " kg")),
        "oz" => Some((28.349523125, " oz")),
        _ => None,
    };
    if let Some((from, _)) = volume(unit) {
        let (to, suffix) = mass(target)?;
        return quantity(amount * from * grams_per_cup / to, suffix, true, env);
    }
    let (from, _) = mass(unit)?;
    let (to, suffix) = volume(target)?;
    quantity(amount * from / grams_per_cup / to, suffix, true, env)
}

fn science(query: &str, env: &Environment) -> Option<Value> {
    let lower = query.to_lowercase();
    for (name, value, suffix) in [
        ("speed of light", 299792458.0, " m/s"),
        ("speed of sound", 343.0, " m/s"),
        ("standard gravity", 9.80665, " m/s²"),
        ("gravitational constant", 6.6743e-11, " m³/(kg·s²)"),
        ("planck constant", 6.62607015e-34, " J·s"),
        ("boltzmann constant", 1.380649e-23, " J/K"),
        ("avogadro number", 6.02214076e23, ""),
        ("earth radius", 6371.0, " km"),
        ("absolute zero", -273.15, " °C"),
    ] {
        if lower == name || lower.strip_prefix("the ") == Some(name) {
            return quantity(value, suffix, true, env);
        }
    }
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
    })?;
    quantity(molar_mass(formula)?, " g/mol", false, env)
}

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
    if formula.is_empty()
        || formula.len() > 64
        || !formula.bytes().any(|byte| byte.is_ascii_uppercase())
    {
        return None;
    }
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
