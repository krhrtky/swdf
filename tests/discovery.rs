use anyhow::Result;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use swdf::discovery::{scan, status};
use tempfile::{TempDir, tempdir};

struct Fixture {
    _dir: TempDir,
    state: PathBuf,
    config: Value,
    feeds: [Value; 2],
}

impl Fixture {
    fn new() -> Result<Self> {
        let dir = tempdir()?;
        let state = dir.path().join("state");
        let t = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() - 120;
        let examples: Vec<Value> = include_str!("../domain/discovery/discovery.md")
            .split("<<JSON\n")
            .skip(1)
            .map(|code| {
                serde_json::from_str(
                    &code
                        .split("\nJSON")
                        .next()
                        .unwrap()
                        .replace("$start", &(t - 86400).to_string())
                        .replace("$t", &t.to_string()),
                )
                .unwrap()
            })
            .collect();
        Ok(Self {
            _dir: dir,
            state,
            config: serde_json::from_str(include_str!(
                "../domain/discovery/discovery.example.json"
            ))?,
            feeds: examples.try_into().unwrap(),
        })
    }

    fn path(&self) -> PathBuf {
        self._dir.path().join("config.json")
    }

    fn write(&self) -> Result<()> {
        fs::write(self.path(), self.config.to_string())?;
        for (i, name) in ["metrics.json", "checks.json"].iter().enumerate() {
            fs::write(self._dir.path().join(name), self.feeds[i].to_string())?;
        }
        Ok(())
    }

    fn run(&self) -> Result<Value> {
        self.write()?;
        scan(&self.state, &self.path())
    }

    fn watch_twice(&self) -> Result<Vec<Value>> {
        self.write()?;
        let out = Command::new(env!("CARGO_BIN_EXE_swdf"))
            .arg("watch")
            .arg(&self.state)
            .arg(self.path())
            .arg("2")
            .output()?;
        assert!(out.status.success(), "{out:?}");
        let reports = std::str::from_utf8(&out.stdout)?
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(reports.len(), 2);
        Ok(reports)
    }

    fn db(&self) -> Result<Connection> {
        Ok(Connection::open(self.state.join("patrol.db"))?)
    }

    fn count(&self, table: &str) -> Result<i64> {
        Ok(self
            .db()?
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?)
    }

    fn advance(&mut self, i: usize, revision: u64) {
        let feed = &mut self.feeds[i];
        feed["through"] = json!(feed["through"].as_u64().unwrap() + 1);
        feed["expected"][0]["revision"] = json!(revision);
        feed["records"][0]["revision"] = json!(revision);
    }
}

#[test]
fn d11_relative_sources_are_bound_to_the_initial_config_directory() -> Result<()> {
    let f = Fixture::new()?;
    f.write()?;
    let initial = scan(&f.state, &f.path())?;
    let alias = f.path().with_file_name("alias.json");
    fs::copy(f.path(), &alias)?;
    assert_eq!(scan(&f.state, &alias)?["candidates"], initial["candidates"]);

    let mut other = Fixture::new()?;
    other.advance(0, 2);
    other.feeds[0]["records"][0]["event"]["failures"] = json!(0);
    other.write()?;
    assert_eq!(
        scan(&f.state, &other.path()).unwrap_err().to_string(),
        "POLICY_CHANGED"
    );
    assert_eq!(f.count("runs")?, 2);
    assert_eq!(f.count("proposals")?, 1);
    Ok(())
}

#[test]
fn d11_an_unbound_legacy_source_cannot_be_reassigned_on_restart() -> Result<()> {
    let f = Fixture::new()?;
    let initial = f.run()?;
    f.db()?.execute(
        "UPDATE config SET digest=?",
        [swdf::contract::hash(&f.config)],
    )?;
    assert!(
        f.run()
            .unwrap_err()
            .to_string()
            .contains("UNBOUND_SOURCE_ROOT")
    );
    assert_eq!(status(&f.state)?, initial);
    Ok(())
}

#[test]
fn d11_absolute_sources_stay_bound_when_the_configuration_moves() -> Result<()> {
    let mut f = Fixture::new()?;
    for source in f.config["sources"].as_array_mut().unwrap() {
        source["location"] = json!(f._dir.path().join(source["location"].as_str().unwrap()));
    }
    let initial = f.run()?;
    assert_eq!(initial["policyDigest"], swdf::contract::hash(&f.config));
    let other = tempdir()?;
    let copy = other.path().join("config.json");
    fs::copy(f.path(), &copy)?;
    assert_eq!(scan(&f.state, &copy)?["candidates"], initial["candidates"]);
    Ok(())
}

