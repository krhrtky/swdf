mod quint;

use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

struct Case {
    config: &'static str,
    generated: usize,
    distinct: usize,
    invariants: &'static str,
    properties: &'static str,
}

impl Case {
    fn module(&self) -> PathBuf {
        let path = Path::new(self.config);
        if path.ends_with("FactorySpots.cfg") {
            return path.with_file_name("MCFactory.qnt");
        }
        path.with_extension("qnt")
    }
}

#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { config: "domain/factory/MCFactory.cfg", generated: 13472, distinct: 5561,
        invariants: "TypeOK Complete Once ExactRefs Truthful Capability",
        properties: "Authorized Stable Validity" },
    Case { config: "domain/factory/FactorySpots.cfg", generated: 7631, distinct: 3216,
        invariants: "NoOldPass LostIsUnknown NoSendAfterStop WrongParentBlocked NoStaleEvidence",
        properties: "" },
    Case { config: "domain/factory/MCCertification.cfg", generated: 108943, distinct: 27652,
        invariants: "CertType UnknownOnLapse CanReconcile",
        properties: "Certified Monitored NoRevival" },
    Case { config: "domain/admission/MCReadiness.cfg", generated: 3601, distinct: 926,
        invariants: "ReadinessType AccessBounded EveryReason AdviceCorrect StageBounded FreshAssessment",
        properties: "DiagnosisReadOnly ReadinessProgress" },
    Case { config: "domain/admission/MCAdmission.cfg", generated: 7404, distinct: 2455,
        invariants: "AdmissionType QueueAtomic AdmitOnce Exclusive PendingReadable",
        properties: "BoundSignature ValidAdmission DelegatedOrder ScanDeadline JustifiedHold ScanProgress QueueProgress" },
    Case { config: "domain/autonomy/MCAutonomy.cfg", generated: 4329, distinct: 1610,
        invariants: "AutonomyType CostAfterCheck HaltOnMiss OutcomeEvidence NextResponse AlternativeOnly",
        properties: "RepairOnly PendingReadOnly FixedOutcome QueryProgress ObservationProgress" },
    Case { config: "domain/application/MCDispatch.cfg", generated: 21778, distinct: 2077,
        invariants: "Bounded Once CurrentProof Version MergeEvidence",
        properties: "Approval Idempotent Trial Decision Order" },
    Case { config: "domain/application/MCRelease.cfg", generated: 106452, distinct: 9745,
        invariants: "Ordered Applied", properties: "Authorized NoResend" },
    Case { config: "domain/application/MCApplication.cfg", generated: 61684, distinct: 14387,
        invariants: "BoundApproval CurrentAnswer FrozenCandidate VerifiedHandoff",
        properties: "PinnedTrial Repairable FreshWrite" },
    Case { config: "src/local/IssueWait.model/MCIssueWait.cfg", generated: 35259, distinct: 11784,
        invariants: "TypeOK Reservation Consistent Available", properties: "Safety" },
    Case { config: "src/local/IssueWait.model/MCTransactions.cfg", generated: 396, distinct: 168,
        invariants: "NoLateGrant Snapshot OriginalCause Priority FreshInput", properties: "" },
];

fn collect(root: &Path, dir: &Path, files: &mut BTreeSet<PathBuf>) -> Result<()> {
    let relative_dir = dir.strip_prefix(root)?;
    let model_dir = dir.extension().is_some_and(|e| e == "model")
        || CASES
            .iter()
            .any(|case| Path::new(case.config).parent() == Some(relative_dir));
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if matches!(entry.file_name().to_str(), Some(".git" | "target")) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(root, &path, files)?;
            continue;
        }
        let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        ensure!(
            !extension.eq_ignore_ascii_case("tla"),
            "{}: TLA+ は一時ディレクトリに生成してください",
            path.display()
        );
        let check = entry.file_name().as_encoded_bytes().starts_with(b"MC");
        if extension == "qnt" || (extension == "cfg" && (check || model_dir)) {
            ensure!(kind.is_file(), "{}: 通常ファイルが必要です", path.display());
            files.insert(path.strip_prefix(root)?.to_owned());
        }
    }
    Ok(())
}

