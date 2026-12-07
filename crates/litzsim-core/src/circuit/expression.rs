use super::transfer::MAX_ORDER;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Debug)]
pub(super) struct Problem {
    pub reason: &'static str,
    pub message: String,
}

impl Problem {
    pub fn syntax(message: impl Into<String>) -> Self {
        Self {
            reason: "syntax",
            message: message.into(),
        }
    }

    pub fn domain(message: impl Into<String>) -> Self {
        Self {
            reason: "domain",
            message: message.into(),
        }
    }
}

pub(super) fn finite(value: f64) -> Result<f64, Problem> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Problem {
            reason: "nonFinite",
            message: "Expression produced a non-finite value".into(),
        })
    }
}

pub(super) fn identifier(name: &str) -> bool {
    matches!(
        name.as_bytes().first(),
        Some(b'a'..=b'z' | b'A'..=b'Z' | b'_')
    ) && name.bytes().all(identifier_byte)
}

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

pub(super) const RESERVED: [&str; 3] = ["pi", "sqrt", "s"];

enum Node<'a> {
    Number(f64, &'a str),
    Pi,
    Name(&'a str),
    S,
    Sqrt(usize),
    Negate(usize),
    Binary(u8, usize, usize),
}

/// Children precede parents so that evaluation and disposal need no recursion.
pub(super) struct Expression<'a>(Vec<Node<'a>>);

impl<'a> Expression<'a> {
    pub fn parse(text: &'a str, allow_s: bool) -> Result<Self, Problem> {
        let mut parser = Parser {
            text,
            position: 0,
            allow_s,
            nodes: Vec::new(),
        };
        parser.expression(0, 0)?;
        if parser.peek().is_some() {
            return Err(parser.syntax("Expected an operator"));
        }
        Ok(Self(parser.nodes))
    }

    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.0.iter().filter_map(|node| match node {
            Node::Name(name) => Some(*name),
            _ => None,
        })
    }

    /// Flat syntax for display. Child indices point to earlier nodes, with the root last.
    pub fn display_nodes(&self) -> Value {
        Value::Array(
            self.0
                .iter()
                .map(|node| match *node {
                    Node::Number(_, literal) => json!({"kind": "number", "literal": literal}),
                    Node::Pi => json!({"kind": "pi"}),
                    Node::Name(name) => json!({"kind": "name", "name": name}),
                    Node::S => json!({"kind": "s"}),
                    Node::Sqrt(operand) => json!({"kind": "sqrt", "operand": operand}),
                    Node::Negate(operand) => json!({"kind": "negate", "operand": operand}),
                    Node::Binary(op, left, right) => json!({
                        "kind": "binary", "operator": char::from(op), "left": left, "right": right,
                    }),
                })
                .collect(),
        )
    }

    pub fn scalar(&self, values: &BTreeMap<&str, f64>) -> Result<f64, Problem> {
        Ok(self
            .evaluate(self.0.len(), values)?
            .last()
            .expect("parsed expression")
            .coefficients[0])
    }

    pub fn transfer(&self, values: &BTreeMap<&str, f64>) -> Result<(Vec<f64>, Vec<f64>), Problem> {
        let Some(&Node::Binary(b'/', numerator, denominator)) = self.0.last() else {
            return Err(Problem::syntax(
                "Expected a top-level division in the transfer function",
            ));
        };
        let terms = self.evaluate(self.0.len() - 1, values)?;
        let numerator = &terms[numerator];
        let denominator = &terms[denominator];
        let coefficients = |polynomial: &Polynomial, powers: Range<usize>| {
            polynomial.coefficients[powers]
                .iter()
                .rev()
                .copied()
                .collect()
        };
        let numerator_degree = (1..=numerator.degree)
            .rev()
            .find(|&power| numerator.coefficients[power] != 0.0)
            .unwrap_or(0);
        Ok((
            coefficients(numerator, 0..numerator_degree + 1),
            coefficients(denominator, 0..denominator.degree + 1),
        ))
    }

    fn evaluate(
        &self,
        count: usize,
        values: &BTreeMap<&str, f64>,
    ) -> Result<Vec<Polynomial>, Problem> {
        let mut terms: Vec<Polynomial> = Vec::with_capacity(count);
        for node in &self.0[..count] {
            let term = match *node {
                Node::Number(number, _) => Polynomial::constant(finite(number)?),
                Node::Pi => Polynomial::constant(std::f64::consts::PI),
                Node::Name(name) => {
                    Polynomial::constant(*values.get(name).ok_or_else(|| Problem {
                        reason: "undefined",
                        message: format!("Undefined variable: {name}"),
                    })?)
                }
                Node::S => Polynomial {
                    coefficients: [0.0, 1.0, 0.0, 0.0],
                    degree: 1,
                },
                Node::Sqrt(index) => {
                    Polynomial::constant(finite(terms[index].scalar("sqrt argument")?.sqrt())?)
                }
                Node::Negate(index) => terms[index].scale(-1.0)?,
                Node::Binary(op, lhs, rhs) => terms[lhs].binary(op, terms[rhs])?,
            };
            terms.push(term);
        }
        Ok(terms)
    }
}

