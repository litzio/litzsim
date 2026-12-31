use super::transfer::{LEGACY_ORDER, MAX_EXPRESSION_ORDER};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod rational;
pub(super) use rational::Term;

pub(super) fn is_literal_unit(unit: &str) -> bool {
    matches!(unit, "Ohm" | "ohm" | "H" | "F" | "V" | "A" | "Hz" | "W")
}

#[derive(Debug)]
pub(crate) struct Problem {
    pub reason: &'static str,
    pub message: String,
    /// Boxed so that runtime evaluation results stay small.
    pub detail: Option<Box<Detail>>,
}

/// Where in the expression text a problem is, for display. Offsets count UTF-16
/// code units like JavaScript string indices; `end` is exclusive.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Detail {
    pub reason: &'static str,
    pub start: usize,
    pub end: usize,
}

impl Detail {
    /// The whole of `text`, for a value that is not wrong by itself.
    pub(super) fn whole(reason: &'static str, text: &str) -> Option<Box<Self>> {
        Some(Box::new(Self {
            reason,
            start: 0,
            end: text.encode_utf16().count(),
        }))
    }
}

impl Problem {
    pub fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            detail: None,
        }
    }

    pub fn syntax(message: impl Into<String>) -> Self {
        Self::new("syntax", message)
    }

    pub fn domain(message: impl Into<String>) -> Self {
        Self::new("domain", message)
    }

    /// A name nothing defines. `inf` is known but not a value to calculate with.
    pub fn undefined(what: &str, name: &str) -> Self {
        if name == INFINITY {
            Self::domain(INFINITY_USE)
        } else if misspelled_infinity(name) {
            Self::new(
                "undefined",
                format!("Undefined {what}: {name}. {INFINITY_SPELLING}"),
            )
        } else {
            Self::new("undefined", format!("Undefined {what}: {name}"))
        }
    }

    /// `start..end` are byte offsets into `text`.
    fn at(mut self, reason: &'static str, text: &str, start: usize, end: usize) -> Self {
        let utf16 = |byte: usize| text[..byte].encode_utf16().count();
        self.detail = Some(Box::new(Detail {
            reason,
            start: utf16(start),
            end: utf16(end),
        }));
        self
    }

    /// Points at `token`, a slice of `text`, unless the problem is already located
    /// or `token` lies elsewhere.
    fn at_token(self, reason: &'static str, text: &str, token: &str) -> Self {
        let start = token.as_ptr().addr().wrapping_sub(text.as_ptr().addr());
        if self.detail.is_some() || start > text.len() || start + token.len() > text.len() {
            return self;
        }
        self.at(reason, text, start, start + token.len())
    }
}

pub(super) fn finite(value: f64) -> Result<f64, Problem> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Problem::new(
            "nonFinite",
            "Expression produced a non-finite value",
        ))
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
    CONSTANTS.iter().any(|constant| constant.name == name) || function(name).is_some()
}

/// Where a name may appear: numeric expressions (numeric parameters and variables,
/// math function blocks) and s-expressions (variables and transfer functions).
const EVERYWHERE: &[&str] = &["numeric", "sExpression"];
const S_EXPRESSION: &[&str] = &["sExpression"];
/// The whole text of a limit, never part of an expression.
const LIMIT: &[&str] = &["limit"];

pub(super) const INFINITY: &str = "inf";
pub(super) const INFINITY_USE: &str = "inf cannot be used here. Only the limits of a pi, a type2 (Type II), a limiter or a clamping integrator can be unlimited: write inf alone as max or -inf alone as min";

const INFINITY_SPELLING: &str = "For no limit, write inf alone as max or -inf alone as min of a pi, a type2 (Type II), a limiter or a clamping integrator";

/// `Inf` or `infinity` in any case, written for the `inf` of a limit.
fn misspelled_infinity(name: &str) -> bool {
    name != INFINITY
        && (name.eq_ignore_ascii_case(INFINITY) || name.eq_ignore_ascii_case("infinity"))
}

struct Constant {
    name: &'static str,
    contexts: &'static [&'static str],
    description: &'static str,
}

const CONSTANTS: &[Constant] = &[
    Constant {
        name: "pi",
        contexts: EVERYWHERE,
        description: "Ratio of a circle's circumference to its diameter",
    },
    Constant {
        name: "s",
        contexts: S_EXPRESSION,
        description: "Laplace variable",
    },
    Constant {
        name: INFINITY,
        contexts: LIMIT,
        description: "No limit: inf alone as max or -inf alone as min of a pi, a type2 (Type II), a limiter or a clamping integrator",
    },
];

const TF_SIGNATURE: &str = "tf([bn, ..., b0], [an, ..., a0])";
const TF_DESCRIPTION: &str =
    "Transfer function from numerator and denominator coefficients in descending powers of s";

enum Math {
    Unary(fn(f64) -> f64),
    Binary(fn(f64, f64) -> f64),
    Variadic(fn(&[f64]) -> f64),
}

use Math::{Binary, Unary, Variadic};

struct Function {
    names: &'static [&'static str],
    math: Math,
    signature: &'static str,
    description: &'static str,
}

