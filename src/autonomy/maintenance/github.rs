use super::gh;
use crate::github::{id, oid, text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

const API: &str = "repos/krhrtky/swdf";
const REPO: u64 = 1_518_104_533;
const WORKFLOW: u64 = 474_362_743;
const JOB: &str = "Specification and mutation tests";
const PREFIX: &str = "swdf/self-";

fn get(path: &str) -> Result<Value> {
    gh(&[&format!("{API}/{path}")])
}

fn list<'a>(response: &'a Value, field: &str) -> Result<&'a [Value]> {
    let rows = response[field].as_array().context("GITHUB_LIST")?;
    ensure!(response["total_count"] == rows.len(), "GITHUB_INCOMPLETE");
    Ok(rows)
}

fn main_at(sha: &str) -> Result<()> {
    let main = get("branches/main")?;
    ensure!(
        main["name"] == "main" && main["commit"]["sha"] == sha,
        "MAIN_MOVED"
    );
    Ok(())
}

pub(super) fn preflight(base: &str) -> Result<()> {
    let repo = gh(&[API])?;
    ensure!(
        repo["id"] == REPO
            && repo["full_name"] == "krhrtky/swdf"
            && repo["default_branch"] == "main"
            && repo["fork"] == false
            && repo["archived"] == false
            && repo["disabled"] == false
            && repo["allow_merge_commit"] == true
            && repo["permissions"]["push"] == true,
        "SELF_REPOSITORY"
    );
    main_at(base)?;
    let pulls = get("pulls?state=open&per_page=100")?;
    let rows = pulls.as_array().context("GITHUB_LIST")?;
    ensure!(rows.len() < 100, "GITHUB_INCOMPLETE");
    for pull in rows {
        ensure!(
            !text(&pull["head"]["ref"])?.starts_with(PREFIX),
            "SELF_PR_OPEN"
        );
    }
    Ok(())
}

fn target(pull: &Value, branch: &str, head: &str) -> Result<()> {
    ensure!(
        branch.starts_with(PREFIX)
            && pull["state"] == "open"
            && pull["draft"] == false
            && pull["base"]["repo"]["id"] == REPO
            && pull["base"]["ref"] == "main"
            && pull["head"]["repo"]["id"] == REPO
            && pull["head"]["ref"] == branch
            && pull["head"]["sha"] == head,
        "SELF_PR_TARGET"
    );
    Ok(())
}

pub(super) fn open(branch: &str, head: &str, title: &str, body: &str) -> Result<u64> {
    ensure!(branch.starts_with(PREFIX), "SELF_BRANCH");
    let pull = gh(&[
        "-X",
        "POST",
        &format!("{API}/pulls"),
        "-f",
        "base=main",
        "-f",
        &format!("head={branch}"),
        "-f",
        &format!("title={title}"),
        "-f",
        &format!("body={body}"),
    ])?;
    target(&pull, branch, head)?;
    id(&pull["number"])
}

fn passed(run: &Value, head: &str) -> Result<bool> {
    ensure!(run["head_sha"] == head, "CI_TARGET");
    match text(&run["status"])? {
        "completed" => {
            ensure!(run["conclusion"] == "success", "CI_FAILED");
            Ok(true)
        }
        "queued" | "requested" | "pending" | "waiting" | "in_progress"
            if run.get("conclusion").is_some_and(Value::is_null) =>
        {
            Ok(false)
        }
        _ => bail!("CI_UNKNOWN"),
    }
}

fn workflow(run: &Value, pull: &Value) -> Result<bool> {
    let refs = run["pull_requests"].as_array().context("CI_PR")?;
    ensure!(
        run["workflow_id"] == WORKFLOW
            && run["path"] == ".github/workflows/verify-spec.yml"
            && run["event"] == "pull_request"
            && run["repository"]["id"] == REPO
            && run["head_repository"]["id"] == REPO
            && run["head_branch"] == pull["head"]["ref"]
            && text(&run["created_at"])? >= text(&pull["created_at"])?
            && (refs.is_empty()
                || refs.iter().any(|r| r["number"] == pull["number"]
                    && r["head"]["sha"] == pull["head"]["sha"]
                    && r["base"]["sha"] == pull["base"]["sha"])),
        "CI_PR"
    );
    passed(run, oid(&pull["head"]["sha"])?)
}

fn checks(sha: &str, required: Option<(u64, u64)>) -> Result<bool> {
    let checks = get(&format!("commits/{sha}/check-runs?per_page=100"))?;
    let statuses = get(&format!("commits/{sha}/status?per_page=100"))?;
    ensure!(statuses["sha"] == sha, "STATUS_TARGET");
    let mut done = true;
    let runs = list(&checks, "check_runs")?;
    for check in runs {
        done &= passed(check, sha)?;
    }
    if let Some((suite, job)) = required {
        ensure!(
            runs.iter().any(|c| c["id"] == job
                && c["name"] == JOB
                && c["check_suite"]["id"] == suite
                && c["app"]["slug"] == "github-actions"),
            "CI_CHECK"
        );
    }
    for status in list(&statuses, "statuses")? {
        match text(&status["state"])? {
            "success" => (),
            "pending" => done = false,
            _ => bail!("STATUS_FAILED"),
        }
    }
    Ok(done)
}

