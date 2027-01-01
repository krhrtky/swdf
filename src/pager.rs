mod expression;

use anyhow::{Result, ensure};
use expression::Expression;
use serde::Serialize;
use serde_json::Value;

pub const PREFIX: &str = "export function canNext(p: number, n: number): boolean {\n  if (p < 1 || p > n) return false;\n  return ";
pub const SUFFIX: &str = ";\n}\n\nexport function next(p: number, n: number): number {\n  return canNext(p, n) ? p + 1 : p;\n}\n\nexport function prev(p: number): number {\n  return Math.max(1, p - 1);\n}\n";

const BASE: &str = "p <= n";
const DYNAMIC_CASES: usize = 231 + 4127 + 2;

pub fn good_expression() -> String {
    let excluded = (1..=21).map(|n| format!("n !== {n}")).collect::<Vec<_>>();
    format!("p <= n && (p !== n || ({}))", excluded.join(" && "))
}

pub fn representatives() -> Vec<f64> {
    [0., 0.5]
        .into_iter()
        .chain((1..=20).map(f64::from).flat_map(|i| [i, i + 0.25, i + 0.5]))
        .chain([21., 22., 23., f64::NAN])
        .collect()
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub ac1_failures: usize,
    pub ac2_failures: usize,
    pub outside_failures: usize,
    pub regression_failures: usize,
    pub runtime_failures: usize,
    pub controls: Option<Controls>,
    pub reproduced: bool,
    #[serde(skip)]
    observations: Vec<Value>,
}

#[derive(Debug, Serialize)]
pub struct Controls {
    pub red_before: bool,
    pub good_reference: bool,
    pub bad_boundary: bool,
    pub always_off: bool,
}

impl Report {
    pub fn agrees(&self, values: &[Value]) -> bool {
        self.observations.len() == DYNAMIC_CASES && self.observations == values
    }

    pub fn passed(&self) -> bool {
        self.ac1_failures == 0
            && self.ac2_failures == 0
            && self.regression_failures == 0
            && self.outside_failures == 0
            && self.runtime_failures == 0
            && self
                .controls
                .as_ref()
                .is_some_and(|c| c.red_before && c.good_reference && c.bad_boundary && c.always_off)
    }

    pub fn repairable(&self) -> bool {
        self.reproduced
            && self.controls.is_none()
            && self.outside_failures == 0
            && (self.ac1_failures > 0 || self.ac2_failures > 0)
    }
}

#[derive(Debug, Default, PartialEq)]
struct Failures {
    last: Vec<u8>,
    earlier: Vec<(u8, u8)>,
    outside: Vec<(usize, usize)>,
    first_page: bool,
    previous: bool,
    last_disabled: bool,
    forward_enabled: bool,
}

fn acceptance(p: f64, n: f64) -> Option<bool> {
    if !(1.0..=21.0).contains(&n) || n.fract() != 0. {
        return None;
    }
    let mut pages = 1..=n as u8;
    pages.find(|&page| f64::from(page) == p)?;
    Some(pages.next().is_some())
}

fn guarded(expression: &Expression, p: f64, n: f64) -> bool {
    if p < 1. || p > n {
        return false;
    }
    expression.eval(p, n)
}

pub(crate) fn predicate(source: &str) -> Result<impl Fn(f64, f64) -> bool + use<>> {
    let expression = Expression::parse(source)?;
    Ok(move |p, n| guarded(&expression, p, n))
}

fn evaluate(expression: &Expression) -> (Failures, Vec<Value>) {
    let can_next = |p, n| guarded(expression, p, n);
    let next = |p: u8, n: u8| {
        if can_next(p.into(), n.into()) {
            p + 1
        } else {
            p
        }
    };
    let prev = |p: u8| (p - 1).max(1);
    let first_page = can_next(1., 3.);
    let previous = prev(2);
    let last_disabled = next(3, 3);
    let forward_enabled = next(20, 21);
    let mut failures = Failures {
        first_page: !first_page,
        previous: previous != 1,
        last_disabled: last_disabled != 3,
        forward_enabled: forward_enabled != 21,
        ..Failures::default()
    };
    let values = representatives();
    let mut observations = Vec::with_capacity(values.len() * values.len() + 4);
    for (i, &p) in values.iter().enumerate() {
        for (j, &n) in values.iter().enumerate() {
            let actual = can_next(p, n);
            observations.push(Value::Bool(actual));
            match acceptance(p, n) {
                Some(false) if actual => failures.last.push(n as u8),
                Some(true) if !actual => failures.earlier.push((p as u8, n as u8)),
                None if actual != (1. <= p && p <= n) => failures.outside.push((i, j)),
                _ => {}
            }
        }
    }
    observations.extend([
        first_page.into(),
        previous.into(),
        last_disabled.into(),
        forward_enabled.into(),
    ]);
    (failures, observations)
}

fn controls() -> Result<Controls> {
    let included = (1..=21).map(|n| format!("n === {n}")).collect::<Vec<_>>();
    let alternate = format!("p <= n && !(p === n && ({}))", included.join(" || "));
    let (baseline, _) = evaluate(&Expression::parse(BASE)?);
    let (positive, _) = evaluate(&Expression::parse(&alternate)?);
    let (boundary, _) = evaluate(&Expression::parse("p <= n")?);
    let (off, _) = evaluate(&Expression::parse("false")?);
    Ok(Controls {
        red_before: baseline.last.contains(&2)
            && baseline.last.contains(&21)
            && !baseline.first_page
            && !baseline.previous
            && baseline.outside.is_empty(),
        good_reference: positive == Failures::default(),
        bad_boundary: boundary.last.contains(&21),
        always_off: off.earlier.contains(&(19, 20)),
    })
}

pub fn verify(expression: &str) -> Result<Report> {
    ensure!(expression != BASE, "empty change");
    let candidate = Expression::parse(expression)?;
    let (failures, observations) = evaluate(&candidate);
    ensure!(
        observations.len() == DYNAMIC_CASES,
        "incomplete observations"
    );
    let passed = failures == Failures::default();
    Ok(Report {
        ac1_failures: failures.last.len(),
        ac2_failures: failures.earlier.len(),
        outside_failures: failures.outside.len(),
        regression_failures: failures.outside.len()
            + usize::from(failures.first_page)
            + usize::from(failures.previous),
        runtime_failures: usize::from(failures.last_disabled)
            + usize::from(failures.forward_enabled),
        controls: passed.then(controls).transpose()?,
        reproduced: !passed
            && failures.outside.is_empty()
            && evaluate(&candidate).1 == observations,
        observations,
    })
}

#[cfg(test)]
mod tests;
