use super::*;
use crate::discovery::{FetchedIssue, IssueSnapshot};
use rusqlite::Connection;
use tempfile::{TempDir, tempdir};

pub(super) fn repository_id(name: &str, _: u64) -> Result<String> {
    match name {
        "example/product" => Ok("R_PRODUCT".into()),
        "example/search" => Ok("R_SEARCH".into()),
        _ => bail!("unexpected repository {name}"),
    }
}

fn lab(updates: Value) -> Result<TempDir> {
    let mut settings = contract::parse(include_bytes!(
        "../../../domain/autonomy/autonomy.example.json"
    ))?;
    for (key, value) in updates.as_object().unwrap() {
        settings[key] = value.clone();
    }
    let root = tempdir()?;
    setup(
        root.path(),
        serde_json::from_value(settings)?,
        Clock::Fixed(START),
        Origin::Fixture(repository_id),
    )?;
    Ok(root)
}

fn step(dir: &TempDir, offset: u64) -> Result<Value> {
    tick(dir.path(), Clock::Fixed(START + offset))
}

fn simulate(dir: &TempDir, sim: Value) -> Result<()> {
    Ok(fs::write(
        dir.path().join("simulation.json"),
        serde_json::to_vec(&sim)?,
    )?)
}

fn first(state: &Value) -> &Value {
    &state["orders"][0]["job"]
}

fn test_host(dir: &TempDir, clock: Clock, read_issue: IssueReader) -> Result<Host<'_>> {
    let db = Store::open(dir.path())?;
    let sealed = db.sealed()?;
    let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
    let (slot, deadline) = db.start(clock.now(), &grant.settings)?;
    Ok(Host {
        dir: dir.path(),
        db,
        grant,
        authority: hash(&sealed),
        clock,
        origin: Origin::Fixture(repository_id),
        deadline,
        slot,
        read_issue,
        publisher: Publisher::github(),
    })
}

fn issue_config() -> Result<Value> {
    let mut config = contract::parse(include_bytes!(
        "../../../domain/autonomy/autonomy.example.json"
    ))?;
    config["repository"] = json!("example/product");
    config["profiles"][0]["issue"] = json!({"repository":"example/product","number":23});
    Ok(config)
}

fn issue_lab() -> Result<TempDir> {
    lab(json!({"repository":"example/product","profiles":[issue_config()?["profiles"][0]]}))
}

fn issue_round(dir: &TempDir, offset: u64, read: IssueReader) -> Result<Value> {
    cycle_with_reader(dir.path(), Clock::Fixed(START + offset), false, read)
}

const FREE_TEXT: &str = "一覧の最終ページで次へ進めてしまう問題を直してください。";
const INITIAL: &str = "2026-01-01T00:00:00Z";
const UPDATED: &str = "2026-01-02T00:00:00Z";

fn issue_body() -> &'static str {
    include_str!("../../../domain/autonomy/autonomy.md")
        .split_once("```markdown\n")
        .and_then(|(_, rest)| rest.split_once("\n```"))
        .expect("Issue example in domain/autonomy/autonomy.md")
        .0
}

fn issue_with_body(target: &IssueRef, body: &str, at: &str) -> Result<FetchedIssue> {
    assert_eq!(target.repository, "example/product");
    assert_eq!(target.number, 23);
    fetched_issue(target, body, at)
}

fn fetched_issue(target: &IssueRef, body: &str, at: &str) -> Result<FetchedIssue> {
    Ok(FetchedIssue {
        snapshot: IssueSnapshot {
            repository: target.repository.clone(),
            repository_id: repository_id(&target.repository, 0)?,
            number: target.number,
            node_id: if target.repository == "example/product" {
                format!("I_{}", target.number)
            } else {
                format!("I_SEARCH_{}", target.number)
            },
            updated_at: at.into(),
            state: "OPEN".into(),
            assignees: 0,
            body_digest: hash(&json!(body)),
            blocked_by: 0,
        },
        body: body.into(),
    })
}

#[test]
fn a102_stop_after_fetch_discards_even_an_empty_selection() -> Result<()> {
    use crate::quint::{Machine, issue_wait::State};
    let mut pending = State::initial().pop().unwrap();
    for id in [1, 2] {
        pending = pending
            .fetch(id.into(), "edit".into(), true.into())
            .pop()
            .unwrap();
    }
    let stopped = pending.stop().pop().unwrap();
    assert_eq!(pending.commit(0.into()).len(), 1);
    assert!(stopped.commit(0.into()).is_empty());

    let mut config = issue_config()?;
    config["profiles"][1]["issue"] = json!({"number":24});
    let dir = lab(config)?;
    let host = test_host(&dir, Clock::Fixed(START), |target, _| {
        fetched_issue(target, FREE_TEXT, INITIAL)
    })?;
    let (proof, duplicates) = host.evaluate(&Value::Null, START, None)?;
    assert_eq!(proof["decision"], "IDLE");
    assert_eq!(proof["issueWaits"].as_object().unwrap().len(), 2);
    host.db.stop(START, "REVOKED")?;
    let error = Store::record_scan(&host, &proof, duplicates, None, None).unwrap_err();
    assert_eq!(error.to_string(), "REVOKED");
    assert!(host.db.scan(None)?.is_null());
    assert_eq!(host.db.usage()?, (0, 0, 0));
    Ok(())
}

fn open_issue(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
    issue_with_body(target, issue_body(), INITIAL)
}

fn edited_issue(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
    issue_with_body(target, issue_body(), UPDATED)
}

fn closed_issue(target: &IssueRef, deadline: u64) -> Result<FetchedIssue> {
    let mut issue = edited_issue(target, deadline)?;
    issue.snapshot.state = "CLOSED".into();
    Ok(issue)
}

fn assigned_issue(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
    let mut issue = issue_with_body(target, issue_body(), "2026-01-03T00:00:00Z")?;
    issue.snapshot.assignees = 1;
    Ok(issue)
}

fn different_target_issue(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
    let body = issue_body().replace("src/pager.ts#canNext", "src/other.ts#canNext");
    issue_with_body(target, &body, UPDATED)
}

fn unavailable_issue(_: &IssueRef, _: u64) -> Result<FetchedIssue> {
    bail!("GITHUB_ISSUE_UNAVAILABLE")
}

#[test]
fn a82_github_issues_are_rechecked_before_any_reservation() -> Result<()> {
    let dir = issue_lab()?;
    let held = issue_round(&dir, 0, unavailable_issue)?;
    assert_eq!(held["decision"], "HELD");
    assert_eq!(held["reason"], "GITHUB_ISSUE_UNAVAILABLE");
    let closed = issue_round(&dir, 1, closed_issue)?;
    assert_eq!(closed["decision"], "IDLE");
    assert_eq!(closed["excluded"]["list"], "RESOLVED");
    assert_eq!(closed["next"], START + 61);
    let conflict = issue_round(&dir, 61, edited_issue)?;
    assert_eq!(conflict["decision"], "HELD");
    assert_eq!(conflict["reason"], "GITHUB_ISSUE_CONFLICT");
    assert_eq!(conflict["issues"], closed["issues"]);
    let assigned = issue_round(&dir, 62, assigned_issue)?;
    assert_eq!(assigned["decision"], "IDLE");
    assert_eq!(assigned["excluded"]["list"], "ALREADY_ASSIGNED");
    assert_eq!(assigned["next"], START + 122);
    let stale = issue_round(&dir, 122, edited_issue)?;
    assert_eq!(stale["decision"], "HELD");
    assert_eq!(stale["reason"], "GITHUB_ISSUE_CONFLICT");
    assert_eq!(stale["issues"], assigned["issues"]);
    assert_eq!(Store::open(dir.path())?.usage()?, (0, 0, 0));
    Ok(())
}

#[test]
fn a83_a87_only_an_unchanged_ready_github_issue_can_continue_after_ci() -> Result<()> {
    fn incomplete(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
        issue_with_body(target, FREE_TEXT, UPDATED)
    }
    fn edited_at_same_time(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
        let body = issue_body().replace("最終ページで", "一覧の最終ページで");
        assert_ne!(body, issue_body());
        issue_with_body(target, &body, INITIAL)
    }

    for (read, reason, readiness) in [
        (open_issue as IssueReader, None, None),
        (closed_issue, Some("ISSUE_CLOSED"), Some("BLOCKED")),
        (assigned_issue, Some("ISSUE_ASSIGNED"), Some("BLOCKED")),
        (edited_issue, Some("ISSUE_CHANGED"), Some("READY")),
        (unavailable_issue, Some("GITHUB_ISSUE_UNAVAILABLE"), None),
        (incomplete, Some("ISSUE_BLOCKED"), Some("BLOCKED")),
        (
            different_target_issue,
            Some("ISSUE_ESCALATED"),
            Some("ESCALATE"),
        ),
        (edited_at_same_time, Some("ISSUE_CHANGED"), Some("READY")),
    ] {
        let dir = issue_lab()?;
        simulate(&dir, json!({"ci_delay":5}))?;
        let waiting = issue_round(&dir, 0, open_issue)?;
        assert_eq!(waiting["decision"], "WAIT");
        assert_eq!(waiting["issueWaits"], json!({}));
        assert_eq!(
            first(&waiting)["mockSends"],
            json!(["createRef", "createPR"])
        );
        assert_eq!(
            status(dir.path())?["issues"]["list"],
            json!({
                "repository":"example/product","repositoryId":"R_PRODUCT","number":23,"nodeId":"I_23",
                "state":"OPEN","updatedAt":INITIAL,"assignees":0,
                "bodyDigest":hash(&json!(issue_body())),"blockedBy":0,
                "readiness":{"decision":"READY","reasons":[],"missing":[]}
            })
        );
        let next = issue_round(&dir, 5, read)?;
        let Some(reason) = reason else {
            assert_eq!(next["decision"], "OBSERVED");
            assert_eq!(
                first(&next)["mockSends"],
                json!(["createRef", "createPR", "publishStatus", "merge"])
            );
            continue;
        };
        for stopped in [next, issue_round(&dir, 6, open_issue)?] {
            assert_eq!(stopped["decision"], "SUSPENDED");
            assert_eq!(stopped["reason"], reason);
            assert_eq!(stopped["lastIssueCheck"]["reason"], reason);
            assert_eq!(stopped["lastIssueCheck"]["id"], "list");
            assert_eq!(stopped["lastIssueCheck"]["at"], START + 5);
            let issue = &stopped["lastIssueCheck"]["issue"];
            assert_eq!(issue["readiness"]["decision"], json!(readiness));
            assert!(!issue.to_string().contains(FREE_TEXT));
            assert_eq!(stopped["orders"], waiting["orders"]);
            assert_eq!(stopped["issues"], waiting["issues"]);
        }
    }
    Ok(())
}

#[test]
fn a83_a87_loss_of_issue_readiness_after_claim_prevents_the_first_send() -> Result<()> {
    use std::sync::Mutex;

    static CHANGE: Mutex<Option<(PathBuf, IssueReader)>> = Mutex::new(None);
    fn after_claim(target: &IssueRef, deadline: u64) -> Result<FetchedIssue> {
        let (root, changed) = CHANGE.lock().unwrap().clone().unwrap();
        if let Some(row) = Store::open(&root)?.active()? {
            let path = root.join("jobs").join(row.work).join("ledger.db");
            if path.exists()
                && Connection::open(path)?.query_row(
                    "SELECT EXISTS(SELECT 1 FROM audit WHERE event='CLAIM')",
                    [],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return changed(target, deadline);
            }
        }
        open_issue(target, deadline)
    }

    for (read, reason, state) in [
        (closed_issue as IssueReader, "ISSUE_CLOSED", "CLOSED"),
        (different_target_issue, "ISSUE_ESCALATED", "OPEN"),
    ] {
        let dir = issue_lab()?;
        *CHANGE.lock().unwrap() = Some((dir.path().into(), read));
        let stopped = issue_round(&dir, 0, after_claim)?;
        assert_eq!(stopped["decision"], "SUSPENDED");
        assert_eq!(stopped["reason"], reason);
        assert_eq!(stopped["lastIssueCheck"]["issue"]["state"], state);
        assert_eq!(stopped["spent"], 5);
        assert_eq!(first(&stopped)["mockSends"], json!([]));
        let restarted = issue_round(&dir, 1, open_issue)?;
        assert_eq!(restarted["reason"], reason);
        assert_eq!(first(&restarted)["mockSends"], json!([]));
    }
    Ok(())
}

#[test]
fn a84_github_token_is_not_needed_to_confirm_and_observe_an_issued_merge() -> Result<()> {
    let dir = issue_lab()?;
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let sent = issue_round(&dir, 0, open_issue)?;
    assert_eq!(sent["decision"], "RECONCILE");
    let confirmed = cycle_with_reader(dir.path(), Clock::Fixed(START + 1), true, |_, _| {
        bail!("GITHUB_TOKEN_REQUIRED")
    })?;
    assert_eq!(first(&confirmed)["outcome"], "OBSERVED");
    assert_eq!(first(&confirmed)["mockSends"], first(&sent)["mockSends"]);
    Ok(())
}