fn check_config(case: &Case, text: &str) -> Result<()> {
    let mut active = text
        .lines()
        .map(|line| line.split_once(r"\*").map_or(line, |(s, _)| s))
        .collect::<Vec<_>>()
        .join(" ");
    while let Some(end) = active.find("*)") {
        let start = active[..end].rfind("(*").context("unexpected *)")?;
        active.replace_range(start..end + 2, " ");
    }
    ensure!(!active.contains("(*"), "unterminated TLC comment");

    let mut sections = BTreeMap::<_, Vec<_>>::new();
    let mut section = "";
    for token in active.split_whitespace() {
        section = match token {
            "INIT" | "NEXT" => {
                ensure!(
                    sections.insert(token, vec![]).is_none(),
                    "{token} が重複しています"
                );
                token
            }
            "CONSTANT" | "CONSTANTS" => "CONSTANT",
            "INVARIANT" | "INVARIANTS" => "INVARIANT",
            "PROPERTY" | "PROPERTIES" => "PROPERTY",
            "SPECIFICATION" | "CONSTRAINT" | "CONSTRAINTS" | "ACTION_CONSTRAINT"
            | "ACTION_CONSTRAINTS" | "SYMMETRY" | "VIEW" | "CHECK_DEADLOCK" => {
                bail!("探索条件を変更する指定 {token}")
            }
            _ => {
                ensure!(!section.is_empty(), "不明な指定 {token}");
                sections.entry(section).or_default().push(token);
                continue;
            }
        };
    }
    for (key, value) in [("INIT", "init"), ("NEXT", "step")] {
        ensure!(
            sections.get(key).is_some_and(|v| v == &[value]),
            "{key} {value} が1件必要です"
        );
    }
    let inherited: &[&str] = match case.config {
        "domain/application/MCRelease.cfg" => &["MCDispatch.cfg"],
        "domain/application/MCApplication.cfg" => &["MCDispatch.cfg", "MCRelease.cfg"],
        _ => &[],
    };
    let shared = CASES.iter().filter(|c| {
        inherited
            .iter()
            .any(|file| Path::new(c.config).ends_with(file))
    });
    for model in std::iter::once(case).chain(shared) {
        for (kind, names) in [
            ("INVARIANT", model.invariants),
            ("PROPERTY", model.properties),
        ] {
            let active = sections.entry(kind).or_default();
            for name in names.split_whitespace() {
                let index = active
                    .iter()
                    .position(|&item| item == name)
                    .with_context(|| format!("{kind} {name} が無効です"))?;
                active.swap_remove(index);
            }
        }
    }
    for kind in ["INVARIANT", "PROPERTY"] {
        ensure!(
            sections[kind].is_empty(),
            "{kind} の重複または未登録項目 {:?}",
            sections[kind]
        );
    }
    Ok(())
}

fn check_tree(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = BTreeSet::new();
    collect(root, root, &mut files)?;
    let mut required = BTreeSet::from([
        PathBuf::from("verification/Scenarios.qnt"),
        PathBuf::from("domain/autonomy/Campaign.qnt"),
        PathBuf::from("domain/discovery/Discovery.qnt"),
        PathBuf::from("verification/pager/Pager.qnt"),
        PathBuf::from("domain/application/Replay.qnt"),
    ]);
    for case in CASES {
        let module = case.module();
        let design = module
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("MC"))
            .context(case.config)?;
        required.insert(module.with_file_name(design));
        required.insert(module);
        required.insert(PathBuf::from(case.config));
    }
    if let Some(path) = required.difference(&files).next() {
        bail!("{} がありません", path.display());
    }
    for path in files.difference(&required) {
        if path.extension().is_some_and(|e| e == "cfg")
            || path
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b"MC"))
        {
            bail!(
                "{}: モデルと設定の組を確認し CASES に期待値を追加してください",
                path.display()
            );
        }
    }
    for case in CASES {
        check_config(case, &fs::read_to_string(root.join(case.config))?).context(case.config)?;
    }
    Ok(files
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "qnt"))
        .collect())
}