struct Parser<'a> {
    text: &'a str,
    position: usize,
    allow_s: bool,
    nodes: Vec<Node<'a>>,
}

impl<'a> Parser<'a> {
    fn peek(&mut self) -> Option<u8> {
        while self
            .text
            .as_bytes()
            .get(self.position)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.position += 1;
        }
        self.text.as_bytes().get(self.position).copied()
    }

    fn syntax(&self, message: &str) -> Problem {
        Problem::syntax(format!("{message} at byte {}", self.position + 1))
    }

    fn push(&mut self, node: Node<'a>) -> usize {
        let index = self.nodes.len();
        self.nodes.push(node);
        index
    }

    fn expression(&mut self, minimum: u8, depth: usize) -> Result<usize, Problem> {
        // Only nested parentheses, prefixes and right-associative operators grow the stack.
        if depth >= 128 {
            return Err(self.syntax("Expression nesting is too deep"));
        }
        let mut lhs = match self.peek() {
            Some(b'(') => self.group(depth)?,
            Some(sign @ (b'+' | b'-')) => {
                self.position += 1;
                let operand = self.expression(5, depth + 1)?;
                if sign == b'-' {
                    self.push(Node::Negate(operand))
                } else {
                    operand
                }
            }
            Some(b'0'..=b'9' | b'.') => {
                let start = self.position;
                let number = self.number()?;
                self.push(Node::Number(number, &self.text[start..self.position]))
            }
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'_') => {
                let start = self.position;
                self.take_while(identifier_byte);
                let node = match &self.text[start..self.position] {
                    "pi" => Node::Pi,
                    "s" if self.allow_s => Node::S,
                    "s" => return Err(self.syntax("s is only allowed in a transfer expression")),
                    "sqrt" if self.peek() == Some(b'(') => Node::Sqrt(self.group(depth)?),
                    "sqrt" => return Err(self.syntax("Expected '(' after sqrt")),
                    name => Node::Name(name),
                };
                self.push(node)
            }
            _ => return Err(self.syntax("Expected a number, name or parenthesis")),
        };
        loop {
            let (op, left, right) = match self.peek() {
                Some(op @ (b'+' | b'-')) => (op, 1, 2),
                Some(op @ (b'*' | b'/')) => (op, 3, 4),
                Some(op @ b'^') => (op, 7, 7),
                _ => break,
            };
            if left < minimum {
                break;
            }
            self.position += 1;
            let rhs = self.expression(right, depth + 1)?;
            lhs = self.push(Node::Binary(op, lhs, rhs));
        }
        Ok(lhs)
    }

    fn group(&mut self, depth: usize) -> Result<usize, Problem> {
        self.position += 1;
        let term = self.expression(0, depth + 1)?;
        if self.peek() != Some(b')') {
            return Err(self.syntax("Expected ')'"));
        }
        self.position += 1;
        Ok(term)
    }

    fn take_while(&mut self, predicate: impl Fn(u8) -> bool) {
        while self
            .text
            .as_bytes()
            .get(self.position)
            .copied()
            .is_some_and(&predicate)
        {
            self.position += 1;
        }
    }

    fn number(&mut self) -> Result<f64, Problem> {
        let bytes = self.text.as_bytes();
        let start = self.position;
        self.take_while(|byte| byte.is_ascii_digit());
        if bytes.get(self.position) == Some(&b'.') {
            self.position += 1;
            self.take_while(|byte| byte.is_ascii_digit());
        }
        let mantissa_end = self.position;
        let mut exponent = 0;
        if matches!(bytes.get(self.position), Some(b'e' | b'E')) {
            self.position += 1;
            let exponent_start = self.position;
            let negative = bytes.get(self.position) == Some(&b'-');
            if matches!(bytes.get(self.position), Some(b'+' | b'-')) {
                self.position += 1;
            }
            let digits = self.position;
            self.take_while(|byte| byte.is_ascii_digit());
            if digits == self.position {
                return Err(self.syntax("Expected exponent digits"));
            }
            exponent = self.text[exponent_start..self.position]
                .parse::<i64>()
                .unwrap_or(if negative { i64::MIN } else { i64::MAX });
        }
        let end = self.position;
        let scale = match bytes.get(end) {
            Some(b'p') => -12,
            Some(b'n') => -9,
            Some(b'u') => -6,
            Some(b'm') => -3,
            Some(b'k') => 3,
            Some(b'M') => 6,
            Some(b'G') => 9,
            _ => 0,
        };
        if scale != 0 {
            self.position += 1;
        }
        if bytes
            .get(self.position)
            .copied()
            .is_some_and(identifier_byte)
        {
            return Err(self.syntax("Invalid numeric suffix"));
        }
        // Combining decimal exponents before conversion rounds once, just like JSON literals.
        let scaled;
        let literal = if scale == 0 {
            &self.text[start..end]
        } else {
            scaled = format!(
                "{}e{}",
                &self.text[start..mantissa_end],
                exponent.saturating_add(scale)
            );
            &scaled
        };
        literal.parse().map_err(|_| self.syntax("Invalid number"))
    }
}

