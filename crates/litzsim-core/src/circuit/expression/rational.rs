use super::{
    LEGACY_ORDER, MAX_EXPRESSION_ORDER as LIMIT, Polynomial, Problem, division_by_zero, finite,
    scalar_binary,
};

/// Keep the first s-valued token for diagnostics, even for s^0 or s-s.
#[derive(Clone, Copy, Debug)]
pub(in crate::circuit) enum Term<'a> {
    Number(f64),
    Transfer {
        source: &'a str,
        numerator: Polynomial,
        denominator: Polynomial,
    },
}

impl From<f64> for Term<'_> {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl<'a> Term<'a> {
    pub(in crate::circuit) fn referenced(self, name: &str) -> Result<Term<'_>, Problem> {
        Ok(match self {
            Self::Number(value) => Term::Number(finite(value)?),
            Self::Transfer {
                numerator,
                denominator,
                ..
            } => Term::Transfer {
                source: name,
                numerator,
                denominator,
            },
        })
    }

    pub(in crate::circuit) fn number(self, context: &str) -> Result<f64, Problem> {
        match self {
            Self::Number(value) => Ok(value),
            Self::Transfer { source, .. } => Err(Problem::domain(format!(
                "{context} cannot use s-expression {source}"
            ))),
        }
    }

    pub(super) fn s() -> Self {
        let mut numerator = Polynomial::constant(0.0);
        numerator.degree = 1;
        numerator.coefficients[1] = 1.0;
        Self::Transfer {
            source: "s",
            numerator,
            denominator: Polynomial::constant(1.0),
        }
    }

    fn fraction(
        source: &'a str,
        numerator: Polynomial,
        denominator: Polynomial,
    ) -> Result<Self, Problem> {
        // The next operation must see the same degrees for inline and named operands.
        let denominator = denominator.trimmed();
        denominator.check_divisor()?;
        Ok(Self::Transfer {
            source,
            numerator: numerator.trimmed(),
            denominator,
        })
    }

    pub(super) fn tf(
        terms: &[Self],
        numerator: &[usize],
        denominator: &[usize],
    ) -> Result<Self, Problem> {
        if numerator.len() > denominator.len() {
            return Err(Problem::domain("numerator order exceeds denominator order"));
        }
        let polynomial = |key: &str, indices: &[usize]| {
            let mut result = Polynomial::zero(indices.len() - 1, LIMIT)?;
            for (i, &index) in indices.iter().enumerate() {
                result.coefficients[result.degree - i] =
                    terms[index].number(&format!("tf {key} coefficient {}", i + 1))?;
            }
            Ok(result)
        };
        let numerator = polynomial("numerator", numerator)?;
        let denominator = polynomial("denominator", denominator)?;
        if denominator.coefficients[denominator.degree] == 0.0 {
            return Err(Problem::domain(
                "denominator leading coefficient must be nonzero",
            ));
        }
        Self::fraction("tf", numerator, denominator)
    }

    pub(in crate::circuit) fn coefficients(self) -> (Vec<f64>, Vec<f64>) {
        (
            self.numerator().descending(),
            self.denominator().descending(),
        )
    }

    pub(super) fn numerator(self) -> Polynomial {
        match self {
            Self::Number(value) => Polynomial::constant(value),
            Self::Transfer { numerator, .. } => numerator,
        }
    }

    fn denominator(self) -> Polynomial {
        match self {
            Self::Number(_) => Polynomial::constant(1.0),
            Self::Transfer { denominator, .. } => denominator,
        }
    }

    pub(super) fn negate(self) -> Result<Self, Problem> {
        Ok(match self {
            Self::Number(value) => Self::Number(-value),
            Self::Transfer {
                source,
                numerator,
                denominator,
            } => Self::Transfer {
                source,
                numerator: numerator.scale(-1.0)?,
                denominator,
            },
        })
    }

    pub(super) fn binary(self, op: u8, rhs: Self, polynomial_sides: bool) -> Result<Self, Problem> {
        let source = match (self, rhs) {
            (Self::Number(a), Self::Number(b)) => {
                if op == b'/' && b == 0.0 {
                    return Err(division_by_zero());
                }
                return Ok(Self::Number(scalar_binary(op, a, b)?));
            }
            (Self::Transfer { source, .. }, _) | (_, Self::Transfer { source, .. }) => source,
        };
        let (a, b) = (self.numerator(), self.denominator());
        let (c, d) = (rhs.numerator(), rhs.denominator());
        if polynomial_sides {
            return Ok(Self::Transfer {
                source,
                numerator: a.binary(op, c, LEGACY_ORDER)?,
                denominator: Polynomial::constant(1.0),
            });
        }

        // Bound every product before expanding any of them. Do not cancel common factors.
        let product = |x: Polynomial, y: Polynomial| x.binary(b'*', y, LIMIT);
        let check = |degree| Polynomial::check_order(degree, LIMIT);
        let (numerator, denominator) = match op {
            b'+' | b'-' => {
                check(
                    (a.degree + d.degree)
                        .max(c.degree + b.degree)
                        .max(b.degree + d.degree),
                )?;
                (
                    product(a, d)?.binary(op, product(c, b)?, LIMIT)?,
                    product(b, d)?,
                )
            }
            b'*' => {
                check((a.degree + c.degree).max(b.degree + d.degree))?;
                (product(a, c)?, product(b, d)?)
            }
            b'/' => {
                c.check_divisor()?;
                check((a.degree + d.degree).max(b.degree + c.degree))?;
                (product(a, d)?, product(b, c)?)
            }
            b'^' => {
                let power = rhs.number("Exponent")?;
                if power.fract() != 0.0 {
                    return Err(Problem::domain("s-expression exponent must be an integer"));
                }
                check(a.degree.max(b.degree).saturating_mul(power.abs() as usize))?;
                let (a, b) = if power < 0.0 {
                    a.check_divisor()?;
                    (b, a)
                } else {
                    (a, b)
                };
                let exponent = Polynomial::constant(power.abs());
                (
                    a.binary(b'^', exponent, LIMIT)?,
                    b.binary(b'^', exponent, LIMIT)?,
                )
            }
            _ => unreachable!("parsed operator"),
        };
        Self::fraction(source, numerator, denominator)
    }
}

impl Polynomial {
    fn check_divisor(self) -> Result<(), Problem> {
        if self.degree == 0 && self.coefficients[0] == 0.0 {
            return Err(division_by_zero());
        }
        Ok(())
    }
}