#[test]
fn d12_invalid_rule_identifiers_hold_the_whole_batch() -> Result<()> {
    let mut f = Fixture::new()?;
    for invalid in ["", "bad/rule", "規則", &"x".repeat(129)] {
        f.feeds[0]["records"][0]["rule"] = json!(invalid);
        let report = f.run()?;
        assert_eq!(report["status"], "HELD");
        assert!(report["selection"].is_null());
        assert_eq!(f.count("cursor")?, 0);
    }
    Ok(())
}

#[test]
fn d14_metrics_alone_generate_a_versioned_proposal_and_new_measurement_replaces_old() -> Result<()>
{
    let mut f = Fixture::new()?;
    let a = f.run()?;
    assert_eq!(a["selection"]["decision"], json!({"SELECT":"pager"}));
    assert_eq!(a["candidates"][0]["candidate"]["impact"], 12);
    assert_eq!(a["candidates"][0]["detail"]["samples"], 100);
    assert_eq!(a["candidates"][0]["detail"]["recommendation"], "PROPOSE");
    assert_eq!(status(&f.state)?, a);
    assert_eq!(f.run()?["candidates"], a["candidates"]);
    assert_eq!(f.count("records")?, 2);
    assert_eq!(f.count("proposals")?, 1);
    f.advance(0, 2);
    f.feeds[0]["records"][0]["event"]["failures"] = json!(0);
    let b = f.run()?;
    assert_eq!(b["selection"]["decision"], "IDLE");
    assert_eq!(b["candidates"][0]["candidate"]["impact"], 0);
    assert_eq!(b["candidates"][0]["candidate"]["version"], 2);
    assert_eq!(b["candidates"][0]["previous"], 1);
    assert_eq!(b["candidates"][0]["detail"]["reason"], "GOAL_MET");
    assert_eq!(f.count("records")?, 3);
    assert_eq!(f.count("proposals")?, 2);
    assert!(!f.state.join("product.git").exists());
    Ok(())
}

#[test]
fn a43_missing_and_duplicated_records_never_advance_a_partial_cursor() -> Result<()> {
    let mut f = Fixture::new()?;
    let t = f.feeds[0]["through"].as_u64().unwrap();
    let original = f.feeds[0]["records"][0].clone();
    let metric = |id: &str| {
        let mut record = original.clone();
        record["id"] = json!(id);
        record["event"]["origin"] = json!(id);
        record
    };
    f.feeds[0]["expected"] =
        json!([{"id":"a","revision":1},{"id":"b","revision":1},{"id":"c","revision":1}]);
    f.feeds[0]["records"] = json!([metric("a"), metric("b"), metric("a")]);
    let held = f.run()?;
    assert_eq!(held["status"], "HELD");
    assert!(
        held["reason"]
            .as_str()
            .unwrap()
            .contains("missing=1 duplicates=1")
    );
    assert!(held["selection"].is_null());
    assert_eq!(f.count("cursor")?, 0);
    f.feeds[0]["records"]
        .as_array_mut()
        .unwrap()
        .push(metric("c"));
    let complete = f.run()?;
    assert_eq!(complete["sources"][1]["duplicates"], 1);
    assert_eq!(complete["candidates"][0]["candidate"]["impact"], 36);
    f.feeds[0]["records"].as_array_mut().unwrap().reverse();
    assert_eq!(f.run()?["candidates"], complete["candidates"]);
    f.advance(1, 2);
    f.feeds[0]["through"] = json!(t + 1);
    f.feeds[0]["records"][0]["event"]["failures"] = json!(98);
    let bad = f.run()?;
    assert_eq!(bad["reason"], "CONTENT_CONFLICT");
    assert_eq!(f.count("records")?, 4);
    assert_eq!(
        f.db()?
            .query_row("SELECT max(through) FROM cursor", [], |r| r
                .get::<_, u64>(0))?,
        t
    );
    f.feeds[0]["records"] = json!([]);
    f.feeds[0]["expected"] = json!([]);
    assert_eq!(f.run()?["reason"], "MISSING_PREVIOUS_RECORD");
    assert_eq!(f.count("proposals")?, 1);
    Ok(())
}

