pub mod static_check;

use crate::{call, candidate_git as git, digest, runner};
use anyhow::{Context, Result, bail, ensure};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, Statement};
use oxc_parser::Parser;
use oxc_span::SourceType;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
};

type Object = Map<String, Value>;

fn object(value: &Value) -> Result<&Object> {
    value.as_object().context("PLAN")
}

fn array(value: &Value) -> Result<&[Value]> {
    value.as_array().map(Vec::as_slice).context("PLAN")
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn complete<'a>(
    expected: impl IntoIterator<Item = &'a str>,
    actual: impl IntoIterator<Item = &'a str>,
) -> bool {
    let mut names = BTreeSet::new();
    expected.into_iter().all(|id| names.insert(id))
        && actual.into_iter().all(|id| names.remove(id))
        && names.is_empty()
}

fn strings(values: &[Value]) -> impl Iterator<Item = &str> {
    values.iter().filter_map(Value::as_str)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExprType {
    Boolean,
    Number,
}

impl ExprType {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "boolean" => Ok(Self::Boolean),
            "number" => Ok(Self::Number),
            _ => bail!("SCOPE"),
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
            Self::Number => "number",
        }
    }
}

struct Module<'a> {
    method: Option<&'a str>,
    parameters: Vec<&'a str>,
    prefix: &'a str,
    suffix: &'a str,
    result_type: ExprType,
    reference: &'a str,
}

type Modules<'a> = BTreeMap<&'a str, Module<'a>>;

fn modules<'a>(order: &Value, profile: &'a Value) -> Result<Modules<'a>> {
    static IDENTIFIER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^[a-zA-Z_][a-zA-Z_0-9]*$").unwrap());
    static END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\breturn +$").unwrap());
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bimport\b").unwrap());
    let mut modules = BTreeMap::new();
    let multiple = profile.get("modules").is_some();
    let files = array(&order["files"])?;
    let entries: Vec<_> = if multiple {
        ensure!(
            [
                "file",
                "prefix",
                "suffix",
                "parameters",
                "reference",
                "returnType"
            ]
            .iter()
            .all(|k| profile.get(*k).is_none())
                && files.len() >= 2,
            "SCOPE"
        );
        object(&profile["modules"])?
            .iter()
            .map(|(file, m)| (file.as_str(), m))
            .collect()
    } else {
        ensure!(profile.get("returnType").is_none(), "SCOPE");
        vec![(text(&profile["file"]).context("SCOPE")?, profile)]
    };
    ensure!(
        files.len() == entries.len() && complete(strings(files), entries.iter().map(|e| e.0)),
        "SCOPE"
    );
    for (file, m) in entries {
        let prefix = text(&m["prefix"]).context("SCOPE")?;
        let suffix = text(&m["suffix"]).context("SCOPE")?;
        let parameters = array(&m["parameters"])?;
        let names: Vec<_> = strings(parameters).collect();
        ensure!(
            names.len() == parameters.len()
                && names.iter().all(|s| IDENTIFIER.is_match(s))
                && names.iter().collect::<BTreeSet<_>>().len() == names.len(),
            "SCOPE"
        );
        let method = if multiple {
            Some(text(&m["method"]).context("SCOPE")?)
        } else {
            None
        };
        let result_type = if let Some(name) = method {
            let kind = ExprType::parse(text(&m["returnType"]).context("SCOPE")?)?;
            ensure!(IDENTIFIER.is_match(name), "SCOPE");
            let args = names
                .iter()
                .map(|s| format!("{s}: number"))
                .collect::<Vec<_>>()
                .join(", ");
            let declaration = format!("export function {name}({args}): {} {{", kind.as_str());
            let body = prefix.strip_prefix(&declaration).context("SCOPE")?;
            ensure!(
                !body.contains(['{', '}']) && !IMPORT.is_match(prefix) && !IMPORT.is_match(suffix),
                "SCOPE"
            );
            kind
        } else {
            ExprType::Boolean
        };
        ensure!(END.is_match(prefix) && suffix.starts_with(';'), "SCOPE");
        let module = Module {
            method,
            parameters: names,
            prefix,
            suffix,
            result_type,
            reference: text(&m["reference"]).context("SCOPE")?,
        };
        module.expression(module.reference)?;
        modules.insert(file, module);
    }
    Ok(modules)
}