#[derive(Clone, Copy)]
struct Polynomial {
    coefficients: [f64; MAX_ORDER + 1],
    // Keep the degree of the expression even if a coefficient evaluates to zero.
    degree: usize,
}

impl Polynomial {
    fn constant(value: f64) -> Self {
        Self {
            coefficients: [value, 0.0, 0.0, 0.0],
            degree: 0,
        }
    }

    fn zero(degree: usize) -> Result<Self, Problem> {
        if degree > MAX_ORDER {
            return Err(Problem::domain("Polynomial order exceeds 3"));
        }
        Ok(Self {
            coefficients: [0.0; MAX_ORDER + 1],
            degree,
        })
    }

    fn scalar(self, context: &str) -> Result<f64, Problem> {
        if self.degree != 0 {
            return Err(Problem::domain(format!("{context} must be scalar")));
        }
        Ok(self.coefficients[0])
    }

    fn scale(mut self, factor: f64) -> Result<Self, Problem> {
        for value in &mut self.coefficients[..=self.degree] {
            *value = finite(*value * factor)?;
        }
        Ok(self)
    }

    fn binary(self, op: u8, rhs: Self) -> Result<Self, Problem> {
        if self.degree == 0 && rhs.degree == 0 {
            let left = self.coefficients[0];
            let right = rhs.coefficients[0];
            let value = match op {
                b'+' => left + right,
                b'-' => left - right,
                b'*' => left * right,
                b'/' => left / right,
                b'^' => left.powf(right),
                _ => unreachable!("parsed operator"),
            };
            return Ok(Self::constant(finite(value)?));
        }
        match op {
            b'+' | b'-' => {
                let mut result = Self::zero(self.degree.max(rhs.degree))?;
                for i in 0..=result.degree {
                    let right = rhs.coefficients[i];
                    result.coefficients[i] = finite(if op == b'+' {
                        self.coefficients[i] + right
                    } else {
                        self.coefficients[i] - right
                    })?;
                }
                Ok(result)
            }
            b'*' => {
                let mut result = Self::zero(self.degree + rhs.degree)?;
                for i in 0..=self.degree {
                    for j in 0..=rhs.degree {
                        let product = finite(self.coefficients[i] * rhs.coefficients[j])?;
                        result.coefficients[i + j] = finite(result.coefficients[i + j] + product)?;
                    }
                }
                Ok(result)
            }
            b'/' => {
                let divisor = rhs.scalar("Divisor")?;
                let mut result = self;
                for value in &mut result.coefficients[..=self.degree] {
                    *value = finite(*value / divisor)?;
                }
                Ok(result)
            }
            b'^' => {
                let power = rhs.scalar("Exponent")?;
                if power < 0.0 || power.fract() != 0.0 {
                    return Err(Problem::domain(
                        "Polynomial exponent must be a nonnegative integer",
                    ));
                }
                Self::zero(self.degree.saturating_mul(power as usize))?;
                let mut result = Self::constant(1.0);
                for _ in 0..power as usize {
                    result = result.binary(b'*', self)?;
                }
                Ok(result)
            }
            _ => unreachable!("parsed operator"),
        }
    }
}
