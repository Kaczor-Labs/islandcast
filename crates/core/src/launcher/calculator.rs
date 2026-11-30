//! Arithmetic typed into the search field.

/// An expression the search field holds, with its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calculation {
    /// The expression as the card shows it, with one space around each operator.
    pub expression: String,
    /// The answer in plain digits, ready to copy.
    pub answer: String,
}

/// Evaluates `query` as arithmetic: `+ - * / ^ %`, parentheses and decimal numbers.
///
/// `None` unless the whole query is an expression with at least one operator and a finite answer,
/// so a bare number or an application's name never becomes a card.
pub fn calculate(query: &str) -> Option<Calculation> {
    let tokens = tokenize(query)?;
    if !tokens
        .iter()
        .any(|token| matches!(token, Token::Operator(_)))
    {
        return None;
    }
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
    };
    let value = parser.sum()?;
    if parser.position != tokens.len() || !value.is_finite() {
        return None;
    }
    Some(Calculation {
        expression: describe(&tokens),
        answer: format_number(value),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Number(f64),
    Operator(char),
    Open,
    Close,
}

fn tokenize(query: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut characters = query.chars().peekable();
    while let Some(&character) = characters.peek() {
        match character {
            ' ' => {
                characters.next();
            }
            '0'..='9' | '.' => {
                let mut digits = String::new();
                while let Some(&digit) = characters.peek()
                    && (digit.is_ascii_digit() || digit == '.')
                {
                    digits.push(digit);
                    characters.next();
                }
                tokens.push(Token::Number(digits.parse().ok()?));
            }
            '(' | ')' => {
                tokens.push(if character == '(' {
                    Token::Open
                } else {
                    Token::Close
                });
                characters.next();
            }
            _ => {
                let operator = match character {
                    '+' => '+',
                    '-' | '−' => '−',
                    '*' | '×' => '×',
                    '/' | '÷' => '÷',
                    '^' => '^',
                    '%' => '%',
                    _ => return None,
                };
                tokens.push(Token::Operator(operator));
                characters.next();
            }
        }
    }
    Some(tokens)
}

struct Parser<'tokens> {
    tokens: &'tokens [Token],
    position: usize,
}

impl Parser<'_> {
    fn take(&mut self, wanted: &[char]) -> Option<char> {
        let Some(Token::Operator(operator)) = self.tokens.get(self.position) else {
            return None;
        };
        wanted.contains(operator).then(|| {
            self.position += 1;
            *operator
        })
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(operator) = self.take(&['+', '−']) {
            let right = self.product()?;
            value = if operator == '+' {
                value + right
            } else {
                value - right
            };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.unary()?;
        while let Some(operator) = self.take(&['×', '÷', '%']) {
            let right = self.unary()?;
            value = match operator {
                '×' => value * right,
                '÷' => value / right,
                _ => value % right,
            };
        }
        Some(value)
    }

    fn unary(&mut self) -> Option<f64> {
        if self.take(&['−']).is_some() {
            return Some(-self.unary()?);
        }
        self.power()
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if self.take(&['^']).is_some() {
            // Right-associative, and the exponent may carry its own sign.
            return Some(base.powf(self.unary()?));
        }
        Some(base)
    }

    fn atom(&mut self) -> Option<f64> {
        let token = *self.tokens.get(self.position)?;
        self.position += 1;
        match token {
            Token::Number(value) => Some(value),
            Token::Open => {
                let value = self.sum()?;
                (self.tokens.get(self.position) == Some(&Token::Close)).then(|| {
                    self.position += 1;
                    value
                })
            }
            Token::Operator(_) | Token::Close => None,
        }
    }
}

fn describe(tokens: &[Token]) -> String {
    let mut text = String::new();
    let mut previous: Option<Token> = None;
    for &token in tokens {
        // A minus that follows nothing, an operator or an opening bracket is a sign, not an operation.
        let sign = token == Token::Operator('−')
            && matches!(previous, None | Some(Token::Operator(_) | Token::Open));
        match token {
            Token::Number(value) => text.push_str(&format_number(value)),
            Token::Open => text.push('('),
            Token::Close => text.push(')'),
            Token::Operator(operator) if sign => text.push(operator),
            Token::Operator(operator) => {
                text.push(' ');
                text.push(operator);
                text.push(' ');
            }
        }
        previous = Some(token);
    }
    text
}

/// Up to ten decimals, without trailing zeros or a negative zero.
fn format_number(value: f64) -> String {
    let text = format!("{value:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.replace('-', "−")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(query: &str) -> Option<String> {
        calculate(query).map(|calculation| calculation.answer)
    }

    #[test]
    fn operators_follow_precedence_and_brackets() {
        assert_eq!(answer("12*4.5").as_deref(), Some("54"));
        assert_eq!(answer("2 + 3 * 4").as_deref(), Some("14"));
        assert_eq!(answer("(2 + 3) * 4").as_deref(), Some("20"));
        assert_eq!(answer("2 ^ 3 ^ 2").as_deref(), Some("512"));
        assert_eq!(answer("-2 ^ 2").as_deref(), Some("−4"));
        assert_eq!(answer("10 / 4").as_deref(), Some("2.5"));
        assert_eq!(answer("10 % 4").as_deref(), Some("2"));
        assert_eq!(answer("1 / 3").as_deref(), Some("0.3333333333"));
        assert_eq!(answer("0.1 + 0.2").as_deref(), Some("0.3"));
        assert_eq!(answer("3 - 5").as_deref(), Some("−2"));
    }

    #[test]
    fn only_a_complete_expression_with_an_operator_is_answered() {
        for query in [
            "", "42", "safari", "v50", "2 +", "(2 + 3", "2 + 3)", "1 / 0", "1..2 + 1", "2 2 + 1",
        ] {
            assert_eq!(calculate(query), None, "query {query:?}");
        }
    }

    #[test]
    fn the_card_spaces_operators_and_keeps_signs_tight() {
        let calculation = calculate("12*4.5").unwrap();
        assert_eq!(calculation.expression, "12 × 4.5");
        assert_eq!(calculate("-3*(-2+1)").unwrap().expression, "−3 × (−2 + 1)");
    }
}
