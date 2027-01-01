use super::{Measurements, ORIGINAL, Runs, Verdict, answer_content, node_grid, reports, valid};
use crate::{contract::hash, local::git::source_name, pager};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Api {
    pub file: String,
    pub method: String,
    pub behavior: String,
}

const SUFFIX: &str = ";\n}\n";
const STATIC: [&str; 4] = [
    "fixed-source",
    "return-type",
    "expression-limits",
    "node-exit",
];
fn integers(variable: &str, limit: usize) -> String {
    (1..=limit)
        .map(|i| format!("{variable} === {i}"))
        .collect::<Vec<_>>()
        .join(" || ")
}

fn stock_expression(limit: usize) -> String {
    format!("({}) && ({})", integers("p", limit), integers("n", 21))
}

impl Api {
    fn threshold(&self) -> Option<usize> {
        let digits = self.behavior.strip_prefix("threshold-")?;
        if !matches!(digits.as_bytes(), [b'2'..=b'9'] | [b'1', b'0'..=b'9']) {
            return None;
        }
        digits.parse().ok()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.behavior.as_str(), "next" | "last" | "first")
                || self.threshold().is_some(),
            "BEHAVIOR"
        );
        source_name(&self.file)?;
        let reserved = "arguments await break case catch class const continue debugger default \
            delete do else enum eval export extends false finally for function if implements \
            import in instanceof interface let new null package private protected public return \
            static super switch this throw true try typeof var void while with yield NaN globalThis";
        ensure!(
            !self.method.is_empty()
                && self.method.len() + "(p,n) を呼ぶ".chars().count() <= 2000
                && self
                    .method
                    .bytes()
                    .enumerate()
                    .all(|(i, c)| c.is_ascii_alphabetic()
                        || matches!(c, b'_' | b'$')
                        || (i > 0 && c.is_ascii_digit()))
                && !reserved.split_whitespace().any(|w| w == self.method),
            "METHOD"
        );
        Ok(())
    }

    fn prefix(&self) -> String {
        pager::PREFIX.replacen("canNext", &self.method, 1)
    }

    pub fn source(&self, expr: &str) -> String {
        format!("{}{expr}{SUFFIX}", self.prefix())
    }

    fn base(&self) -> &'static str {
        if self.behavior == "next" {
            ORIGINAL
        } else {
            "false"
        }
    }

    pub fn original(&self) -> String {
        self.source(self.base())
    }

    fn fixed<'a>(&self, src: &'a str) -> Result<&'a str> {
        src.strip_prefix(&self.prefix())
            .and_then(|s| s.strip_suffix(SUFFIX))
            .context("FIXED_SOURCE")
    }

    pub fn expression<'a>(&self, answer: &'a Value) -> Result<&'a str> {
        self.validate()?;
        let expr = self.fixed(answer_content(answer, &self.file)?)?;
        ensure!(expr != self.base(), "EMPTY_CHANGE");
        let _ = pager::predicate(expr)?;
        Ok(expr)
    }

    fn boundary(&self, n: usize) -> usize {
        if self.behavior == "first" { 1 } else { n }
    }

    pub(in crate::local) fn ac1(&self, p: usize, n: usize) -> bool {
        match self.threshold() {
            Some(limit) => p <= limit,
            None => p == self.boundary(n),
        }
    }

    pub(in crate::local) fn expected(&self, p: usize, n: usize) -> bool {
        if let Some(limit) = self.threshold() {
            return (1..=n).take(limit).any(|remaining| remaining == p);
        }
        let mut pages = 1..=n;
        match self.behavior.as_str() {
            "next" => pages.contains(&(p + 1)),
            "last" => pages.next_back() == Some(p),
            _ => pages.next() == Some(p),
        }
    }

    pub fn criteria(&self) -> Value {
        let when = format!("{}(p,n) を呼ぶ", self.method);
        if let Some(limit) = self.threshold() {
            let domain = "残数 p と容量 n が整数で 1 ≤ p ≤ n ≤ 21";
            return json!([
                {"id":"AC-1","given":format!("{domain}、残数が {limit} 以下"),"when":when,"then":"true を返して警告する"},
                {"id":"AC-2","given":format!("{domain}、残数が {limit} より多い"),"when":when,"then":"false を返して警告しない"}
            ]);
        }
        let edge = if self.behavior == "first" {
            "先頭"
        } else {
            "最終"
        };
        let at_edge = self.behavior != "next";
        json!([
            {"id":"AC-1","given":format!("整数 1 ≤ p ≤ n ≤ 21 の{edge}ページ"),"when":when,"then":format!("{at_edge} を返す")},
            {"id":"AC-2","given":format!("整数 1 ≤ p ≤ n ≤ 21 の{edge}以外のページ"),"when":when,"then":format!("{} を返す",!at_edge)}
        ])
    }

    fn solution(&self) -> String {
        if let Some(limit) = self.threshold() {
            return stock_expression(limit);
        }
        if self.behavior == "next" {
            return pager::good_expression();
        }
        let range = integers("n", 21);
        let edge = if self.behavior == "first" { "1" } else { "n" };
        format!("p === {edge} && ({range})")
    }

    fn reference_source(&self) -> String {
        if let Some(limit) = self.threshold() {
            let outside = |axis: &str| {
                (1..=21)
                    .map(|value| format!("{axis} !== {value}"))
                    .collect::<Vec<_>>()
                    .join(" && ")
            };
            return self.source(&format!(
                "p <= {limit} && !({}) && !({})",
                outside("p"),
                outside("n")
            ));
        }
        let boundary_pairs = (1..=21)
            .map(|n| format!("(p === {} && n === {n})", self.boundary(n)))
            .collect::<Vec<_>>()
            .join(" || ");
        if self.behavior == "next" {
            self.source(&format!("p <= n && !({boundary_pairs})"))
        } else {
            self.source(&boundary_pairs)
        }
    }

    pub fn answer(&self) -> Value {
        let criteria = self.criteria();
        let details = criteria
            .as_array()
            .unwrap()
            .iter()
            .map(|ac| json!({"id":ac["id"],"implementation":ac["then"],"validation":ac["given"]}))
            .collect::<Vec<_>>();
        json!({"changes":[{"file":self.file,"content":self.source(&self.solution())}],
               "criteria":details,"unresolved":[]})
    }

    pub(in crate::local) fn public_cases(&self) -> [(&'static str, usize, usize); 2] {
        if let Some(limit) = self.threshold() {
            return [("AC-1", limit, 20), ("AC-2", limit + 1, 20)];
        }
        let boundary = self.boundary(2);
        [("AC-1", boundary, 2), ("AC-2", 3 - boundary, 2)]
    }

    fn runtime(&self) -> [(&'static str, usize, usize); 2] {
        if let Some(limit) = self.threshold() {
            return [
                ("atThreshold", limit, 21),
                ("aboveThreshold", limit + 1, 21),
            ];
        }
        [("last", 2, 2), ("forward", 1, 2)]
    }

    fn case(&self, p: usize, n: usize) -> (&'static str, String) {
        let public = self
            .public_cases()
            .iter()
            .any(|&(_, x, y)| (x, y) == (p, n));
        let suite = match (public, self.ac1(p, n)) {
            (true, true) => "public-AC-1",
            (true, false) => "public-AC-2",
            (false, true) => "private-AC-1",
            (false, false) => "private-AC-2",
        };
        let role = if self.threshold().is_some() {
            "stock"
        } else {
            "page"
        };
        (suite, format!("{role}-{p}-{n}"))
    }

    pub fn input(&self) -> Value {
        let public = self.public_cases().map(|(id, p, n)| {
            json!({"id":id,"caseId":self.case(p,n).1,"file":self.file,"method":self.method,
                   "args":[p,n],"expected":self.expected(p,n)})
        });
        json!({"base":{(self.file.clone()):self.original()},
            "edits":[{"file":self.file,"method":self.method,
                "parameters":[{"name":"p","type":"number"},{"name":"n","type":"number"}],
                "returnType":"boolean","prefix":self.prefix(),"suffix":SUFFIX}],
            "publicCases":public})
    }

    fn mutants(&self) -> [(&'static str, String, usize, usize); 2] {
        if let Some(limit) = self.threshold() {
            return [
                ("threshold-too-low", stock_expression(limit - 1), limit, 21),
                (
                    "threshold-too-high",
                    stock_expression(limit + 1),
                    limit + 1,
                    21,
                ),
            ];
        }
        let wrong = if self.behavior == "next" {
            "false"
        } else {
            "true"
        };
        [
            ("bad-boundary", self.base().into(), self.boundary(21), 21),
            ("bad-other", wrong.into(), 19, 20),
        ]
    }

    pub fn mutations(&self) -> Value {
        let mut mutations = json!({});
        for (id, _, p, n) in self.mutants() {
            let (suite, case_id) = self.case(p, n);
            mutations[id] = json!({"suite":suite,"caseId":case_id});
        }
        mutations
    }

    pub fn suites(&self) -> Value {
        let mut tests = Runs::new();
        for n in 1..=21 {
            for p in 1..=n {
                let (suite, id) = self.case(p, n);
                tests.entry(suite).or_default().push(id);
            }
        }
        let points = pager::representatives();
        for (i, &p) in points.iter().enumerate() {
            for (j, &n) in points.iter().enumerate() {
                if !valid(p, n) {
                    tests
                        .entry("regression")
                        .or_default()
                        .push(format!("outside-{i}-{j}"));
                }
            }
        }
        tests.insert("runtime", self.runtime().map(|(id, ..)| id.into()).to_vec());
        tests.insert("static", STATIC.map(String::from).to_vec());
        tests.insert(
            "control",
            ["red-before", "good-reference"]
                .into_iter()
                .chain(self.mutants().map(|(id, ..)| id))
                .map(String::from)
                .collect(),
        );
        json!(tests)
    }

    fn check_plan(&self, plan: &Value) -> Result<()> {
        self.validate()?;
        ensure!(plan["allow"] == json!([self.file]), "SCOPE");
        ensure!(
            plan["tests"] == self.suites() && plan["mutations"] == self.mutations(),
            "PLAN"
        );
        Ok(())
    }

    fn inspect(&self, src: &str, values: &[Value]) -> Result<(BTreeSet<String>, Runs)> {
        let evaluate = pager::predicate(self.fixed(src)?)?;
        let points = pager::representatives();
        let grid = points.len() * points.len();
        ensure!(
            grid == 4356 && values.len() == grid + self.runtime().len(),
            "INCOMPLETE_GRID"
        );
        let mut ran = Runs::new();
        let mut failures = BTreeSet::new();
        let mut observed = values.iter();
        let mut record =
            |suite: &'static str, id: String, p: f64, n: f64, expected: bool| -> Result<()> {
                let actual = observed
                    .next()
                    .and_then(Value::as_bool)
                    .context("RESULT_TYPE")?;
                ensure!(actual == evaluate(p, n), "EVALUATOR_DISAGREEMENT");
                if actual != expected {
                    failures.insert(format!("{suite}/{id}"));
                }
                ran.entry(suite).or_default().push(id);
                Ok(())
            };
        for (i, &p) in points.iter().enumerate() {
            for (j, &n) in points.iter().enumerate() {
                if valid(p, n) {
                    let (suite, id) = self.case(p as usize, n as usize);
                    record(suite, id, p, n, self.expected(p as usize, n as usize))?;
                } else {
                    let original = self.behavior == "next" && p >= 1. && p <= n;
                    record("regression", format!("outside-{i}-{j}"), p, n, original)?;
                }
            }
        }
        for (id, p, n) in self.runtime() {
            record(
                "runtime",
                id.into(),
                p as f64,
                n as f64,
                self.expected(p, n),
            )?;
        }
        Ok((failures, ran))
    }

    fn measure(&self, src: &str) -> Result<Measurements> {
        self.validate()?;
        let _ = pager::predicate(self.fixed(src)?)?;
        let calls = self
            .runtime()
            .map(|(_, p, n)| format!("evaluate({p},{n})"))
            .join(",");
        let (values, exit) = node_grid(src, &self.method, &calls)?;
        let (failures, ran) = self.inspect(src, &values)?;
        Ok(Measurements {
            failures,
            values,
            ran,
            source: src.to_owned(),
            exit,
        })
    }

    fn red_before(&self, failures: &BTreeSet<String>) -> bool {
        let mut expected = BTreeSet::new();
        for n in 1..=21 {
            for p in 1..=n {
                if self.ac1(p, n) {
                    let (suite, id) = self.case(p, n);
                    expected.insert(format!("{suite}/{id}"));
                }
            }
        }
        for (id, p, n) in self.runtime() {
            if self.ac1(p, n) {
                expected.insert(format!("runtime/{id}"));
            }
        }
        &expected == failures
    }

    pub fn preflight(&self, src: &str) -> Result<()> {
        ensure!(src == self.original(), "BASE_MISMATCH");
        ensure!(
            self.red_before(&self.measure(src)?.failures),
            "NOT_REPRODUCED"
        );
        ensure!(
            self.measure(&self.reference_source())?.failures.is_empty(),
            "CONTROL"
        );
        Ok(())
    }

    pub fn verify(&self, src: &str, plan: &Value) -> Result<Verdict> {
        self.check_plan(plan)?;
        ensure!(src != self.original(), "EMPTY_CHANGE");
        let actual = self.measure(src)?;
        let mut evidence = json!({"api":self,"measured":actual,"ran":actual.ran});
        if !actual.failures.is_empty() {
            ensure!(actual == self.measure(src)?, "FLAKY");
            let repairable = actual.failures.iter().any(|s| s.contains("-AC-"))
                && !actual.failures.iter().any(|s| s.starts_with("regression/"));
            return Ok(Verdict {
                failures: actual.failures,
                repairable,
                evidence,
            });
        }
        evidence["red-before"] = json!(self.measure(&self.original())?);
        evidence["good-reference"] = json!(self.measure(&self.reference_source())?);
        for (id, expr, _, _) in self.mutants() {
            evidence[id] = json!(self.measure(&self.source(&expr))?);
        }
        self.check_controls(&evidence)?;
        Ok(Verdict {
            failures: actual.failures,
            repairable: false,
            evidence,
        })
    }

    fn replay(&self, record: &Value, src: &str) -> Result<(BTreeSet<String>, Runs)> {
        ensure!(
            record["source"] == src && record["exit"] == 0,
            "RUN_MISMATCH"
        );
        let (failures, ran) =
            self.inspect(src, record["values"].as_array().context("NO_MEASUREMENTS")?)?;
        ensure!(record["failures"] == json!(failures), "FAILURE_MISMATCH");
        Ok((failures, ran))
    }

    fn check_controls(&self, evidence: &Value) -> Result<(Vec<String>, Vec<Value>)> {
        let (red, _) = self.replay(&evidence["red-before"], &self.original())?;
        ensure!(self.red_before(&red), "NOT_REPRODUCED");
        let (good, _) = self.replay(&evidence["good-reference"], &self.reference_source())?;
        ensure!(good.is_empty(), "CONTROL");
        let mut ran = vec!["red-before".to_string(), "good-reference".to_string()];
        let mut mutations = Vec::new();
        for (id, replacement, p, n) in self.mutants() {
            let src = self.source(&replacement);
            ensure!(evidence["measured"]["source"] != src, "EQUIVALENT_MUTATION");
            let (detected, _) = self.replay(&evidence[id], &src)?;
            let (suite, case_id) = self.case(p, n);
            ensure!(
                detected.contains(&format!("{suite}/{case_id}")),
                "UNDETECTED {id}"
            );
            ran.push(id.to_owned());
            mutations.push(
                json!({"id":id,"outcome":"KILLED","detectedBy":{"suite":suite,"caseId":case_id},
                                 "artifact":hash(&evidence[id])}),
            );
        }
        Ok((ran, mutations))
    }

    pub fn proof(&self, plan: &Value, binding: &str, evidence: &Value) -> Result<Value> {
        self.check_plan(plan)?;
        ensure!(evidence["api"] == json!(self), "PROFILE_MISMATCH");
        let measured = &evidence["measured"];
        let src = measured["source"].as_str().context("MISSING_SOURCE")?;
        let (failures, mut ran) = self.replay(measured, src)?;
        ensure!(
            failures.is_empty() && src != self.original(),
            "CANDIDATE_FAILED"
        );
        ensure!(evidence["ran"] == json!(ran), "RUN_IDS_MISMATCH");
        ran.insert("static", STATIC.map(String::from).to_vec());
        let (controls, mutations) = self.check_controls(evidence)?;
        ran.insert("control", controls);
        let reports = reports(plan, ran, binding, &hash(evidence))?;
        Ok(
            json!({"binding":binding,"positiveControl":"PASS","verified":true,"reports":reports,"mutations":mutations}),
        )
    }

    pub fn observe(&self, src: &str) -> Result<Value> {
        let observation = self.measure(src)?;
        let values = &observation.values;
        let [(first, ..), (second, ..)] = self.runtime();
        Ok(
            json!({(first):values[values.len()-2],(second):values[values.len()-1],"passed":observation.failures.is_empty()}),
        )
    }
}

#[cfg(test)]
mod tests;