fn diagnosis(body: &str) -> Value {
    let api = serde_json::from_value(issue_config().unwrap()["profiles"][0]["api"].take()).unwrap();
    let target = IssueRef {
        repository: "example/product".into(),
        number: 23,
    };
    let current = CheckedIssue::assess(issue_with_body(&target, body, INITIAL).unwrap(), &api);
    json!(current)["readiness"].take()
}

#[test]
fn a85_missing_inputs_and_placeholders_prevent_execution() {
    assert_eq!(
        diagnosis(""),
        json!({
            "decision":"BLOCKED","reasons":["INCOMPLETE"],
            "missing":["acceptance","goal","reproduction","target"]
        })
    );
    for text in ["", "未定。", "**TODO**", "TBD\n---", "<!-- 目的を書く -->"] {
        let body = issue_body().replace("最終ページで「次へ」を押せないようにする。", text);
        let result = diagnosis(&body);
        assert_eq!(result["decision"], "BLOCKED", "{text}");
        assert_eq!(result["missing"], json!(["goal"]));
    }
    for (before, after, missing) in [
        ("- (1, 2) -> true", "", "trueExample"),
        (
            "- (2, 2) -> false",
            "- (1, 1) -> false",
            "reproductionExample",
        ),
    ] {
        let result = diagnosis(&issue_body().replace(before, after));
        assert_eq!(result["decision"], "BLOCKED");
        assert_eq!(result["missing"], json!([missing]));
    }
}

#[test]
fn a85_reproduction_and_all_examples_must_be_checkable() {
    let ready = format!(
        "{}\n## 依存関係\nなし\n## 必要な権限\nなし\n## 未決事項\nなし",
        issue_body()
    );
    assert_eq!(diagnosis(&ready.replace('\n', "\r\n"))["decision"], "READY");
    for (body, reason) in [
        (
            ready.replace("canNext(2, 2)", "canNext(1, 2)"),
            "NOT_REPRODUCIBLE",
        ),
        (
            ready.replace("canNext(2, 2)", "canNext(0, 2)"),
            "INVALID_REPRODUCTION",
        ),
        (format!("{ready}\n## その他\nなし"), "INVALID_FORMAT"),
        (ready.replace("## 対象", "  \t## 対象"), "INVALID_FORMAT"),
        (format!("```\n{ready}\n```"), "INVALID_FORMAT"),
        (
            format!("{}\n## 依存関係\n#123", issue_body()),
            "DECLARED_DEPENDENCY",
        ),
    ] {
        let result = diagnosis(&body);
        assert_eq!(result["decision"], "BLOCKED");
        assert_eq!(result["reasons"], json!([reason]));
    }
    for invalid in [
        "(2, 1) -> false",
        "(1, 22) -> true",
        "(1, 1) -> 0",
        "(1, 2) -> true && run()",
    ] {
        let result = diagnosis(&format!("{}\n- {invalid}", issue_body()));
        assert_eq!(result["decision"], "BLOCKED");
        assert_eq!(result["reasons"], json!(["INVALID_EXAMPLE"]));
    }
}

#[test]
fn a86_conflicts_and_unapproved_actions_require_a_human_decision() {
    for (suffix, reason) in [
        ("## 未決事項\n#123", "UNRESOLVED_DECISION"),
        (
            "## 必要な権限\n本番環境への書き込み",
            "ADDITIONAL_PERMISSION",
        ),
        ("## 対象\nsrc/pager.ts#canNext", "DUPLICATE_SECTION"),
        ("- (1, 1) -> true", "EXPECTATION_MISMATCH"),
    ] {
        let result = diagnosis(&format!("{}\n{suffix}", issue_body()));
        assert_eq!(
            result,
            json!({"decision":"ESCALATE","reasons":[reason],"missing":[]})
        );
    }
    for cases in [
        "- (2, 2) -> false\n- (2, 2) -> true",
        "- (2, 2) -> true\n- (2, 2) -> false",
    ] {
        let (spec, _) = issue_body().split_once("- (2, 2)").unwrap();
        assert_eq!(
            diagnosis(&format!("{spec}{cases}")),
            json!({
                "decision":"ESCALATE", "reasons":["CONFLICTING_EXAMPLES","EXPECTATION_MISMATCH"], "missing":[]
            })
        );
    }
}

#[test]
fn a85_an_incomplete_issue_waits_without_reservation_until_its_body_is_ready() -> Result<()> {
    let dir = issue_lab()?;
    assert_eq!(status(dir.path())?["issueStates"]["23"]["state"], "UNREAD");
    let blocked = issue_round(&dir, 0, |target, _| {
        issue_with_body(target, FREE_TEXT, INITIAL)
    })?;
    assert_eq!(blocked["issueStates"]["23"]["state"], "WAITING_FOR_UPDATE");
    assert_eq!(blocked["issueStates"]["23"]["nextCheckAt"], START + 60);
    assert_eq!(blocked["decision"], "IDLE");
    assert_eq!(blocked["excluded"]["list"], "DEFER");
    let issue = &blocked["issues"]["list"];
    assert_eq!(issue["bodyDigest"], hash(&json!(FREE_TEXT)));
    assert_eq!(issue["readiness"]["decision"], "BLOCKED");
    assert_eq!(issue["readiness"]["missing"].as_array().unwrap().len(), 4);
    assert_eq!(blocked["orders"], json!([]));
    assert_eq!(blocked["reserved"], 0);
    assert_eq!(blocked["spent"], 0);
    assert!(!blocked.to_string().contains(FREE_TEXT));
    let scan = Store::open(dir.path())?.scan(None)?;
    assert!(!scan.to_string().contains(FREE_TEXT));
    assert_eq!(scan["proposals"][0]["detail"]["reason"], "ISSUE_BLOCKED");

    assert_eq!(blocked["next"], START + 60);
    let conflict = issue_round(&dir, 60, open_issue)?;
    assert_eq!(conflict["reason"], "GITHUB_ISSUE_CONFLICT");
    assert_eq!(conflict["reserved"], 0);
    let ready = issue_round(&dir, 61, edited_issue)?;
    assert_eq!(ready["issues"]["list"]["readiness"]["decision"], "READY");
    assert_eq!(ready["decision"], "OBSERVED");
    assert_eq!(ready["count"], 1);
    Ok(())
}

#[test]
fn a86_resolving_a_dependency_allows_selection_without_an_issue_edit() -> Result<()> {
    let dir = issue_lab()?;
    let blocked = issue_round(&dir, 0, |target, deadline| {
        let mut issue = open_issue(target, deadline)?;
        issue.snapshot.blocked_by = 1;
        Ok(issue)
    })?;
    let before = &blocked["issues"]["list"];
    assert_eq!(
        blocked["issueStates"]["23"]["state"],
        "WAITING_FOR_DEPENDENCIES"
    );
    assert_eq!(before["blockedBy"], 1);
    assert_eq!(before["readiness"]["decision"], "BLOCKED");
    assert_eq!(blocked["excluded"]["list"], "DEFER");
    assert_eq!(blocked["reserved"], 0);
    assert_eq!(blocked["issueWaits"]["list"]["delaySeconds"], 60);
    let ready = issue_round(&dir, 60, open_issue)?;
    let after = &ready["issues"]["list"];
    assert_eq!(after["updatedAt"], before["updatedAt"]);
    assert_eq!(after["bodyDigest"], before["bodyDigest"]);
    assert_eq!(after["blockedBy"], 0);
    assert_eq!(after["readiness"]["decision"], "READY");
    assert_eq!(ready["issueWaits"], json!({}));
    assert_eq!(ready["issueReads"], json!(["list"]));
    assert_eq!(ready["decision"], "OBSERVED");
    Ok(())
}

#[test]
fn a86_an_issue_outside_the_delegated_file_leaves_other_work_eligible() -> Result<()> {
    let dir = lab(issue_config()?)?;
    let state = issue_round(&dir, 0, different_target_issue)?;
    assert_eq!(state["issues"]["list"]["readiness"]["decision"], "ESCALATE");
    assert_eq!(state["excluded"]["list"], "ESCALATE");
    let scan = Store::open(dir.path())?.scan(None)?;
    assert_eq!(scan["proposals"][0]["detail"]["reason"], "ISSUE_ESCALATED");
    assert_eq!(state["decision"], "OBSERVED");
    assert_eq!(state["count"], 1);
    assert_eq!(state["orders"][0]["id"], "search");
    Ok(())
}

mod publishing {
    use super::*;
    use crate::discovery::publication::Post;
    use std::cell::RefCell;

    thread_local! {
        static POSTS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
        static REVOKER: RefCell<Option<Store>> = const { RefCell::new(None) };
    }

    const PUBLISHER: Publisher = Publisher {
        find: |_, _, _| Ok(None),
        send: |post, _| {
            let (target, mut value) = match post {
                Post::Create {
                    target,
                    title,
                    body,
                } => (target, json!({"title":title,"body":body})),
                Post::Comment {
                    target,
                    number,
                    node_id,
                    body,
                } => (
                    target,
                    json!({"number":number,"nodeId":node_id,"body":body}),
                ),
            };
            value["repository"] = json!(target.name);
            value["repositoryId"] = json!(target.node_id);
            POSTS.with_borrow_mut(|posts| posts.push(value));
            Ok(23)
        },
    };

    fn write_config(mode: &str) -> Result<Value> {
        POSTS.with_borrow_mut(Vec::clear);
        let mut profile = issue_config()?["profiles"][0].take();
        profile["github_write"] = json!(mode);
        if mode == "create_and_comment" {
            profile.as_object_mut().unwrap().remove("issue");
            profile["report_repository"] = json!("example/product");
        }
        Ok(json!({"repository":"example/product","profiles":[profile]}))
    }

    fn write_lab(mode: &str) -> Result<TempDir> {
        lab(write_config(mode)?)
    }

    fn round(dir: &TempDir, offset: u64, read: IssueReader, publisher: Publisher) -> Result<Value> {
        cycle_with_publisher(
            dir.path(),
            Clock::Fixed(START + offset),
            false,
            read,
            publisher,
            Origin::Fixture(repository_id),
        )
    }

    fn blocked(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
        fetched_issue(target, FREE_TEXT, UPDATED)
    }

    fn assert_notification(action: &str) {
        POSTS.with_borrow(|posts| {
            assert_eq!(posts.len(), 1, "{posts:?}");
            assert_eq!(posts[0]["repository"], "example/product");
            assert_eq!(posts[0]["repositoryId"], "R_PRODUCT");
            assert_eq!(posts[0]["number"], 23);
            assert_eq!(posts[0]["nodeId"], "I_23");
            let message = posts[0]["body"].as_str().unwrap();
            for text in ["BLOCKED", "目的", "対象", "再現手順", "受入条件", action] {
                assert!(message.contains(text), "{message}");
            }
            assert!(!message.contains(FREE_TEXT));
        });
    }

    #[test]
    fn a88_a_comment_cannot_trigger_another_comment_on_the_same_blocker() -> Result<()> {
        let dir = write_lab("comment")?;
        let before = round(&dir, 0, blocked, PUBLISHER)?;
        assert_eq!(before["count"], 0);
        assert!(
            before["guidance"]["list"]
                .as_str()
                .unwrap()
                .contains("次の確認時刻")
        );
        assert_notification("次の確認時刻");
        let after = round(
            &dir,
            60,
            |target, _| fetched_issue(target, FREE_TEXT, "2026-01-03T00:00:00Z"),
            PUBLISHER,
        )?;
        assert_eq!(after["issues"]["list"]["updatedAt"], "2026-01-03T00:00:00Z");
        assert_eq!(after["issueWaits"]["list"]["delaySeconds"], 120);
        assert_eq!(after["reserved"], 0);
        assert_notification("次の確認時刻");
        Ok(())
    }

    #[test]
    fn a88_a92_comments_go_to_the_application_owning_the_issue() -> Result<()> {
        POSTS.with_borrow_mut(Vec::clear);
        let mut profile = issue_config()?["profiles"][0].take();
        profile["github_write"] = json!("comment");
        profile["report_repository"] = profile["issue"]["repository"].clone();
        let dir = lab(json!({"repository":"example/product","profiles":[profile]}))?;
        let report = round(&dir, 0, blocked, PUBLISHER)?;
        assert_eq!(report["github"][0]["repository"], "example/product");
        assert_notification("次の確認時刻");
        Ok(())
    }

    #[test]
    fn a88_an_unavailable_issue_and_a_failed_notification_are_distinct() -> Result<()> {
        let dir = write_lab("comment")?;
        let unavailable = round(&dir, 0, unavailable_issue, PUBLISHER)?;
        assert_eq!(unavailable["reason"], "GITHUB_ISSUE_UNAVAILABLE");
        assert_eq!(unavailable["guidance"], json!({}));
        let missing_token = Publisher {
            find: |_, _, _| bail!("GITHUB_WRITE_TOKEN_REQUIRED"),
            ..PUBLISHER
        };
        let held = round(&dir, 1, blocked, missing_token)?;
        assert_eq!(held["reason"], "GITHUB_PUBLICATION_HELD");
        assert_eq!(
            held["last"]["github"]["error"],
            "GITHUB_WRITE_TOKEN_REQUIRED"
        );
        assert!(
            held["guidance"]["list"]
                .as_str()
                .unwrap()
                .contains("受入条件")
        );
        assert_eq!(held["github"], json!([]));
        POSTS.with_borrow(|posts| assert!(posts.is_empty()));
        let retry = round(&dir, 61, blocked, PUBLISHER)?;
        assert_eq!(retry["github"][0]["status"], "CONFIRMED");
        assert_notification("次の確認時刻");
        Ok(())
    }