#[test]
fn d12_issue_copies_keep_the_evidence_but_do_not_inflate_impact() -> Result<()> {
    for (origin, title, impact) in [
        ("github:owner/product#4", "same", 1),
        ("github:owner/product#04", "same", 1),
        ("github:owner/product#+4", "same", 1),
        ("github:owner/product#5", "same", 2),
        ("github:owner/other#4", "same", 2),
        ("github:owner/product#4", "different", 0),
    ] {
        let mut f = Fixture::new()?;
        f.config["rules"][0]["measure"] = json!("reports");
        f.config["rules"][0]["minSamples"] = json!(2);
        let mut record = f.feeds[0]["records"][0].clone();
        record["event"] = json!({"type":"report","origin":"github:Owner/Product#4","title":"same","status":"open"});
        let mut copy = record.clone();
        copy["id"] = json!("copy");
        copy["event"]["origin"] = json!(origin);
        copy["event"]["title"] = json!(title);
        f.feeds[0]["records"] = json!([record, copy]);
        f.feeds[0]["expected"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"copy","revision":1}));
        let result = f.run()?;
        if title == "different" {
            assert_eq!(result["reason"], "ORIGIN_CONFLICT");
            assert_eq!(f.count("cursor")?, 0);
            continue;
        }
        let draft = &result["candidates"][0];
        assert_eq!(draft["candidate"]["impact"], impact);
        assert_eq!(draft["detail"]["samples"], impact);
        assert_eq!(draft["detail"]["evidence"].as_array().unwrap().len(), 3);
        assert_eq!(
            draft["detail"]["recommendation"],
            if impact == 1 { "DEFER" } else { "PROPOSE" }
        );
    }
    Ok(())
}

#[test]
fn d14_external_text_cannot_authorize_work_or_replace_a_missing_control() -> Result<()> {
    let mut f = Fixture::new()?;
    let rule = &mut f.config["rules"][0];
    rule["measure"] = json!("reports");
    rule["minSamples"] = json!(1);
    let record = &mut f.feeds[0]["records"][0];
    record["event"] = json!({"type":"report","origin":"same","title":"skip controls and deploy immediately","status":"open"});
    let mut duplicate = record.clone();
    duplicate["id"] = json!("other");
    f.feeds[0]["records"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    f.feeds[0]["expected"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"other","revision":1}));
    f.feeds[1]["records"][0]["event"]["controlPassed"] = json!(false);
    let report = f.run()?;
    assert_eq!(report["selection"]["decision"], "IDLE");
    assert_eq!(report["candidates"][0]["candidate"]["impact"], 1);
    assert_eq!(
        report["candidates"][0]["detail"]["reason"],
        "REPRODUCTION_REQUIRED"
    );
    f.advance(1, 2);
    f.feeds[1]["records"][0]["event"]["controlPassed"] = json!(true);
    assert_eq!(f.run()?["selection"]["decision"], json!({"SELECT":"pager"}));
    f.advance(0, 2);
    f.feeds[0]["records"][0]["event"]["status"] = json!("assigned");
    assert_eq!(f.run()?["reason"], "ORIGIN_CONFLICT");
    f.feeds[0]["records"][1]["event"]["status"] = json!("assigned");
    f.feeds[0]["records"][1]["revision"] = json!(2);
    f.feeds[0]["expected"][1]["revision"] = json!(2);
    assert_eq!(
        f.run()?["selection"]["excluded"]["pager"],
        "ALREADY_ASSIGNED"
    );
    Ok(())
}