fn type_of(node: &Expression<'_>, parameters: &[&str]) -> Result<ExprType> {
    use Expression::*;
    match node {
        Identifier(id) if parameters.contains(&id.name.as_str()) => Ok(ExprType::Number),
        NumericLiteral(lit)
            if lit.value.fract() == 0.0 && lit.value.abs() < (1_u64 << 53) as f64 =>
        {
            Ok(ExprType::Number)
        }
        BooleanLiteral(_) => Ok(ExprType::Boolean),
        ParenthesizedExpression(p) => type_of(&p.expression, parameters),
        UnaryExpression(unary)
            if unary.operator.as_str() == "!"
                && type_of(&unary.argument, parameters)? == ExprType::Boolean =>
        {
            Ok(ExprType::Boolean)
        }
        LogicalExpression(op)
            if matches!(op.operator.as_str(), "&&" | "||")
                && type_of(&op.left, parameters)? == ExprType::Boolean
                && type_of(&op.right, parameters)? == ExprType::Boolean =>
        {
            Ok(ExprType::Boolean)
        }
        BinaryExpression(op) => {
            let kind = type_of(&op.left, parameters)?;
            ensure!(kind == type_of(&op.right, parameters)?, "SCOPE");
            match (kind, op.operator.as_str()) {
                (ExprType::Number, "+" | "-") => Ok(ExprType::Number),
                (ExprType::Number, "<" | ">" | "<=" | ">=") => Ok(ExprType::Boolean),
                (_, "===" | "!==") => {
                    match (
                        op.left.without_parentheses(),
                        op.right.without_parentheses(),
                    ) {
                        (NumericLiteral(a), NumericLiteral(b)) => {
                            ensure!(a.value == b.value, "SCOPE")
                        }
                        (BooleanLiteral(a), BooleanLiteral(b)) => {
                            ensure!(a.value == b.value, "SCOPE")
                        }
                        _ => {}
                    }
                    Ok(ExprType::Boolean)
                }
                _ => bail!("SCOPE"),
            }
        }
        _ => bail!("SCOPE"),
    }
}

impl Module<'_> {
    fn expression<'a>(&self, source: &'a str) -> Result<(&'a str, ExprType, usize)> {
        let expression = source
            .strip_prefix(self.prefix)
            .and_then(|s| s.strip_suffix(self.suffix))
            .context("SCOPE")?;
        ensure!(
            source.len() <= 65536
                && expression.len() <= 512
                && expression.trim() == expression
                && expression
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_ <>=!()+&|-".contains(&b)),
            "SCOPE"
        );
        let arena = Allocator::default();
        let parsed = Parser::new(&arena, expression, SourceType::mjs()).parse();
        ensure!(!parsed.panicked && parsed.errors.is_empty(), "SCOPE");
        let [Statement::ExpressionStatement(stmt)] = parsed.program.body.as_slice() else {
            bail!("SCOPE")
        };
        let kind = type_of(&stmt.expression, &self.parameters)?;
        ensure!(kind == self.result_type, "SCOPE");
        Ok((expression, kind, parsed.program.body.len()))
    }
}

fn input(row: &Value) -> Value {
    json!([row["file"], row["method"], row["args"]])
}

fn file_of<'a>(profile: &'a Value, row: &'a Value) -> Result<&'a str> {
    let file = row.get("file");
    ensure!(file.is_some() == profile.get("modules").is_some(), "PLAN");
    text(file.unwrap_or_else(|| &profile["file"])).context("PLAN")
}

fn witness<'a>(profile: &'a Value, target: &'a Value) -> Result<Case<'a>> {
    let suite = text(&target["suite"]).context("PLAN")?;
    let id = text(&target["caseId"]).context("PLAN")?;
    let row = profile["cases"][suite].get(id).context("PLAN")?;
    Ok(Case { suite, id, row })
}

pub fn validate_plan(order: &Value, plan: &Value, profile: &Value) -> Result<()> {
    let error = call("checkPlan", &[order.clone(), plan.clone()])?;
    if let Some(reason) = error.as_str() {
        bail!("{reason}");
    }
    ensure!(error.is_null(), "PLAN");
    validate_profile(order, plan, profile)
}

