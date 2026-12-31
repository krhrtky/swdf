use super::{Target, gh};
use crate::github::{id, oid, text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

fn worker_branch(name: &str) -> bool {
    name.starts_with("swdf/worker-") || name.starts_with("swdf/self-")
}

fn endpoint(target: &Target, path: &str) -> String {
    format!("repos/{}{path}", target.repo)
}

fn get(target: &Target, path: &str) -> Result<Value> {
    gh(&[&endpoint(target, path)])
}

fn list<'a>(response: &'a Value, field: &str) -> Result<&'a [Value]> {
    let rows = response[field].as_array().context("GITHUB_LIST")?;
    ensure!(response["total_count"] == rows.len(), "GITHUB_INCOMPLETE");
    Ok(rows)
}

fn tip(target: &Target) -> Result<String> {
    let branch = target.branch.replace('/', "%2F");
    let current = get(target, &format!("/branches/{branch}"))?;
    ensure!(current["name"] == target.branch, "BRANCH_TARGET");
    Ok(oid(&current["commit"]["sha"])?.to_owned())
}

pub(super) fn preflight(target: &Target, base: &str) -> Result<()> {
    let repo = get(target, "")?;
    ensure!(
        repo["id"] == target.id
            && repo["full_name"] == target.repo
            && repo["default_branch"] == target.branch
            && repo["fork"] == false
            && repo["archived"] == false
            && repo["disabled"] == false
            && repo["allow_merge_commit"] == true
            && repo["permissions"]["push"] == true,
        "WORKER_REPOSITORY"
    );
    ensure!(tip(target)? == base, "BASE_MOVED");
    let pulls = get(target, "/pulls?state=open&per_page=100")?;
    let rows = pulls.as_array().context("GITHUB_LIST")?;
    ensure!(rows.len() < 100, "GITHUB_INCOMPLETE");
    for pull in rows {
        ensure!(
            !worker_branch(text(&pull["head"]["ref"])?),
            "WORKER_PR_OPEN"
        );
    }
    Ok(())
}

fn check_pull(target: &Target, pull: &Value, branch: &str, head: &str) -> Result<()> {
    ensure!(
        worker_branch(branch)
            && pull["state"] == "open"
            && pull["draft"] == false
            && pull["base"]["repo"]["id"] == target.id
            && pull["base"]["ref"] == target.branch
            && pull["head"]["repo"]["id"] == target.id
            && pull["head"]["ref"] == branch
            && pull["head"]["sha"] == head,
        "WORKER_PR_TARGET"
    );
    Ok(())
}

pub(super) fn confirm_open(
    target: &Target,
    pr: u64,
    branch: &str,
    base: &str,
    head: &str,
) -> Result<()> {
    let pull = get(target, &format!("/pulls/{pr}"))?;
    check_pull(target, &pull, branch, head)?;
    ensure!(
        pull["number"] == pr && pull["base"]["sha"] == base && pull["merged"] == false,
        "WORKER_PR_TARGET"
    );
    Ok(())
}

pub(super) fn open(
    target: &Target,
    branch: &str,
    head: &str,
    title: &str,
    body: &str,
) -> Result<u64> {
    ensure!(worker_branch(branch), "WORKER_BRANCH");
    let pull = gh(&[
        "-X",
        "POST",
        &endpoint(target, "/pulls"),
        "-f",
        &format!("base={}", target.branch),
        "-f",
        &format!("head={branch}"),
        "-f",
        &format!("title={title}"),
        "-f",
        &format!("body={body}"),
    ])?;
    check_pull(target, &pull, branch, head)?;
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

fn associated(refs: &[Value], pull: &Value) -> Result<()> {
    ensure!(
        matches!(refs, [r] if r["number"] == pull["number"]
            && r["head"]["sha"] == pull["head"]["sha"]
            && r["base"]["sha"] == pull["base"]["sha"]),
        "CI_PR"
    );
    Ok(())
}

fn workflows<'a>(
    target: &Target,
    runs: &'a [Value],
    pull: &Value,
) -> Result<Option<[&'a Value; 2]>> {
    let latest = |event: &str| -> Result<Option<&'a Value>> {
        let Some(run) = runs
            .iter()
            .filter(|r| r["event"] == event && r["head_branch"] == pull["head"]["ref"])
            .max_by_key(|r| r["run_number"].as_u64())
        else {
            return Ok(None);
        };
        ensure!(
            run["workflow_id"] == target.workflow
                && run["path"] == target.path
                && run["repository"]["id"] == target.id
                && run["head_repository"]["id"] == target.id,
            "CI_WORKFLOW"
        );
        if event == "pull_request" {
            ensure!(
                text(&run["created_at"])? >= text(&pull["created_at"])?,
                "CI_PR"
            );
            let refs = run["pull_requests"].as_array().context("CI_PR")?;
            if !refs.is_empty() {
                associated(refs, pull)?;
            }
        }
        Ok(passed(run, oid(&pull["head"]["sha"])?)?.then_some(run))
    };
    let [Some(pr), Some(push)] = [latest("pull_request")?, latest("push")?] else {
        return Ok(None);
    };
    ensure!(
        pr["id"] != push["id"] && pr["check_suite_id"] != push["check_suite_id"],
        "CI_WORKFLOW"
    );
    Ok(Some([pr, push]))
}