    #[test]
    fn a101_repository_changes_during_feedback_still_block_other_reservations() -> Result<()> {
        use std::cell::Cell;
        thread_local! {
            static CHECKS: Cell<u32> = const {Cell::new(0)};
        }
        let mut config = issue_config()?;
        config["profiles"][0]["github_write"] = json!("comment");
        let dir = lab(config)?;
        let result = cycle_with_publisher(
            dir.path(),
            Clock::Fixed(START),
            false,
            blocked,
            PUBLISHER,
            Origin::Fixture(|name, at| {
                CHECKS.with(|checks| {
                    let n = checks.get();
                    checks.set(n + 1);
                    if n == 1 {
                        bail!("GITHUB_BASE_CHANGED");
                    }
                    repository_id(name, at)
                })
            }),
        )?;
        assert_eq!(result["reason"], "GITHUB_BASE_CHANGED");
        assert_eq!(result["decision"], "SUSPENDED");
        assert_eq!(result["count"], 0);
        assert_eq!(result["reserved"], 0);
        assert_eq!(result["github"], json!([]));
        Ok(())
    }

    #[test]
    fn a101_failed_feedback_does_not_prevent_another_issue_from_running() -> Result<()> {
        POSTS.with_borrow_mut(Vec::clear);
        let mut config = issue_config()?;
        config["profiles"][0]["github_write"] = json!("comment");
        config["profiles"][1]["issue"] = json!({"number":24});
        let dir = lab(config)?;
        let missing_token = Publisher {
            find: |post, _, _| {
                assert!(matches!(post, Post::Comment { number: 23, .. }));
                POSTS.with_borrow_mut(|posts| posts.push(json!("comment lookup")));
                bail!("GITHUB_WRITE_TOKEN_REQUIRED")
            },
            send: |_, _| panic!("cannot publish without credentials"),
        };
        let done = round(
            &dir,
            0,
            |target, deadline| match target.number {
                23 => {
                    POSTS.with_borrow_mut(|posts| posts.push(json!("read list")));
                    blocked(target, deadline)
                }
                24 => ready_search_issue(target, deadline),
                _ => panic!("unexpected issue"),
            },
            missing_token,
        )?;
        POSTS.with_borrow(|posts| {
            assert_eq!(*posts, [json!("read list"), json!("comment lookup")]);
        });
        assert_eq!(done["excluded"]["list"], "DEFER");
        assert_eq!(done["decision"], "OBSERVED");
        assert_eq!(done["count"], 1);
        assert_eq!(done["orders"][0]["id"], "search");
        assert_eq!(done["reserved"], 15);
        assert_eq!(done["github"], json!([]));
        assert_eq!(
            done["last"]["github"]["error"],
            "GITHUB_WRITE_TOKEN_REQUIRED"
        );
        Ok(())
    }

    #[test]
    fn a107_resume_preserves_feedback_and_the_original_retry_deadline() -> Result<()> {
        for mode in ["held", "confirmed", "legacy", "recheck"] {
            let dir = write_lab("comment")?;
            let db = Store::open(dir.path())?;
            db.0.execute_batch(
                "CREATE TRIGGER interrupt_finish AFTER UPDATE OF next ON scope
                 BEGIN SELECT RAISE(ABORT, 'FINISH_INTERRUPTED'); END;",
            )?;
            let publisher = if mode == "confirmed" {
                PUBLISHER
            } else {
                Publisher {
                    find: |_, _, _| bail!("GITHUB_WRITE_TOKEN_REQUIRED"),
                    ..PUBLISHER
                }
            };
            let error = round(&dir, 0, blocked, publisher).unwrap_err();
            assert_eq!(error.to_string(), "FINISH_INTERRUPTED");
            db.0.execute_batch("DROP TRIGGER interrupt_finish")?;
            if mode == "legacy" {
                db.0.execute("UPDATE slots SET report=NULL", [])?;
            }
            drop(db);
            let origin = if mode == "recheck" {
                Origin::Fixture(|_, _| bail!("GITHUB_REPOSITORY_UNAVAILABLE"))
            } else {
                Origin::Fixture(repository_id)
            };
            let resumed = cycle_with_publisher(
                dir.path(),
                Clock::Fixed(START + 1),
                false,
                |_, _| panic!("duplicate read"),
                Publisher {
                    find: |_, _, _| panic!("duplicate lookup"),
                    send: |_, _| panic!("duplicate send"),
                },
                origin,
            )?;
            if mode == "recheck" {
                assert_eq!(
                    resumed["last"]["recheckError"],
                    "GITHUB_REPOSITORY_UNAVAILABLE"
                );
            }
            match mode {
                "confirmed" => {
                    assert_eq!(resumed["decision"], "IDLE");
                    assert_eq!(resumed["last"]["github"]["status"], "CONFIRMED");
                }
                "legacy" => assert_eq!(resumed["reason"], "SCAN_REASON_UNAVAILABLE"),
                _ => {
                    assert_eq!(resumed["decision"], "HELD");
                    assert_eq!(resumed["reason"], "GITHUB_PUBLICATION_HELD");
                    assert_eq!(
                        resumed["last"]["github"],
                        json!({"profile":"list","error":"GITHUB_WRITE_TOKEN_REQUIRED"})
                    );
                }
            }
            assert_eq!(resumed["next"], START + 60);
            assert_eq!(resumed["issueStates"]["23"]["nextCheckAt"], START + 60);
            assert_eq!(resumed["reserved"], 0);
            POSTS.with_borrow(|posts| assert_eq!(posts.len(), usize::from(mode == "confirmed")));
        }
        Ok(())
    }

    #[test]
    fn a107_resume_preserves_feedback_for_another_issue_without_reserving_twice() -> Result<()> {
        let mut config = issue_config()?;
        config["profiles"][0]["github_write"] = json!("comment");
        config["profiles"][1]["issue"] = json!({"number":24});
        let dir = lab(config)?;
        let db = Store::open(dir.path())?;
        db.0.execute_batch(
            "CREATE TRIGGER interrupt_finish BEFORE UPDATE OF finished ON slots
             BEGIN SELECT RAISE(ABORT, 'FINISH_INTERRUPTED'); END;",
        )?;
        let error = round(
            &dir,
            0,
            |target, at| match target.number {
                23 => blocked(target, at),
                _ => ready_search_issue(target, at),
            },
            Publisher {
                find: |_, _, _| bail!("GITHUB_WRITE_TOKEN_REQUIRED"),
                send: |_, _| panic!("missing credentials"),
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "FINISH_INTERRUPTED");
        db.0.execute_batch("DROP TRIGGER interrupt_finish")?;
        let resumed = round(
            &dir,
            1,
            ready_search_issue,
            Publisher {
                find: |_, _, _| panic!("duplicate lookup"),
                send: |_, _| panic!("duplicate send"),
            },
        )?;
        assert_eq!(resumed["decision"], "OBSERVED");
        assert_eq!(resumed["issueStates"]["24"]["state"], "COMPLETED");
        assert_eq!(resumed["issueStates"]["23"]["nextCheckAt"], START + 60);
        assert_eq!(resumed["next"], START + 60);
        assert_eq!(
            resumed["last"]["github"]["error"],
            "GITHUB_WRITE_TOKEN_REQUIRED"
        );
        assert_eq!(db.usage()?, (1, 15, 5));
        Ok(())
    }

    #[test]
    fn a88_recheck_skips_a_comment_when_the_issuer_already_fixed_the_body() -> Result<()> {
        let dir = write_lab("comment")?;
        let edit = Publisher {
            find: |_, _, _| {
                POSTS.with_borrow_mut(|posts| posts.push(json!("checked")));
                Ok(None)
            },
            ..PUBLISHER
        };
        let held = round(
            &dir,
            0,
            |target, _| {
                if POSTS.with_borrow(|posts| posts.is_empty()) {
                    fetched_issue(target, FREE_TEXT, INITIAL)
                } else {
                    fetched_issue(target, issue_body(), UPDATED)
                }
            },
            edit,
        )?;
        assert_eq!(held["last"]["github"]["error"], "GITHUB_POST_STALE");
        assert_eq!(held["github"], json!([]));
        POSTS.with_borrow(|posts| assert_eq!(*posts, [json!("checked")]));
        Ok(())
    }

    #[test]
    fn a89_no_issue_is_created_when_the_goal_is_met() -> Result<()> {
        let dir = write_lab("create_and_comment")?;
        let path = dir.path().join("monitor.json");
        let mut feed = read_json(&path)?;
        feed["records"][0]["failures"] = json!(0);
        fs::write(path, serde_json::to_vec(&feed)?)?;
        let idle = round(&dir, 0, unavailable_issue, PUBLISHER)?;
        assert_eq!(idle["decision"], "IDLE");
        assert_eq!(idle["count"], 0);
        POSTS.with_borrow(|posts| assert!(posts.is_empty()));
        Ok(())
    }

    #[test]
    fn a89_creation_checks_the_source_and_authority_under_the_write_lock() -> Result<()> {
        for (ttl, timeout, reason) in [
            (90, 90, "STALE_SOURCE"),
            (6, 90, "DELEGATION_EXPIRED"),
            (90, 6, "SLOT_EXPIRED"),
        ] {
            let mut config = write_config("create_and_comment")?;
            config["max_age_seconds"] = json!(6);
            config["ttl_seconds"] = json!(ttl);
            config["timeout_seconds"] = json!(timeout);
            let dir = lab(config)?;
            let mut host = test_host(&dir, Clock::Fixed(START), unavailable_issue)?;
            host.publisher = PUBLISHER;
            host.clock = freshness::clock_when_locked(&dir, 6)?;
            assert_eq!(host.choose().unwrap_err().to_string(), reason);
            assert_eq!(host.db.publications()?, json!([]));
            assert!(host.db.scan(None)?.is_null());
            assert_eq!(host.db.usage()?, (0, 0, 0));
            POSTS.with_borrow(|posts| assert!(posts.is_empty()));
        }
        Ok(())
    }

    #[test]
    fn a89_a90_changed_input_blocks_creation_but_allows_a_receipt_lookup() -> Result<()> {
        for pending in [false, true] {
            let dir = write_lab("create_and_comment")?;
            let mut host = test_host(&dir, Clock::Fixed(START), unavailable_issue)?;
            let (proof, _) = host.evaluate(&Value::Null, START, None)?;
            host.publisher = PUBLISHER;
            if pending {
                host.publisher.send = |post, deadline| {
                    (PUBLISHER.send)(post, deadline)?;
                    bail!("LOST_REPLY")
                };
                host.publish_before_selection(&proof)?;
                assert_eq!(host.db.publications()?[0]["status"], "UNKNOWN");
                host.publisher.find = |_, _, _| Ok(Some(23));
            }
            let path = dir.path().join("monitor.json");
            let mut feed = read_json(&path)?;
            feed["records"][0]["failures"] = json!(0);
            fs::write(path, serde_json::to_vec(&feed)?)?;
            let result = host.publish_before_selection(&proof);
            if pending {
                assert_eq!(result?.unwrap()["github"]["status"], "CONFIRMED");
                assert_eq!(host.db.publications()?[0]["remoteId"], 23);
            } else {
                assert_eq!(result.unwrap_err().to_string(), "SOURCE_CHANGED");
                assert_eq!(host.db.publications()?, json!([]));
            }
            POSTS.with_borrow(|posts| assert_eq!(posts.len(), usize::from(pending)));
        }
        Ok(())
    }

    #[test]
    fn a89_creation_waits_for_the_remote_issue_before_reserving_work() -> Result<()> {
        let dir = write_lab("create_and_comment")?;
        let created = round(&dir, 0, unavailable_issue, PUBLISHER)?;
        assert_eq!(created["orders"], json!([]));
        assert_eq!(created["reserved"], 0);
        POSTS.with_borrow(|posts| {
            assert_eq!(posts.len(), 1);
            assert!(!posts[0]["title"].as_str().unwrap().is_empty());
            let body = posts[0]["body"].as_str().unwrap();
            assert_eq!(diagnosis(body)["decision"], "READY", "{body}");
        });
        let next = round(&dir, 1, blocked, PUBLISHER)?;
        assert_eq!(next["issues"]["list"]["number"], 23);
        assert_eq!(next["issues"]["list"]["readiness"]["decision"], "BLOCKED");
        assert_eq!(next["orders"], json!([]));
        assert_eq!(next["reserved"], 0);
        POSTS.with_borrow(|posts| {
            assert_eq!(posts.len(), 2);
            assert_eq!(posts[1]["number"], 23);
        });
        Ok(())
    }

    #[test]
    fn a90_lost_create_reply_is_reconciled_without_a_second_post() -> Result<()> {
        let dir = write_lab("create_and_comment")?;
        let lost_reply = Publisher {
            send: |post, deadline| {
                (PUBLISHER.send)(post, deadline)?;
                bail!("LOST_REPLY")
            },
            ..PUBLISHER
        };
        round(&dir, 0, unavailable_issue, lost_reply)?;
        round(&dir, 1, unavailable_issue, PUBLISHER)?;
        POSTS.with_borrow(|posts| assert_eq!(posts.len(), 1));
        assert_eq!(status(dir.path())?["reserved"], 0);
        let recovered = Publisher {
            find: |post, marker, _| {
                let Post::Create { body, .. } = post else {
                    panic!("expected issue lookup");
                };
                assert!(!marker.is_empty() && body.contains(marker));
                POSTS.with_borrow(|posts| assert_eq!(posts[0]["body"], *body));
                Ok(Some(23))
            },
            ..PUBLISHER
        };
        let found = round(&dir, 2, open_issue, recovered)?;
        assert_eq!(found["count"], 0);
        let next = round(&dir, 3, open_issue, recovered)?;
        assert_eq!(next["issues"]["list"]["number"], 23);
        assert_eq!(next["count"], 1);
        POSTS.with_borrow(|posts| assert_eq!(posts.len(), 1));
        Ok(())
    }

    #[test]
    fn a91_lost_readiness_during_ci_notifies_once_and_stays_suspended() -> Result<()> {
        let dir = write_lab("comment")?;
        simulate(&dir, json!({"ci_delay":5}))?;
        let waiting = round(&dir, 0, open_issue, PUBLISHER)?;
        assert_eq!(waiting["decision"], "WAIT");
        assert_eq!(
            first(&waiting)["mockSends"],
            json!(["createRef", "createPR"])
        );
        POSTS.with_borrow(|posts| assert!(posts.is_empty()));
        for offset in [5, 6] {
            let stopped = round(&dir, offset, blocked, PUBLISHER)?;
            assert_eq!(stopped["decision"], "SUSPENDED");
            assert_eq!(stopped["reason"], "ISSUE_BLOCKED");
            assert!(
                stopped["guidance"]["list"]
                    .as_str()
                    .unwrap()
                    .contains("新しい委任")
            );
            assert_eq!(stopped["orders"], waiting["orders"]);
            assert_notification("新しい委任");
        }
        Ok(())
    }

    fn revoke_on_lock_contention(host: &Host<'_>) -> Result<()> {
        let other = Store::open(host.dir)?;
        other.0.execute_batch("BEGIN IMMEDIATE")?;
        other.stop(host.clock.now(), "REVOKED")?;
        REVOKER.with_borrow_mut(|pending| *pending = Some(other));
        host.db.0.busy_handler(Some(|_| {
            REVOKER.with_borrow_mut(|pending| {
                pending
                    .take()
                    .is_some_and(|db| db.0.execute_batch("COMMIT").is_ok())
            })
        }))?;
        Ok(())
    }

    #[test]
    fn r07_r34_revocation_is_ordered_with_each_delegated_write() -> Result<()> {
        let dir = lab(json!({}))?;
        simulate(&dir, json!({"ci_delay":5}))?;
        assert_eq!(step(&dir, 0)?["decision"], "WAIT");
        let db = Store::open(dir.path())?;
        let sealed = db.sealed()?;
        let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
        let (slot, deadline) = db.start(START + 5, &grant.settings)?;
        let host = Host {
            dir: dir.path(),
            db,
            grant,
            authority: hash(&sealed),
            clock: Clock::Fixed(START + 5),
            origin: Origin::Fixture(repository_id),
            deadline,
            slot,
            read_issue: unavailable_issue,
            publisher: PUBLISHER,
        };
        let profile = host.profile(&host.db.active()?.unwrap())?;
        let permit = profile.permit.unwrap();
        let other = Store::open(dir.path())?;
        other.0.busy_timeout(Duration::ZERO)?;
        permit.while_active(START, |at| {
            assert_eq!(at, START + 5);
            let err = other.stop(at, "REVOKED").unwrap_err();
            assert_eq!(
                err.downcast_ref::<rusqlite::Error>()
                    .unwrap()
                    .sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy)
            );
            Ok(())
        })?;
        revoke_on_lock_contention(&host)?;
        let err = host
            .db
            .while_active(&permit, START, |_| panic!("revoked write"))
            .unwrap_err();
        assert_eq!(err.to_string(), "REVOKED");
        Ok(())
    }