pub(crate) fn validate_profile(order: &Value, plan: &Value, profile: &Value) -> Result<()> {
    runner::validate_limits(&profile["limits"])?;
    if let Some(limits) = profile.get("agentLimits") {
        runner::validate_limits(limits)?;
    }
    let modules = modules(order, profile)?;
    let tests = object(&plan["tests"])?;
    let cases = object(&profile["cases"])?;
    let defects = object(&profile["defects"])?;
    let mutations = object(&plan["mutations"])?;
    ensure!(
        complete(
            strings(array(&plan["tests"]["static"])?),
            ["type", "lint", "scope", "build"]
        ) && complete(
            tests.keys().map(String::as_str),
            cases
                .keys()
                .map(String::as_str)
                .chain(["static", "control"])
        ) && defects.keys().eq(mutations.keys()),
        "PLAN"
    );
    let mut oracle = HashMap::new();
    let mut public = HashSet::new();
    let mut private = HashSet::new();
    let mut covered = HashSet::new();
    for (suite, entries) in cases {
        let entries = object(entries)?;
        ensure!(
            complete(
                strings(array(&plan["tests"][suite])?),
                entries.keys().map(String::as_str)
            ),
            "PLAN"
        );
        for row in entries.values() {
            let file = file_of(profile, row)?;
            let m = modules.get(file).context("PLAN")?;
            let method = text(&row["method"]).context("PLAN")?;
            let args = array(&row["args"])?;
            let expected = &row["expected"];
            ensure!(
                args.iter().all(runner::safe_integer) && runner::observable(expected),
                "PLAN"
            );
            if m.method == Some(method) {
                ensure!(
                    args.len() == m.parameters.len()
                        && expected.is_boolean() == (m.result_type == ExprType::Boolean),
                    "PLAN"
                );
                covered.insert((file, suite.split('-').next().context("PLAN")?));
            }
            let input = input(row);
            ensure!(
                oracle
                    .insert(input.clone(), expected)
                    .is_none_or(|v| v == expected),
                "CONTRADICTION"
            );
            if suite.starts_with("public-") {
                public.insert(input);
            } else if suite.starts_with("private-") {
                private.insert(input);
            }
        }
    }
    ensure!(public.is_disjoint(&private), "PRIVATE_OVERLAP");
    let red = witness(profile, &profile["red"])?;
    let actual = &profile["red"]["actual"];
    ensure!(
        runner::observable(actual) && red.row["expected"] != *actual,
        "PLAN"
    );
    for (id, target) in mutations {
        let test = witness(profile, target)?.row;
        let defect = &defects[id];
        let file = file_of(profile, defect)?;
        let actual = &defect["actual"];
        ensure!(
            file == file_of(profile, test)?
                && runner::observable(actual)
                && actual.is_boolean() == test["expected"].is_boolean()
                && *actual != test["expected"],
            "PLAN"
        );
        if let Some(method) = modules[file].method {
            ensure!(test["method"] == method, "PLAN");
            covered.insert((file, "defect"));
        }
    }
    if profile.get("modules").is_some() {
        for file in modules.keys() {
            ensure!(
                ["regression", "runtime", "public", "private", "defect"]
                    .iter()
                    .all(|kind| covered.contains(&(*file, *kind))),
                "PLAN"
            );
        }
    }
    let criteria = array(&order["criteria"])?;
    let business = profile["business"].as_object().context("BASIS")?;
    ensure!(
        complete(
            business.keys().map(String::as_str),
            criteria.iter().filter_map(|c| text(&c["id"]))
        ),
        "BASIS"
    );
    for (id, basis) in business {
        let boundary = &basis["boundary"];
        let counter = &basis["counterexample"];
        let matches = ["public-", "private-"].iter().any(|prefix| {
            cases
                .get(&format!("{prefix}{id}"))
                .and_then(Value::as_object)
                .is_some_and(|rows| rows.values().any(|row| input(row) == input(boundary)))
        });
        ensure!(
            text(&basis["source"]).is_some()
                && text(&basis["owner"]).is_some()
                && matches
                && boundary.get("file") == counter.get("file")
                && boundary["expected"] != counter["expected"]
                && [boundary, counter]
                    .iter()
                    .all(|row| oracle.get(&input(row)) == Some(&&row["expected"])),
            "BASIS"
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Case<'a> {
    suite: &'a str,
    id: &'a str,
    row: &'a Value,
}

fn all_cases(profile: &Value) -> Result<Vec<Case<'_>>> {
    let mut jobs = Vec::new();
    for (suite, entries) in object(&profile["cases"])? {
        for (id, row) in object(entries)? {
            jobs.push(Case { suite, id, row });
        }
    }
    Ok(jobs)
}

fn assertion(id: &str, expected: &Value, actual: &Value) -> Value {
    json!({"id":id, "expected":expected, "actual":actual, "result":if expected == actual {"PASS"} else {"FAIL"}})
}

fn passed(row: &Value) -> bool {
    row["result"] == "PASS"
}

fn references(modules: &Modules<'_>) -> Value {
    Value::Object(
        modules
            .iter()
            .map(|(file, m)| ((*file).into(), Value::from(m.reference)))
            .collect(),
    )
}

type FixtureObserver = dyn Fn(&str, &[Value], &Value) -> Result<Value> + Send + Sync;

enum Backend {
    Isolated(Value),
    Fixture {
        answers: Vec<Value>,
        observe: Box<FixtureObserver>,
    },
}

pub struct Candidate {
    pub repo: PathBuf,
    profile: Value,
    backend: Backend,
}

impl Candidate {
    #[cfg(test)]
    pub(crate) fn fail_reproduction(&mut self) {
        let Backend::Fixture { observe, .. } = &mut self.backend else {
            panic!("expected fixture")
        };
        *observe = Box::new(|_, _, _| bail!("RUNNER"));
    }

    pub(crate) fn mismatches(&self, order: &Value) -> Result<Vec<&str>> {
        let modules = modules(order, &self.profile)?;
        let base = git::sources(
            &self.repo,
            text(&order["base"]).context("REF")?,
            &order["files"],
        )?;
        Ok(modules
            .into_iter()
            .filter_map(|(file, module)| {
                let source = base[file].as_str()?;
                module.expression(source).is_err().then_some(file)
            })
            .collect())
    }

    pub fn new(repo: &Path, config: &Value) -> Result<Self> {
        let runtime = &config["runtime"];
        let profile = &config["profile"];
        runner::validate_runtime(runtime)?;
        if config["mode"] != "local" || profile.get("staticImage").is_some() {
            ensure!(
                text(&profile["staticImage"]).is_some_and(|s| runner::IMAGE.is_match(s)),
                "IMAGE"
            );
        }
        runner::validate_limits(&profile["limits"])?;
        runner::validate_limits(profile.get("agentLimits").unwrap_or(&profile["limits"]))?;
        Ok(Self {
            repo: repo.into(),
            profile: profile.clone(),
            backend: Backend::Isolated(runtime.clone()),
        })
    }

    pub fn fixture(repo: &Path, config: &Value, answers: Vec<Value>) -> Result<Self> {
        ensure!(
            config["mode"] == "local" && config["profile"].get("staticImage").is_none(),
            "MODE"
        );
        Ok(Self {
            repo: repo.into(),
            profile: config["profile"].clone(),
            backend: Backend::Fixture {
                answers,
                observe: Box::new(runner::execute_limited),
            },
        })
    }

    fn observe(
        &self,
        modules: &Modules<'_>,
        bundle: &Value,
        jobs: &[Case<'_>],
    ) -> Result<Vec<Value>> {
        let profile = &self.profile;
        let mut results = vec![Value::Null; jobs.len()];
        for (&file, module) in modules {
            let content = text(&bundle[file]).context("SCOPE")?;
            module.expression(content)?;
            let tests: Vec<_> = jobs
                .iter()
                .enumerate()
                .filter(|(_, test)| file_of(profile, test.row).ok() == Some(file))
                .collect();
            if tests.is_empty() {
                continue;
            }
            let calls: Vec<_> = tests
                .iter()
                .map(|(_, test)| json!({"method":test.row["method"], "args":test.row["args"]}))
                .collect();
            let output = match &self.backend {
                Backend::Isolated(runtime) => {
                    runner::observe(runtime, content, &calls, &profile["limits"])?
                }
                Backend::Fixture { observe, .. } => observe(content, &calls, &profile["limits"])?,
            };
            let output = output.as_array().context("OUTPUT")?;
            ensure!(
                output.len() == tests.len() && output.iter().all(runner::observable),
                "OUTPUT"
            );
            for ((index, test), actual) in tests.into_iter().zip(output) {
                let mut row = assertion(test.id, &test.row["expected"], actual);
                row["suite"] = test.suite.into();
                if profile.get("modules").is_some() {
                    row["file"] = file.into();
                }
                results[index] = row;
            }
        }
        ensure!(!results.contains(&Value::Null), "PLAN");
        Ok(results)
    }

    pub fn preflight(&self, order: &Value, plan: &Value) -> Result<Value> {
        let p = &self.profile;
        validate_plan(order, plan, p)?;
        self.reproduce(order)
    }

    pub(crate) fn observe_merged(&self, order: &Value, merge: &str) -> Result<Vec<Value>> {
        let modules = modules(order, &self.profile)?;
        let content = git::sources(&self.repo, merge, &order["files"])?;
        let cases = all_cases(&self.profile)?;
        let jobs: Vec<_> = cases
            .into_iter()
            .filter(|c| {
                matches!(c.suite, "regression" | "runtime") || c.suite.starts_with("public-")
            })
            .collect();
        self.observe(&modules, &content, &jobs)
    }

    pub(crate) fn reproduce(&self, order: &Value) -> Result<Value> {
        let p = &self.profile;
        let modules = modules(order, p)?;
        let base = git::sources(
            &self.repo,
            text(&order["base"]).context("REF")?,
            &order["files"],
        )?;
        let cases = all_cases(p)?;
        let mut baseline: Vec<_> = cases
            .iter()
            .filter(|c| c.suite == "regression")
            .copied()
            .collect();
        baseline.push(witness(p, &p["red"])?);
        let mut regression = self.observe(&modules, &base, &baseline)?;
        let red = regression.pop().context("PLAN")?;
        ensure!(regression.iter().all(passed), "REGRESSION");
        ensure!(
            red["result"] == "FAIL" && red["actual"] == p["red"]["actual"],
            "NOT_REPRODUCED"
        );
        let mut jobs = Vec::new();
        for (suite, basis) in object(&p["business"])? {
            for id in ["boundary", "counterexample"] {
                jobs.push(Case {
                    suite,
                    id,
                    row: &basis[id],
                });
            }
        }
        let count = jobs.len();
        jobs.extend(cases);
        let reference = self.observe(&modules, &references(&modules), &jobs)?;
        ensure!(reference.iter().all(passed), "BASIS");
        Ok(
            json!({"base":order["base"], "regression":regression,"red":red,"business":&reference[..count]}),
        )
    }

    fn public_files<'a>(&self, files: &'a Value) -> Result<&'a Value> {
        match self.profile.get("modules") {
            Some(_) => Ok(files),
            None => files
                .get(text(&self.profile["file"]).context("SCOPE")?)
                .context("SCOPE"),
        }
    }

    fn request(
        &self,
        order: &Value,
        attempt: u64,
        base: &Value,
        previous: &Value,
        failures: &Value,
    ) -> Result<Value> {
        let p = &self.profile;
        let tests: Object = object(&p["cases"])?
            .iter()
            .filter(|(id, _)| id.starts_with("public-"))
            .map(|(id, cases)| (id.clone(), cases.clone()))
            .collect();
        let mut feedback = BTreeSet::new();
        for failure in array(failures)? {
            let (suite, _) = text(failure)
                .and_then(|s| s.split_once('/'))
                .context("PLAN")?;
            let id = suite
                .strip_prefix("private-")
                .or_else(|| suite.strip_prefix("public-"))
                .unwrap_or(suite);
            if matches!(id, "runtime" | "regression") || p["business"].get(id).is_some() {
                feedback.insert(id);
            }
        }
        let prior = if previous.is_null() {
            Value::Null
        } else {
            let files = git::sources(
                &self.repo,
                text(&previous["head"]).context("REF")?,
                &order["files"],
            )?;
            self.public_files(&files)?.clone()
        };
        Ok(
            json!({"order":order, "attempt":attempt, "base":self.public_files(base)?,
            "previous":prior, "tests":tests, "failures":feedback,"limits":p["limits"]}),
        )
    }

    pub fn build(
        &self,
        order: &Value,
        plan: &Value,
        attempt: u64,
        previous: &Value,
        failures: &Value,
        budget: &Value,
    ) -> Result<Value> {
        let p = &self.profile;
        validate_plan(order, plan, p)?;
        ensure!((1..=3).contains(&attempt), "BUDGET");
        let modules = modules(order, p)?;
        let base = git::sources(
            &self.repo,
            text(&order["base"]).context("REF")?,
            &order["files"],
        )?;
        let request = self.request(order, attempt, &base, previous, failures)?;
        let answer = match &self.backend {
            Backend::Isolated(runtime) => runner::codex(
                runtime,
                p.get("agentLimits").unwrap_or(&p["limits"]),
                &request,
                budget,
            )?,
            Backend::Fixture { answers, .. } => answers
                .get(attempt as usize - 1)
                .context("UNRESOLVED")?
                .clone(),
        };
        let criteria = answer["criteria"].as_array().context("UNRESOLVED")?;
        ensure!(
            answer["unresolved"] == json!([])
                && complete(
                    criteria.iter().filter_map(|c| text(&c["id"])),
                    array(&order["criteria"])?
                        .iter()
                        .filter_map(|c| text(&c["id"]))
                )
                && criteria
                    .iter()
                    .all(|c| ["id", "implementation", "validation"]
                        .iter()
                        .all(|key| text(&c[key]).is_some())),
            "UNRESOLVED"
        );
        let changes = answer["changes"].as_array().context("SCOPE")?;
        let mut files = BTreeSet::new();
        ensure!(!changes.is_empty(), "SCOPE");
        for change in changes {
            let file = text(&change["file"]).context("SCOPE")?;
            let content = text(&change["content"]).context("SCOPE")?;
            ensure!(
                object(change)?.len() == 2 && files.insert(file) && content != base[file],
                "SCOPE"
            );
            modules.get(file).context("SCOPE")?.expression(content)?;
        }
        git::freeze(
            &self.repo,
            order,
            text(&plan["orderDigest"]).context("PLAN")?,
            attempt,
            changes,
        )
    }

    pub fn inspect(&self, order: &Value, head: &str, attempt: u64) -> Result<Value> {
        let info = git::inspect(&self.repo, order, head, attempt)?;
        let files = git::sources(&self.repo, head, &order["files"])?;
        for (file, module) in modules(order, &self.profile)? {
            module.expression(text(&files[file]).context("SCOPE")?)?;
        }
        Ok(info)
    }

    pub fn recover(&self, order: &Value, order_digest: &str, attempt: u64) -> Result<Value> {
        ensure!(
            digest(order) == order_digest && (1..=3).contains(&attempt),
            "BINDING"
        );
        match git::recovered_head(&self.repo, order, order_digest, attempt)? {
            Some(head) => self.inspect(order, &head, attempt),
            None => Ok(Value::Null),
        }
    }
}