fn job(target: &Target, run: &Value, head: &str) -> Result<Option<(u64, u64)>> {
    let run_id = id(&run["id"])?;
    let jobs = get(
        target,
        &format!("/actions/runs/{run_id}/jobs?filter=latest&per_page=100"),
    )?;
    let mut matches = list(&jobs, "jobs")?
        .iter()
        .filter(|job| job["name"] == target.job);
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
    Ok(Some((id(&run["check_suite_id"])?, id(&job["id"])?)))
}

fn checked_runs(
    target: &Target,
    runs: &[Value],
    sha: &str,
    required: &[(u64, u64)],
) -> Result<bool> {
    let mut done = true;
    for check in runs {
        done &= passed(check, sha)?;
    }
    for &(suite, job) in required {
        ensure!(
            runs.iter().any(|c| c["id"] == job
                && c["name"] == target.job
                && c["check_suite"]["id"] == suite
                && c["app"]["slug"] == "github-actions"),
            "CI_CHECK"
        );
    }
    Ok(done)
}

fn checks(target: &Target, sha: &str, required: &[(u64, u64)]) -> Result<bool> {
    let checks = get(target, &format!("/commits/{sha}/check-runs?per_page=100"))?;
    let statuses = get(target, &format!("/commits/{sha}/status?per_page=100"))?;
    ensure!(statuses["sha"] == sha, "STATUS_TARGET");
    let mut done = checked_runs(target, list(&checks, "check_runs")?, sha, required)?;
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
    target: &Target,
    pr: u64,
    branch: &str,
    base: &str,
    head: &str,
) -> Result<Option<(String, u64, u64)>> {
    let pull = get(target, &format!("/pulls/{pr}"))?;
    check_pull(target, &pull, branch, head)?;
    ensure!(
        pull["number"] == pr && pull["base"]["sha"] == base && pull["merged"] == false,
        "WORKER_PR_TARGET"
    );
    if pull["mergeable"].is_null() || pull["mergeable_state"] == "unknown" {
        return Ok(None);
    }
    ensure!(pull["mergeable"] == true, "MERGE_CONFLICT");
    let preview = oid(&pull["merge_commit_sha"])?;
    let runs = get(
        target,
        &format!(
            "/actions/workflows/{}/runs?head_sha={head}&per_page=100",
            target.workflow
        ),
    )?;
    let Some([run, push]) = workflows(target, list(&runs, "workflow_runs")?, &pull)? else {
        return Ok(None);
    };
    if run["pull_requests"].as_array().is_some_and(Vec::is_empty) {
        let refs = get(target, &format!("/commits/{head}/pulls?per_page=100"))?;
        associated(refs.as_array().context("CI_PR")?, &pull)?;
    }
    let [Some(pr_job), Some(push_job)] = [job(target, run, head)?, job(target, push, head)?] else {
        return Ok(None);
    };
    ensure!(pr_job.1 != push_job.1, "CI_JOB");
    if !checks(target, head, &[pr_job, push_job])? || !checks(target, preview, &[])? {
        return Ok(None);
    }
    if pull["mergeable_state"] == "unstable" {
        return Ok(None);
    }
    let reviews = get(target, &format!("/pulls/{pr}/reviews?per_page=100"))?;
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
    ensure!(tip(target)? == base, "BASE_MOVED");
    Ok(Some((preview.to_owned(), id(&run["id"])?, pr_job.1)))
}

pub(super) fn merge(target: &Target, pr: u64, head: &str) -> Result<String> {
    let result = gh(&[
        "-X",
        "PUT",
        &endpoint(target, &format!("/pulls/{pr}/merge")),
        "-f",
        "merge_method=merge",
        "-f",
        &format!("sha={head}"),
    ])?;
    ensure!(result["merged"] == true, "MERGE_FAILED");
    Ok(oid(&result["sha"])?.to_owned())
}