#[test]
fn r03_repair_requires_current_inputs() {
    use swdf::quint::{Machine, V, factory::State};
    let initial = State::initial().pop().unwrap();
    assert_eq!(initial.repair()[0].attempt.json(), 2);
    for input in ["base", "head", "policy", "profile", "evidence"] {
        let stale = initial.invalidate(V::from(input)).pop().unwrap();
        assert!(stale.repair().is_empty(), "{input}");
    }
}

#[test]
fn rust_machines_use_current_quint_sources_and_settings() -> Result<()> {
    use sha2::{Digest, Sha256};
    let mut inputs = BTreeSet::new();
    for &(path, expected) in swdf::quint::SOURCES {
        ensure!(inputs.insert(PathBuf::from(path)), "duplicate input {path}");
        let actual = hex::encode(Sha256::digest(fs::read(path).context(path)?));
        ensure!(
            actual == expected,
            "{path} changed. Regenerate with python3 tools/quint/generate.py"
        );
    }
    for source in check_tree(Path::new("."))? {
        let text = fs::read_to_string(&source)?;
        if text
            .lines()
            .map(str::trim_start)
            .any(|s| s.starts_with("var ") || s.starts_with("action "))
        {
            ensure!(
                inputs.contains(&source),
                "unmapped Quint source {}",
                source.display()
            );
        }
    }
    Ok(())
}

#[test]
fn adr_0023_sources_and_active_checks() -> Result<()> {
    check_tree(Path::new(".")).context("ADR 0023")?;
    Ok(())
}

#[test]
fn disabled_checks_and_changed_entry_points_are_rejected() -> Result<()> {
    let case = CASES
        .iter()
        .find(|c| c.config.ends_with("/MCRelease.cfg"))
        .unwrap();
    let original = r"INIT init
        NEXT step
        INVARIANTS Bounded Once CurrentProof Version MergeEvidence Ordered Applied
        PROPERTIES Approval Idempotent Trial Decision Order Authorized NoResend";
    check_config(case, original)?;
    check_config(case, &format!("(* NEXT Wrong *) {original}"))?;
    for (old, new, reason) in [
        ("INIT init", "INIT Init", "INIT init"),
        ("NEXT step", "NEXT Direct", "NEXT step"),
        ("NEXT step", "NEXT step\nNEXT step", "重複"),
        ("INIT init", "(* INIT init *)", "INIT init"),
        (" Order ", " ", "PROPERTY Order"),
        (" Order ", " Order Surprise ", "Surprise"),
        (" Ordered ", " ", "INVARIANT Ordered"),
        ("NoResend", r"\* NoResend", "PROPERTY NoResend"),
        ("NEXT step", "NEXT step\nCONSTRAINT Limit", "CONSTRAINT"),
    ] {
        let error = check_config(case, &original.replace(old, new)).unwrap_err();
        ensure!(error.to_string().contains(reason), "{error}");
    }
    Ok(())
}

#[test]
fn application_checks_admission_publication_and_evidence_together() -> Result<()> {
    let case = CASES
        .iter()
        .find(|c| c.config.ends_with("/MCApplication.cfg"))
        .unwrap();
    let original = fs::read_to_string(case.config)?;
    check_config(case, &original)?;
    for name in ["CurrentProof", "NoResend", "VerifiedHandoff", "FreshWrite"] {
        let error = check_config(case, &original.replace(name, "")).unwrap_err();
        ensure!(error.to_string().contains(name), "{error}");
    }
    Ok(())
}