struct Reports<'a> {
    plan: &'a Value,
    binding: Value,
    reports: Vec<Value>,
    artifacts: Object,
}

impl Reports<'_> {
    fn record(&mut self, id: &str, mut data: Value) -> Value {
        data["id"] = id.into();
        data["binding"] = self.binding.clone();
        data["verifier"] = self.plan["inputs"]["verifier"].clone();
        data["environment"] = self.plan["inputs"]["environment"].clone();
        let reference = digest(&data);
        self.artifacts.insert(reference.clone(), data);
        reference.into()
    }

    fn report(&mut self, id: &str, cases: &[Value], mut details: Value) {
        let result = if cases.iter().all(passed) {
            "PASS"
        } else {
            "FAIL"
        };
        let ran: Vec<_> = cases.iter().map(|row| &row["id"]).collect();
        details["cases"] = json!(cases);
        details["exit"] = json!(0);
        let reference = self.record(id, details);
        self.reports
            .push(json!({"id":id,"result":result,"ran":ran,"artifact":reference}));
    }

    fn finish(self, positive: &str, mutations: Vec<Value>, failures: Vec<String>) -> Value {
        json!({"proof":{"binding":self.binding,"reports":self.reports,"positiveControl":positive,"mutations":mutations},
            "artifacts":self.artifacts,"failures":failures})
    }
}