pub(super) fn confirmed(
    target: &Target,
    pr: u64,
    base: &str,
    head: &str,
    merge: &str,
) -> Result<bool> {
    let pull = get(target, &format!("/pulls/{pr}"))?;
    ensure!(
        pull["number"] == pr
            && pull["head"]["sha"] == head
            && pull["head"]["repo"]["id"] == target.id
            && pull["base"]["repo"]["id"] == target.id
            && pull["base"]["ref"] == target.branch,
        "MERGE_UNCONFIRMED"
    );
    if pull["state"] == "open" && pull["merged"] == false {
        return Ok(false);
    }
    ensure!(
        pull["state"] == "closed" && pull["merged"] == true && pull["merge_commit_sha"] == merge,
        "MERGE_UNCONFIRMED"
    );
    let sha = tip(target)?;
    ensure!(sha == merge || sha == base, "BASE_MOVED");
    Ok(sha == merge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn target() -> Target {
        Target {
            repo: "team/project".into(),
            id: 42,
            branch: "trunk".into(),
            workflow: 101,
            path: ".github/workflows/ci.yml".into(),
            job: "Rust tests".into(),
        }
    }

    #[test]
    fn both_latest_workflows_must_pass_for_the_same_branch_and_head() -> Result<()> {
        let target = target();
        let head = "a".repeat(40);
        let branch = "swdf/worker-test";
        let pull = json!({"number":3,"created_at":"2026-12-31T01:00:00Z","state":"open","draft":false,
            "head":{"repo":{"id":42},"ref":branch,"sha":head},
            "base":{"repo":{"id":42},"ref":"trunk","sha":"base"}});
        assert_eq!(endpoint(&target, "/pulls/3"), "repos/team/project/pulls/3");
        assert!(worker_branch("swdf/self-test"));
        check_pull(&target, &pull, branch, &head)?;
        for (field, value) in [("ref", json!("other")), ("repo", json!({"id":43}))] {
            let mut wrong = pull.clone();
            wrong["base"][field] = value;
            assert!(check_pull(&target, &wrong, branch, &head).is_err());
        }
        let run = json!({"id":2,"check_suite_id":22,"run_number":2,
            "workflow_id":101,"path":".github/workflows/ci.yml",
            "event":"pull_request","repository":{"id":42},"head_repository":{"id":42},
            "created_at":pull["created_at"],"head_branch":pull["head"]["ref"],"head_sha":head,
            "pull_requests":[pull],"status":"completed","conclusion":"success"});
        let mut push = run.clone();
        push["event"] = json!("push");
        push["id"] = json!(1);
        push["check_suite_id"] = json!(11);
        push["run_number"] = json!(1);
        push["created_at"] = json!("2026-12-31T00:59:59Z");
        push["pull_requests"] = json!([]);
        let runs = [push.clone(), run.clone()];
        assert_eq!(workflows(&target, &runs, &pull)?, Some([&run, &push]));
        for single in &runs {
            assert!(workflows(&target, std::slice::from_ref(single), &pull)?.is_none());
            let mut latest = single.clone();
            latest["run_number"] = json!(3);
            latest["status"] = json!("queued");
            latest["conclusion"] = Value::Null;
            let mut updated = vec![latest, run.clone(), push.clone()];
            assert!(workflows(&target, &updated, &pull)?.is_none());
            updated[0]["status"] = json!("completed");
            updated[0]["conclusion"] = json!("failure");
            assert!(workflows(&target, &updated, &pull).is_err());
        }
        for (field, value) in [
            ("head_sha", json!("b".repeat(40))),
            ("workflow_id", json!(1)),
            ("path", json!(".github/workflows/other.yml")),
            ("repository", json!({"id":43})),
            ("head_repository", json!({"id":43})),
            ("pull_requests", json!([{"number":4}])),
            ("created_at", push["created_at"].clone()),
        ] {
            let mut other = run.clone();
            other[field] = value;
            assert!(
                workflows(&target, &[other, push.clone()], &pull).is_err(),
                "{field}"
            );
        }
        push["head_branch"] = json!("other");
        assert!(workflows(&target, &[run, push], &pull)?.is_none());
        assert!(associated(&[], &pull).is_err());
        assert!(associated(&[pull.clone(), pull.clone()], &pull).is_err());
        Ok(())
    }

    #[test]
    fn pending_checks_wait_and_only_success_counts_as_complete() -> Result<()> {
        let target = target();
        let check = json!({"head_sha":"head","status":"in_progress","conclusion":null});
        assert!(!passed(&check, "head")?);
        for result in ["failure", "skipped", "neutral", "cancelled", "timed_out"] {
            let finished = json!({"head_sha":"head","status":"completed","conclusion":result});
            assert!(passed(&finished, "head").is_err(), "{result}");
        }
        let required = [(11, 111), (22, 222)];
        let mut runs = required.map(|(suite, job)| {
            json!({
                "head_sha":"head", "status":"completed","conclusion":"success",
                "check_suite":{"id":suite},"app":{"slug":"github-actions"},"name":"Rust tests","id":job
            })
        });
        assert!(checked_runs(&target, &runs, "head", &required)?);
        assert!(checked_runs(&target, &runs[1..], "head", &required).is_err());
        let mut other = runs.clone();
        other[1]["name"] = json!("Other tests");
        assert!(checked_runs(&target, &other, "head", &required).is_err());
        runs[0]["check_suite"]["id"] = json!(22);
        assert!(checked_runs(&target, &runs, "head", &required).is_err());
        assert!(list(&json!({"total_count":2,"check_runs":[check]}), "check_runs").is_err());
        Ok(())
    }
}
