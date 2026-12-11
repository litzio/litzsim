use super::transfer::MAX_ORDER;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Range;

pub(super) fn is_literal_unit(unit: &str) -> bool {
    matches!(unit, "Ohm" | "ohm" | "H" | "F" | "V" | "A" | "Hz" | "W")
}

#[derive(Debug)]
pub(crate) struct Problem {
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

pub(super) fn reserved(name: &str) -> bool {
    matches!(name, "pi" | "s") || function(name).is_some()
}

enum Math {
    Unary(fn(f64) -> f64),
    Binary(fn(f64, f64) -> f64),
    Variadic(fn(&[f64]) -> f64),
}

use Math::{Binary, Unary, Variadic};

const FUNCTIONS: &[(&[&str], Math)] = &[
    (&["sin"], Unary(f64::sin)),
    (&["cos"], Unary(f64::cos)),
    (&["tan"], Unary(f64::tan)),
    (&["asin", "arcsin"], Unary(f64::asin)),
    (&["acos", "arccos"], Unary(f64::acos)),
    (&["atan", "arctan"], Unary(f64::atan)),
    (&["atan2"], Binary(f64::atan2)),
    (&["sinh"], Unary(f64::sinh)),
    (&["cosh"], Unary(f64::cosh)),
    (&["tanh"], Unary(f64::tanh)),
    (&["pow"], Binary(f64::powf)),
    (&["pwr"], Binary(|x, y| x.abs().powf(y))),
    (&["sqr"], Unary(|x| x * x)),
    (&["sqrt"], Unary(f64::sqrt)),
    (
        &["hypot"],
        Variadic(|args| args.iter().copied().fold(0.0, f64::hypot)),
    ),
    (&["exp"], Unary(f64::exp)),
    (&["ln", "log"], Unary(f64::ln)),
    (&["log10"], Unary(f64::log10)),
    (&["abs"], Unary(f64::abs)),
    (
        &["sign"],
        Unary(|x| if x == 0.0 { 0.0 } else { x.signum() }),
    ),
    (&["ceil"], Unary(f64::ceil)),
    (&["floor"], Unary(f64::floor)),
    (
        &["min"],
        Variadic(|args| args.iter().copied().fold(f64::INFINITY, f64::min)),
    ),
    (
        &["max"],
        Variadic(|args| args.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
    ),
];

/// Functions whose value steps where the argument crosses a threshold.
fn steps(function: usize) -> bool {
    matches!(FUNCTIONS[function].0[0], "sign" | "ceil" | "floor")
}

fn function(name: &str) -> Option<&'static Math> {
    FUNCTIONS.iter().find_map(|(names, math)| {
        names
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(name))
            .then_some(math)
    })
}

impl Math {
    fn arity_error(&self, count: usize) -> Option<&'static str> {
        match self {
            Unary(_) if count != 1 => Some("expects one argument"),
            Binary(_) if count != 2 => Some("expects two arguments"),
            Variadic(_) if count == 0 => Some("expects at least one argument"),
            _ => None,
        }
    }

    fn evaluate(&self, name: &str, args: &[f64]) -> Result<f64, Problem> {
        let value = match self {
            Unary(evaluate) => evaluate(args[0]),
            Binary(evaluate) => evaluate(args[0], args[1]),
            Variadic(evaluate) => evaluate(args),
        };
        finite(value).map_err(|mut problem| {
            problem.message = if value.is_nan() {
                format!("{name} is undefined for these arguments")
            } else {
                format!("{name} produced a non-finite value")
            };
            problem
        })
    }
}

