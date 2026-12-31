use super::{
    Change, Language, RustProfile, Target, acceptance, cargo, cargo_output, profile, repair, string,
};
use crate::autonomy::product;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Debug)]
struct Edit {
    file: String,
    lint: String,
    line: u64,
    start: usize,
    old: String,
    replacement: String,
    lookup: bool,
}

impl Edit {
    fn name(&self) -> String {
        format!("{}:{} {}", self.file, self.line, self.lint)
    }

    fn assessment(&self, impact: u64) -> (&'static str, &'static str) {
        match self.lint.as_str() {
            "clippy::or_fun_call" if impact > 0 => {
                ("PROPOSE", "値があるときに既定値の参照を省けます。")
            }
            "clippy::or_fun_call" => ("DEFER", "計測した入力で省ける既定値の参照は0回です。"),
            "clippy::missing_const_for_fn" => {
                ("PROPOSE", "const fn にすると定数式の中でも呼び出せます。")
            }
            "clippy::redundant_clone" => ("PROPOSE", "元の値を移動できるため、複製を省けます。"),
            "clippy::semicolon_if_nothing_returned"
            | "clippy::semicolon_inside_block"
            | "clippy::semicolon_outside_block"
            | "clippy::unreadable_literal"
            | "clippy::inconsistent_digit_grouping"
            | "clippy::separated_literal_suffix"
            | "clippy::unseparated_literal_suffix"
            | "clippy::doc_markdown" => ("DEFER", "表記だけが変わるため、改善対象から除外します。"),
            "clippy::redundant_pub_crate"
            | "clippy::wildcard_imports"
            | "clippy::enum_glob_use" => (
                "DEFER",
                "公開範囲やインポートの変更には個別の確認が必要です。",
            ),
            _ => (
                "PROPOSE",
                "Clippy が自動修正できる診断で、修正前後の診断件数と実行結果を比較できます。",
            ),
        }
    }
}

#[derive(Default)]
struct Scan {
    warnings: BTreeMap<String, usize>,
    edits: Vec<Edit>,
}