    #[test]
    fn a105_revocation_while_waiting_for_the_write_lock_prevents_publication() -> Result<()> {
        for (mode, suspended) in [
            ("create_and_comment", false),
            ("comment", false),
            ("comment", true),
        ] {
            let dir = write_lab(mode)?;
            if suspended {
                simulate(&dir, json!({"ci_delay":5}))?;
                round(&dir, 0, open_issue, PUBLISHER)?;
                let deferred = Publisher {
                    find: |_, _, _| bail!("GITHUB_WRITE_TOKEN_REQUIRED"),
                    ..PUBLISHER
                };
                let stopped = round(&dir, 5, blocked, deferred)?;
                assert_eq!(stopped["reason"], "ISSUE_BLOCKED");
                assert_eq!(stopped["github"], json!([]));
            }
            let db = Store::open(dir.path())?;
            let sealed = db.sealed()?;
            let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
            let (slot, deadline) = db.start(START + 6, &grant.settings)?;
            let host = Host {
                dir: dir.path(),
                db,
                grant,
                authority: hash(&sealed),
                clock: Clock::Fixed(START + 6),
                origin: Origin::Fixture(repository_id),
                deadline,
                slot,
                read_issue: blocked,
                publisher: PUBLISHER,
            };
            revoke_on_lock_contention(&host)?;
            if suspended {
                let mut report = json!({});
                host.notify_suspension(&mut report);
                assert_eq!(report["github"]["error"], "PUBLICATION_STOPPED");
            } else {
                assert_eq!(host.process(false).unwrap_err().to_string(), "REVOKED");
            }
            assert!(host.db.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM stops WHERE reason='REVOKED')",
                [],
                |r| r.get::<_, bool>(0)
            )?);
            assert_eq!(host.db.publications()?, json!([]));
            POSTS.with_borrow(|posts| assert!(posts.is_empty()));
        }
        Ok(())
    }

    #[test]
    fn a105_revocation_after_a_committed_claim_cannot_reissue_it() -> Result<()> {
        let dir = write_lab("comment")?;
        let other = Store::open(dir.path())?;
        REVOKER.with_borrow_mut(|pending| *pending = Some(other));
        let lost_reply = Publisher {
            send: |post, deadline| {
                let db = REVOKER.with_borrow_mut(|pending| pending.take().unwrap());
                assert_eq!(db.publications()?[0]["status"], "UNKNOWN");
                db.stop(START, "REVOKED")?;
                (PUBLISHER.send)(post, deadline)?;
                bail!("LOST_REPLY")
            },
            ..PUBLISHER
        };
        let first = round(&dir, 0, blocked, lost_reply)?;
        assert_eq!(first["reason"], "REVOKED");
        assert_eq!(first["github"][0]["status"], "UNKNOWN");
        let restart = round(&dir, 60, blocked, PUBLISHER)?;
        assert_eq!(restart["github"], first["github"]);
        POSTS.with_borrow(|posts| assert_eq!(posts.len(), 1));
        Ok(())
    }

    #[test]
    fn a92_publication_requires_an_unambiguous_destination_and_permission() -> Result<()> {
        for (profile, fields, reason) in [
            (
                1,
                json!({"github_write":"create_and_comment","report_repository":"../app"}),
                "DEVELOPMENT_REPOSITORY_MISMATCH",
            ),
            (
                1,
                json!({"github_write":"create_and_comment","report_repository":"example/search"}),
                "DEVELOPMENT_REPOSITORY_MISMATCH",
            ),
            (
                1,
                json!({"github_write":"comment"}),
                "INVALID_GITHUB_WRITE_SCOPE",
            ),
            (
                1,
                json!({"report_repository":"example/product"}),
                "INVALID_GITHUB_WRITE_SCOPE",
            ),
            (
                0,
                json!({"github_write":"comment","report_repository":"example/search"}),
                "DEVELOPMENT_REPOSITORY_MISMATCH",
            ),
            (
                0,
                json!({"github_write":"create_and_comment"}),
                "INVALID_GITHUB_WRITE_SCOPE",
            ),
        ] {
            let mut config = issue_config()?;
            for (key, value) in fields.as_object().unwrap() {
                config["profiles"][profile][key] = value.clone();
            }
            assert_eq!(lab(config).unwrap_err().to_string(), reason, "{fields}");
        }
        Ok(())
    }

    #[test]
    fn a92_destination_resolution_must_complete_before_issuing_a_grant() -> Result<()> {
        let mut config = issue_config()?;
        config["profiles"][0]["github_write"] = json!("comment");
        let settings: Settings = serde_json::from_value(config)?;
        let dir = tempdir()?;
        let error = setup(
            dir.path(),
            settings.clone(),
            Clock::Fixed(START),
            Origin::Fixture(|_, _| bail!("GITHUB_TOKEN_REQUIRED")),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "GITHUB_TOKEN_REQUIRED");
        assert!(!dir.path().join("delegation.json").exists());
        assert!(!dir.path().join("factory.db").exists());
        setup(
            dir.path(),
            settings.clone(),
            Clock::Fixed(START),
            Origin::Fixture(repository_id),
        )?;
        let grant = read_json(&dir.path().join("delegation.json"))?;
        assert_eq!(grant["data"]["repository_id"], "R_PRODUCT");
        setup(
            dir.path(),
            settings,
            Clock::Fixed(START),
            Origin::Fixture(|_, _| panic!("must not rebind an existing grant")),
        )?;
        Ok(())
    }

    #[test]
    fn a93_identical_issue_numbers_belong_to_distinct_applications() -> Result<()> {
        POSTS.with_borrow_mut(Vec::clear);
        for (index, rule, repo, id, node) in [
            (0, "list", "example/product", "R_PRODUCT", "I_23"),
            (1, "search", "example/search", "R_SEARCH", "I_SEARCH_23"),
        ] {
            let mut profile = issue_config()?["profiles"][index].take();
            profile.as_object_mut().unwrap().remove("issue");
            profile["github_write"] = json!("create_and_comment");
            let dir = lab(json!({"repository":repo, "profiles":[profile]}))?;
            for offset in [0, 1, 61] {
                let state = round(&dir, offset, blocked, PUBLISHER)?;
                assert_eq!(state["count"], 0);
            }
            let state = status(dir.path())?;
            assert_eq!(state["development"]["repository"], repo);
            assert_eq!(state["development"]["repositoryId"], id);
            let receipts = state["github"].as_array().unwrap();
            assert_eq!(receipts.len(), 2);
            assert_eq!(state["issues"][rule]["repository"], repo);
            assert_eq!(state["issues"][rule]["number"], 23);
            for kind in ["CREATE", "COMMENT"] {
                assert!(
                    receipts.iter().any(|r| {
                        r["profile"] == rule
                            && r["repository"] == repo
                            && r["repositoryId"] == id
                            && r["kind"] == kind
                            && r["status"] == "CONFIRMED"
                    }),
                    "{receipts:?}"
                );
            }
            POSTS.with_borrow(|posts| {
                let mut sent = posts.iter().filter(|post| post["repository"] == repo);
                let created = sent.next().unwrap();
                assert_eq!(created["repositoryId"], id);
                assert!(created["title"].is_string());
                let comment = sent.next().unwrap();
                assert_eq!(comment["repositoryId"], id);
                assert_eq!(comment["number"], 23);
                assert_eq!(comment["nodeId"], node);
                assert!(sent.next().is_none());
            });
        }
        Ok(())
    }

    #[test]
    fn a94_a_reused_repository_name_cannot_redirect_a_comment() -> Result<()> {
        let dir = write_lab("comment")?;
        let held = round(
            &dir,
            0,
            |target, deadline| {
                let mut issue = blocked(target, deadline)?;
                issue.snapshot.repository_id = "R_REPLACEMENT".into();
                Ok(issue)
            },
            PUBLISHER,
        )?;
        assert_eq!(held["decision"], "HELD");
        assert_eq!(held["reason"], "GITHUB_REPOSITORY_CHANGED");
        assert_eq!(held["orders"], json!([]));
        assert_eq!(held["github"], json!([]));
        POSTS.with_borrow(|posts| assert!(posts.is_empty()));
        Ok(())
    }
}

#[test]
fn a40_a41_replaced_or_expired_authority_cannot_be_restored() -> Result<()> {
    let dir = lab(json!({}))?;
    let path = dir.path().join("delegation.json");
    let mut doc = read_json(&path)?;
    let bytes = fs::read(&path)?;
    doc["data"]["settings"]["repo"] = json!(321);
    fs::write(&path, serde_json::to_vec(&doc)?)?;
    let rejected = step(&dir, 0)?;
    assert_eq!(rejected["reason"], "DELEGATION_CHANGED");
    fs::write(path, bytes)?;
    assert_eq!(step(&dir, 1)?["count"], 0);
    let expired = lab(json!({"ttl_seconds":5}))?;
    assert_eq!(step(&expired, 5)?["reason"], "DELEGATION_EXPIRED");
    for invalid in [
        json!({"target":"dev"}),
        json!({"mode":"auto"}),
        json!({"profiles":[]}),
        json!({"generation":0}),
    ] {
        assert!(lab(invalid).is_err());
    }
    Ok(())
}