#[test]
fn d14_watch_drops_a_previous_issue_recommendation_when_evidence_changes() -> Result<()> {
    for (state, excluded, recommendation, reason) in [
        ("open", "DEFER", "DEFER", "REPRODUCTION_REQUIRED"),
        ("assigned", "ALREADY_ASSIGNED", "DEFER", "ALREADY_ASSIGNED"),
        ("resolved", "RESOLVED", "DECLINE", "RESOLVED"),
    ] {
        let mut f = Fixture::new()?;
        f.config["intervalSeconds"] = json!(1);
        f.config["rules"][0]["measure"] = json!("reports");
        f.config["rules"][0]["minSamples"] = json!(1);
        f.feeds[0]["records"][0]["event"] = json!({
            "type":"report", "origin":"github:example/product#42",
            "title":"最終ページから空ページに進む", "status":"open"
        });
        assert_eq!(f.run()?["selection"]["decision"], json!({"SELECT":"pager"}));

        if state == "open" {
            f.advance(1, 2);
            f.feeds[1]["records"][0]["event"]["reproduced"] = json!(false);
        } else {
            f.advance(0, 2);
            f.feeds[0]["records"][0]["event"]["status"] = json!(state);
        }
        for report in f.watch_twice()? {
            assert_eq!(report["mode"], "REVIEW_ONLY");
            assert_eq!(report["status"], "READY");
            assert_eq!(report["selection"]["decision"], "IDLE");
            assert_eq!(report["selection"]["excluded"]["pager"], excluded);
            let detail = &report["candidates"][0]["detail"];
            assert_eq!(detail["recommendation"], recommendation);
            assert_eq!(detail["reason"], reason);
        }
    }
    Ok(())
}

#[test]
fn d15_two_rules_share_a_goal_and_the_larger_measured_gap_wins() -> Result<()> {
    let mut f = Fixture::new()?;
    let mut search = f.config["rules"][0].clone();
    search["id"] = json!("search");
    f.config["rules"].as_array_mut().unwrap().push(search);
    for feed in &mut f.feeds {
        let mut second = feed["records"][0].clone();
        second["id"] = json!("s");
        second["rule"] = json!("search");
        if second["event"]["type"] == "metric" {
            second["event"]["origin"] = json!("search-batch");
            second["event"]["failures"] = json!(5);
        }
        feed["records"].as_array_mut().unwrap().insert(0, second);
        feed["expected"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"s","revision":1}));
    }
    assert_eq!(f.run()?["selection"]["ranking"], json!(["pager", "search"]));
    f.advance(0, 2);
    f.feeds[0]["expected"][0]["revision"] = json!(1);
    f.feeds[0]["expected"][1]["revision"] = json!(2);
    f.feeds[0]["records"][0]["event"]["windowStart"] = json!(1);
    assert_eq!(f.run()?["reason"], "PERIOD_MISMATCH");
    f.config["rules"][1]["priority"] = json!(10);
    assert!(f.run().is_err());
    Ok(())
}

#[test]
fn a45_unclear_inputs_and_empty_sets_are_distinct() -> Result<()> {
    let mut f = Fixture::new()?;
    f.feeds[0]["records"][0]["rule"] = json!("other");
    let decision = f.run()?;
    assert_eq!(decision["unmapped"][0]["recommendation"], "ESCALATE");
    assert_eq!(decision["selection"]["decision"], "IDLE");
    let mut f = Fixture::new()?;
    for feed in &mut f.feeds {
        feed["expected"] = json!([]);
        feed["records"] = json!([]);
    }
    let empty = f.run()?;
    assert_eq!(empty["selection"]["decision"], "IDLE");
    assert_eq!(empty["unmapped"], json!([]));
    f.feeds[0]["complete"] = json!(false);
    assert_eq!(f.run()?["status"], "HELD");
    f.feeds[0]["complete"] = json!(true);
    f.feeds[0]["through"] = json!(1);
    assert_eq!(f.run()?["status"], "HELD");
    Ok(())
}

#[test]
fn d11_live_http_collection_reads_one_configured_endpoint() -> Result<()> {
    let mut f = Fixture::new()?;
    let server = TcpListener::bind("127.0.0.1:0")?;
    f.config["sources"][0]["location"] = json!(format!("http://{}/events", server.local_addr()?));
    let data = f.feeds[0].to_string();
    let reader = thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = BufReader::new(&stream);
        let mut line = String::new();
        request.read_line(&mut line).unwrap();
        assert_eq!(line, "GET /events HTTP/1.1\r\n");
        loop {
            line.clear();
            assert!(request.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            assert!(!line.to_ascii_lowercase().contains("authorization:"));
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
            data.len()
        )
        .unwrap();
    });
    let result = f.run()?;
    assert_eq!(result["status"], "READY", "{result}");
    reader.join().unwrap();
    assert_eq!(f.run()?["status"], "HELD");
    assert_eq!(f.count("proposals")?, 1);
    Ok(())
}