fn edit(
    dir: &Path,
    config: &RustProfile,
    file: &str,
    lint: &str,
    diagnostic: &Value,
) -> Result<Option<Edit>> {
    if !config.files.iter().any(|f| f == file) {
        return Ok(None);
    }
    let suggestions: Vec<_> = diagnostic["children"]
        .as_array()
        .context("CLIPPY")?
        .iter()
        .filter_map(|child| child["spans"].as_array())
        .flatten()
        .filter(|span| span["suggested_replacement"].is_string())
        .collect();
    let [span] = suggestions.as_slice() else {
        return Ok(None);
    };
    if span["file_name"] != file || !span["expansion"].is_null() {
        return Ok(None);
    }
    let path = dir.join(file);
    ensure!(
        fs::symlink_metadata(&path)?.is_file()
            && path.canonicalize()? == dir.canonicalize()?.join(file),
        "SCOPE"
    );
    let source = fs::read_to_string(path)?;
    let offset =
        |key: &str| -> Result<usize> { Ok(usize::try_from(span[key].as_u64().context("SPAN")?)?) };
    let start = offset("byte_start")?;
    let old = source.get(start..offset("byte_end")?).context("SPAN")?;
    let replacement = span["suggested_replacement"]
        .as_str()
        .context("SUGGESTION")?;
    if old == replacement || old.len().max(replacement.len()) > 512 {
        return Ok(None);
    }
    let lookup = lint == "clippy::or_fun_call";
    if lookup {
        // Clippy marks lazy rewrites as placeholders. Only defer a direct shared JSON lookup.
        if !config.lazy_json_lookups
            || !Regex::new(r#"^unwrap_or\(&[a-z_][a-z_0-9]*\["[a-zA-Z_0-9]+"\]\)$"#)?.is_match(old)
            || replacement != old.replacen("unwrap_or(", "unwrap_or_else(|| ", 1)
            || source.matches(old).count() != 1
            || source.contains(replacement)
        {
            return Ok(None);
        }
    } else if span["suggestion_applicability"] != "MachineApplicable" {
        return Ok(None);
    }
    Ok(Some(Edit {
        file: file.into(),
        lint: lint.into(),
        line: span["line_start"].as_u64().context("SPAN")?,
        start,
        old: old.into(),
        replacement: replacement.into(),
        lookup,
    }))
}

fn parse(dir: &Path, config: &RustProfile, output: &[u8]) -> Result<Scan> {
    let mut scan = Scan::default();
    let mut complete = false;
    for line in std::str::from_utf8(output)?.lines() {
        ensure!(!complete, "CLIPPY_TRAILING");
        let row: Value = serde_json::from_str(line)?;
        if row["reason"] == "build-finished" {
            ensure!(row["success"] == true, "CLIPPY_FAILED");
            complete = true;
            continue;
        }
        if row["reason"] != "compiler-message" {
            continue;
        }
        let message = &row["message"];
        ensure!(message["level"] != "error", "CLIPPY_FAILED");
        let Some(lint) = message["code"]["code"].as_str() else {
            continue;
        };
        if !lint.starts_with("clippy::") {
            continue;
        }
        let span = message["spans"]
            .as_array()
            .context("CLIPPY")?
            .iter()
            .find(|s| s["is_primary"] == true)
            .context("CLIPPY_SPAN")?;
        let file = span["file_name"].as_str().context("CLIPPY_FILE")?;
        let key = format!("{file} {lint}");
        *scan.warnings.entry(key).or_default() += 1;
        if let Some(candidate) = edit(dir, config, file, lint, message)? {
            scan.edits.push(candidate);
        }
    }
    ensure!(complete, "CLIPPY_INCOMPLETE");
    scan.edits
        .sort_by(|a, b| (&a.file, a.start, &a.lint).cmp(&(&b.file, b.start, &b.lint)));
    ensure!(
        scan.edits
            .windows(2)
            .all(|p| p[0].name() != p[1].name() || p[0].start != p[1].start),
        "DUPLICATE"
    );
    Ok(scan)
}

fn scan(dir: &Path, config: &RustProfile) -> Result<Scan> {
    let output = cargo_output(
        dir,
        &[
            "clippy",
            "--locked",
            "--offline",
            "-p",
            &config.package,
            "--no-deps",
            "--message-format=json",
            "--",
            "-Wclippy::pedantic",
            "-Wclippy::nursery",
            "-Wclippy::redundant_clone",
            "-Aclippy::missing_errors_doc",
            "-Aclippy::missing_panics_doc",
            "-Aclippy::too_many_lines",
        ],
    )?;
    parse(dir, config, &output)
}

struct Survey<'a> {
    scan: &'a Scan,
    chosen: usize,
}

fn candidates(scan: &Scan, measured: &Value) -> Result<Vec<Value>> {
    let mut counters = measured["counters"].as_array().context("COUNTERS")?.iter();
    let mut candidates = Vec::new();
    for (index, edit) in scan.edits.iter().enumerate() {
        let saved = if edit.lookup {
            let c = counters.next().context("COUNTERS")?;
            c["some"].as_u64().context("COUNTERS")?
        } else {
            0
        };
        let id = format!("{}:{:020}:{}", edit.file, edit.start, edit.lint);
        let (reason, rationale) = edit.assessment(saved);
        candidates.push(json!({"id":id,"priority":1,"impact":saved,"firstSeen":0,
            "index":index,"reason":reason,"rationale":rationale,"profile":edit.lint,"issue":edit.name(),"file":edit.file,"title":Survey{scan,chosen:index}.title()}));
    }
    ensure!(counters.next().is_none(), "COUNTERS");
    Ok(candidates)
}

#[cfg(test)]
fn rank(candidates: &[Value]) -> Result<Vec<(usize, u64)>> {
    product::ranked(candidates)?
        .into_iter()
        .map(|row| {
            Ok((
                usize::try_from(row["index"].as_u64().context("INDEX")?)?,
                row["impact"].as_u64().context("IMPACT")?,
            ))
        })
        .collect()
}

pub(super) struct RustTask<'a> {
    config: &'a RustProfile,
    scan: Scan,
}

