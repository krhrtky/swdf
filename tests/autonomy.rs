use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env, fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

fn example() -> Result<Value> {
    Ok(serde_json::from_str(include_str!(
        "../spec/autonomy.example.json"
    ))?)
}

fn success(out: Output) -> Result<String> {
    ensure!(out.status.success(), "{out:?}");
    Ok(String::from_utf8(out.stdout)?)
}

struct Lab {
    root: TempDir,
    dir: PathBuf,
}

impl Lab {
    fn init(config: Option<&Value>) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("state");
        let lab = Self { root, dir };
        let mut cmd = lab.command("auto-init");
        if let Some(value) = config {
            let path = lab.root.path().join("config.json");
            fs::write(&path, serde_json::to_vec(value)?)?;
            cmd.arg(path);
        }
        success(cmd.output()?)?;
        Ok(lab)
    }

    fn command(&self, action: &str) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_swdf"));
        cmd.arg(action).arg(&self.dir);
        cmd
    }

    fn run(&self, count: usize) -> Result<()> {
        success(self.command("auto").arg(count.to_string()).output()?)?;
        Ok(())
    }

    fn status(&self) -> Result<Value> {
        Ok(serde_json::from_str(&success(
            self.command("auto-status").output()?,
        )?)?)
    }

    fn monitor(&self) -> Result<Value> {
        Ok(serde_json::from_slice(&fs::read(
            self.dir.join("monitor.json"),
        )?)?)
    }

    fn publish(&self, feed: &Value) -> Result<()> {
        Ok(fs::write(
            self.dir.join("monitor.json"),
            serde_json::to_vec(feed)?,
        )?)
    }

    fn git_raw(&self, args: &[&str]) -> Result<String> {
        let out = Command::new("git")
            .env_clear()
            .env("PATH", env::var_os("PATH").context("PATH")?)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(self.dir.join("product.git"))
            .args(args)
            .output()?;
        success(out)
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        Ok(self.git_raw(args)?.trim_end().to_owned())
    }

    fn check_history(&self, status: &Value, expected: &[(&str, &str)]) -> Result<()> {
        let orders = status["orders"].as_array().context("orders")?;
        assert_eq!(orders.len(), expected.len(), "{status}");
        assert_eq!(status["reserved"], expected.len() * 15);
        assert_eq!(status["spent"], expected.len() * 5);
        let history = self.git(&["rev-list", "--reverse", "--first-parent", "refs/heads/main"])?;
        let commits: Vec<_> = history.lines().collect();
        assert_eq!(commits.len(), expected.len() + 1);
        let mut keys = BTreeSet::new();
        for (i, (id, file)) in expected.iter().enumerate() {
            let order = &orders[i];
            let job = &order["job"];
            assert_eq!(order["id"], *id);
            assert_eq!(order["active"], false);
            let key = order["key"].as_str().context("key")?;
            assert_eq!(
                key,
                format!("101/{}", job["workId"].as_str().context("workId")?)
            );
            assert!(keys.insert(key));
            assert_eq!(job["phase"], "MERGED");
            assert_eq!(job["outcome"], "OBSERVED");
            assert_eq!(
                job["mockSends"],
                json!(["createRef", "createPR", "publishStatus", "merge"])
            );
            assert_eq!(job["trials"].as_array().context("trials")?.len(), 1);
            let base = commits[i];
            let merged = commits[i + 1];
            let candidate = &job["trials"][0]["candidate"];
            let head = candidate["head"].as_str().context("head")?;
            let tree = candidate["tree"].as_str().context("tree")?;
            assert_eq!(job["base"], base);
            assert_eq!(
                job["merge"],
                json!({"head":merged,"parents":[base,head],"tree":tree})
            );
            assert_eq!(
                self.git(&["show", "-s", "--format=%T %P", head])?,
                format!("{tree} {base}")
            );
            assert_eq!(
                self.git(&["show", "-s", "--format=%T %P", merged])?,
                format!("{tree} {base} {head}")
            );
            assert_eq!(self.git(&["diff", "--name-only", base, head])?, *file);
        }
        Ok(())
    }

    fn exercise_merged_apis(&self, with_first: bool) -> Result<()> {
        let merged = self.git(&["rev-parse", "refs/heads/main"])?;
        let mut script = String::from("import assert from 'node:assert/strict';\n");
        for (file, method, expected) in [
            ("pager", "canNext", "p < n"),
            ("search", "isLastResultPage", "p === n"),
            ("start", "isFirstPage", "p === 1"),
        ] {
            if file == "start" && !with_first {
                continue;
            }
            let name = format!("{file}.ts");
            let source = self.git_raw(&["show", &format!("{merged}:src/{name}")])?;
            fs::write(self.root.path().join(&name), source)?;
            script.push_str(&format!(
                "import {{ {method} }} from './{name}';\n\
                 for(let n=1;n<=21;++n) for(let p=1;p<=n;++p) \
                 assert.equal({method}(p,n), {expected}, '{method} '+p+'/'+n);\n"
            ));
        }
        success(
            Command::new("node")
                .env_clear()
                .env("PATH", env::var_os("PATH").context("PATH")?)
                .current_dir(self.root.path())
                .args(["--no-warnings", "--input-type=module", "--eval", &script])
                .output()?,
        )?;
        Ok(())
    }
}