#[test]
fn a41_changes_during_issue_fetch_prevent_reservations_after_restart() -> Result<()> {
    use std::cell::RefCell;
    thread_local! {
        static CHANGE: RefCell<Option<(PathBuf, Value)>> = const {RefCell::new(None)};
    }
    for (name, value, reason) in [
        ("delegation.json", json!({}), "DELEGATION_CHANGED"),
        (
            "simulation.json",
            json!({"failed_qualification":true}),
            "QUALIFICATION_FAILED",
        ),
    ] {
        let dir = issue_lab()?;
        let path = dir.path().join(name);
        let initial = fs::read(&path)?;
        CHANGE.set(Some((path.clone(), value)));
        let interrupted = issue_round(&dir, 0, |target, deadline| {
            if let Some((file, value)) = CHANGE.take() {
                fs::write(file, serde_json::to_vec(&value)?)?;
            }
            open_issue(target, deadline)
        })?;
        fs::write(path, initial)?;
        for state in [interrupted, issue_round(&dir, 1, open_issue)?] {
            assert_eq!(state["reason"], reason);
            assert_eq!(state["decision"], "SUSPENDED");
            assert_eq!(state["reserved"], 0);
            assert_eq!(state["orders"], json!([]));
            assert_eq!(state["github"], json!([]));
        }
    }
    Ok(())
}

#[test]
fn a42_stalled_or_missed_schedule_survives_restart() -> Result<()> {
    let dir = lab(json!({"max_delay_seconds":5}))?;
    assert_eq!(step(&dir, 5)?["reason"], "MISSED_SLOT");
    assert_eq!(step(&dir, 6)?["count"], 0);
    let dir = lab(json!({"timeout_seconds":5}))?;
    let db = Store::open(dir.path())?;
    let settings = serde_json::from_value(db.sealed()?["data"]["settings"].clone())?;
    db.start(START, &settings)?;
    db.watchdog(START + 5, 30)?;
    assert_eq!(step(&dir, 6)?["reason"], "SLOT_EXPIRED");
    assert_eq!(db.usage()?, (0, 0, 0));
    Ok(())
}

#[test]
fn a48_exact_reservation_is_not_debited_again_and_shortfall_stops_selection() -> Result<()> {
    let short = lab(json!({"budget":14}))?;
    let held = step(&short, 0)?;
    assert_eq!(held["decision"], "HELD");
    assert_eq!(held["count"], 0);
    let enough = lab(json!({"budget":15}))?;
    let done = step(&enough, 0)?;
    assert_eq!(done["decision"], "OBSERVED", "{done}");
    let second = step(&enough, 1)?;
    assert_eq!(second["decision"], "HELD");
    assert_eq!(second["reserved"], 15);
    assert_eq!(second["spent"], 5);
    assert_eq!(second["orders"], done["orders"]);
    Ok(())
}

#[test]
fn a49_waits_for_matching_ci_and_rejects_timeout_or_replacement() -> Result<()> {
    for (after, changed, reason) in [
        (5, false, None),
        (10, false, Some("CI_TIMEOUT")),
        (5, true, Some("CI_HEAD_CHANGED")),
    ] {
        let dir = lab(json!({"ci_timeout_seconds":10}))?;
        simulate(&dir, json!({"ci_delay":5}))?;
        let waiting = step(&dir, 0)?;
        assert_eq!(waiting["decision"], "WAIT", "{waiting}");
        assert_eq!(
            first(&waiting)["mockSends"],
            json!(["createRef", "createPR"])
        );
        assert_eq!(first(&waiting)["ci"]["next"], START + 5);
        simulate(&dir, json!({"ci_delay":5,"changed_sha":changed}))?;
        let done = step(&dir, after)?;
        if let Some(reason) = reason {
            assert_eq!(done["reason"], reason);
            assert_eq!(first(&done)["mockSends"], first(&waiting)["mockSends"]);
        } else {
            assert_eq!(done["decision"], "OBSERVED", "{done}");
            assert_eq!(
                first(&done)["mockSends"],
                json!(["createRef", "createPR", "publishStatus", "merge"])
            );
        }
    }
    Ok(())
}

mod freshness {
    use super::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static NOW: Cell<u64> = const { Cell::new(START) };
        static AT_LOCK: RefCell<Option<(Store, u64)>> = const { RefCell::new(None) };
    }

    pub(super) fn clock_when_locked(dir: &TempDir, offset: u64) -> Result<Clock> {
        NOW.set(START);
        advance_when_locked(dir, offset)?;
        Ok(Clock::Fixture(now))
    }

    fn advance_when_locked(dir: &TempDir, offset: u64) -> Result<()> {
        let other = Store::open(dir.path())?;
        other.0.busy_timeout(Duration::ZERO)?;
        AT_LOCK.with_borrow_mut(|pending| *pending = Some((other, START + offset)));
        Ok(())
    }

    fn now() -> u64 {
        AT_LOCK.with_borrow_mut(|pending| {
            let Some((other, at)) = pending else { return };
            if let Err(error) = other.0.execute_batch("BEGIN IMMEDIATE; ROLLBACK") {
                assert_eq!(
                    error.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy)
                );
                NOW.set(*at);
                *pending = None;
            }
        });
        NOW.get()
    }

    #[test]
    fn a41_selection_requires_the_same_fresh_input_under_the_write_lock() -> Result<()> {
        for offset in [5, 6] {
            let dir = lab(json!({"max_age_seconds":6}))?;
            NOW.set(START);
            let host = test_host(&dir, Clock::Fixture(now), unavailable_issue)?;
            advance_when_locked(&dir, offset)?;
            let result = host.choose();
            assert_eq!(NOW.get(), START + offset);
            if offset < 6 {
                assert_eq!(result?["decision"], "OBSERVED");
                assert_eq!(host.db.usage()?.0, 1);
            } else {
                assert_eq!(result.unwrap_err().to_string(), "STALE_SOURCE");
                assert!(host.db.scan(None)?.is_null());
                assert_eq!(host.db.usage()?, (0, 0, 0));
            }
        }

        let dir = lab(json!({}))?;
        let host = test_host(&dir, Clock::Fixed(START), unavailable_issue)?;
        let (proof, duplicates) = host.evaluate(&Value::Null, START, None)?;
        let path = dir.path().join("monitor.json");
        let mut current = read_json(&path)?;
        current["records"][0]["failures"] = json!(0);
        fs::write(path, serde_json::to_vec(&current)?)?;
        let error = Store::record_scan(&host, &proof, duplicates, None, None).unwrap_err();
        assert_eq!(error.to_string(), "SOURCE_CHANGED");
        assert!(host.db.scan(None)?.is_null());
        Ok(())
    }

    #[test]
    fn a41_authority_and_slot_must_still_be_valid_when_the_source_is_rechecked() -> Result<()> {
        fn tick() -> u64 {
            NOW.replace(NOW.get() + 1)
        }
        for (settings, reason) in [
            (json!({"ttl_seconds":2}), "DELEGATION_EXPIRED"),
            (json!({"timeout_seconds":2}), "SLOT_EXPIRED"),
        ] {
            let dir = lab(settings)?;
            let mut host = test_host(&dir, Clock::Fixed(START), unavailable_issue)?;
            let (proof, duplicates) = host.evaluate(&Value::Null, START, None)?;
            NOW.set(START);
            host.clock = Clock::Fixture(tick);
            let result = Store::record_scan(&host, &proof, duplicates, None, None);
            assert_eq!(result.unwrap_err().to_string(), reason);
            assert_eq!(host.db.reason()?.as_deref(), Some(reason));
            assert!(host.db.scan(None)?.is_null());
            assert_eq!(host.db.usage()?, (0, 0, 0));
        }
        Ok(())
    }

    #[test]
    fn a41_merge_requires_fresh_input_at_both_claim_and_send() -> Result<()> {
        for (expire_at_claim, offset) in [(true, 7), (false, 7), (false, 6)] {
            let dir = lab(json!({"max_age_seconds":7}))?;
            simulate(&dir, json!({"ci_delay":5}))?;
            assert_eq!(step(&dir, 0)?["decision"], "WAIT");
            NOW.set(START + 5);
            let host = test_host(&dir, Clock::Fixture(now), unavailable_issue)?;
            let row = host.db.active()?.unwrap();
            let path = dir.path().join("jobs").join(&row.work);
            let mut factory = Factory {
                ledger: Ledger::open(&path)?.0,
                product: Repository::open(dir.path(), false)?,
                profile: host.profile(&row)?,
                now: now(),
            };
            let mut job = factory.ledger.load()?;
            assert!(factory.ready_to_publish(&mut job)?);
            factory.publish(&mut job)?;
            assert!(factory.poll(&mut job, false)?);
            assert_eq!(job.phase, Phase::Published);
            if expire_at_claim {
                advance_when_locked(&dir, offset)?;
                let Err(error) = factory.claim(&mut job) else {
                    panic!("expired monitor input allowed a merge claim");
                };
                assert_eq!(error.to_string(), "STALE_SOURCE");
                assert_eq!(factory.ledger.load()?.operations.len(), 3);
            } else {
                let claim = factory.claim(&mut job)?;
                advance_when_locked(&dir, offset)?;
                factory.transmit(claim)?;
                let saved = factory.ledger.load()?;
                let op = &saved.operations[3];
                assert_eq!(op.origin, Some(START + offset));
                if offset < 7 {
                    assert!(factory.ledger.query(op)?.is_some());
                    assert_ne!(factory.product.tip()?, row.base);
                    continue;
                }
                assert_eq!(saved.stopped.as_deref(), Some("STALE_SOURCE"));
                assert!(factory.ledger.query(op)?.is_none());
            }
            assert_eq!(NOW.get(), START + offset);
            assert_eq!(factory.product.tip()?, row.base);
        }
        Ok(())
    }
}

#[test]
fn a41_a50_lost_reply_followed_by_revocation_allows_only_readback_and_observation() -> Result<()> {
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let pending = step(&dir, 0)?;
    assert_eq!(pending["decision"], "RECONCILE", "{pending}");
    assert_eq!(first(&pending)["phase"], "UNKNOWN");
    Store::open(dir.path())?.stop(START, "REVOKED")?;
    let confirmed = step(&dir, 1)?;
    assert_eq!(confirmed["decision"], "SUSPENDED");
    assert_eq!(first(&confirmed)["outcome"], "OBSERVED", "{confirmed}");
    assert_eq!(first(&confirmed)["mockSends"], first(&pending)["mockSends"]);
    assert_eq!(step(&dir, 2)?["count"], 1);
    Ok(())
}

#[test]
fn a50_quint_manual_lookup_neither_consumes_nor_renews_automatic_polls() {
    use crate::quint::{Machine, autonomy::State};
    for initial in State::initial() {
        let mut pending = initial
            .preflight()
            .into_iter()
            .flat_map(|state| state.reserve())
            .flat_map(|state| state.verify())
            .flat_map(|state| state.submit_merge())
            .next()
            .unwrap();
        for polls in 0..=4 {
            assert_eq!(pending.polls.json(), polls);
            let manual = pending.manual();
            assert!(manual.iter().any(|s| s.phase.json() == "MERGED"));
            assert!(manual.iter().any(|s| s == &pending));
            assert!(
                manual
                    .iter()
                    .all(|s| s.polls == pending.polls && s.writes == pending.writes)
            );
            let auto = pending.query();
            if polls == 4 {
                assert!(auto.is_empty());
                break;
            }
            assert!(auto.iter().all(|s| s.polls.json() == polls + 1));
            pending = auto
                .into_iter()
                .find(|s| s.phase.json() == "UNKNOWN")
                .unwrap();
        }
    }
}

#[test]
fn a50_a53_reconciliation_preserves_transient_stops_and_confirms_the_sent_merge() -> Result<()> {
    for (manual, reason) in [
        (true, "QUALIFICATION_FAILED"),
        (true, "CONFIRMED_MISS"),
        (false, "CONFIRMED_MISS"),
    ] {
        let dir = lab(json!({}))?;
        simulate(&dir, json!({"lose_reply":"merge"}))?;
        let pending = step(&dir, 0)?;
        assert_eq!(first(&pending)["phase"], "UNKNOWN");
        assert_eq!(first(&pending)["operations"][3]["polls"], json!([]));
        let signal = if reason == "QUALIFICATION_FAILED" {
            json!({"failed_qualification":true})
        } else {
            json!({"late_miss":pending["orders"][0]["key"]})
        };
        simulate(&dir, signal)?;
        let confirmed = cycle(dir.path(), Clock::Fixed(START + 1), manual)?;
        assert_eq!(confirmed["decision"], "SUSPENDED", "{manual} {reason}");
        assert_eq!(confirmed["reason"], reason);
        assert_eq!(first(&confirmed)["outcome"], "OBSERVED");
        assert_eq!(
            first(&confirmed)["operations"][3]["polls"]
                .as_array()
                .unwrap()
                .len(),
            usize::from(!manual)
        );
        assert_eq!(first(&confirmed)["mockSends"], first(&pending)["mockSends"]);

        simulate(&dir, json!({}))?;
        let restarted = step(&dir, 2)?;
        assert_eq!(restarted["reason"], reason);
        assert_eq!(restarted["orders"], confirmed["orders"]);
        assert_eq!(restarted["reserved"], pending["reserved"]);
        assert_eq!(restarted["spent"], pending["spent"]);
    }
    Ok(())
}