fn baseline(dir: &Path, config: &RustProfile) -> Result<(Scan, Value)> {
    config.check_files(dir)?;
    let scan = scan(dir, config)?;
    let sites = scan
        .edits
        .iter()
        .filter(|e| e.lookup)
        .map(|e| (e.file.as_str(), e.old.as_str()))
        .collect::<Vec<_>>();
    let goals = acceptance::measure(dir, config)?;
    let measured = profile::measure(dir, config, &sites)?;
    let mut rows = candidates(&scan, &measured)?;
    rows.extend(acceptance::candidates(config, &goals)?);
    let before = json!({"warnings":scan.warnings,"profile":measured,"goals":goals,
        "candidates":rows,"sites":scan.edits.iter().filter(|e|e.lookup).map(Edit::name).collect::<Vec<_>>()});
    Ok((scan, before))
}

impl<'a> Language for &'a RustProfile {
    type Task = RustTask<'a>;
    fn name(&self) -> &'static str {
        "rust"
    }
    fn target(&self) -> &Target {
        &self.github
    }
    fn discover(&self, dir: &Path) -> Result<(Self::Task, Value)> {
        let (scan, before) = baseline(dir, self)?;
        Ok((RustTask { config: self, scan }, before))
    }
}

enum TargetChange<'a> {
    Goal(usize, &'a acceptance::Goal),
    Lint(Survey<'a>),
}

impl RustTask<'_> {
    fn resolve(&self, c: &Value) -> Result<TargetChange<'_>> {
        let index = usize::try_from(c["index"].as_u64().context("INDEX")?)?;
        if c["source"] == "acceptance" {
            let goal = self.config.goals.get(index).context("GOAL")?;
            ensure!(
                c["file"] == goal.file && c["id"] == format!("acceptance:{}", goal.id),
                "GOAL"
            );
            return Ok(TargetChange::Goal(index, goal));
        }
        let edit = self.scan.edits.get(index).context("INDEX")?;
        ensure!(
            c["file"] == edit.file && c["issue"] == edit.name() && c["source"] == edit.lint,
            "SELECTION"
        );
        Ok(TargetChange::Lint(Survey {
            scan: &self.scan,
            chosen: index,
        }))
    }

    fn measure(
        &self,
        dir: &Path,
        c: &Value,
        before: &Value,
        verify: bool,
    ) -> Result<(Value, Value)> {
        let mut result;
        let next;
        match self.resolve(c)? {
            TargetChange::Goal(index, _) => {
                let (_, mut measured) = baseline(dir, self.config)?;
                let rows = measured
                    .as_object_mut()
                    .context("MEASUREMENT")?
                    .remove("candidates")
                    .context("CANDIDATES")?;
                next = product::ranked(rows.as_array().context("CANDIDATES")?)?
                    .first()
                    .map_or(Value::Null, |c| c["issue"].clone());
                if verify {
                    acceptance::verify(index, &before["goals"], &measured["goals"])?;
                    ensure!(
                        ["warnings", "profile", "sites"]
                            .iter()
                            .all(|field| measured[*field] == before[*field]),
                        "REGRESSION"
                    );
                }
                result = measured;
            }
            TargetChange::Lint(survey) => {
                let goals = acceptance::measure(dir, self.config)?;
                if verify {
                    ensure!(goals == before["goals"], "GOAL_REGRESSION");
                    (result, next) = survey.measure(dir, self.config, before)?;
                } else {
                    result = survey.replay(dir, self.config, before)?;
                    next = Value::Null;
                }
                result["goals"] = goals;
            }
        }
        Ok((result, next))
    }
}

