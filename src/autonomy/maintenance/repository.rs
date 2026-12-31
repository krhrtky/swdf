use super::{RustProfile, cargo_output, profile, repair};
use crate::autonomy::intake;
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
    } else if span["suggestion_applicability"] != "MachineApplicable"
        || matches!(
            lint,
            "clippy::redundant_pub_crate" | "clippy::wildcard_imports" | "clippy::enum_glob_use"
        )
    {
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

pub(super) struct Survey {
    scan: Scan,
    chosen: usize,
}

fn rank(scan: &Scan, measured: &Value) -> Result<Vec<(usize, u64)>> {
    let mut counters = measured["counters"].as_array().context("COUNTERS")?.iter();
    let mut candidates = Vec::new();
    for (index, edit) in scan.edits.iter().enumerate() {
        let saved = if edit.lookup {
            let c = counters.next().context("COUNTERS")?;
            let count = c["some"].as_u64().context("COUNTERS")?;
            if count == 0 {
                continue;
            }
            count
        } else {
            0
        };
        let id = format!("{}:{:020}:{}", edit.file, edit.start, edit.lint);
        candidates.push(json!({"id":id,"priority":1,"impact":saved,"firstSeen":0,
            "index":index,"reason":"PROPOSE"}));
    }
    ensure!(counters.next().is_none(), "COUNTERS");
    let selected = intake::winner(&candidates).cloned();
    candidates.sort_by(|a, b| intake::rank(a).cmp(&intake::rank(b)));
    ensure!(selected.as_ref() == candidates.first(), "SELECTION");
    candidates
        .iter()
        .map(|row| {
            Ok((
                usize::try_from(row["index"].as_u64().context("INDEX")?)?,
                row["impact"].as_u64().context("IMPACT")?,
            ))
        })
        .collect()
}

impl Survey {
    pub(super) fn discover(dir: &Path, config: &RustProfile) -> Result<(Option<Self>, Value)> {
        config.check_files(dir)?;
        let scan = scan(dir, config)?;
        let sites: Vec<_> = scan
            .edits
            .iter()
            .filter(|e| e.lookup)
            .map(|e| (e.file.as_str(), e.old.as_str()))
            .collect();
        let measured = profile::measure(dir, config, &sites)?;
        let ranked = rank(&scan, &measured)?;
        let rows: Vec<_> = ranked
            .iter()
            .map(|&(index, saved)| json!({"issue":scan.edits[index].name(),"avoidable":saved}))
            .collect();
        let before = json!({"warnings":scan.warnings,"profile":measured,"ranking":rows,
            "sites":scan.edits.iter().filter(|e|e.lookup).map(Edit::name).collect::<Vec<_>>()});
        Ok((
            ranked.first().map(|&(chosen, _)| Self { scan, chosen }),
            before,
        ))
    }

    fn selected(&self) -> &Edit {
        &self.scan.edits[self.chosen]
    }

    pub(super) fn file(&self) -> &str {
        &self.selected().file
    }

    pub(super) fn name(&self) -> String {
        self.selected().name()
    }

    pub(super) fn title(&self) -> String {
        let edit = self.selected();
        if edit.lookup {
            format!("{} で値が指定済みのときに既定値の参照を省く", edit.file)
        } else {
            format!("{} の {} の指摘を解消する", edit.file, edit.lint)
        }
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

    pub(super) fn measure(
        &self,
        dir: &Path,
        config: &RustProfile,
        before: &Value,
    ) -> Result<Value> {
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
        self.verify(&actual, before, &measured)?;
        let mut remaining = measured.clone();
        if self.selected().lookup {
            remaining["counters"]
                .as_array_mut()
                .context("COUNTERS")?
                .remove(self.lookup_index());
        }
        let next = rank(&actual, &remaining)?
            .first()
            .map(|&(index, _)| actual.edits[index].name());
        Ok(
            json!({"warnings":actual.warnings,"profile":measured,"sites":before["sites"],"next":next}),
        )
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
        let config = RustProfile::parse(include_bytes!("../../../examples/rust/swdf.json"))?;
        let file = "src/demo.rs";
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
            "src/autonomy/maintenance.rs",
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
            lint: "clippy::example".into(),
            line: 1,
            start: 0,
            old: "fn".into(),
            replacement: "const fn".into(),
            lookup,
        }
    }

    #[test]
    fn measured_savings_outrank_static_fixes_and_unused_sites_are_ineligible() -> Result<()> {
        let scan = Scan {
            edits: vec![example(false), example(true), example(true), example(true)],
            ..Scan::default()
        };
        let profile = json!({"counters":[{"some":2},{"some":0},{"some":7}]});
        assert_eq!(rank(&scan, &profile)?, [(3, 7), (1, 2), (0, 0)]);
        assert!(rank(&scan, &json!({"counters":[]})).is_err());
        let survey = Survey { scan, chosen: 0 };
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
        let survey = Survey { scan, chosen: 0 };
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
        assert!(survey.verify(&survey.scan, &baseline, &observed).is_err());
        let mut regressed = observed;
        regressed["controls"][0] = json!("different");
        assert!(survey.verify(&fixed, &baseline, &regressed).is_err());
        Ok(())
    }
}