#[test]
fn a50_unconfirmed_merge_cannot_be_resent_or_overtaken() -> Result<()> {
    let dir = lab(json!({"interval_seconds":1}))?;
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let state = step(&dir, 0)?;
    let git = Repository::open(dir.path(), false)?;
    let applied = git.tip()?;
    let path = dir
        .path()
        .join("jobs")
        .join(first(&state)["workId"].as_str().unwrap());
    let db = Connection::open(path.join("github.db"))?;
    let result: Vec<u8> = db.query_row("SELECT result FROM sends WHERE kind='merge'", [], |r| {
        r.get(0)
    })?;
    db.execute(
        "UPDATE sends SET result=? WHERE kind='merge'",
        [b"invalid data".to_vec()],
    )?;
    let manual = cycle(dir.path(), Clock::Fixed(START + 1), true)?;
    assert_eq!(manual["next"], state["next"]);
    assert_eq!(first(&manual)["operations"], first(&state)["operations"]);
    for time in [1, 2, 5, 30, 120, 121] {
        let pending = step(&dir, time)?;
        if time == 1 {
            assert_eq!(
                first(&pending)["operations"][3]["polls"],
                json!([START + 1])
            );
        }
        assert_eq!(pending["count"], 1);
        assert_eq!(first(&pending)["mockSends"], first(&state)["mockSends"]);
        assert_eq!(first(&pending)["phase"], "UNKNOWN");
        assert_eq!(git.tip()?, applied);
        if [1, 5, 30].contains(&time) {
            let manual = cycle(dir.path(), Clock::Fixed(START + time), true)?;
            assert_eq!(first(&manual)["phase"], "UNKNOWN");
            assert_eq!(first(&manual)["operations"], first(&pending)["operations"]);
        }
    }
    let last = status(dir.path())?;
    assert_eq!(
        first(&last)["operations"][3]["polls"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    db.execute("UPDATE sends SET result=? WHERE kind='merge'", [result])?;
    simulate(&dir, json!({"late_miss":"101/other-job"}))?;
    let confirmed = cycle(dir.path(), Clock::Fixed(START + 122), true)?;
    assert_eq!(confirmed["decision"], "OBSERVED");
    assert_eq!(first(&confirmed)["outcome"], "OBSERVED");
    assert_eq!(first(&confirmed)["mockSends"], first(&state)["mockSends"]);
    assert_eq!(
        first(&confirmed)["operations"][3]["polls"],
        first(&last)["operations"][3]["polls"]
    );
    Ok(())
}

#[test]
fn a51_missing_observation_records_the_overdue_transition_once() -> Result<()> {
    let dir = lab(json!({"observation_seconds":10}))?;
    simulate(&dir, json!({"missing_observation":true}))?;
    let waiting = step(&dir, 0)?;
    let path = dir
        .path()
        .join("jobs")
        .join(first(&waiting)["workId"].as_str().unwrap());
    let before = Ledger::open(&path)?.0.load()?;
    assert_eq!(before.application.phase.json(), "MERGED");
    for offset in [10, 11] {
        let late = step(&dir, offset)?;
        assert_eq!(late["reason"], "OBSERVATION_OVERDUE");
        assert_eq!(first(&late)["outcome"], "OVERDUE");
        let saved = Ledger::open(&path)?.0.load()?;
        assert_eq!(saved.application.phase.json(), "INCONCLUSIVE");
        assert!(saved.reports.is_empty());
        assert_eq!(saved.version, before.version + 1);
    }
    Ok(())
}

#[test]
fn a51_observation_blocks_following_work_even_when_interval_is_long() -> Result<()> {
    let dir = lab(json!({"interval_seconds":30,"observation_seconds":10}))?;
    simulate(&dir, json!({"missing_observation":true}))?;
    let state = step(&dir, 0)?;
    assert_eq!(first(&state)["outcome"], "WAIT");
    assert_eq!(state["next"], START + 9);
    assert_eq!(step(&dir, 9)?["count"], 1);
    simulate(&dir, json!({}))?;
    let late = step(&dir, 10)?;
    assert_eq!(late["reason"], "OBSERVATION_OVERDUE");
    assert_eq!(first(&late)["outcome"], "OVERDUE");
    assert_eq!(step(&dir, 50)?["count"], 1);
    Ok(())
}

#[test]
fn a53_late_miss_and_failed_qualification_latch_across_healthy_restarts() -> Result<()> {
    let dir = lab(json!({}))?;
    let accepted = step(&dir, 0)?;
    simulate(&dir, json!({"late_miss":accepted["orders"][0]["key"]}))?;
    assert_eq!(step(&dir, 1)?["reason"], "CONFIRMED_MISS");
    simulate(&dir, json!({}))?;
    let suspended = step(&dir, 2)?;
    assert_eq!(suspended["orders"], accepted["orders"]);
    assert_eq!(suspended["reason"], "CONFIRMED_MISS");
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"failed_qualification":true}))?;
    assert_eq!(step(&dir, 0)?["reason"], "QUALIFICATION_FAILED");
    simulate(&dir, json!({}))?;
    assert_eq!(step(&dir, 1)?["count"], 0);
    Ok(())
}

#[test]
fn a46_recovery_confirms_an_old_send_but_requires_fresh_selection_for_the_next() -> Result<()> {
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"lose_reply":"createRef"}))?;
    assert_eq!(step(&dir, 0)?["decision"], "RECONCILE");
    let path = dir.path().join("monitor.json");
    let mut source = read_json(&path)?;
    source["at"] = json!(START + 1);
    source["records"][0]["revision"] = json!(2);
    source["records"][0]["resolved"] = json!(true);
    source["expected"][0]["revision"] = json!(2);
    fs::write(path, serde_json::to_vec(&source)?)?;
    let recovered = step(&dir, 1)?;
    assert_eq!(first(&recovered)["operations"][0]["confirmed"], true);
    let stopped = step(&dir, 2)?;
    assert_eq!(stopped["reason"], "REAUTHORIZATION_FAILED");
    assert_eq!(first(&stopped)["mockSends"], json!(["createRef"]));
    Ok(())
}

#[test]
fn a47_crash_between_job_observation_and_scheduler_commit_is_recoverable() -> Result<()> {
    let dir = lab(json!({}))?;
    let db = Store::open(dir.path())?;
    let sealed = db.sealed()?;
    let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
    let (slot, deadline) = db.start(START, &grant.settings)?;
    let host = Host {
        dir: dir.path(),
        db,
        grant,
        authority: hash(&sealed),
        clock: Clock::Fixed(START),
        origin: Origin::Github,
        deadline,
        slot,
        read_issue: IssueRef::fetch,
        publisher: Publisher::github(),
    };
    let original = host.process(false)?;
    assert_eq!(original["decision"], "OBSERVED");
    let snapshot = original["settlement"]["job"].clone();
    host.db.0.execute_batch("CREATE TRIGGER reject_finish BEFORE UPDATE OF finished ON slots BEGIN SELECT RAISE(ABORT,'HALT'); END;")?;
    assert!(host.db.finish(slot, START, START + 1, &original).is_err());
    assert!(host.db.active()?.is_some());
    host.db.0.execute_batch("DROP TRIGGER reject_finish")?;
    drop(host);
    let resumed = step(&dir, 1)?;
    assert_eq!(resumed["count"], 1);
    assert_eq!(first(&resumed), &snapshot);
    assert_eq!(resumed["reserved"], 15);
    assert_eq!(resumed["spent"], 5);
    Ok(())
}

#[test]
fn a52_only_another_method_for_the_same_goal_inherits_an_unmet_observation() -> Result<()> {
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"unmet":"list"}))?;
    let first_round = step(&dir, 0)?;
    assert_eq!(first(&first_round)["outcome"], "REEVALUATE");
    let second = step(&dir, 1)?;
    assert_eq!(first(&second), first(&first_round));
    let evidence = Store::open(dir.path())?.scan(Some(2))?;
    assert_eq!(
        evidence["referrals"]["search"]["from"],
        first_round["orders"][0]["key"]
    );
    assert_eq!(
        evidence["referrals"]["search"]["merge"],
        first(&first_round)["merge"]["head"]
    );
    assert_eq!(second["count"], 2);
    assert_eq!(step(&dir, 2)?["decision"], "IDLE");
    Ok(())
}

#[test]
fn a54_delegation_binds_the_admission_checks_and_input_schemas() -> Result<()> {
    let dir = lab(json!({}))?;
    let db = Store::open(dir.path())?;
    let mut grant = db.sealed()?["data"].take();
    let assets = &mut grant["assets"];
    for (path, file) in [
        ("/readiness", "src/readiness.rs"),
        ("/wire", "src/contract/wire.rs"),
        ("/schemas/approval", "domain/admission/approval.schema.json"),
        (
            "/schemas/contract",
            "domain/application/contract.schema.json",
        ),
        ("/schemas/answer", "domain/factory/codex-answer.schema.json"),
    ] {
        assert_eq!(
            assets.pointer(path).context(file)?,
            &profile::digest(&fs::read(file)?),
            "{file}"
        );
    }

    assets["schemas"]["approval"] = json!(profile::digest(b"{}"));
    let stale = profile::sign(&grant, "delegation");
    db.0.execute(
        "UPDATE scope SET grant_doc=?",
        [contract::canonical(&stale)],
    )?;
    fs::write(
        dir.path().join("delegation.json"),
        serde_json::to_vec(&stale)?,
    )?;
    let stopped = step(&dir, 0)?;
    assert_eq!(stopped["decision"], "SUSPENDED");
    assert_eq!(stopped["reason"], "QUALIFICATION_CHANGED");
    assert_eq!(stopped["reserved"], 0);
    assert_eq!(stopped["github"], json!([]));
    Ok(())
}

#[test]
fn a54_missing_evidence_prevents_next_order_even_after_prior_success() -> Result<()> {
    let dir = lab(json!({}))?;
    let one = step(&dir, 0)?;
    let job_dir = dir
        .path()
        .join("jobs")
        .join(first(&one)["workId"].as_str().unwrap());
    Connection::open(job_dir.join("evidence.db"))?.execute("DELETE FROM evidence", [])?;
    let held = step(&dir, 1)?;
    assert_eq!(held["decision"], "SUSPENDED");
    assert_eq!(held["count"], 1);
    assert_eq!(held["orders"], one["orders"]);
    Ok(())
}

#[test]
fn a53_watchdog_remembers_a_transient_qualification_failure() -> Result<()> {
    let dir = tempdir()?;
    init(dir.path(), None)?;
    simulate(&dir, json!({"failed_qualification":true}))?;
    assert_eq!(monitor(dir.path())?["reason"], "QUALIFICATION_FAILED");
    simulate(&dir, json!({}))?;
    assert_eq!(
        tick(dir.path(), Clock::System)?["reason"],
        "QUALIFICATION_FAILED"
    );
    Ok(())
}

#[test]
fn inventory_and_search_share_the_same_history_and_keep_their_own_criteria() -> Result<()> {
    let mut cfg = contract::parse(include_bytes!(
        "../../../domain/autonomy/autonomy.example.json"
    ))?;
    cfg["repo"] = json!(305);
    cfg["profiles"][0] = json!({"rule":{"id":"stock","goal":"inventory","priority":1,
        "min_samples":100,"limit":0,"audience":"倉庫担当者","hypothesis":"残数5以下で在庫警告を表示","refute":"残数5で警告なし、または6で警告"},
        "api":{"file":"src/stock.ts","method":"lowStock","behavior":"threshold-5"},"initial":{"samples":250,"failures":6}});
    cfg["profiles"][1]["rule"]["priority"] = json!(2);
    let dir = lab(cfg)?;
    simulate(&dir, json!({"bad_first":"stock"}))?;
    let inventory = step(&dir, 0)?;
    assert_eq!(inventory["reserved"], 15);
    assert_eq!(inventory["spent"], 10, "{inventory}");
    assert_eq!(first(&inventory)["trials"][0]["failures"], 1);
    assert_eq!(first(&inventory)["trials"][1]["failures"], 0);
    assert_eq!(first(&inventory)["mockSends"].as_array().unwrap().len(), 4);
    assert_eq!(inventory["orders"][0]["id"], "stock", "{inventory}");
    let probe = &first(&inventory)["probes"][0]["data"]["values"];
    assert_eq!(probe["atThreshold"], true);
    assert_eq!(probe["aboveThreshold"], false);
    let later = step(&dir, 1)?;
    assert_eq!(
        later["orders"][1]["job"]["base"],
        first(&inventory)["merge"]["head"]
    );
    assert_eq!(later["orders"][1]["job"]["outcome"], "OBSERVED");
    let product = Repository::open(dir.path(), false)?;
    assert_eq!(
        product.source_at(&product.tip()?, "src/stock.ts")?,
        product.source_at(
            first(&inventory)["merge"]["head"].as_str().unwrap(),
            "src/stock.ts"
        )?
    );
    Ok(())
}