impl Change for RustTask<'_> {
    fn implement(&self, dir: &Path, c: &Value, before: &Value) -> Result<()> {
        let pkg = &self.config.package;
        cargo(dir, &["fmt", "--package", pkg, "--", "--check"])?;
        let path = dir.join(string(&c["file"])?);
        let source = fs::read_to_string(&path)?;
        let updated = match self.resolve(c)? {
            TargetChange::Goal(_, goal) => acceptance::implement(goal, &source, &before["goals"])?,
            TargetChange::Lint(survey) => survey.implement(&source)?,
        };
        fs::write(path, updated)?;
        cargo(dir, &["fmt", "--package", pkg])
    }

    fn verify(&self, dir: &Path, c: &Value, before: &Value) -> Result<(Value, Value)> {
        let pkg = &self.config.package;
        let outcome = self.measure(dir, c, before, true)?;
        cargo(dir, &["check", "--locked", "-p", pkg, "--all-targets"])?;
        cargo(
            dir,
            &[
                "clippy",
                "--locked",
                "-p",
                pkg,
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        cargo(
            dir,
            &["test", "--locked", "-p", pkg, "--", "--test-threads=4"],
        )?;
        Ok(outcome)
    }

    fn replay(&self, dir: &Path, c: &Value, before: &Value) -> Result<Value> {
        cargo(dir, &["clean", "-p", &self.config.package])?;
        Ok(self.measure(dir, c, before, false)?.0)
    }

    fn description(&self, c: &Value, before: &Value, after: &Value) -> Result<String> {
        Ok(match self.resolve(c)? {
            TargetChange::Goal(_, goal) => format!(
                "受入例の実測値が期待値と一致しなかったため、{}を選定しました。変更後にこの受入例を満たし、ほかの観測値と診断件数が維持されることを確認しました。",
                goal.title
            ),
            TargetChange::Lint(survey) => survey.description(before, after),
        })
    }
}

impl Survey<'_> {
    fn selected(&self) -> &Edit {
        &self.scan.edits[self.chosen]
    }

    pub(super) fn name(&self) -> String {
        self.selected().name()
    }

    pub(super) fn title(&self) -> String {
        let edit = self.selected();
        let change = match edit.lint.as_str() {
            "clippy::or_fun_call" => "値が指定済みのときに既定値の参照を省く",
            "clippy::missing_const_for_fn" => "関数を定数式でも呼び出せるようにする",
            "clippy::must_use_candidate" => "戻り値の使い忘れを検出できるようにする",
            "clippy::redundant_clone" => "所有権を移して不要な複製を省く",
            _ => return format!("{} の {} の指摘を解消する", edit.file, edit.lint),
        };
        format!("{}:{} で{change}", edit.file, edit.line)
    }

    pub(super) fn implement(&self, source: &str) -> Result<String> {
        let e = self.selected();
        let end = e.start + e.old.len();
        ensure!(source.get(e.start..end) == Some(&e.old), "SOURCE_CHANGED");
        if e.lookup {
            let answer = repair::expression(&format!(
                "Fix the Rust Clippy {} diagnostic at {}. Return only the replacement method invocation for {} in the expression field. Preserve the exact lookup. Evaluate it lazily using an argumentless closure with no block and standard rustfmt spacing. Do not include the receiver, leading dot or semicolon. No tools.",
                e.lint,
                e.name(),
                e.old
            ))?;
            ensure!(answer.trim() == e.replacement, "SUGGESTION_MISMATCH");
        }
        let mut result = source.to_owned();
        result.replace_range(e.start..end, &e.replacement);
        Ok(result)
    }

    fn verify(&self, actual: &Scan, before: &Value, measured: &Value) -> Result<()> {
        let mut expected = self.scan.warnings.clone();
        let edit = self.selected();
        let key = format!("{} {}", edit.file, edit.lint);
        let count = expected.get_mut(&key).context("WARNING")?;
        *count -= 1;
        if *count == 0 {
            expected.remove(&key);
        }
        ensure!(actual.warnings == expected, "REGRESSION");
        let mut expected_profile = before["profile"].clone();
        if edit.lookup {
            let position = self.lookup_index();
            let row = &mut expected_profile["counters"][position];
            let some = row["some"].as_u64().context("COUNTERS")?;
            ensure!(some > 0, "NO_EFFECT");
            row["fallback"] = row["fallback"]
                .as_u64()
                .context("COUNTERS")?
                .checked_sub(some)
                .context("COUNTERS")?
                .into();
        }
        ensure!(*measured == expected_profile, "PROFILE_REGRESSION");
        Ok(())
    }

    fn lookup_index(&self) -> usize {
        self.scan.edits[..self.chosen]
            .iter()
            .filter(|e| e.lookup)
            .count()
    }

    fn read(&self, dir: &Path, config: &RustProfile, before: &Value) -> Result<(Scan, Value)> {
        let actual = scan(dir, config)?;
        let sites: Vec<_> = self
            .scan
            .edits
            .iter()
            .enumerate()
            .filter(|(_, e)| e.lookup)
            .map(|(i, e)| {
                (
                    e.file.as_str(),
                    if i == self.chosen {
                        e.replacement.as_str()
                    } else {
                        e.old.as_str()
                    },
                )
            })
            .collect();
        let measured = profile::measure(dir, config, &sites)?;
        let result = json!({"warnings":actual.warnings,"profile":measured,"sites":before["sites"]});
        Ok((actual, result))
    }

    pub(super) fn replay(&self, dir: &Path, config: &RustProfile, before: &Value) -> Result<Value> {
        Ok(self.read(dir, config, before)?.1)
    }

    pub(super) fn measure(
        &self,
        dir: &Path,
        config: &RustProfile,
        before: &Value,
    ) -> Result<(Value, Value)> {
        let (actual, result) = self.read(dir, config, before)?;
        self.verify(&actual, before, &result["profile"])?;
        let mut remaining = result["profile"].clone();
        if self.selected().lookup {
            remaining["counters"]
                .as_array_mut()
                .context("COUNTERS")?
                .remove(self.lookup_index());
        }
        let rows = candidates(&actual, &remaining)?;
        let next = product::ranked(&rows)?.first().map(|v| &v["issue"]);
        Ok((result, json!(next)))
    }

    pub(super) fn description(&self, before: &Value, after: &Value) -> String {
        let e = self.selected();
        let key = format!("{} {}", e.file, e.lint);
        let mut body = format!(
            "対象の Rust パッケージを Clippy で調べ、適用可能な {} 件のうち `{}` を選定しました。\n\nこのファイルの同種の診断は {} 件から {} 件になりました。",
            before["ranking"].as_array().map_or(0, Vec::len),
            self.name(),
            before["warnings"][&key],
            after["warnings"][&key].as_u64().unwrap_or(0)
        );
        if e.lookup {
            let position = self.lookup_index();
            body.push_str(&format!("\n\nプロファイルの計測処理を各1回実行し、省略できる既定値の評価が最も多い箇所を選びました。この箇所の評価回数は {} 回から {} 回になりました。",before["profile"]["counters"][position]["fallback"],after["profile"]["counters"][position]["fallback"]));
        } else {
            body.push_str("\n\n");
            body.push_str(e.assessment(0).1);
        }
        body.push_str("\n\n計測対象の出力とほかの診断件数が変わらないことを確認しました。計測用のコードは差分に含めていません。");
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(file: &str, old: &str, replacement: &str) -> Value {
        json!({"reason":"compiler-message","message":{
            "level":"warning","code":{"code":"clippy::or_fun_call"},
            "spans":[{"file_name":file,"is_primary":true}],
            "children":[{"spans":[{"file_name":file,"line_start":1,"byte_start":0,"byte_end":old.len(),
                "suggested_replacement":replacement,"suggestion_applicability":"HasPlaceholders"}]}]}})
    }

    #[test]
    fn discovery_requires_a_complete_build_and_ignores_protected_or_ambiguous_changes() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        fs::create_dir(dir.path().join("src"))?;
        let mut config = RustProfile::parse(include_bytes!("../../../examples/rust/swdf.json"))?;
        let file = "src/demo.rs";
        config.files = vec![file.into()];
        config.lazy_json_lookups = true;
        let old = r#"unwrap_or(&row["other"])"#;
        let lazy = r#"unwrap_or_else(|| &row["other"])"#;
        fs::write(dir.path().join(file), old)?;
        let finish = json!({"reason":"build-finished","success":true});
        let msg = diagnostic(file, old, lazy);
        assert!(parse(dir.path(), &config, msg.to_string().as_bytes()).is_err());
        let run = |message: &Value| {
            parse(
                dir.path(),
                &config,
                format!("{message}\n{finish}").as_bytes(),
            )
        };
        assert_eq!(run(&msg)?.edits.len(), 1);
        for path in [
            "src/autonomy/development.rs",
            "src/gate.rs",
            "src/../tests/runtime.rs",
            ".github/workflows/verify-spec.yml",
        ] {
            let scan = run(&diagnostic(path, old, lazy))?;
            assert_eq!(scan.warnings.len(), 1);
            assert!(scan.edits.is_empty());
        }
        assert!(
            run(&diagnostic(file, old, "unwrap_or_else(|| do_io())"))?
                .edits
                .is_empty()
        );
        fs::write(dir.path().join(file), old.repeat(2))?;
        assert!(run(&msg)?.edits.is_empty());
        Ok(())
    }

    fn example(lookup: bool) -> Edit {
        Edit {
            file: "src/demo.rs".into(),
            lint: if lookup {
                "clippy::or_fun_call"
            } else {
                "clippy::missing_const_for_fn"
            }
            .into(),
            line: 1,
            start: 0,
            old: "fn".into(),
            replacement: "const fn".into(),
            lookup,
        }
    }

    #[test]
    fn measured_savings_outrank_static_fixes_and_unused_sites_are_ineligible() -> Result<()> {
        let style = Edit {
            lint: "clippy::semicolon_if_nothing_returned".into(),
            ..example(false)
        };
        let other = Edit {
            lint: "clippy::needless_collect".into(),
            ..example(false)
        };
        let mut edits = vec![
            example(false),
            example(true),
            example(true),
            example(true),
            other,
            style,
        ];
        for (index, edit) in edits.iter_mut().enumerate() {
            edit.start = index;
        }
        let scan = Scan {
            edits,
            ..Scan::default()
        };
        let profile = json!({"counters":[{"some":2},{"some":0},{"some":7}]});
        let rows = candidates(&scan, &profile)?;
        assert_eq!(rank(&rows)?, [(3, 7), (1, 2), (0, 0), (4, 0)]);
        assert_eq!(rows[0]["profile"], "clippy::missing_const_for_fn");
        assert_eq!(
            rows[0]["issue"],
            "src/demo.rs:1 clippy::missing_const_for_fn"
        );
        assert_eq!(rows[2]["reason"], "DEFER");
        assert_eq!(rows[5]["reason"], "DEFER");
        assert_ne!(rows[2]["rationale"], rows[5]["rationale"]);
        assert!(rank(&rows[5..])?.is_empty());
        assert!(candidates(&scan, &json!({"counters":[]})).is_err());
        let survey = Survey {
            scan: &scan,
            chosen: 0,
        };
        assert!(survey.title().contains("定数式"));
        assert_eq!(survey.implement("fn f() {}")?, "const fn f() {}");
        assert!(survey.implement("moved fn f() {}").is_err());
        Ok(())
    }

    #[test]
    fn resolving_a_warning_requires_the_predicted_effect_and_preserved_controls() -> Result<()> {
        let selected = example(true);
        let key = format!("{} {}", selected.file, selected.lint);
        let scan = Scan {
            edits: vec![selected],
            warnings: BTreeMap::from([(key, 1)]),
        };
        let survey = Survey {
            scan: &scan,
            chosen: 0,
        };
        let baseline =
            json!({"profile":{"counters":[{"some":5,"fallback":9}],"controls":["a","b"]}});
        let observed = json!({"counters":[{"some":5,"fallback":4}],"controls":["a","b"]});
        let fixed = Scan::default();
        survey.verify(&fixed, &baseline, &observed)?;
        assert!(
            survey
                .verify(&fixed, &baseline, &baseline["profile"])
                .is_err()
        );
        assert!(survey.verify(survey.scan, &baseline, &observed).is_err());
        let mut regressed = observed;
        regressed["controls"][0] = json!("different");
        assert!(survey.verify(&fixed, &baseline, &regressed).is_err());
        Ok(())
    }
}
