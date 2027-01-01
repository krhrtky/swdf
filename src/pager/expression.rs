use anyhow::{Result, bail, ensure};

pub(super) enum Expression {
    Boolean(bool),
    Compare(Value, Comparison, Value),
    Not(Box<Self>),
    All(Vec<Self>),
    Any(Vec<Self>),
}

pub(super) enum Value {
    Page,
    Total,
    Integer(u8),
}

pub(super) enum Comparison {
    Equal,
    Different,
    Less,
    AtMost,
    Greater,
    AtLeast,
}

impl Value {
    fn number(&self, page: f64, total: f64) -> f64 {
        match self {
            Self::Page => page,
            Self::Total => total,
            Self::Integer(n) => f64::from(*n),
        }
    }
}

impl Expression {
    pub(super) fn parse(source: &str) -> Result<Self> {
        ensure!(
            source.is_ascii() && (1..=1024).contains(&source.len()),
            "expected 1..1024 ASCII bytes"
        );
        let mut parser = Parser { rest: source };
        let parsed = parser.expr(0)?;
        ensure!(parser.rest.is_empty(), "unexpected tokens after expression");
        Ok(parsed)
    }

    pub(super) fn eval(&self, p: f64, n: f64) -> bool {
        match self {
            Self::Boolean(value) => *value,
            Self::Not(expr) => !expr.eval(p, n),
            Self::All(terms) => terms.iter().all(|term| term.eval(p, n)),
            Self::Any(terms) => terms.iter().any(|term| term.eval(p, n)),
            Self::Compare(left, comparison, right) => {
                let a = left.number(p, n);
                let b = right.number(p, n);
                match comparison {
                    Comparison::Equal => a == b,
                    Comparison::Different => a != b,
                    Comparison::Less => a < b,
                    Comparison::AtMost => a <= b,
                    Comparison::Greater => a > b,
                    Comparison::AtLeast => a >= b,
                }
            }
        }
    }
}

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn take(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start_matches([' ', '\t']);
        if let Some(tail) = self.rest.strip_prefix(token) {
            self.rest = tail;
            return true;
        }
        false
    }

    fn expr(&mut self, depth: usize) -> Result<Expression> {
        let mut terms = vec![self.and(depth)?];
        while self.take("||") {
            terms.push(self.and(depth)?);
        }
        Ok(Expression::Any(terms))
    }

    fn and(&mut self, depth: usize) -> Result<Expression> {
        let mut terms = vec![self.term(depth, true)?];
        while self.take("&&") {
            terms.push(self.term(depth, true)?);
        }
        Ok(Expression::All(terms))
    }

    fn term(&mut self, depth: usize, allow_comparison: bool) -> Result<Expression> {
        ensure!(depth <= 64, "nesting exceeds 64");
        if self.take("!") {
            return Ok(Expression::Not(Box::new(self.term(depth + 1, false)?)));
        }
        if self.take("(") {
            let inner = self.expr(depth + 1)?;
            ensure!(self.take(")"), "expected closing parenthesis");
            return Ok(inner);
        }
        if self.take("true") {
            return Ok(Expression::Boolean(true));
        }
        if self.take("false") {
            return Ok(Expression::Boolean(false));
        }
        ensure!(allow_comparison, "negated comparisons need parentheses");
        let left = self.value()?;
        let comparison = if self.take("===") {
            Comparison::Equal
        } else if self.take("!==") {
            Comparison::Different
        } else if self.take("<=") {
            Comparison::AtMost
        } else if self.take(">=") {
            Comparison::AtLeast
        } else if self.take("<") {
            Comparison::Less
        } else if self.take(">") {
            Comparison::Greater
        } else {
            bail!("expected numeric comparison")
        };
        Ok(Expression::Compare(left, comparison, self.value()?))
    }

    fn value(&mut self) -> Result<Value> {
        if self.take("p") {
            return Ok(Value::Page);
        }
        if self.take("n") {
            return Ok(Value::Total);
        }
        let count = self.rest.bytes().take_while(u8::is_ascii_digit).count();
        ensure!(
            (1..=2).contains(&count) && !self.rest.starts_with('0'),
            "expected p, n or 1..21"
        );
        let (digits, tail) = self.rest.split_at(count);
        let value = digits.parse()?;
        ensure!(value <= 21, "literal outside 1..21");
        self.rest = tail;
        Ok(Value::Integer(value))
    }
}