const fn f(
    names: &'static [&'static str],
    math: Math,
    signature: &'static str,
    description: &'static str,
) -> Function {
    Function {
        names,
        math,
        signature,
        description,
    }
}

/// The functions both the parser and `functions` listing read.
const FUNCTIONS: &[Function] = &[
    f(&["sin"], Unary(f64::sin), "sin(x)", "Sine of x in radians"),
    f(
        &["cos"],
        Unary(f64::cos),
        "cos(x)",
        "Cosine of x in radians",
    ),
    f(
        &["tan"],
        Unary(f64::tan),
        "tan(x)",
        "Tangent of x in radians",
    ),
    f(
        &["asin", "arcsin"],
        Unary(f64::asin),
        "asin(x)",
        "Inverse sine in radians",
    ),
    f(
        &["acos", "arccos"],
        Unary(f64::acos),
        "acos(x)",
        "Inverse cosine in radians",
    ),
    f(
        &["atan", "arctan"],
        Unary(f64::atan),
        "atan(x)",
        "Inverse tangent in radians",
    ),
    f(
        &["atan2"],
        Binary(f64::atan2),
        "atan2(y, x)",
        "Angle of the point (x, y) in radians",
    ),
    f(&["sinh"], Unary(f64::sinh), "sinh(x)", "Hyperbolic sine"),
    f(&["cosh"], Unary(f64::cosh), "cosh(x)", "Hyperbolic cosine"),
    f(&["tanh"], Unary(f64::tanh), "tanh(x)", "Hyperbolic tangent"),
    f(
        &["pow"],
        Binary(f64::powf),
        "pow(x, y)",
        "x raised to the power y",
    ),
    f(
        &["pwr"],
        Binary(|x, y| x.abs().powf(y)),
        "pwr(x, y)",
        "Absolute value of x raised to the power y",
    ),
    f(&["sqr"], Unary(|x| x * x), "sqr(x)", "x squared"),
    f(&["sqrt"], Unary(f64::sqrt), "sqrt(x)", "Square root"),
    f(
        &["hypot"],
        Variadic(|args| args.iter().copied().fold(0.0, f64::hypot)),
        "hypot(x1, x2, ...)",
        "Square root of the sum of squares",
    ),
    f(
        &["exp"],
        Unary(f64::exp),
        "exp(x)",
        "e raised to the power x",
    ),
    f(&["ln", "log"], Unary(f64::ln), "ln(x)", "Natural logarithm"),
    f(
        &["log10"],
        Unary(f64::log10),
        "log10(x)",
        "Base-10 logarithm",
    ),
    f(&["abs"], Unary(f64::abs), "abs(x)", "Absolute value"),
    f(
        &["sign"],
        Unary(|x| if x == 0.0 { 0.0 } else { x.signum() }),
        "sign(x)",
        "-1, 0 or 1 by the sign of x",
    ),
    f(
        &["ceil"],
        Unary(f64::ceil),
        "ceil(x)",
        "Smallest integer not less than x",
    ),
    f(
        &["floor"],
        Unary(f64::floor),
        "floor(x)",
        "Largest integer not greater than x",
    ),
    f(
        &["min"],
        Variadic(|args| args.iter().copied().fold(f64::INFINITY, f64::min)),
        "min(x1, x2, ...)",
        "Smallest argument",
    ),
    f(
        &["max"],
        Variadic(|args| args.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        "max(x1, x2, ...)",
        "Largest argument",
    ),
];

/// Functions and constants an expression may use, read from the parser's own tables.
pub fn catalog() -> Value {
    let functions = FUNCTIONS
        .iter()
        .map(|function| {
            let (minimum, maximum) = function.math.arity();
            json!({
                "name": function.names[0],
                "aliases": &function.names[1..],
                "signature": function.signature,
                "minArguments": minimum,
                "maxArguments": maximum,
                "contexts": EVERYWHERE,
                "description": function.description,
            })
        })
        .chain([json!({
            "name": "tf",
            "aliases": [],
            "signature": TF_SIGNATURE,
            "minArguments": 2,
            "maxArguments": 2,
            "contexts": S_EXPRESSION,
            "description": TF_DESCRIPTION,
        })])
        .collect::<Vec<_>>();
    let constants = CONSTANTS
        .iter()
        .map(|constant| {
            json!({
                "name": constant.name,
                "contexts": constant.contexts,
                "description": constant.description,
            })
        })
        .collect::<Vec<_>>();
    json!({"functions": functions, "constants": constants})
}

fn function_index(name: &str) -> Option<usize> {
    FUNCTIONS.iter().position(|function| {
        function
            .names
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(name))
    })
}

fn function(name: &str) -> Option<&'static Math> {
    function_index(name).map(|index| &FUNCTIONS[index].math)
}

impl Math {
    fn arity(&self) -> (usize, Option<usize>) {
        match self {
            Unary(_) => (1, Some(1)),
            Binary(_) => (2, Some(2)),
            Variadic(_) => (1, None),
        }
    }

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
    Tf(Box<[usize]>, Box<[usize]>),
    Negate(usize),
    Binary(u8, usize, usize),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Syntax {
    Scalar,
    Rational,
}

/// Children precede parents so that evaluation and disposal need no recursion.
/// The source text locates problems; node strings are slices of it.
pub(super) struct Expression<'a>(Vec<Node<'a>>, &'a str);

impl<'a> Expression<'a> {
    pub fn parse(text: &'a str, allow_s: bool) -> Result<Self, Problem> {
        Self::parse_with(
            text,
            if allow_s {
                Syntax::Rational
            } else {
                Syntax::Scalar
            },
        )
    }