#[test]
fn orphaned_models_and_generated_sources_are_rejected() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for file in check_tree(Path::new("."))?
        .into_iter()
        .chain(CASES.iter().map(|c| c.config.into()))
    {
        let dest = root.join(&file);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(file, dest)?;
    }
    check_tree(root)?;
    for name in [
        "domain/factory/Untracked.tla",
        "Legacy.tla",
        "domain/factory/MCNew.qnt",
        "domain/factory/MCNew.cfg",
        "domain/factory/Untracked.cfg",
    ] {
        let file = root.join(name);
        fs::write(&file, "")?;
        let error = check_tree(root).unwrap_err();
        ensure!(error.to_string().contains(name), "{error}");
        fs::remove_file(file)?;
    }
    for name in ["Dispatch.qnt", "MCDispatch.qnt", "MCDispatch.cfg"] {
        let file = Path::new("domain/application").join(name);
        fs::remove_file(root.join(&file))?;
        let error = check_tree(root).unwrap_err();
        ensure!(error.to_string().contains(name), "{error}");
        fs::copy(&file, root.join(&file))?;
    }
    Ok(())
}

#[test]
#[ignore = "requires Quint 0.35.1"]
fn adr_0023_properties_belong_to_the_checking_module() -> Result<()> {
    let sources = check_tree(Path::new("."))?;
    let definitions = quint::check(&sources)?;
    for case in CASES {
        let path = case.module();
        let names = definitions
            .get(&path)
            .with_context(|| path.display().to_string())?;
        for name in case
            .invariants
            .split_whitespace()
            .chain(case.properties.split_whitespace())
        {
            ensure!(
                names.contains(name),
                "{}: {name} must be a boolean property in {}",
                case.config,
                path.display()
            );
        }
    }
    Ok(())
}

fn compile(work: &Path, modules: impl Iterator<Item = PathBuf>) -> Result<()> {
    // 同時起動すると同じポートで Apalache サーバーを起動しようとする。
    static COMPILER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = COMPILER.lock().unwrap();
    let models = modules.collect::<BTreeSet<_>>();
    let status = Command::new("sh")
        .arg("tools/compile.sh")
        .arg(work)
        .args(models)
        .status()?;
    ensure!(status.success(), "tools/compile.sh failed: {status}");
    Ok(())
}

fn wait_tlc(mut child: Child, case: &Case) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() > Duration::from_secs(120) {
            child.kill()?;
            child.wait()?;
            bail!("{}: TLC が120秒を超えたため未検証", case.config);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "requires Quint, Apalache, Java 21 and TLA2TOOLS_JAR"]
fn adr_0023_generated_models_exhaust_the_approved_state_spaces() -> Result<()> {
    check_tree(Path::new("."))?;
    let jar = env::var_os("TLA2TOOLS_JAR")
        .context("set TLA2TOOLS_JAR to the absolute path of tla2tools.jar")?;
    let work = tempfile::tempdir()?;
    compile(work.path(), CASES.iter().map(Case::module))?;
    for case in CASES {
        let config = Path::new(case.config).file_name().unwrap();
        let model = case.module().with_extension("tla");
        fs::copy(case.config, work.path().join(config))?;
        let log_path = work.path().join("tlc.log");
        let stdout = fs::File::create(&log_path)?;
        let child = Command::new("java")
            .current_dir(work.path())
            .args(["-XX:+UseParallelGC", "-cp"])
            .arg(&jar)
            .args(["tlc2.TLC", "-workers", "1", "-config"])
            .arg(config)
            .arg(model.file_name().unwrap())
            .stderr(stdout.try_clone()?)
            .stdout(stdout)
            .spawn()?;
        let status = wait_tlc(child, case)?;
        let log = fs::read_to_string(log_path)?;
        let counts = format!(
            "{} states generated, {} distinct states found, 0 states left on queue.",
            case.generated, case.distinct
        );
        ensure!(
            status.success()
                && log.contains("Running breadth-first search")
                && log.contains("Model checking completed. No error has been found.")
                && log.lines().any(|line| line == counts),
            "{}: expected {counts}\n{log}",
            case.config
        );
        println!("{}: {counts}", case.config);
    }
    Ok(())
}

mod graph;
