use super::{CASES, Case, check_tree, compile, wait_tlc};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    env, fs,
    hash::Hash,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use swdf::quint::{self, Machine};

const CAMPAIGN: Case = Case {
    config: "domain/autonomy/Campaign.cfg",
    generated: 946,
    distinct: 259,
    invariants: "Safe",
    properties: "",
};

const REPLAY: Case = Case {
    config: "domain/application/Replay.cfg",
    generated: 34488,
    distinct: 4226,
    invariants: "",
    properties: "",
};

fn normalize(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields {
                normalize(field);
                if let ("#set" | "#map", Value::Array(entries)) = (key.as_str(), field) {
                    entries.sort_by_cached_key(Value::to_string);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn canonical(mut value: Value) -> String {
    normalize(&mut value);
    value.to_string()
}

type StateId = Arc<str>;
type Edges = BTreeSet<(String, StateId)>;

struct Graph {
    init: BTreeSet<StateId>,
    rows: HashMap<StateId, Edges>,
}

fn discover<S: Machine + Eq + Hash>(
    state: S,
    seen: &mut HashMap<S, StateId>,
    queue: &mut VecDeque<S>,
) -> StateId {
    if let Some(id) = seen.get(&state) {
        return id.clone();
    }
    let id: StateId = canonical(state.snapshot()).into();
    seen.insert(state.clone(), id.clone());
    queue.push_back(state);
    id
}

fn explore<S: Machine + Eq + Hash>(limit: usize) -> Result<Graph> {
    let mut seen = HashMap::new();
    let mut queue = VecDeque::new();
    let init = S::initial()
        .into_iter()
        .map(|s| discover(s, &mut seen, &mut queue))
        .collect();
    let mut rows = HashMap::new();
    while let Some(state) = queue.pop_front() {
        let source = seen[&state].clone();
        let mut edges = BTreeSet::new();
        for step in state.transitions() {
            let calls = step
                .actions
                .into_iter()
                .map(|(name, args)| {
                    Value::Array(
                        std::iter::once(Value::from(name))
                            .chain(args.iter().map(quint::V::json))
                            .collect(),
                    )
                })
                .collect();
            let target = discover(step.state, &mut seen, &mut queue);
            edges.insert((canonical(Value::Array(calls)), target));
        }
        ensure!(
            seen.len() <= limit,
            "Rust reached more than {limit} states from {source}"
        );
        ensure!(
            rows.insert(source.clone(), edges).is_none(),
            "duplicate Rust snapshot {source}"
        );
    }
    Ok(Graph { init, rows })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Initial {
    init: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    state: Value,
    edges: Vec<(Value, Value)>,
}

impl Graph {
    fn compare(mut self, tlc: impl BufRead, case: &Case) -> Result<()> {
        let mut lines = tlc.lines();
        let first: Initial =
            serde_json::from_str(&lines.next().context("missing TLC initial states")??)?;
        // 同じ結果への複数の証人も TLC の生成数に含まれる。初期値と遷移の照合では集合で扱う。
        let mut generated = first.init.len();
        let init = first
            .init
            .into_iter()
            .map(|state| StateId::from(canonical(state)))
            .collect::<BTreeSet<_>>();
        ensure!(
            !init.is_empty() && self.init == init,
            "initial states: missing {:?}, extra {:?}",
            init.difference(&self.init).next(),
            self.init.difference(&init).next()
        );
        let count = self.rows.len();
        let mut distinct_edges = 0;
        for line in lines {
            let row: Row = serde_json::from_str(&line?)?;
            let source = canonical(row.state);
            let actual = self
                .rows
                .remove(source.as_str())
                .with_context(|| format!("duplicate TLC state or unreachable in Rust: {source}"))?;
            generated += row.edges.len();
            let expected: Edges = row
                .edges
                .into_iter()
                .map(|(calls, target)| (canonical(calls), canonical(target).into()))
                .collect();
            ensure!(
                actual == expected,
                "source {source}\nmissing edge {:?}\nextra edge {:?}",
                expected.difference(&actual).next(),
                actual.difference(&expected).next()
            );
            distinct_edges += expected.len();
        }
        ensure!(
            self.rows.is_empty(),
            "missing TLC state {:?}",
            self.rows.keys().next()
        );
        ensure!(
            count == case.distinct && generated == case.generated,
            "expected {} states and {} generated, found {count} states and {generated} generated",
            case.distinct,
            case.generated
        );
        println!(
            "{}: {} initial, {count} states, {distinct_edges} labeled edges, {generated} generated",
            case.config,
            init.len()
        );
        Ok(())
    }
}

fn compare_case(case: &Case, rows: impl BufRead) -> Result<()> {
    let graph = match Path::new(case.config).file_stem().and_then(|s| s.to_str()) {
        Some("MCFactory") => explore::<quint::factory::State>(case.distinct),
        Some("FactorySpots") => explore::<quint::factory_spots::State>(case.distinct),
        Some("MCCertification") => explore::<quint::certification::State>(case.distinct),
        Some("MCReadiness") => explore::<quint::readiness::State>(case.distinct),
        Some("MCAdmission") => explore::<quint::admission::State>(case.distinct),
        Some("MCAutonomy") => explore::<quint::autonomy::State>(case.distinct),
        Some("MCDispatch") => explore::<quint::dispatch::State>(case.distinct),
        Some("MCRelease") => explore::<quint::release::State>(case.distinct),
        Some("MCApplication") => explore::<quint::application::State>(case.distinct),
        Some("MCIssueWait") => explore::<quint::issue_wait::State>(case.distinct),
        Some("MCTransactions") => explore::<quint::transactions::State>(case.distinct),
        Some("Campaign") => explore::<quint::campaign::State>(case.distinct),
        Some("Replay") => explore::<quint::replay::State>(case.distinct),
        _ => bail!("no Rust machine for {}", case.config),
    }?;
    graph.compare(rows, case)
}

fn replay_module(dir: &Path) -> Result<PathBuf> {
    for name in ["Dispatch.qnt", "Replay.qnt"] {
        fs::copy(Path::new("domain/application").join(name), dir.join(name))?;
    }
    let trace = quint::replay::State::TRACE
        .iter()
        .map(|&(phase, attempt, handoffs)| format!(r#"("{phase}",{attempt},{handoffs})"#))
        .collect::<Vec<_>>()
        .join(",");
    let module = dir.join("ReplayGraph.qnt");
    fs::write(
        &module,
        format!(
            r#"module ReplayGraph {{
  import Replay.* from "./Replay"
  export Replay.*
  pure val InputTrace = [{trace}]
}}
"#
        ),
    )?;
    Ok(module)
}

#[test]
#[ignore = "requires Python 3, Quint, Apalache, Java 21 JDK and TLA2TOOLS_JAR"]
fn generated_rust_matches_every_tlc_transition() -> Result<()> {
    check_tree(Path::new("."))?;
    let status = Command::new("python3")
        .args(["tools/quint/generate.py", "--check"])
        .status()?;
    ensure!(
        status.success(),
        "Quint code generation check failed: {status}"
    );
    let jar = env::var_os("TLA2TOOLS_JAR")
        .context("set TLA2TOOLS_JAR to the absolute path of tla2tools.jar")?;
    let work = tempfile::tempdir()?;
    let dir = work.path();
    let status = Command::new("javac")
        .arg("-cp")
        .arg(&jar)
        .arg("-d")
        .arg(dir)
        .arg("tools/quint/Graph.java")
        .status()?;
    ensure!(status.success(), "Graph.java compilation failed: {status}");
    let cases = CASES.iter().chain([&CAMPAIGN, &REPLAY]);
    let replay = replay_module(dir)?;
    let module = |case: &Case| {
        if case.config == REPLAY.config {
            replay.clone()
        } else {
            case.module()
        }
    };
    compile(dir, cases.clone().map(module))?;
    let classpath = env::join_paths([Path::new("."), Path::new(&jar)])?;
    for case in cases {
        let cfg = Path::new(case.config).file_name().unwrap();
        if case.config == CAMPAIGN.config {
            fs::write(dir.join(cfg), "INIT init\nNEXT step\nINVARIANT Safe\n")?;
        } else if case.config == REPLAY.config {
            fs::write(
                dir.join(cfg),
                "CONSTANT Clients = {1, 2}\nCONSTANT Trace <- InputTrace\nINIT init\nNEXT step\n",
            )?;
        } else {
            fs::copy(case.config, dir.join(cfg))?;
        }
        let data = dir.join("states.jsonl");
        let log = dir.join("graph.log");
        let child = Command::new("java")
            .current_dir(dir)
            .arg("-cp")
            .arg(&classpath)
            .arg("tlc2.tool.impl.Graph")
            .arg(module(case).file_stem().unwrap())
            .arg(Path::new(cfg).file_stem().unwrap())
            .stdout(fs::File::create(&data)?)
            .stderr(fs::File::create(&log)?)
            .spawn()?;
        let status = wait_tlc(child, case)?;
        ensure!(
            status.success(),
            "{}: TLC graph failed: {status}\n{}",
            case.config,
            fs::read_to_string(log)?
        );
        compare_case(case, BufReader::new(fs::File::open(data)?)).context(case.config)?;
    }
    Ok(())
}

#[test]
fn same_counts_do_not_hide_missing_or_extra_permissions() -> Result<()> {
    #[derive(Clone, Default, PartialEq, Eq, Hash)]
    struct Once(bool);

    impl Machine for Once {
        const VARIABLES: &'static [&'static str] = &["sent"];
        const ACTIONS: &'static [&'static str] = &["Check", "Issue"];
        fn initial() -> Vec<Self> {
            vec![Self(false)]
        }
        fn transitions(&self) -> Vec<quint::Transition<Self>> {
            if self.0 {
                return vec![quint::Transition {
                    actions: vec![],
                    state: Self(true),
                }];
            }
            [false, true]
                .into_iter()
                .map(|sent| quint::Transition {
                    actions: vec![("Check", vec![]), ("Issue", vec![1.into()])],
                    state: Self(sent),
                })
                .collect()
        }
        fn snapshot(&self) -> Value {
            u8::from(self.0).into()
        }
    }

    let case = Case {
        config: "Once",
        generated: 6,
        distinct: 2,
        invariants: "",
        properties: "",
    };
    let reference = r#"{"init":[0,0]}
{"state":1,"edges":[[[],1]]}
{"state":0,"edges":[[[["Check"],["Issue",1]],0],[[["Check"],["Issue",1]],1],[[["Check"],["Issue",1]],1]]}"#;
    let check = |rows: &str| explore::<Once>(case.distinct)?.compare(rows.as_bytes(), &case);
    check(reference)?;
    for (before, after, message) in [
        ("[0,0]", "[0,1]", "initial states"),
        (r#"["Check"],"#, "", "missing edge"),
        (r#"["Issue",1]"#, r#"["Issue",2]"#, "missing edge"),
        (
            r#"["Check"],["Issue",1]"#,
            r#"["Issue",1],["Check"]"#,
            "missing edge",
        ),
        (r#"["Issue",1]],1"#, r#"["Issue",1]],0"#, "extra edge"),
        (r#"["Issue",1]],0"#, r#"["Issue",1]],1"#, "extra edge"),
        ("[[[],1]]", "[]", "extra edge"),
        ("[[[],1]]", r#"[[[],1],[[["Issue",1]],1]]"#, "missing edge"),
        (r#""state":0"#, r#""state":1"#, "duplicate TLC state"),
        (r#""state":0"#, r#""state":2"#, "unreachable in Rust"),
        ("[0,0]", "[0]", "generated"),
    ] {
        let changed = reference.replace(before, after);
        let error = check(&changed).unwrap_err();
        ensure!(
            error.to_string().contains(message),
            "{before} -> {after}: {error}"
        );
    }
    let truncated = reference.lines().take(2).collect::<Vec<_>>().join("\n");
    let error = check(&truncated).unwrap_err();
    ensure!(error.to_string().contains("missing TLC state"), "{error}");
    Ok(())
}