#[test]
fn a95_one_repository_is_bound_before_reading_any_issue() -> Result<()> {
    let mut config = issue_config()?;
    config["profiles"][0]["issue"] = json!({"number":23});
    let dir = lab(config.clone())?;
    let status = status(dir.path())?;
    let target = &status["development"];
    assert_eq!(target["repository"], "example/product");
    assert_eq!(target["repo"], 101);
    assert_eq!(target["repositoryId"], "R_PRODUCT");
    assert_eq!(target["base"], Repository::open(dir.path(), false)?.tip()?);
    config["repository"] = json!("example/search");
    let rejected = setup(
        dir.path(),
        serde_json::from_value(config)?,
        Clock::Fixed(START),
        Origin::Fixture(|_, _| panic!("an existing instance cannot change its source")),
    )
    .unwrap_err();
    assert_eq!(rejected.to_string(), "EXISTING_DELEGATION");
    let held = issue_round(&dir, 0, |reference, deadline| {
        let mut value = open_issue(reference, deadline)?;
        value.snapshot.repository_id = "R_SEARCH".into();
        Ok(value)
    })?;
    assert_eq!(held["reason"], "GITHUB_REPOSITORY_CHANGED");
    assert_eq!(held["count"], 0);
    assert_eq!(held["github"], json!([]));
    Ok(())
}

#[test]
fn a96_replacing_either_repository_id_or_moving_main_invalidates_the_base() -> Result<()> {
    let dir = issue_lab()?;
    let grant: Grant = serde_json::from_value(Store::open(dir.path())?.sealed()?["data"].clone())?;
    let original = DevelopmentRepo {
        node_id: "R_PRODUCT".into(),
        database_id: 101,
        head: grant.base.clone(),
    };
    grant.check_repository(&original)?;
    for replacement in [
        DevelopmentRepo {
            node_id: "R_SEARCH".into(),
            ..original.clone()
        },
        DevelopmentRepo {
            database_id: 102,
            ..original.clone()
        },
    ] {
        assert_eq!(
            grant
                .check_repository(&replacement)
                .unwrap_err()
                .to_string(),
            "GITHUB_REPOSITORY_CHANGED"
        );
    }
    let changed = DevelopmentRepo {
        head: "1".repeat(40),
        ..original
    };
    assert_eq!(
        grant.check_repository(&changed).unwrap_err().to_string(),
        "GITHUB_BASE_CHANGED"
    );
    let suspended = cycle_with_publisher(
        dir.path(),
        Clock::Fixed(START),
        false,
        |_, _| panic!("must stop before reading an Issue"),
        Publisher::github(),
        Origin::Fixture(|_, _| Ok("R_SEARCH".into())),
    )?;
    assert_eq!(suspended["decision"], "SUSPENDED");
    assert_eq!(suspended["reason"], "GITHUB_REPOSITORY_CHANGED");
    assert_eq!(suspended["count"], 0);
    Ok(())
}

#[test]
fn a97_losing_registration_blocks_new_work_but_not_reconciliation() -> Result<()> {
    let dir = issue_lab()?;
    let first_runner = runner_lock(dir.path())?;
    let inherited = first_runner.0.try_clone()?;
    assert_eq!(
        runner_lock(dir.path()).unwrap_err().to_string(),
        "INSTANCE_ALREADY_RUNNING"
    );
    drop(first_runner);
    let _next_runner = runner_lock(dir.path())?;
    drop(inherited);
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let sent = issue_round(&dir, 0, open_issue)?;
    assert_eq!(sent["decision"], "RECONCILE");
    let authority = hash(&Store::open(dir.path())?.sealed()?);
    Registry::lock_at(dir.path(), "R_PRODUCT")?.release(dir.path(), &authority)?;
    let confirmed = cycle_with_reader(dir.path(), Clock::Fixed(START + 1), true, |_, _| {
        panic!("no new issue checks")
    })?;
    assert_eq!(confirmed["reason"], "GITHUB_INSTANCE_MISMATCH");
    assert_eq!(first(&confirmed)["outcome"], "OBSERVED");
    assert_eq!(first(&confirmed)["mockSends"], first(&sent)["mockSends"]);
    Ok(())
}

#[test]
fn a99_issue_backoff_survives_restart_and_resets_on_change() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static READS: AtomicUsize = AtomicUsize::new(0);
    fn read(target: &IssueRef, deadline: u64) -> Result<FetchedIssue> {
        match READS.fetch_add(1, Ordering::Relaxed) {
            0..=3 => closed_issue(target, deadline),
            _ => assigned_issue(target, deadline),
        }
    }

    let dir = lab(json!({
        "repository":"example/product","profiles":[issue_config()?["profiles"][0]],
        "issue_retry_seconds":3,"issue_retry_max_seconds":7
    }))?;
    let settings = Store::open(dir.path())?.sealed()?["data"]["settings"].clone();
    for (index, (at, delay)) in [(0, 3), (3, 6), (9, 7), (16, 7), (23, 3)]
        .into_iter()
        .enumerate()
    {
        let fresh = issue_round(&dir, at, read)?;
        assert_eq!(fresh["decision"], "IDLE");
        assert_eq!(fresh["issueReads"], json!(["list"]));
        assert_eq!(
            fresh["issueWaits"],
            json!({"list":{
                "checkedAt":START+at, "nextCheckAt":START+at+delay, "delaySeconds":delay
            }})
        );
        assert_eq!(fresh["next"], START + at + delay);
        let restarted = setup(
            dir.path(),
            serde_json::from_value(settings.clone())?,
            Clock::Fixed(START + at + 1),
            Origin::Fixture(repository_id),
        )?;
        assert_eq!(restarted["issueWaits"], fresh["issueWaits"]);
        let early = issue_round(&dir, at + delay - 1, read)?;
        assert_eq!(early["issues"], fresh["issues"]);
        assert_eq!(early["next"], fresh["next"]);
        assert_eq!(READS.load(Ordering::Relaxed), index + 1);
    }
    assert_eq!(status(dir.path())?["excluded"]["list"], "ALREADY_ASSIGNED");
    assert_eq!(Store::open(dir.path())?.usage()?, (0, 0, 0));
    Ok(())
}

#[test]
fn a99_issue_backoff_cannot_defer_delegation_expiry() -> Result<()> {
    let dir = lab(json!({
        "repository":"example/product","profiles":[issue_config()?["profiles"][0]],
        "ttl_seconds":10
    }))?;
    let idle = issue_round(&dir, 0, closed_issue)?;
    assert_eq!(idle["next"], START + 10);
    let expired = issue_round(&dir, 10, |_, _| panic!("expired delegation"))?;
    assert_eq!(expired["decision"], "SUSPENDED");
    assert_eq!(expired["reason"], "DELEGATION_EXPIRED");
    Ok(())
}

fn ready_search_issue(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
    assert_eq!(target.number, 24, "list is still waiting");
    let body = "## 目的\n検索結果の最終ページを判定する\n\n## 対象\nsrc/search.ts#isLastResultPage\n\n## 再現手順\nisLastResultPage(2, 2)\n\n## 受入条件\n- (2, 2) -> true\n- (1, 2) -> false";
    fetched_issue(target, body, "2026-01-03T00:00:00Z")
}

#[test]
fn a100_only_the_due_issue_is_read_during_selection_and_ci_reauthorization() -> Result<()> {
    let mut config = issue_config()?;
    config["profiles"][1]["issue"] = json!({"number":24});
    let dir = lab(config)?;
    let initial = issue_round(&dir, 0, |target, _| {
        fetched_issue(target, FREE_TEXT, INITIAL)
    })?;
    assert_eq!(initial["next"], START + 60);
    let pending = issue_round(&dir, 60, |target, _| match target.number {
        23 => fetched_issue(target, FREE_TEXT, INITIAL),
        24 => fetched_issue(target, issue_body(), UPDATED),
        _ => panic!("unexpected issue"),
    })?;
    assert_eq!(pending["issueReads"], json!(["list", "search"]));
    assert_eq!(pending["issueWaits"]["list"]["nextCheckAt"], START + 180);
    assert_eq!(pending["issueWaits"]["search"]["nextCheckAt"], START + 120);
    assert_eq!(
        pending["issues"]["search"]["readiness"]["decision"],
        "ESCALATE"
    );
    assert_eq!(pending["next"], START + 120);

    simulate(&dir, json!({"ci_delay":5}))?;
    let waiting = issue_round(&dir, 120, ready_search_issue)?;
    assert_eq!(waiting["decision"], "WAIT");
    assert_eq!(waiting["orders"][0]["id"], "search");
    assert_eq!(waiting["issueReads"], json!(["search"]));
    assert_eq!(waiting["issueStates"]["23"]["state"], "WAITING_FOR_UPDATE");
    assert_eq!(waiting["issueStates"]["24"]["state"], "IN_PROGRESS");
    assert_eq!(waiting["issues"]["list"], pending["issues"]["list"]);
    assert_eq!(waiting["excluded"]["list"], "DEFER");
    assert_eq!(
        waiting["issueWaits"],
        json!({"list":pending["issueWaits"]["list"]})
    );
    let proof = Store::open(dir.path())?.scan(Some(1))?;
    for field in ["issueReads", "issueWaits", "issues"] {
        assert_eq!(proof[field], waiting[field], "{field}");
    }
    let done = issue_round(&dir, 125, ready_search_issue)?;
    assert_eq!(done["decision"], "OBSERVED");
    assert_eq!(done["issueStates"]["24"]["state"], "COMPLETED");
    assert_eq!(done["next"], START + 180);
    assert_eq!(done["count"], 1);
    assert_eq!(
        first(&done)["mockSends"],
        json!(["createRef", "createPR", "publishStatus", "merge"])
    );
    Ok(())
}

#[test]
fn a99_retry_limits_are_positive_and_ordered() -> Result<()> {
    for (start, cap) in [(0, 60), (10, 9), (60, 86401)] {
        let error =
            lab(json!({"issue_retry_seconds":start,"issue_retry_max_seconds":cap})).unwrap_err();
        assert_eq!(error.to_string(), "LIMITS");
    }
    Ok(())
}

#[test]
fn a102_a_waiting_issue_does_not_hide_new_monitor_evidence_or_become_authority() -> Result<()> {
    let mut config = issue_config()?;
    config["max_orders"] = json!(1);
    config["profiles"][1]["initial"]["failures"] = json!(0);
    let dir = lab(config)?;
    let blocked = issue_round(&dir, 0, closed_issue)?;
    assert_eq!(blocked["next"], START + 1);
    let path = dir.path().join("monitor.json");
    let mut feed = read_json(&path)?;
    feed["at"] = json!(START + 1);
    feed["expected"][1]["revision"] = json!(2);
    feed["records"][1]["revision"] = json!(2);
    feed["records"][1]["failures"] = json!(7);
    fs::write(path, serde_json::to_vec(&feed)?)?;
    let other = issue_round(&dir, 1, |_, _| panic!("list is not due"))?;
    assert_eq!(other["issueReads"], json!([]));
    assert_eq!(other["issueWaits"], blocked["issueWaits"]);
    assert_eq!(other["count"], 1);
    assert_eq!(other["orders"][0]["id"], "search");
    assert_eq!(other["decision"], "OBSERVED");
    assert_eq!(other["next"], START + 60);
    let idle = issue_round(&dir, 2, |_, _| panic!("list is still not due"))?;
    assert_eq!(idle, other);
    let failure = issue_round(&dir, 60, unavailable_issue)?;
    assert_eq!(failure["reason"], "GITHUB_ISSUE_UNAVAILABLE");
    assert_eq!(failure["count"], 1);
    assert_eq!(failure["next"], START + 61);
    let limited = issue_round(&dir, 61, closed_issue)?;
    assert_eq!(limited["reason"], "LIMIT");
    assert_eq!(limited["next"], START + 181);
    Ok(())
}