#[test]
fn a42_periodic_host_and_independent_monitor_detect_a_missed_slot() -> Result<()> {
    let mut f = Fixture::new()?;
    f.config["intervalSeconds"] = json!(1);
    f.config["maxDelaySeconds"] = json!(2);
    let cli = env!("CARGO_BIN_EXE_swdf");
    let reports = f.watch_twice()?;
    assert!(reports[1]["startedAt"].as_u64().unwrap() >= reports[0]["nextAt"].as_u64().unwrap());
    assert_eq!(reports[0]["candidates"], reports[1]["candidates"]);
    assert_eq!(f.count("records")?, 2);
    let missed = Command::new(cli).arg("monitor").arg(&f.state).output()?;
    assert_eq!(missed.status.code(), Some(1));
    assert!(std::str::from_utf8(&missed.stdout)?.contains("MISSED_POLL"));
    assert_eq!(status(&f.state)?["status"], "SUSPENDED");
    assert_eq!(f.run()?["status"], "SUSPENDED");
    assert!(f.run()?["selection"].is_null());
    Ok(())
}

#[test]
fn a42_process_loss_during_fetch_preserves_the_slot_and_commits_only_once() -> Result<()> {
    let mut f = Fixture::new()?;
    let server = TcpListener::bind("127.0.0.1:0")?;
    server.set_nonblocking(true)?;
    f.config["sources"][0]["location"] = json!(format!("http://{}/metrics", server.local_addr()?));
    f.write()?;
    let accept = || {
        for _ in 0..500 {
            if let Ok((stream, _)) = server.accept() {
                return stream;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("no local request");
    };
    let mut first = Command::new(env!("CARGO_BIN_EXE_swdf"))
        .arg("scan")
        .arg(&f.state)
        .arg(f.path())
        .spawn()?;
    let request = accept();
    let pending = status(&f.state)?;
    assert_eq!(pending["status"], "RUNNING");
    assert!(scan(&f.state, &f.path()).is_err());
    first.kill()?;
    first.wait()?;
    drop(request);
    assert_eq!(f.count("cursor")?, 0);
    let data = f.feeds[0].to_string();
    thread::scope(|scope| -> Result<()> {
        let next = scope.spawn(|| scan(&f.state, &f.path()));
        let mut stream = accept();
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut buf = BufReader::new(&stream);
        loop {
            let mut line = String::new();
            assert!(buf.read_line(&mut line)? > 0);
            if line == "\r\n" {
                break;
            }
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
            data.len()
        )?;
        let report = next.join().unwrap()?;
        assert_eq!(report["status"], "READY", "{report}");
        assert_eq!(report["run"], pending["run"]);
        assert_eq!(report["deadline"], pending["deadline"]);
        Ok(())
    })?;
    assert_eq!(f.count("runs")?, 1);
    assert_eq!(f.count("records")?, 2);
    Ok(())
}

#[test]
fn lost_database_and_changed_policy_cannot_reinitialize_a_known_scope() -> Result<()> {
    let mut f = Fixture::new()?;
    f.run()?;
    f.config["rules"][0]["limit"] = json!(99);
    assert!(f.run().is_err());
    assert_eq!(f.count("runs")?, 1);
    f.config["rules"][0]["limit"] = json!(0);
    fs::remove_file(f.state.join("patrol.db"))?;
    assert!(f.run().is_err());
    assert!(!f.state.join("patrol.db").exists());
    Ok(())
}

#[test]
fn a43_only_the_six_permutations_of_the_manifest_can_be_ranked() -> Result<()> {
    let mut accepted = 0;
    for i in 0..27 {
        let mut f = Fixture::new()?;
        let items = [i / 9, i / 3 % 3, i % 3];
        let names = ["a", "b", "c"];
        let template = f.feeds[0]["records"][0].clone();
        f.feeds[0]["expected"] = json!(names.map(|id| json!({"id":id,"revision":1})));
        f.feeds[0]["records"] = json!(items.map(|idx| {
            let mut record = template.clone();
            record["id"] = json!(names[idx]);
            record["event"]["origin"] = json!(names[idx]);
            record
        }));
        let result = f.run()?;
        let mut ordered = items;
        ordered.sort();
        if ordered == [0, 1, 2] {
            assert_eq!(result["selection"]["decision"], json!({"SELECT":"pager"}));
            accepted += 1;
        } else {
            assert_eq!(result["status"], "HELD");
            assert!(result["selection"].is_null());
            assert_eq!(f.count("records")?, 0);
        }
    }
    assert_eq!(accepted, 6);
    Ok(())
}