impl Candidate {
    fn reread(&self, order: &Value, candidate: &Value) -> Result<Value> {
        let head = text(&candidate["head"]).context("BINDING")?;
        let attempt = candidate["attempt"].as_u64().context("BINDING")?;
        let actual = self.inspect(order, head, attempt)?;
        ensure!(
            object(&actual)?
                .iter()
                .all(|(key, value)| *value == candidate[key]),
            "BINDING"
        );
        git::sources(&self.repo, head, &order["files"])
    }

    fn challenge(
        &self,
        modules: &Modules<'_>,
        bundle: &Value,
        jobs: &[Case<'_>],
        id: &str,
        target: &Value,
    ) -> Result<Value> {
        let p = &self.profile;
        let defect = &p["defects"][id];
        let file = file_of(p, defect)?;
        let module = modules.get(file).context("CAPABILITY")?;
        let content = text(&bundle[file]).context("CAPABILITY")?;
        let run = || -> Result<Value> {
            let (before, _, _) = module.expression(content)?;
            let anchor = text(&defect["anchor"]).context("CAPABILITY")?;
            let replacement = text(&defect["replacement"]).context("CAPABILITY")?;
            ensure!(
                module.prefix.ends_with(anchor)
                    && content.matches(anchor).count() == 1
                    && before != replacement,
                "CAPABILITY"
            );
            let mut mutant = bundle.clone();
            mutant[file] = format!("{}{}{}", module.prefix, replacement, module.suffix).into();
            let toolchain = static_check::isolated(p, &mutant)?;
            let rows = self.observe(modules, &mutant, jobs)?;
            let detected = rows
                .iter()
                .find(|r| r["suite"] == target["suite"] && r["id"] == target["caseId"]);
            let killed = detected
                .is_some_and(|row| row["result"] == "FAIL" && row["actual"] == defect["actual"])
                && rows
                    .iter()
                    .all(|row| row.get("file") == defect.get("file") || passed(row));
            let outcome = if killed {
                "KILLED"
            } else if rows.iter().all(passed) {
                "SURVIVED"
            } else {
                "ERROR"
            };
            Ok(
                json!({"patch":{"file":file,"anchor":anchor,"before":before,"replacement":replacement},
                "after":digest(&mutant[file]),"toolchain":toolchain,"cases":rows,"exit":0,"outcome":outcome}),
            )
        };
        let mut trial = match run() {
            Ok(data) => data,
            Err(err) => {
                let outcome = match err.to_string().as_str() {
                    "STOP_UNKNOWN" => return Err(err),
                    "TIMEOUT" => "TIMEOUT",
                    _ => "ERROR",
                };
                json!({"outcome":outcome,"exit":null,"cases":[]})
            }
        };
        trial["before"] = digest(&bundle[file]).into();
        trial["witness"] = target.clone();
        Ok(trial)
    }

    pub fn verify(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        let p = &self.profile;
        let before = self.preflight(order, plan)?;
        let modules = modules(order, p)?;
        let content = self.reread(order, candidate)?;
        let toolchain = static_check::isolated(p, &content)?;
        let jobs = all_cases(p)?;
        let run = |files: &Value| self.observe(&modules, files, &jobs);
        let results = run(&content)?;
        let failures: Vec<_> = jobs
            .iter()
            .zip(&results)
            .filter(|(_, row)| !passed(row))
            .map(|(case, _)| format!("{}/{}", case.suite, case.id))
            .collect();
        let mut reports = Reports {
            plan,
            binding: call("binding", &[plan.clone(), candidate.clone()])?,
            reports: Vec::new(),
            artifacts: Object::new(),
        };
        let base = git::sources(
            &self.repo,
            text(&order["base"]).context("REF")?,
            &order["files"],
        )?;
        let mut modified = Vec::new();
        let mut required_types = json!({});
        let mut actual_types = json!({});
        let mut expected_syntax = json!({});
        let mut actual_syntax = json!({});
        let mut sources = json!({});
        for (&file, m) in &modules {
            if base[file] != content[file] {
                modified.push(file);
            }
            let (_, actual_type, statements) =
                m.expression(text(&content[file]).context("SCOPE")?)?;
            required_types[file] = m.result_type.as_str().into();
            actual_types[file] = actual_type.as_str().into();
            expected_syntax[file] = json!(["ExpressionStatement"]);
            actual_syntax[file] = json!(vec!["ExpressionStatement"; statements]);
            sources[file] = digest(&content[file]).into();
        }
        let check = |name: &str, expected: &Value, actual: &Value| {
            if toolchain.is_null() {
                assertion(name, expected, actual)
            } else {
                assertion(name, &json!(0), &toolchain["steps"][name]["exit"])
            }
        };
        let checks = [
            assertion("scope", &json!(modified), &candidate["modified"]),
            check("type", &required_types, &actual_types),
            check("lint", &expected_syntax, &actual_syntax),
            check("build", &json!(jobs.len()), &json!(results.len())),
        ];
        reports.report(
            "static",
            &checks,
            json!({"head":candidate["head"],"tree":candidate["tree"],
                "source":self.public_files(&sources)?,"toolchain":toolchain}),
        );
        for suite in object(&p["cases"])?.keys() {
            let cases: Vec<_> = results
                .iter()
                .filter(|row| row["suite"] == suite.as_str())
                .cloned()
                .collect();
            reports.report(suite, &cases, json!({}));
        }
        if !failures.is_empty() {
            ensure!(results == run(&content)?, "FLAKY");
            ensure!(content == self.reread(order, candidate)?, "BINDING");
            return Ok(reports.finish("UNKNOWN", Vec::new(), failures));
        }
        let reference = references(&modules);
        let reference_build = static_check::isolated(p, &reference)?;
        let positive = run(&reference)?;
        let control = if positive.iter().all(passed) {
            "PASS"
        } else {
            "FAIL"
        };
        let mut controls = vec![
            assertion("red-before", &json!("FAIL"), &before["red"]["result"]),
            assertion("good-reference", &json!("PASS"), &json!(control)),
        ];
        let mut mutations = Vec::new();
        for (id, target) in object(&plan["mutations"])? {
            let trial = self.challenge(&modules, &content, &jobs, id, target)?;
            let outcome = trial["outcome"].clone();
            let detected = if outcome == "KILLED" {
                target.clone()
            } else {
                Value::Null
            };
            let reference = reports.record(id, trial);
            controls.push(assertion(id, &json!("KILLED"), &outcome));
            mutations.push(
                json!({"id":id,"outcome":outcome,"detectedBy":detected,"artifact":reference}),
            );
        }
        reports.report(
            "control",
            &controls,
            json!({"before":before,"positive":positive,"toolchain":reference_build,"mutations":mutations}),
        );
        ensure!(content == self.reread(order, candidate)?, "BINDING");
        Ok(reports.finish(control, mutations, failures))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tempfile::TempDir;

    fn example() -> Result<(TempDir, Candidate, Value, Value)> {
        let mut data: Value = serde_json::from_str(include_str!("../examples/pager/single.json"))?;
        let dir = tempfile::tempdir()?;
        let mut order = data["order"].take();
        order["base"] = git::init_fixture(dir.path(), &data["base"])?.into();
        let config = &data["config"];
        let service = Candidate::fixture(
            dir.path(),
            config,
            serde_json::from_value(data["answers"].clone())?,
        )?;
        let mut plan =
            serde_json::from_str::<Value>(include_str!("../spec/example.json"))?["plan"].take();
        for key in ["tests", "mutations", "allow"] {
            plan[key] = config[key].clone();
        }
        plan["orderDigest"] = digest(&order).into();
        plan["profileDigest"] = digest(config).into();
        plan["policyDigest"] = call("policyDigest", &[plan.clone()])?;
        Ok((dir, service, order, plan))
    }

    fn observer(service: &mut Candidate, replacement: Box<FixtureObserver>) {
        let Backend::Fixture { observe, .. } = &mut service.backend else {
            panic!("fixture")
        };
        *observe = replacement;
    }

    #[test]
    fn a07_agent_receives_only_public_cases_and_failed_requirement_ids() -> Result<()> {
        let (_dir, service, order, plan) = example()?;
        let first = service.build(&order, &plan, 1, &Value::Null, &json!([]), &Value::Null)?;
        let base = git::sources(
            &service.repo,
            order["base"].as_str().unwrap(),
            &order["files"],
        )?;
        let request = service.request(
            &order,
            2,
            &base,
            &first,
            &json!([
                "private-AC-1/last-twenty",
                "runtime/last-disabled",
                "private-AC-1/single"
            ]),
        )?;
        assert_eq!(request["failures"], json!(["AC-1", "runtime"]));
        assert_eq!(
            request["previous"],
            git::sources(
                &service.repo,
                first["head"].as_str().unwrap(),
                &order["files"]
            )?["src/pager.ts"]
        );
        assert_eq!(request["tests"].as_object().unwrap().len(), 2);
        for secret in [
            "last-twenty",
            "penultimate",
            "private-",
            "bad-boundary",
            "always-off",
        ] {
            assert!(!request.to_string().contains(secret));
        }
        Ok(())
    }

    #[test]
    fn a19_partial_output_timeouts_and_inconsistent_repeated_measurements_are_not_repairs()
    -> Result<()> {
        let (_dir, mut service, order, plan) = example()?;
        let first = service.build(&order, &plan, 1, &Value::Null, &json!([]), &Value::Null)?;
        let source = git::sources(
            &service.repo,
            first["head"].as_str().unwrap(),
            &order["files"],
        )?["src/pager.ts"]
            .clone();
        for code in ["OUTPUT", "TIMEOUT", "FLAKY"] {
            let content = source.clone();
            let checks = AtomicUsize::new(0);
            observer(
                &mut service,
                Box::new(move |source, calls, limits| {
                    assert!(calls.iter().all(|row| row.as_object().unwrap().len() == 2
                        && row["args"].is_array()
                        && row["method"].is_string()));
                    let mut actual = runner::execute_limited(source, calls, limits)?;
                    if source == content {
                        match code {
                            "OUTPUT" => return Ok(json!([])),
                            "TIMEOUT" => bail!("TIMEOUT"),
                            "FLAKY" if checks.fetch_add(1, Ordering::Relaxed) == 1 => {
                                actual[0] = json!(!actual[0].as_bool().unwrap())
                            }
                            _ => {}
                        }
                    }
                    Ok(actual)
                }),
            );
            assert_eq!(
                service
                    .verify(&order, &plan, &first)
                    .unwrap_err()
                    .to_string(),
                code
            );
        }
        Ok(())
    }

    #[test]
    fn a18_a19_r13_runs_a_second_reference_after_normal_checks_and_counts_timed_out_mutants()
    -> Result<()> {
        let (_dir, mut service, order, plan) = example()?;
        let good = service.build(&order, &plan, 2, &Value::Null, &json!([]), &Value::Null)?;
        let p = &service.profile;
        let reference = p["reference"].clone();
        let mutant = format!(
            "{}false{}",
            p["prefix"].as_str().unwrap(),
            p["suffix"].as_str().unwrap()
        );
        let count = Arc::new(AtomicUsize::new(0));
        let controls = Arc::clone(&count);
        observer(
            &mut service,
            Box::new(move |source, calls, limits| {
                if source == reference {
                    assert!(calls.contains(&json!({"method":"canNext","args":[4,10]})));
                    controls.fetch_add(1, Ordering::Relaxed);
                }
                if source == mutant {
                    bail!("TIMEOUT");
                }
                runner::execute_limited(source, calls, limits)
            }),
        );
        let result = service.verify(&order, &plan, &good)?;
        assert_eq!(count.load(Ordering::Relaxed), 2);
        assert_eq!(result["proof"]["positiveControl"], "PASS");
        let mutations = result["proof"]["mutations"].as_array().unwrap();
        assert_eq!(mutations.len(), 2);
        assert!(
            mutations
                .iter()
                .any(|m| m["outcome"] == "TIMEOUT" && m["id"] == "always-off")
        );
        assert_eq!(
            result["proof"]["reports"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["result"],
            "FAIL"
        );
        Ok(())
    }
}