pub(super) fn ready(
    pr: u64,
    branch: &str,
    base: &str,
    head: &str,
) -> Result<Option<(String, u64, u64)>> {
    let pull = get(&format!("pulls/{pr}"))?;
    target(&pull, branch, head)?;
    ensure!(
        pull["number"] == pr && pull["base"]["sha"] == base && pull["merged"] == false,
        "SELF_PR_TARGET"
    );
    if pull["mergeable"].is_null() || pull["mergeable_state"] == "unknown" {
        return Ok(None);
    }
    ensure!(pull["mergeable"] == true, "MERGE_CONFLICT");
    let preview = oid(&pull["merge_commit_sha"])?;
    let runs = get(&format!(
        "actions/workflows/{WORKFLOW}/runs?event=pull_request&head_sha={head}&per_page=100"
    ))?;
    let Some(run) = list(&runs, "workflow_runs")?
        .iter()
        .filter(|r| r["head_branch"] == branch)
        .max_by_key(|r| r["run_number"].as_u64())
    else {
        return Ok(None);
    };
    if !workflow(run, &pull)? {
        return Ok(None);
    }
    let run_id = id(&run["id"])?;
    let jobs = get(&format!(
        "actions/runs/{run_id}/jobs?filter=latest&per_page=100"
    ))?;
    let mut matches = list(&jobs, "jobs")?.iter().filter(|job| job["name"] == JOB);
    let job = matches.next().context("CI_JOB_MISSING")?;
    ensure!(
        matches.next().is_none()
            && job["run_id"] == run_id
            && id(&job["run_attempt"])? == id(&run["run_attempt"])?,
        "CI_JOB"
    );
    if !passed(job, head)? {
        return Ok(None);
    }
    let suite = id(&run["check_suite_id"])?;
    let job_id = id(&job["id"])?;
    if !checks(head, Some((suite, job_id)))? || !checks(preview, None)? {
        return Ok(None);
    }
    if pull["mergeable_state"] == "unstable" {
        return Ok(None);
    }
    let reviews = get(&format!("pulls/{pr}/reviews?per_page=100"))?;
    let rows = reviews.as_array().context("REVIEWS")?;
    ensure!(
        rows.len() < 100
            && rows.iter().all(|r| matches!(
                r["state"].as_str(),
                Some("APPROVED" | "COMMENTED" | "DISMISSED")
            )),
        "REVIEW_REQUIRED"
    );
    ensure!(
        ["requested_reviewers", "requested_teams"]
            .iter()
            .all(|key| pull[*key].as_array().is_some_and(Vec::is_empty))
            && pull["mergeable_state"] == "clean",
        "MERGE_BLOCKED"
    );
    main_at(base)?;
    Ok(Some((preview.to_owned(), run_id, job_id)))
}

pub(super) fn merge(pr: u64, head: &str) -> Result<String> {
    let result = gh(&[
        "-X",
        "PUT",
        &format!("{API}/pulls/{pr}/merge"),
        "-f",
        "merge_method=merge",
        "-f",
        &format!("sha={head}"),
    ])?;
    ensure!(result["merged"] == true, "MERGE_FAILED");
    Ok(oid(&result["sha"])?.to_owned())
}

pub(super) fn confirmed(pr: u64, base: &str, head: &str, merge: &str) -> Result<bool> {
    let pull = get(&format!("pulls/{pr}"))?;
    ensure!(
        pull["number"] == pr
            && pull["head"]["sha"] == head
            && pull["head"]["repo"]["id"] == REPO
            && pull["base"]["repo"]["id"] == REPO
            && pull["base"]["ref"] == "main",
        "MERGE_UNCONFIRMED"
    );
    if pull["state"] == "open" && pull["merged"] == false {
        return Ok(false);
    }
    ensure!(
        pull["state"] == "closed" && pull["merged"] == true && pull["merge_commit_sha"] == merge,
        "MERGE_UNCONFIRMED"
    );
    let tip = get("branches/main")?;
    let sha = oid(&tip["commit"]["sha"])?;
    ensure!(sha == merge || sha == base, "MAIN_MOVED");
    Ok(sha == merge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_pr_workflow_for_the_expected_head_can_pass() -> Result<()> {
        let head = "a".repeat(40);
        let pull = json!({"number":3,"created_at":"2026-12-31T01:00:00Z",
            "head":{"ref":"swdf/self-test","sha":head},"base":{"sha":"base"}});
        let run = json!({"workflow_id":WORKFLOW,"path":".github/workflows/verify-spec.yml",
            "event":"pull_request","repository":{"id":REPO},"head_repository":{"id":REPO},
            "created_at":pull["created_at"],"head_branch":pull["head"]["ref"],"head_sha":head,
            "pull_requests":[pull],"status":"completed","conclusion":"success"});
        assert!(workflow(&run, &pull)?);
        for (field, value) in [
            ("event", json!("push")),
            ("head_sha", json!("b".repeat(40))),
            ("workflow_id", json!(1)),
            ("head_branch", json!("other")),
            ("pull_requests", json!([{"number":4}])),
            ("conclusion", json!("failure")),
        ] {
            let mut other = run.clone();
            other[field] = value;
            assert!(workflow(&other, &pull).is_err(), "{field}");
        }
        Ok(())
    }

    #[test]
    fn pending_checks_wait_and_only_success_counts_as_complete() -> Result<()> {
        let check = json!({"head_sha":"head","status":"in_progress","conclusion":null});
        assert!(!passed(&check, "head")?);
        for result in ["failure", "skipped", "neutral", "cancelled", "timed_out"] {
            let finished = json!({"head_sha":"head","status":"completed","conclusion":result});
            assert!(passed(&finished, "head").is_err(), "{result}");
        }
        assert!(list(&json!({"total_count":2,"check_runs":[check]}), "check_runs").is_err());
        Ok(())
    }
}
