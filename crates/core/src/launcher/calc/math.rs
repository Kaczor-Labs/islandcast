// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Calculator/Model/CalcMath.swift. AGPL-3.0-or-later.

//! The calculator's functions, constants and integer operations.

use std::f64::consts::{E, PI, TAU};

use super::token::Operator;

/// Every integer up to 2^53 is exactly representable as an `f64`.
pub const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

/// A function of one argument.
pub fn function(name: &str) -> Option<fn(f64) -> f64> {
    let function: fn(f64) -> f64 = match name {
        "sqrt" => f64::sqrt,
        "log" => f64::log10,
        "ln" => f64::ln,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "cot" => |x| 1.0 / x.tan(),
        "sec" => |x| 1.0 / x.cos(),
        "csc" => |x| 1.0 / x.sin(),
        "asin" | "arcsin" => f64::asin,
        "acos" | "arccos" => f64::acos,
        "atan" | "arctan" => f64::atan,
        "sinh" => f64::sinh,
        "cosh" => f64::cosh,
        "tanh" => f64::tanh,
        "asinh" => f64::asinh,
        "acosh" => f64::acosh,
        "atanh" => f64::atanh,
        "cbrt" => f64::cbrt,
        "exp" => f64::exp,
        "log2" => f64::log2,
        "sign" => |x| {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        },
        "trunc" => f64::trunc,
        _ => return None,
    };
    Some(function)
}

pub fn constant(name: &str) -> Option<f64> {
    Some(match name {
        "pi" | "π" => PI,
        "e" => E,
        "tau" | "τ" => TAU,
        "phi" => (1.0 + 5.0_f64.sqrt()) / 2.0,
        "half" => 0.5,
        _ => return None,
    })
}

/// Factorial for non-negative integers; 170! is the last value representable as an `f64`.
pub fn factorial(value: f64) -> Option<f64> {
    if !(value >= 0.0 && value.round() == value && value <= 170.0) {
        return None;
    }
    let mut result = 1.0;
    let mut next = 2.0;
    while next <= value {
        result *= next;
        next += 1.0;
    }
    Some(result)
}

pub fn takes_multiple_arguments(name: &str) -> bool {
    matches!(
        name,
        "hypot"
            | "round"
            | "log"
            | "gcd"
            | "lcm"
            | "atan2"
            | "pow"
            | "root"
            | "fmod"
            | "min"
            | "max"
            | "sum"
            | "avg"
            | "mean"
            | "average"
            | "median"
            | "count"
            | "stddev"
            | "stdev"
    )
}

pub fn is_function(name: &str) -> bool {
    function(name).is_some() || takes_multiple_arguments(name)
}

pub fn evaluate(name: &str, values: &[f64]) -> Option<f64> {
    let &first = values.first()?;
    if !values.iter().all(|value| value.is_finite()) {
        return None;
    }
    let count = values.len() as f64;
    let mean = || values.iter().fold(0.0, |sum, value| sum + value / count);
    let result = match name {
        "min" => values.iter().copied().fold(first, f64::min),
        "max" => values.iter().copied().fold(first, f64::max),
        "sum" => values.iter().sum(),
        "avg" | "mean" | "average" => mean(),
        "median" => {
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            let middle = sorted.len() / 2;
            if sorted.len() % 2 == 1 {
                sorted[middle]
            } else {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            }
        }
        "count" => count,
        // The sample deviation, as spreadsheets' STDEV: a typed list is a sample, not a population.
        "stddev" | "stdev" => {
            if values.len() < 2 {
                return None;
            }
            let mean = mean();
            let squares = values
                .iter()
                .fold(0.0, |sum, value| sum + (value - mean) * (value - mean));
            (squares / (count - 1.0)).sqrt()
        }
        "hypot" => values.iter().fold(0.0, |sum: f64, &value| sum.hypot(value)),
        "gcd" | "lcm" => {
            let mut accumulator: i64 = if name == "gcd" { 0 } else { 1 };
            for &value in values {
                let positive = exact_integer(value)?.abs();
                let (mut a, mut b) = (accumulator, positive);
                while b != 0 {
                    (a, b) = (b, a % b);
                }
                if name == "gcd" {
                    accumulator = a;
                } else if a == 0 {
                    accumulator = 0;
                } else {
                    accumulator = (accumulator / a).checked_mul(positive)?;
                }
            }
            let result = accumulator as f64;
            return (result.abs() < MAX_EXACT_INTEGER).then_some(result);
        }
        _ => {
            if let (1, Some(function)) = (values.len(), function(name)) {
                function(first)
            } else {
                let &[_, second] = values else {
                    return None;
                };
                match name {
                    "round" => {
                        if !(second.fract() == 0.0 && (-308.0..=308.0).contains(&second)) {
                            return None;
                        }
                        let factor = 10.0_f64.powf(second);
                        let scaled = first * factor;
                        if scaled.is_finite() {
                            scaled.round() / factor
                        } else {
                            first
                        }
                    }
                    "log" => {
                        if !(first > 0.0 && second > 0.0 && second != 1.0) {
                            return None;
                        }
                        first.ln() / second.ln()
                    }
                    "atan2" => first.atan2(second),
                    "pow" => first.powf(second),
                    "root" => {
                        if second == 0.0 {
                            return None;
                        }
                        if first < 0.0 && second % 2.0 != 0.0 && second.round() == second {
                            -(-first).powf(1.0 / second)
                        } else {
                            first.powf(1.0 / second)
                        }
                    }
                    "fmod" => first % second,
                    _ => return None,
                }
            }
        }
    };
    result.is_finite().then_some(result)
}

fn exact_integer(value: f64) -> Option<i64> {
    (value.abs() < MAX_EXACT_INTEGER && value.fract() == 0.0).then_some(value as i64)
}

/// `right` is ignored by `BitNot`.
pub fn bitwise(op: Operator, left: f64, right: f64) -> Option<f64> {
    let lhs = exact_integer(left)?;
    let rhs = exact_integer(right)?;
    let result = match op {
        Operator::BitAnd => lhs & rhs,
        Operator::BitOr => lhs | rhs,
        Operator::BitXor => lhs ^ rhs,
        Operator::BitNot => !lhs,
        Operator::ShiftLeft => {
            let shift = u32::try_from(rhs).ok().filter(|shift| *shift < 64)?;
            let shifted = lhs << shift;
            if shifted >> shift != lhs {
                return None;
            }
            shifted
        }
        Operator::ShiftRight => {
            let shift = u32::try_from(rhs).ok().filter(|shift| *shift < 64)?;
            lhs >> shift
        }
        _ => return None,
    };
    let result = result as f64;
    (result.abs() < MAX_EXACT_INTEGER).then_some(result)
}