const LIST: (&str, &str) = ("list", "src/pager.ts");
const SEARCH: (&str, &str) = ("search", "src/search.ts");

#[test]
fn a39_two_orders_preserve_both_apis_across_restart() -> Result<()> {
    let lab = Lab::init(None)?;
    lab.run(3)?;
    let done = lab.status()?;
    assert_eq!(done["decision"], "IDLE", "{done}");
    lab.check_history(&done, &[LIST, SEARCH])?;
    lab.exercise_merged_apis(false)?;
    let refs = lab.git(&["show-ref"])?;
    success(lab.command("auto-init").output()?)?;
    lab.run(1)?;
    let again = lab.status()?;
    for field in ["decision", "orders", "spent", "reserved"] {
        assert_eq!(again[field], done[field], "{field}");
    }
    assert_eq!(lab.git(&["show-ref"])?, refs);
    Ok(())
}

#[test]
fn a44_configured_goal_precedes_impact_and_first_page_is_supported() -> Result<()> {
    let mut config = example()?;
    config["profiles"][0]["rule"]["priority"] = json!(2);
    config["profiles"][1]["rule"]["goal"] = json!("search-navigation");
    let mut start = config["profiles"][0].clone();
    start["rule"]["id"] = json!("start");
    start["rule"]["hypothesis"] = json!("先頭の判別で前ページへの無効遷移を防ぐ");
    start["rule"]["refute"] = json!("先頭を誤判定する");
    start["api"] = json!({"file":"src/start.ts","method":"isFirstPage","behavior":"first"});
    start["initial"]["failures"] = json!(25);
    config["profiles"].as_array_mut().unwrap().push(start);
    let lab = Lab::init(Some(&config))?;
    lab.run(3)?;
    lab.check_history(&lab.status()?, &[SEARCH, ("start", "src/start.ts"), LIST])?;
    lab.exercise_merged_apis(true)
}

#[test]
fn missing_or_conflicting_monitor_records_never_advance_main() -> Result<()> {
    for missing in [true, false] {
        let lab = Lab::init(None)?;
        let before = lab.git(&["show-ref"])?;
        let mut feed = lab.monitor()?;
        let rows = feed["records"].as_array_mut().context("records")?;
        if missing {
            rows.pop();
        } else {
            let mut conflict = rows[0].clone();
            conflict["failures"] = json!(1);
            rows.push(conflict);
        }
        lab.publish(&feed)?;
        let out = lab.command("auto").arg("1").output()?;
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let status = lab.command("auto-status").output()?;
        let state: Value = serde_json::from_slice(&status.stdout)?;
        let reason = if missing {
            "INCOMPLETE_SOURCE"
        } else {
            "CONTENT_CONFLICT"
        };
        assert!(
            state["reason"]
                .as_str()
                .context("held reason")?
                .starts_with(reason),
            "{state}"
        );
        lab.check_history(&state, &[])?;
        assert_eq!(lab.git(&["show-ref"])?, before);
    }
    Ok(())
}

#[test]
fn duplicate_records_do_not_inflate_impact_and_a_new_revision_changes_selection() -> Result<()> {
    let mut config = example()?;
    config["profiles"][1]["rule"]["min_samples"] = json!(200);
    let lab = Lab::init(Some(&config))?;
    let mut feed = lab.monitor()?;
    let repeated = feed["records"][1].clone();
    assert_eq!(repeated["rule"], "search");
    feed["records"]
        .as_array_mut()
        .unwrap()
        .extend([repeated.clone(), repeated]);
    lab.publish(&feed)?;
    lab.run(2)?;
    let done = lab.status()?;
    assert_eq!(done["decision"], "IDLE");
    assert_eq!(done["last"]["duplicates"], 2);
    let search = done["candidates"]
        .as_array()
        .context("candidates")?
        .iter()
        .find(|r| r["id"] == "search")
        .context("search")?;
    assert_eq!(search["impact"], 5);
    lab.check_history(&done, &[LIST])?;

    feed["records"].as_array_mut().unwrap().truncate(2);
    feed["expected"][1]["revision"] = json!(2);
    feed["records"][1]["revision"] = json!(2);
    feed["records"][1]["samples"] = json!(200);
    let next = feed["at"].as_u64().context("at")? + 1;
    feed["at"] = json!(next);
    lab.publish(&feed)?;
    lab.run(1)?;
    let updated = lab.status()?;
    lab.check_history(&updated, &[LIST, SEARCH])?;
    assert_eq!(updated["orders"][0], done["orders"][0]);
    assert_eq!(updated["orders"][1]["version"], 2);
    assert_eq!(updated["orders"][1]["impact"], 5);
    Ok(())
}

#[test]
fn competing_hosts_reserve_and_merge_one_eligible_order_once() -> Result<()> {
    let mut config = example()?;
    config["profiles"][1]["initial"]["failures"] = json!(0);
    let lab = Lab::init(Some(&config))?;
    let start = || {
        lab.command("auto")
            .arg("1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    };
    let first = start()?;
    let second = start()?;
    let a = first.wait_with_output()?;
    let b = second.wait_with_output()?;
    success(a)?;
    success(b)?;
    lab.check_history(&lab.status()?, &[LIST])
}