#[test]
fn a104_interrupted_reservation_rolls_back_the_scan_and_issue_waits() -> Result<()> {
    fn one_ready(target: &IssueRef, deadline: u64) -> Result<FetchedIssue> {
        if target.number == 23 {
            return fetched_issue(target, FREE_TEXT, INITIAL);
        }
        ready_search_issue(target, deadline)
    }

    let mut config = issue_config()?;
    config["profiles"][1]["issue"] = json!({"number":24});
    let dir = lab(config)?;
    let idle = issue_round(&dir, 0, |target, _| {
        fetched_issue(target, FREE_TEXT, INITIAL)
    })?;
    let db = Store::open(dir.path())?;
    let prior = db.scan(None)?;
    assert_eq!(idle["next"], START + 60);
    db.0.execute_batch(
        "CREATE TRIGGER interrupt_reservation AFTER INSERT ON orders
         BEGIN SELECT RAISE(ABORT, 'RESERVATION_INTERRUPTED'); END;",
    )?;
    let interrupted = issue_round(&dir, 60, one_ready)?;
    assert_eq!(interrupted["decision"], "HELD");
    assert_eq!(interrupted["reason"], "RESERVATION_INTERRUPTED");
    assert_eq!(db.scan(None)?, prior);
    assert_eq!(interrupted["issueWaits"], idle["issueWaits"]);
    assert_eq!(interrupted["orders"], json!([]));
    assert_eq!(db.usage()?, (0, 0, 0));

    db.0.execute_batch("DROP TRIGGER interrupt_reservation")?;
    let resumed = issue_round(&dir, 61, one_ready)?;
    assert_eq!(resumed["decision"], "OBSERVED");
    assert_eq!(resumed["orders"][0]["id"], "search");
    assert_eq!(db.usage()?, (1, 15, 5));
    assert_eq!(db.scan(None)?, db.scan(Some(1))?);
    assert_eq!(
        resumed["issueWaits"],
        json!({"list":{"checkedAt":START+61,"nextCheckAt":START+181,"delaySeconds":120}})
    );
    Ok(())
}

#[test]
fn a104_interrupted_issue_recheck_cannot_commit_without_its_stop_reason() -> Result<()> {
    let dir = issue_lab()?;
    simulate(&dir, json!({"ci_delay":5}))?;
    let waiting = issue_round(&dir, 0, open_issue)?;
    assert_eq!(waiting["decision"], "WAIT");
    assert_eq!(waiting["lastIssueCheck"]["issue"]["state"], "OPEN");
    let db = Store::open(dir.path())?;
    db.0.execute_batch(
        "CREATE TRIGGER interrupt_stop AFTER INSERT ON stops
         BEGIN SELECT RAISE(ABORT, 'STOP_INTERRUPTED'); END;",
    )?;
    let error = issue_round(&dir, 5, closed_issue).unwrap_err();
    assert_eq!(error.to_string(), "STOP_INTERRUPTED");
    assert_eq!(db.reason()?, None);
    let interrupted = status(dir.path())?;
    assert_eq!(interrupted["lastIssueCheck"], waiting["lastIssueCheck"]);
    assert_eq!(interrupted["orders"], waiting["orders"]);

    db.0.execute_batch("DROP TRIGGER interrupt_stop")?;
    let stopped = issue_round(&dir, 6, closed_issue)?;
    assert_eq!(stopped["decision"], "SUSPENDED");
    assert_eq!(stopped["reason"], "ISSUE_CLOSED");
    assert_eq!(stopped["lastIssueCheck"]["issue"]["state"], "CLOSED");
    assert_eq!(stopped["lastIssueCheck"]["reason"], stopped["reason"]);
    assert_eq!(stopped["lastIssueCheck"]["at"], START + 6);
    assert_eq!(stopped["orders"], waiting["orders"]);
    Ok(())
}

#[test]
fn a104_committed_wait_is_reused_after_the_finish_transaction_fails() -> Result<()> {
    let dir = issue_lab()?;
    let db = Store::open(dir.path())?;
    db.0.execute_batch(
        "CREATE TRIGGER interrupt_finish BEFORE UPDATE OF next ON scope
         BEGIN SELECT RAISE(ABORT, 'FINISH_INTERRUPTED'); END;",
    )?;
    let error = issue_round(&dir, 0, closed_issue).unwrap_err();
    assert_eq!(error.to_string(), "FINISH_INTERRUPTED");
    let committed = db.scan(None)?;
    assert_eq!(committed["issueWaits"]["list"]["nextCheckAt"], START + 60);
    assert_eq!(db.due()?, START);

    db.0.execute_batch("DROP TRIGGER interrupt_finish")?;
    let resumed = issue_round(&dir, 1, |_, _| panic!("issue was already checked"))?;
    assert_eq!(resumed["decision"], "IDLE");
    assert_eq!(resumed["issueWaits"], committed["issueWaits"]);
    assert_eq!(resumed["next"], START + 60);
    assert_eq!(db.scan(None)?, committed);
    let counts: (u64, u64, u64) = db.0.query_row(
        "SELECT count(*), count(finished), (SELECT count(*) FROM scans) FROM slots",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(counts, (1, 1, 1));
    assert_eq!(db.usage()?, (0, 0, 0));
    Ok(())
}

#[test]
fn a106_summary_keeps_the_finished_report_and_next_wake_in_one_snapshot() -> Result<()> {
    let dir = issue_lab()?;
    let reader = Store::open(dir.path())?;
    let writer = Store::open(dir.path())?;
    let settings = serde_json::from_value(writer.sealed()?["data"]["settings"].clone())?;
    let finish = move |at: u64| -> Result<()> {
        let (slot, _) = writer.start(at, &settings)?;
        let next = at + 1;
        writer.finish(slot, at, next, &json!({"decision":"WAIT","wake":next}))
    };

    let tx = reader.0.unchecked_transaction()?;
    let original = reader.summary()?;
    finish(START)?;
    assert_eq!(reader.summary()?, original);
    tx.rollback()?;
    assert_eq!(reader.summary()?["next"], START + 1);

    std::thread::scope(|scope| -> Result<()> {
        let writes = scope.spawn(move || (1..=32).try_for_each(|i| finish(START + i)));
        for _ in 0..32 {
            let summary = reader.summary()?;
            assert_eq!(summary["last"]["wake"], summary["next"]);
        }
        writes.join().unwrap()
    })?;
    assert_eq!(reader.summary()?["next"], START + 33);
    Ok(())
}

#[test]
fn a108_closed_and_assigned_issues_wait_for_an_update_before_dependencies() -> Result<()> {
    fn closed(target: &IssueRef, deadline: u64) -> Result<FetchedIssue> {
        let mut issue = closed_issue(target, deadline)?;
        issue.snapshot.blocked_by = 1;
        Ok(issue)
    }
    fn assigned(target: &IssueRef, deadline: u64) -> Result<FetchedIssue> {
        let mut issue = assigned_issue(target, deadline)?;
        issue.snapshot.blocked_by = 1;
        Ok(issue)
    }

    for (read, reason) in [
        (closed as IssueReader, "ISSUE_CLOSED"),
        (assigned, "ISSUE_ASSIGNED"),
    ] {
        let dir = issue_lab()?;
        let result = issue_round(&dir, 0, read)?;
        assert_eq!(status(dir.path())?, result);
        assert_eq!(
            result["issues"]["list"]["readiness"]["reasons"],
            json!([reason])
        );
        assert_eq!(
            result["issueStates"]["23"],
            json!({"profile":"list","state":"WAITING_FOR_UPDATE","nextCheckAt":START+60})
        );
        assert_eq!(result["reserved"], 0);
    }
    Ok(())
}

#[test]
#[ignore = "requires Quint 0.35.1"]
fn issue_wait_matches_quint() -> Result<()> {
    fn visible(state: &Value) -> String {
        let states = ["23", "24"].map(|n| &state["issueStates"][n]["state"]);
        let delays = ["list", "search"].map(|id| match &state["issueWaits"][id] {
            Value::Null => 0,
            wait => wait["delaySeconds"].as_u64().unwrap(),
        });
        format!(
            "({}, {}, {}, {})",
            json!(states),
            json!(delays),
            state["reserved"],
            state["decision"] == "SUSPENDED"
        )
    }

    fn commit(pick: usize, state: &Value) -> String {
        let names = state["issueReads"].as_array().unwrap();
        let read = ["list", "search"].map(|id| names.iter().any(|name| name == id));
        assert_eq!(names.len(), read.iter().filter(|&&seen| seen).count());
        format!(
            ".expect(reads == {}).then(I::Commit({pick})).expect(visible == {})",
            json!(read),
            visible(state),
        )
    }

    fn dependency(target: &IssueRef, _: u64) -> Result<FetchedIssue> {
        assert_eq!(target.number, 24);
        let mut issue = fetched_issue(target, FREE_TEXT, INITIAL)?;
        issue.snapshot.blocked_by = 1;
        Ok(issue)
    }

    let mut config = issue_config()?;
    config["profiles"][1]["issue"] = json!({"number":24});
    config["issue_retry_seconds"] = json!(1);
    config["issue_retry_max_seconds"] = json!(4);
    let dir = lab(config)?;
    let initial = status(dir.path())?;
    let first = issue_round(&dir, 0, |target, deadline| match target.number {
        23 => closed_issue(target, deadline),
        _ => fetched_issue(target, FREE_TEXT, INITIAL),
    })?;
    let discarded = issue_round(&dir, 1, |target, deadline| match target.number {
        23 => closed_issue(target, deadline),
        _ => unavailable_issue(target, deadline),
    })?;
    assert_eq!(discarded["decision"], "HELD");
    let changed = issue_round(&dir, 2, |target, deadline| match target.number {
        23 => closed_issue(target, deadline),
        _ => dependency(target, deadline),
    })?;
    let unchanged = issue_round(&dir, 3, dependency)?;
    let capped = issue_round(&dir, 4, closed_issue)?;
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let selected = issue_round(&dir, 5, ready_search_issue)?;
    assert_eq!(selected["decision"], "RECONCILE");
    let completed = issue_round(&dir, 6, ready_search_issue)?;
    assert_eq!(completed["next"], START + 8);
    let saturated = issue_round(&dir, 8, closed_issue)?;
    assert_eq!(saturated["next"], START + 12);
    let reset = issue_round(&dir, 12, assigned_issue)?;
    simulate(&dir, json!({"ci_delay":5}))?;
    let last = issue_round(&dir, 13, |target, _| {
        issue_with_body(target, issue_body(), "2026-01-04T00:00:00Z")
    })?;
    let rejected = issue_round(&dir, 14, |target, deadline| {
        let mut issue = closed_issue(target, deadline)?;
        issue.snapshot.updated_at = "2026-01-05T00:00:00Z".into();
        Ok(issue)
    })?;
    assert_eq!(rejected["reason"], "ISSUE_CLOSED");

    let work = tempdir()?;
    fs::copy(
        "src/local/IssueWait.model/IssueWait.qnt",
        work.path().join("IssueWait.qnt"),
    )?;
    let trace = format!(
        r#"module IssueTrace {{
  import IssueWait(N = 2, Cap = 4) as I from "./IssueWait"
  val visible = ([I::State(1), I::State(2)], [I::facts.get(1).delay, I::facts.get(2).delay], I::reserved, I::stopped)
  val reads = [I::ReadIds.contains(1), I::ReadIds.contains(2)]
  run recordedTest = I::init.expect(visible == {initial})
    .then(I::Fetch(1, "edit", true)).then(I::Fetch(2, "edit", true)){first}
    .then(I::Tick).then(I::Fetch(1, "edit", false)).then(I::Discard).expect(visible == {discarded})
    .then(I::Fetch(1, "edit", false)).then(I::Fetch(2, "dependency", true)){changed}
    .then(I::Tick).then(I::Fetch(2, "dependency", false)){unchanged}
    .then(I::Tick).then(I::Fetch(1, "edit", false)){capped}
    .then(I::Tick).then(I::Fetch(2, "ready", true)){selected}
    .then(I::SendMerge).then(I::Settle).expect(visible == {completed})
    .then(I::Tick).then(I::Tick).then(I::Tick)
    .then(I::Fetch(1, "edit", false)){saturated}
    .then(I::Tick).then(I::Tick).then(I::Tick).then(I::Tick)
    .then(I::Fetch(1, "edit", true)){reset}
    .then(I::Tick).then(I::Fetch(1, "ready", true)){last}
    .then(I::Reject).expect(visible == {rejected})
}}"#,
        initial = visible(&initial),
        first = commit(0, &first),
        discarded = visible(&discarded),
        changed = commit(0, &changed),
        unchanged = commit(0, &unchanged),
        capped = commit(0, &capped),
        selected = commit(2, &selected),
        completed = visible(&completed),
        saturated = commit(0, &saturated),
        reset = commit(0, &reset),
        last = commit(1, &last),
        rejected = visible(&rejected),
    );
    fs::write(work.path().join("IssueTrace.qnt"), &trace)?;
    let output = std::process::Command::new("quint")
        .current_dir(work.path())
        .args([
            "test",
            "IssueTrace.qnt",
            "--backend=typescript",
            "--seed=42",
            "--out=result.json",
        ])
        .output()
        .context("Quint 0.35.1")?;
    let result: Value = serde_json::from_slice(
        &fs::read(work.path().join("result.json"))
            .with_context(|| String::from_utf8_lossy(&output.stderr).into_owned())?,
    )?;
    ensure!(
        output.status.success()
            && result["passed"] == json!(["recordedTest"])
            && ["errors", "failed", "ignored"]
                .iter()
                .all(|key| result[key].as_array().is_some_and(Vec::is_empty)),
        "IssueWait failed {}, errors {}, ignored {}\n{}\n{trace}",
        result["failed"],
        result["errors"],
        result["ignored"],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