    pub fn parse_with(text: &'a str, syntax: Syntax) -> Result<Self, Problem> {
        let mut parser = Parser {
            text,
            position: 0,
            syntax,
            in_function: None,
            nodes: Vec::new(),
        };
        parser.expression(0, 0)?;
        if let Some(byte) = parser.peek() {
            let reason = if matches!(byte, b')' | b']') {
                "unmatchedParenthesis"
            } else {
                "expectedOperator"
            };
            return Err(parser.unexpected(reason, "Expected an operator"));
        }
        Ok(Self(parser.nodes, text))
    }

    /// Named factors multiplying the whole expression. Do not descend into
    /// sums, denominators or function calls to pick a tuning knob.
    pub(super) fn factors(&self) -> Vec<&'a str> {
        let mut pending = vec![self.0.len() - 1];
        let mut names = vec![];
        while let Some(index) = pending.pop() {
            match self.0[index] {
                Node::Name(name) => names.push(name),
                Node::Negate(i) | Node::Binary(b'/', i, _) => pending.push(i),
                Node::Binary(b'*', i, j) => pending.extend([i, j]),
                _ => {}
            }
        }
        names
    }

    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.0.iter().filter_map(|node| match node {
            Node::Name(name) => Some(*name),
            _ => None,
        })
    }

    pub(super) fn renamed(&self, source: &'a str, name: &str, new_name: &str) -> Option<String> {
        let mut result = String::new();
        let mut end = 0;
        for token in self.names().filter(|&token| token == name) {
            let start = token.as_ptr().addr() - source.as_ptr().addr();
            result.push_str(&source[end..start]);
            result.push_str(new_name);
            end = start + token.len();
        }
        if end == 0 {
            return None;
        }
        result.push_str(&source[end..]);
        Some(result)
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

    pub(super) fn has_unit(&self) -> bool {
        self.0.iter().any(|node|matches!(node,Node::Number{literal,unit_start,..} if *unit_start < literal.len()))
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
                ))
                .at_token("ambiguousUnit", self.1, name));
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
                    Node::Tf(ref numerator, ref denominator) => {
                        json!({"kind": "tf", "numerator": numerator, "denominator": denominator})
                    }
                    Node::Negate(operand) => json!({"kind": "negate", "operand": operand}),
                    Node::Binary(op, left, right) => json!({
                        "kind": "binary", "operator": char::from(op), "left": left, "right": right,
                    }),
                })
                .collect(),
        )
    }

    pub fn scalar<'v>(
        &self,
        values: &BTreeMap<&str, impl Copy + Into<Term<'v>>>,
    ) -> Result<f64, Problem> {
        self.value(values)?
            .number("Numeric parameter")
            .map_err(|problem| self.at_s_expression(problem))
    }

    /// Points at the s-expression name a numeric context refused.
    pub(super) fn at_s_expression(&self, problem: Problem) -> Problem {
        match problem.message.rsplit_once(" cannot use s-expression ") {
            Some((_, name)) => match self.names().find(|&token| token == name) {
                Some(token) => problem.at_token("sExpressionNotAllowed", self.1, token),
                None => problem,
            },
            None => problem,
        }
    }

    /// Points at a name `resolve` refused, by the kind of refusal.
    pub(super) fn at_name(&self, problem: Problem, name: &str) -> Problem {
        let reason = match problem.reason {
            "undefined" if misspelled_infinity(name) => "infinitySpelling",
            "undefined" => "undefinedVariable",
            "cycle" => "cycle",
            "syntax" => "ambiguousName",
            "domain" if name == INFINITY => "infinityNotAllowed",
            "domain" => return self.at_s_expression(problem),
            _ => return problem,
        };
        problem.at_token(reason, self.1, name)
    }

    pub fn value<'v>(
        &self,
        values: &BTreeMap<&str, impl Copy + Into<Term<'v>>>,
    ) -> Result<Term<'a>, Problem> {
        Ok(self
            .evaluate(values, false)?
            .pop()
            .expect("parsed expression"))
    }

    pub(super) fn bind(
        &self,
        mut name: impl FnMut(&str) -> Result<ScalarSlot, Problem>,
    ) -> Result<ScalarProgram, Problem> {
        let mut instructions: Vec<(usize, Instruction)> = Vec::new();
        let mut constants = Vec::new();
        let mut depth = 0;
        for node in &self.0 {
            let (mut instruction, arity) = match *node {
                Node::Number { value, .. } => (Instruction::read(ScalarSlot::Constant(value)), 0),
                Node::Pi => (Instruction::Constant(std::f64::consts::PI), 0),
                Node::Name(variable) => (
                    Instruction::read(name(variable).map_err(|p| self.at_name(p, variable))?),
                    0,
                ),
                Node::S | Node::Tf(..) => {
                    return Err(Problem::syntax("Expected a scalar expression"));
                }
                Node::Negate(_) => (Instruction::Negate, 1),
                Node::Binary(op, _, _) => (Instruction::Binary(op), 2),
                Node::Call(name, _, ref arguments) => {
                    let function = function_index(name).expect("parsed function");
                    (
                        Instruction::Call(function, arguments.len()),
                        arguments.len(),
                    )
                }
            };
            let destination = depth - arity;
            let start = instructions.len() - arity;
            // In postorder, fully folded operands are consecutive constant pushes.
            // Keep any failed fold in place so evaluation reports the first error.
            constants.clear();
            let mut operands = instructions[start..].iter();
            while let Some((_, Instruction::Constant(value))) = operands.next() {
                constants.push(*value);
            }
            if arity != 0
                && constants.len() == arity
                && let Ok(Some(value)) =
                    instruction.evaluate(&constants, 0.0, &|_| unreachable!("constant operands"))
            {
                instructions.truncate(start);
                instruction = Instruction::Constant(value);
            }
            instructions.push((destination, instruction));
            depth = destination + 1;
        }
        let scratch_len = instructions
            .iter()
            .map(|(destination, _)| destination + 1)
            .max()
            .expect("parsed expression");
        Ok(ScalarProgram {
            instructions,
            scratch_len,
        })
    }

    pub fn transfer(
        &self,
        values: &BTreeMap<&str, Term<'_>>,
    ) -> Result<(Vec<f64>, Vec<f64>), Problem> {
        // Preserve the exact coefficient-wise arithmetic of every valid v22 block.
        // New syntax and cancelled leading terms require the rational evaluator.
        if let Some(&Node::Binary(b'/', numerator, denominator)) = self.0.last()
            && !self.0.iter().any(|node| match node {
                Node::Name(name) => matches!(values.get(name), Some(Term::Transfer { .. })),
                Node::Tf(..) => true,
                _ => false,
            })
            && let Ok(terms) = self.evaluate(values, true)
        {
            let top = terms[numerator].numerator().trimmed().descending();
            let bottom = terms[denominator].numerator().descending();
            if bottom.len() > 1 && bottom[0] != 0.0 && top.len() <= bottom.len() {
                return Ok((top, bottom));
            }
        }
        Ok(self.value(values)?.coefficients())
    }

    fn evaluate<'v>(
        &self,
        values: &BTreeMap<&str, impl Copy + Into<Term<'v>>>,
        polynomial_sides: bool,
    ) -> Result<Vec<Term<'a>>, Problem> {
        self.validate_units(|unit| values.contains_key(unit))?;
        // v22 evaluates the two sides separately, including coefficient-wise scalar division.
        let count = self.0.len() - usize::from(polynomial_sides);
        let mut terms: Vec<Term> = Vec::with_capacity(count);
        let mut arguments = Vec::new();
        for node in &self.0[..count] {
            let term = match *node {
                Node::Number { value, .. } => Term::Number(finite(value)?),
                Node::Pi => Term::Number(std::f64::consts::PI),
                Node::Name(name) => {
                    let value = values
                        .get(name)
                        .ok_or_else(|| self.at_name(Problem::undefined("variable", name), name))?;
                    (*value).into().referenced(name)?
                }
                Node::S => Term::s(),
                Node::Tf(ref numerator, ref denominator) => {
                    Term::tf(&terms, numerator, denominator)?
                }
                Node::Call(name, math, ref indices) => {
                    arguments.clear();
                    for &index in indices {
                        arguments.push(
                            terms[index]
                                .number(name)
                                .map_err(|problem| self.at_s_expression(problem))?,
                        );
                    }
                    Term::Number(math.evaluate(name, &arguments)?)
                }
                Node::Negate(index) => terms[index].negate()?,
                Node::Binary(op, lhs, rhs) => {
                    terms[lhs].binary(op, terms[rhs], polynomial_sides)?
                }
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
    Constant(f64),
    Read(ScalarSlot),
    Negate,
    Binary(u8),
    Call(usize, usize),
}

impl Instruction {
    fn read(slot: ScalarSlot) -> Self {
        match slot {
            ScalarSlot::Constant(value) if value.is_finite() => Self::Constant(value),
            _ => Self::Read(slot),
        }
    }

    #[inline]
    fn evaluate(
        &self,
        operands: &[f64],
        time: f64,
        input: &impl Fn(usize) -> f64,
    ) -> Result<Option<f64>, Problem> {
        Ok(Some(match *self {
            Self::Constant(value) => value,
            Self::Read(slot) => finite(match slot {
                ScalarSlot::Constant(value) => value,
                ScalarSlot::Input(index) => input(index),
                ScalarSlot::Time => time,
            })?,
            Self::Negate => -operands[0],
            Self::Binary(b'/') if operands[1] == 0.0 => return Ok(None),
            Self::Binary(op) => scalar_binary(op, operands[0], operands[1])?,
            Self::Call(function, arity) => {
                let function = &FUNCTIONS[function];
                function
                    .math
                    .evaluate(function.names[0], &operands[..arity])?
            }
        }))
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct ScalarProgram {
    instructions: Vec<(usize, Instruction)>,
    scratch_len: usize,
}

const INLINE_SCALAR_SLOTS: usize = 32;

/// The functions without a jump or a pole inside their domain. A new function
/// counts as jumping until it is listed here.
const CONTINUOUS: &[&str] = &[
    "sin", "cos", "asin", "acos", "atan", "sinh", "cosh", "tanh", "sqr", "sqrt", "hypot", "exp",
    "ln", "log10", "abs", "min", "max",
];

/// What an output does between the times that the solver locates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Motion {
    /// It keeps its value.
    Steady,
    /// It moves without a jump.
    Continuous,
    /// It can jump at a time that the solver does not search for.
    Jumps,
}

/// Trial and accepted evaluations share the immutable program and own their scratch space.
#[derive(Clone)]
pub(crate) struct ScalarEvaluator {
    program: std::sync::Arc<ScalarProgram>,
    scratch: std::cell::RefCell<Vec<f64>>,
}

impl ScalarEvaluator {
    /// Propagate unknown sensor operands at t=0. Only exact multiplication
    /// by zero removes a dependency. Domain failures wait for actual capture.
    pub(crate) fn initial_value(&self, input: impl Fn(usize) -> Option<f64>) -> Option<f64> {
        let mut values = vec![0.; self.program.scratch_len];
        let mut known = vec![false; values.len()];
        for &(dst, ref op) in &self.program.instructions {
            let count = match *op {
                Instruction::Read(ScalarSlot::Input(pin)) => {
                    let value = input(pin);
                    known[dst] = value.is_some();
                    values[dst] = value.unwrap_or_default();
                    continue;
                }
                Instruction::Call(_, n) => n,
                Instruction::Binary(_) => 2,
                Instruction::Negate => 1,
                _ => 0,
            };
            let args = dst..dst + count;
            if matches!(op, Instruction::Binary(b'/')) && known[dst + 1] && values[dst + 1] == 0. {
                return None;
            }
            if known[args.clone()].iter().all(|v| *v) {
                values[dst] = op
                    .evaluate(&values[dst..], 0., &|_| unreachable!())
                    .ok()??;
                known[dst] = true;
            } else {
                known[dst] = matches!(op, Instruction::Binary(b'*'))
                    && args.into_iter().any(|i| known[i] && values[i] == 0.);
                values[dst] = 0.;
            }
        }
        known[0].then_some(values[0])
    }

    pub(crate) fn new(program: std::sync::Arc<ScalarProgram>) -> Self {
        let scratch = if program.scratch_len <= INLINE_SCALAR_SLOTS {
            Vec::new()
        } else {
            vec![0.0; program.scratch_len]
        };
        Self {
            program,
            scratch: std::cell::RefCell::new(scratch),
        }
    }

    /// How the value moves between located events, when `steady` tells which
    /// inputs change only at those events.
    #[inline]
    pub(crate) fn motion(&self, steady: impl Fn(usize) -> bool) -> Motion {
        let mut held = vec![false; self.program.scratch_len];
        let mut previous = &Instruction::Constant(0.0);
        for (destination, instruction) in &self.program.instructions {
            let at = *destination;
            // In postorder the previous instruction is the last operand.
            let grows = matches!(previous, Instruction::Constant(power) if *power > 0.0);
            let (arity, continuous) = match *instruction {
                Instruction::Constant(_) | Instruction::Read(_) => (0, true),
                Instruction::Negate => (1, true),
                Instruction::Binary(b'^') => (2, grows),
                Instruction::Binary(op) => (2, op != b'/' || held[at + 1]),
                Instruction::Call(function, arity) => (
                    arity,
                    match FUNCTIONS[function].names[0] {
                        "pow" | "pwr" => grows,
                        name => CONTINUOUS.contains(&name),
                    },
                ),
            };
            let constant = match *instruction {
                Instruction::Read(ScalarSlot::Input(index)) => steady(index),
                Instruction::Read(ScalarSlot::Time) => false,
                _ => held[at..at + arity].iter().all(|&held| held),
            };
            if !constant && !continuous {
                return Motion::Jumps;
            }
            held[at] = constant;
            previous = instruction;
        }
        if held[0] {
            Motion::Steady
        } else {
            Motion::Continuous
        }
    }

    /// Division by zero aborts the whole runtime expression and yields no value.
    pub(crate) fn evaluate(
        &self,
        time: f64,
        input: impl Fn(usize) -> f64,
    ) -> Result<Option<f64>, Problem> {
        if self.program.scratch_len <= INLINE_SCALAR_SLOTS {
            self.evaluate_into(&mut [0.0; INLINE_SCALAR_SLOTS], time, input)
        } else {
            self.evaluate_into(&mut self.scratch.borrow_mut(), time, input)
        }
    }

    fn evaluate_into(
        &self,
        scratch: &mut [f64],
        time: f64,
        input: impl Fn(usize) -> f64,
    ) -> Result<Option<f64>, Problem> {
        for (destination, instruction) in &self.program.instructions {
            let operands = &mut scratch[*destination..];
            let Some(value) = instruction.evaluate(operands, time, &input)? else {
                return Ok(None);
            };
            operands[0] = value;
        }
        Ok(Some(scratch[0]))
    }
}

#[cfg(test)]
impl ScalarEvaluator {
    // Carry a tangent beside each live operand for the test-only electrical
    // right limit. Decline operators without a derivative rule.
    pub(crate) fn right_slope(
        &self,
        time: f64,
        input: impl Fn(usize) -> f64,
        slope: impl Fn(usize) -> Option<f64>,
    ) -> Option<f64> {
        let mut x = vec![0.; self.program.scratch_len];
        let mut dx = vec![0.; self.program.scratch_len];
        for &(k, ref op) in &self.program.instructions {
            let value = op.evaluate(&x[k..], time, &input).ok()??;
            dx[k] = match *op {
                Instruction::Constant(_) | Instruction::Read(ScalarSlot::Constant(_)) => 0.,
                Instruction::Read(ScalarSlot::Time) => 1.,
                Instruction::Read(ScalarSlot::Input(pin)) => slope(pin)?,
                Instruction::Negate => -dx[k],
                Instruction::Binary(b'+') => dx[k] + dx[k + 1],
                Instruction::Binary(b'-') => dx[k] - dx[k + 1],
                Instruction::Binary(b'*') => dx[k] * x[k + 1] + x[k] * dx[k + 1],
                Instruction::Binary(b'/') => (dx[k] - value * dx[k + 1]) / x[k + 1],
                Instruction::Call(f, 1) => match FUNCTIONS[f].names[0] {
                    "sin" => x[k].cos() * dx[k],
                    "cos" => -x[k].sin() * dx[k],
                    _ => return None,
                },
                _ => return None,
            };
            x[k] = value;
        }
        Some(dx[0])
    }
}

fn division_by_zero() -> Problem {
    Problem::new("nonFinite", "Division by zero")
}

fn scalar_binary(op: u8, left: f64, right: f64) -> Result<f64, Problem> {
    finite(match op {
        b'+' => left + right,
        b'-' => left - right,
        b'*' => left * right,
        b'/' => left / right,
        b'^' => left.powf(right),
        _ => unreachable!("parsed operator"),
    })
}

#[cfg(test)]
mod scalar_tests {
    use super::*;

    #[test]
    fn compiled_scalar_matches_unfolded_bits_and_errors() {
        let wide = format!("hypot({}x)", "1,".repeat(INLINE_SCALAR_SLOTS));
        for source in [
            "2*pi*x",
            "x*2*pi",
            "0.1*pi*x",
            "x*0.1*pi",
            "x+1e16-1e16",
            "-c*x",
            "(-0)*x",
            "min(1, -2, x)+sin(2*pi*t)+atan2(x, c)",
            "hypot(3, 4)*x",
            "2^3^2+x",
            "x*1e308*1e-308",
            "x+1e500",
            "x+(1e308*1e308)",
            "x+(1/-0)",
            "x+sqrt(-1)",
            "x+exp(1000)",
            &wide,
        ] {
            let expression = Expression::parse(source, false).unwrap();
            let program = expression
                .bind(|name| {
                    Ok(match name {
                        "x" => ScalarSlot::Input(0),
                        "t" => ScalarSlot::Time,
                        "c" => ScalarSlot::Constant(2.0),
                        _ => unreachable!("test name"),
                    })
                })
                .unwrap();
            let evaluator = ScalarEvaluator::new(std::sync::Arc::new(program));
            // Reuse scratch across both failed and successful evaluations.
            for x in [f64::NAN, 3.0, -0.0, 0.0, f64::INFINITY, -1.25] {
                let time = 0.125;
                let expected =
                    expression.scalar(&BTreeMap::from([("x", x), ("t", time), ("c", 2.0)]));
                let actual = evaluator
                    .evaluate(time, |_| x)
                    .and_then(|v| v.ok_or_else(division_by_zero));
                match (actual, expected) {
                    (Ok(a), Ok(b)) => assert_eq!(a.to_bits(), b.to_bits(), "{source}, x={x}"),
                    (Err(a), Err(b)) => {
                        assert_eq!((a.reason, a.message), (b.reason, b.message), "{source}");
                    }
                    pair => panic!("{source}, x={x}: {pair:?}"),
                }
            }
        }
    }

    #[test]
    fn jumps_are_found_in_every_position_of_an_expression() {
        // x moves between events and c keeps its value.
        for (source, expected) in [
            ("c+2", Motion::Steady),
            ("sign(c)/c", Motion::Steady),
            ("x+c", Motion::Continuous),
            ("t", Motion::Continuous),
            ("min(abs(x), 3)/7", Motion::Continuous),
            ("x/c", Motion::Continuous),
            ("c/x", Motion::Jumps),
            ("1/t", Motion::Jumps),
            ("x^2+pow(x, 0.5)", Motion::Continuous),
            ("x^-1", Motion::Jumps),
            ("2^x", Motion::Jumps),
            ("pwr(x, c)", Motion::Jumps),
            ("c*sin(1+sign(x))", Motion::Jumps),
            ("tan(x)", Motion::Jumps),
            ("floor(2*t)", Motion::Jumps),
            ("atan2(c, x)", Motion::Jumps),
            ("hypot(1, x, ceil(c))", Motion::Continuous),
        ] {
            let program = Expression::parse(source, false)
                .unwrap()
                .bind(|name| {
                    Ok(match name {
                        "x" => ScalarSlot::Input(0),
                        "c" => ScalarSlot::Input(1),
                        "t" => ScalarSlot::Time,
                        _ => unreachable!("test name"),
                    })
                })
                .unwrap();
            let evaluator = ScalarEvaluator::new(std::sync::Arc::new(program));
            assert_eq!(evaluator.motion(|input| input == 1), expected, "{source}");
        }
    }

    #[test]
    fn failing_constant_subtrees_keep_runtime_error_order() {
        for (source, expected_reads, message) in [
            ("1/0+x", 0, "Division by zero"),
            ("x+1/0", 1, "Division by zero"),
            ("ARCSIN(2)+x", 0, "asin is undefined for these arguments"),
            ("1e500+x", 0, "Expression produced a non-finite value"),
        ] {
            let program = Expression::parse(source, false)
                .unwrap()
                .bind(|_| Ok(ScalarSlot::Input(0)))
                .unwrap();
            let evaluator = ScalarEvaluator::new(std::sync::Arc::new(program));
            let reads = std::cell::Cell::new(0);
            let problem = evaluator
                .evaluate(0.0, |_| {
                    reads.set(reads.get() + 1);
                    1.0
                })
                .and_then(|v| v.ok_or_else(division_by_zero))
                .unwrap_err();
            assert_eq!(reads.get(), expected_reads, "{source}");
            assert_eq!(
                (problem.reason, problem.message.as_str()),
                ("nonFinite", message)
            );
        }
    }
}

struct Parser<'a> {
    text: &'a str,
    position: usize,
    syntax: Syntax,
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

    /// The message keeps the current byte position; the detail locates `start..end`.
    fn fail(&self, message: &str, reason: &'static str, start: usize, end: usize) -> Problem {
        Problem::syntax(format!("{message} at byte {}", self.position + 1))
            .at(reason, self.text, start, end)
    }

    /// Points at the character at the current position, or at the end of the text.
    /// A character the syntax never uses is reported as such, a whole word at a time.
    fn unexpected(&self, reason: &'static str, message: &str) -> Problem {
        let rest = &self.text[self.position..];
        let (reason, length) = match rest.chars().next() {
            None => (reason, 0),
            Some(c) if c.is_ascii_alphanumeric() || "_.+-*/^(),[]".contains(c) => {
                (reason, c.len_utf8())
            }
            Some(c) if c.is_alphanumeric() => (
                "invalidCharacter",
                rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len()),
            ),
            Some(c) => ("invalidCharacter", c.len_utf8()),
        };
        self.fail(message, reason, self.position, self.position + length)
    }

    /// Call after `peek`. At the end of the text, points at the bracket opened at `open`.
    fn unclosed(&self, open: usize, message: &str) -> Problem {
        if self.position < self.text.len() {
            return self.unexpected("expectedOperator", message);
        }
        let reason = if self.text.as_bytes()[open] == b'[' {
            "unclosedBracket"
        } else {
            "unclosedParenthesis"
        };
        self.fail(message, reason, open, open + 1)
    }

    fn push(&mut self, node: Node<'a>) -> usize {
        let index = self.nodes.len();
        self.nodes.push(node);
        index
    }

    fn expression(&mut self, minimum: u8, depth: usize) -> Result<usize, Problem> {
        // Nesting grows the stack, but adjacent arguments and left-associative operators do not.
        if depth >= 128 {
            let position = self.position;
            return Err(self.fail(
                "Expression nesting is too deep",
                "tooDeep",
                position,
                position,
            ));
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
                let end = self.position;
                let node = match &self.text[start..end] {
                    "pi" => Node::Pi,
                    "s" if self.syntax != Syntax::Scalar => {
                        if let Some(name) = self.in_function {
                            return Err(Problem::domain(format!(
                                "{name} arguments cannot contain s"
                            ))
                            .at("sNotAllowed", self.text, start, end));
                        }
                        Node::S
                    }
                    "s" => {
                        return Err(self.fail(
                            "s is only allowed in a transfer expression",
                            "sNotAllowed",
                            start,
                            end,
                        ));
                    }
                    name if self.syntax == Syntax::Rational
                        && name.eq_ignore_ascii_case("tf")
                        && self.peek() == Some(b'(') =>
                    {
                        let open = self.position;
                        self.position += 1;
                        let numerator = self.coefficients(depth)?;
                        self.expect(b',', "Expected ',' between coefficient arrays", open)?;
                        let denominator = self.coefficients(depth)?;
                        self.expect(b')', "Expected ')'", open)?;
                        Node::Tf(numerator, denominator)
                    }
                    name => match function(name) {
                        Some(math) => self.call(name, start, math, depth)?,
                        // A name cannot be followed by '(', so this was meant as a call.
                        None if self.peek() == Some(b'(') => {
                            let (reason, message) = if name.eq_ignore_ascii_case("tf") {
                                (
                                    "sNotAllowed",
                                    format!("{name} is only allowed in a transfer expression"),
                                )
                            } else {
                                ("unknownFunction", format!("Unknown function: {name}"))
                            };
                            return Err(Problem::syntax(format!(
                                "{message} at byte {}",
                                start + 1
                            ))
                            .at(reason, self.text, start, end));
                        }
                        None => Node::Name(name),
                    },
                };
                self.push(node)
            }
            _ => {
                return Err(
                    self.unexpected("expectedOperand", "Expected a number, name or parenthesis")
                );
            }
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

    /// Expects `byte` inside the bracket opened at `open`.
    fn expect(&mut self, byte: u8, message: &str, open: usize) -> Result<(), Problem> {
        if self.peek() != Some(byte) {
            return Err(self.unclosed(open, message));
        }
        self.position += 1;
        Ok(())
    }

    fn coefficients(&mut self, depth: usize) -> Result<Box<[usize]>, Problem> {
        if self.peek() != Some(b'[') {
            return Err(self.unexpected("expectedCoefficients", "Expected a coefficient array"));
        }
        let open = self.position;
        self.position += 1;
        let mut indices = Vec::new();
        loop {
            Polynomial::check_order(indices.len(), MAX_EXPRESSION_ORDER)
                .map_err(|problem| problem.at("orderTooHigh", self.text, open, self.position))?;
            indices.push(self.expression(0, depth + 1)?);
            if self.peek() == Some(b']') {
                self.position += 1;
                return Ok(indices.into_boxed_slice());
            }
            self.expect(b',', "Expected ',' or ']'", open)?;
        }
    }

    fn group(&mut self, depth: usize) -> Result<usize, Problem> {
        let open = self.position;
        self.position += 1;
        let term = self.expression(0, depth + 1)?;
        if self.peek() != Some(b')') {
            return Err(self.unclosed(open, "Expected ')'"));
        }
        self.position += 1;
        Ok(term)
    }

    fn call(
        &mut self,
        name: &'a str,
        start: usize,
        math: &'static Math,
        depth: usize,
    ) -> Result<Node<'a>, Problem> {
        if self.peek() != Some(b'(') {
            let message = format!("Expected '(' after {name}");
            return Err(self.fail(&message, "expectedCall", start, start + name.len()));
        }
        let open = self.position;
        self.position += 1;
        let previous = self.in_function.replace(name);
        let mut arguments = Vec::new();
        if self.peek() != Some(b')') {
            loop {
                arguments.push(self.expression(0, depth + 1)?);
                match self.peek() {
                    Some(b',') => self.position += 1,
                    Some(b')') => break,
                    _ => return Err(self.unclosed(open, "Expected ',' or ')'")),
                }
            }
        }
        self.in_function = previous;
        if let Some(error) = math.arity_error(arguments.len()) {
            // Through the closing parenthesis.
            let end = self.position + 1;
            return Err(self.fail(&format!("{name} {error}"), "argumentCount", start, end));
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
                return Err(self.fail(
                    "Expected exponent digits",
                    "invalidNumber",
                    start,
                    self.position,
                ));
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
            return Err(self.fail("Invalid numeric suffix", "invalidUnit", end, self.position));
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
        let value = literal
            .parse()
            .map_err(|_| self.fail("Invalid number", "invalidNumber", start, self.position))?;
        Ok(Node::Number {
            value,
            literal: &self.text[start..self.position],
            suffix_start: end - start,
            unit_start: unit_start - start,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Polynomial {
    coefficients: [f64; MAX_EXPRESSION_ORDER + 1],
    // v22 keeps the written degree until the numerator is exported.
    degree: usize,
}

impl Polynomial {
    fn constant(value: f64) -> Self {
        let mut coefficients = [0.0; MAX_EXPRESSION_ORDER + 1];
        coefficients[0] = value;
        Self {
            coefficients,
            degree: 0,
        }
    }

    fn check_order(degree: usize, limit: usize) -> Result<(), Problem> {
        if degree > limit {
            return Err(Problem::domain(format!("Polynomial order exceeds {limit}")));
        }
        Ok(())
    }

    fn zero(degree: usize, limit: usize) -> Result<Self, Problem> {
        Self::check_order(degree, limit)?;
        Ok(Self {
            coefficients: [0.0; MAX_EXPRESSION_ORDER + 1],
            degree,
        })
    }

    fn trimmed(mut self) -> Self {
        while self.degree > 0 && self.coefficients[self.degree] == 0.0 {
            self.degree -= 1;
        }
        self
    }

    fn descending(&self) -> Vec<f64> {
        self.coefficients[..=self.degree]
            .iter()
            .rev()
            .copied()
            .collect()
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

    fn binary(self, op: u8, rhs: Self, limit: usize) -> Result<Self, Problem> {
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
                let mut result = Self::zero(self.degree.max(rhs.degree), limit)?;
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
                let mut result = Self::zero(self.degree + rhs.degree, limit)?;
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
                Self::check_order(self.degree.saturating_mul(power as usize), limit)?;
                let mut result = Self::constant(1.0);
                for _ in 0..power as usize {
                    result = result.binary(b'*', self, limit)?;
                }
                Ok(result)
            }
            _ => unreachable!("parsed operator"),
        }
    }
}