enum Node<'a> {
    Number {
        value: f64,
        literal: &'a str,
        suffix_start: usize,
        unit_start: usize,
    },
    Pi,
    Name(&'a str),
    S,
    Call(&'a str, &'static Math, Box<[usize]>),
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
            in_function: None,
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

    /// Keep the runtime expression and write out its local constants.
    pub(super) fn with_constants(&self, source: &'a str, values: &BTreeMap<&str, f64>) -> String {
        let mut result = String::new();
        let mut end = 0;
        for node in &self.0 {
            let (token, value) = match *node {
                Node::Name(name) => match values.get(name) {
                    Some(&value) => (name, value),
                    None => continue,
                },
                // Remove units so names in the destination scope cannot make
                // an already evaluated numeric literal ambiguous.
                Node::Number {
                    literal,
                    value,
                    suffix_start,
                    ..
                } if suffix_start < literal.len() => (literal, value),
                _ => continue,
            };
            // Tokens are slices of source, in source order.
            let start = token.as_ptr().addr() - source.as_ptr().addr();
            result.push_str(&source[end..start]);
            if value.is_sign_negative() {
                result.push_str(&format!("({value:e})"));
            } else {
                result.push_str(&format!("{value:e}"));
            }
            end = start + token.len();
        }
        result.push_str(&source[end..]);
        result
    }

    pub fn validate_units(&self, is_defined: impl Fn(&str) -> bool) -> Result<(), Problem> {
        for node in &self.0 {
            if let Node::Number {
                literal,
                suffix_start,
                unit_start,
                ..
            } = *node
                && unit_start < literal.len()
                && let Some(start) = [suffix_start, unit_start]
                    .into_iter()
                    .find(|&start| is_defined(&literal[start..]))
            {
                let (number, name) = literal.split_at(start);
                return Err(Problem::syntax(format!(
                    "Ambiguous unit in '{literal}': '{name}' is a defined variable. Write '{number}*{name}' for multiplication."
                )));
            }
        }
        Ok(())
    }

    pub fn literal_unit(&self, source: &str) -> Option<&'a str> {
        let source = source.trim_ascii();
        let source = source
            .strip_prefix(['+', '-'])
            .unwrap_or(source)
            .trim_ascii_start();
        match self.0.first()? {
            Node::Number {
                literal,
                unit_start,
                ..
            } if *literal == source && *unit_start < literal.len() => Some(&literal[*unit_start..]),
            _ => None,
        }
    }

    /// Flat syntax for display. Child indices point to earlier nodes, with the root last.
    pub fn display_nodes(&self) -> Value {
        Value::Array(
            self.0
                .iter()
                .map(|node| match *node {
                    Node::Number { literal, .. } => json!({"kind": "number", "literal": literal}),
                    Node::Pi => json!({"kind": "pi"}),
                    Node::Name(name) => json!({"kind": "name", "name": name}),
                    Node::S => json!({"kind": "s"}),
                    Node::Call(name, _, ref arguments) => {
                        json!({"kind": "call", "name": name, "arguments": arguments})
                    }
                    Node::Negate(operand) => json!({"kind": "negate", "operand": operand}),
                    Node::Binary(op, left, right) => json!({
                        "kind": "binary", "operator": char::from(op), "left": left, "right": right,
                    }),
                })
                .collect(),
        )
    }

    pub fn scalar(&self, values: &BTreeMap<&str, f64>) -> Result<f64, Problem> {
        self.evaluate(self.0.len(), values)?
            .last()
            .expect("parsed expression")
            .scalar("Expression")
    }

    pub(super) fn bind(
        &self,
        mut name: impl FnMut(&str) -> Result<ScalarSlot, Problem>,
    ) -> Result<ScalarProgram, Problem> {
        let instructions = self
            .0
            .iter()
            .map(|node| {
                Ok(match *node {
                    Node::Number { value, .. } => Instruction::Read(ScalarSlot::Constant(value)),
                    Node::Pi => Instruction::Read(ScalarSlot::Constant(std::f64::consts::PI)),
                    Node::Name(variable) => Instruction::Read(name(variable)?),
                    Node::S => return Err(Problem::syntax("Expected a scalar expression")),
                    Node::Negate(index) => Instruction::Negate(index),
                    Node::Binary(op, left, right) => Instruction::Binary(op, left, right),
                    Node::Call(name, _, ref arguments) => {
                        let function = FUNCTIONS
                            .iter()
                            .position(|(names, _)| {
                                names.iter().any(|alias| alias.eq_ignore_ascii_case(name))
                            })
                            .expect("parsed function");
                        Instruction::Call(function, arguments.clone())
                    }
                })
            })
            .collect::<Result<_, Problem>>()?;
        Ok(ScalarProgram(instructions))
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
        self.validate_units(|unit| values.contains_key(unit))?;
        let mut terms: Vec<Polynomial> = Vec::with_capacity(count);
        let mut arguments = Vec::new();
        for node in &self.0[..count] {
            let term = match *node {
                Node::Number { value, .. } => Polynomial::constant(finite(value)?),
                Node::Pi => Polynomial::constant(std::f64::consts::PI),
                Node::Name(name) => {
                    let value = *values.get(name).ok_or_else(|| Problem {
                        reason: "undefined",
                        message: format!("Undefined variable: {name}"),
                    })?;
                    Polynomial::constant(finite(value)?)
                }
                Node::S => Polynomial {
                    coefficients: [0.0, 1.0, 0.0, 0.0],
                    degree: 1,
                },
                Node::Call(name, math, ref indices) => {
                    arguments.clear();
                    for &index in indices {
                        arguments.push(terms[index].scalar("Function argument")?);
                    }
                    Polynomial::constant(math.evaluate(name, &arguments)?)
                }
                Node::Negate(index) => terms[index].scale(-1.0)?,
                Node::Binary(op, lhs, rhs) => terms[lhs].binary(op, terms[rhs])?,
            };
            terms.push(term);
        }
        Ok(terms)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ScalarSlot {
    Constant(f64),
    Input(usize),
    Time,
}

#[derive(Debug, PartialEq)]
enum Instruction {
    Read(ScalarSlot),
    Negate(usize),
    Binary(u8, usize, usize),
    Call(usize, Box<[usize]>),
}

#[derive(Debug, PartialEq)]
pub(crate) struct ScalarProgram(Vec<Instruction>);

/// Trial and accepted evaluations share the immutable program and own their scratch space.
#[derive(Clone)]
pub(crate) struct ScalarEvaluator {
    program: std::sync::Arc<ScalarProgram>,
    scratch: std::cell::RefCell<ScalarScratch>,
}

#[derive(Clone)]
struct ScalarScratch {
    terms: Vec<f64>,
    arguments: Vec<f64>,
}

impl ScalarEvaluator {
    pub(crate) fn new(program: std::sync::Arc<ScalarProgram>) -> Self {
        let terms = Vec::with_capacity(program.0.len());
        let arguments = Vec::with_capacity(
            program
                .0
                .iter()
                .filter_map(|instruction| match instruction {
                    Instruction::Call(_, arguments) => Some(arguments.len()),
                    _ => None,
                })
                .max()
                .unwrap_or(0),
        );
        Self {
            program,
            scratch: std::cell::RefCell::new(ScalarScratch { terms, arguments }),
        }
    }

    pub(crate) fn evaluate(&self, time: f64, input: impl Fn(usize) -> f64) -> Result<f64, Problem> {
        self.run(time, input, |_| ())
    }

    /// Whether the expression calls a function that steps (`sign`, `ceil`,
    /// `floor`).
    pub(crate) fn has_steps(&self) -> bool {
        self.program
            .0
            .iter()
            .any(|instruction| matches!(instruction, Instruction::Call(f, _) if steps(*f)))
    }

    /// The outputs of the stepping function calls, in program order. The
    /// expression steps between two evaluations only if these differ.
    pub(crate) fn step_levels(
        &self,
        time: f64,
        input: impl Fn(usize) -> f64,
        levels: &mut Vec<f64>,
    ) -> Result<(), Problem> {
        levels.clear();
        self.run(time, input, |level| levels.push(level))
            .map(|_| ())
    }

    fn run(
        &self,
        time: f64,
        input: impl Fn(usize) -> f64,
        mut step_level: impl FnMut(f64),
    ) -> Result<f64, Problem> {
        let ScalarScratch { terms, arguments } = &mut *self.scratch.borrow_mut();
        terms.clear();
        for instruction in &self.program.0 {
            let value = match *instruction {
                Instruction::Read(slot) => finite(match slot {
                    ScalarSlot::Constant(value) => value,
                    ScalarSlot::Input(index) => input(index),
                    ScalarSlot::Time => time,
                })?,
                Instruction::Negate(index) => -terms[index],
                Instruction::Binary(op, left, right) => {
                    scalar_binary(op, terms[left], terms[right])?
                }
                Instruction::Call(function, ref indices) => {
                    arguments.clear();
                    arguments.extend(indices.iter().map(|&index| terms[index]));
                    let (names, math) = &FUNCTIONS[function];
                    let value = math.evaluate(names[0], arguments)?;
                    if steps(function) {
                        step_level(value);
                    }
                    value
                }
            };
            terms.push(value);
        }
        Ok(*terms.last().expect("compiled expression"))
    }
}

fn division_by_zero() -> Problem {
    Problem {
        reason: "nonFinite",
        message: "Division by zero".into(),
    }
}

fn scalar_binary(op: u8, left: f64, right: f64) -> Result<f64, Problem> {
    finite(match op {
        b'+' => left + right,
        b'-' => left - right,
        b'*' => left * right,
        b'/' if right == 0.0 => return Err(division_by_zero()),
        b'/' => left / right,
        b'^' => left.powf(right),
        _ => unreachable!("parsed operator"),
    })
}

struct Parser<'a> {
    text: &'a str,
    position: usize,
    allow_s: bool,
    in_function: Option<&'a str>,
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
        // Nesting grows the stack, but adjacent arguments and left-associative operators do not.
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
                let number = self.number()?;
                self.push(number)
            }
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'_') => {
                let start = self.position;
                self.take_while(identifier_byte);
                let node = match &self.text[start..self.position] {
                    "pi" => Node::Pi,
                    "s" if self.allow_s => {
                        if let Some(name) = self.in_function {
                            return Err(Problem::domain(format!(
                                "{name} arguments cannot contain s"
                            )));
                        }
                        Node::S
                    }
                    "s" => return Err(self.syntax("s is only allowed in a transfer expression")),
                    name => match function(name) {
                        Some(math) => self.call(name, math, depth)?,
                        None => Node::Name(name),
                    },
                };
                self.push(node)
            }
            _ => return Err(self.syntax("Expected a number, name or parenthesis")),
        };
        loop {
            let (op, left, right, width) = match self.peek() {
                Some(b'*') if self.text.as_bytes().get(self.position + 1) == Some(&b'*') => {
                    (b'^', 7, 7, 2)
                }
                Some(op @ (b'+' | b'-')) => (op, 1, 2, 1),
                Some(op @ (b'*' | b'/')) => (op, 3, 4, 1),
                Some(op @ b'^') => (op, 7, 7, 1),
                _ => break,
            };
            if left < minimum {
                break;
            }
            self.position += width;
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

    fn call(
        &mut self,
        name: &'a str,
        math: &'static Math,
        depth: usize,
    ) -> Result<Node<'a>, Problem> {
        if self.peek() != Some(b'(') {
            return Err(self.syntax(&format!("Expected '(' after {name}")));
        }
        self.position += 1;
        let previous = self.in_function.replace(name);
        let mut arguments = Vec::new();
        if self.peek() != Some(b')') {
            loop {
                arguments.push(self.expression(0, depth + 1)?);
                match self.peek() {
                    Some(b',') => self.position += 1,
                    Some(b')') => break,
                    _ => return Err(self.syntax("Expected ',' or ')'")),
                }
            }
        }
        self.in_function = previous;
        if let Some(error) = math.arity_error(arguments.len()) {
            return Err(self.syntax(&format!("{name} {error}")));
        }
        self.position += 1;
        Ok(Node::Call(name, math, arguments.into_boxed_slice()))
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

    fn number(&mut self) -> Result<Node<'a>, Problem> {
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
            Some(b'k' | b'K') => 3,
            Some(b'M') => 6,
            Some(b'G') => 9,
            _ => 0,
        };
        if scale != 0 {
            self.position += 1;
        }
        let unit_start = self.position;
        self.take_while(identifier_byte);
        let unit = &self.text[unit_start..self.position];
        if !unit.is_empty() && !is_literal_unit(unit) {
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
        let value = literal.parse().map_err(|_| self.syntax("Invalid number"))?;
        Ok(Node::Number {
            value,
            literal: &self.text[start..self.position],
            suffix_start: end - start,
            unit_start: unit_start - start,
        })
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
        if op == b'/' && rhs.degree == 0 && rhs.coefficients[0] == 0.0 {
            return Err(division_by_zero());
        }
        if self.degree == 0 && rhs.degree == 0 {
            return Ok(Self::constant(scalar_binary(
                op,
                self.coefficients[0],
                rhs.coefficients[0],
            )?));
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
