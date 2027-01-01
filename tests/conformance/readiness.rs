use super::{check, example, quint_set};
use anyhow::Result;
use serde_json::{Value, json};
use std::fmt::Write;
use swdf::readiness::{Facts, Finding, Head, Stage, diagnose, may_inspect};

fn compare(body: &mut String, stage: Stage, faults: &[&str]) -> Result<()> {
    use Finding::*;
    let mut order = example()["order"].take();
    let mut findings = Vec::new();
    for &fault in faults {
        match fault {
            "missing" | "self" | "scope" | "target" | "base" | "moved" => {}
            "malformed" => order["extra"] = json!(true),
            "conflict" => order["criteria"][1]["given"] = order["criteria"][0]["given"].clone(),
            "collision" => findings.push(KeyConflict),
            "held" => findings.push(Held),
            "expression" => findings.push(ProfileMismatch),
            "fixed" => findings.push(NotReproduced),
            "regression" => findings.push(Regression),
            "defer" => findings.push(Defer),
            "escalate" => findings.push(Escalate),
            "decline" => findings.push(Decline),
            "stop" => findings.push(Stopped),
            "pending" => findings.push(Pending),
            "expired" => findings.push(Expired),
            "unavailable" => findings.push(Unavailable),
            "busy" => findings.push(Busy),
            _ => unreachable!("{fault}"),
        }
    }
    let ledger: &[&str] = match stage {
        Stage::Proposed => &[],
        Stage::Adopted => &["adopted"],
        Stage::SignatureRequested => &["adopted", "requested"],
        Stage::Approved => &["adopted", "requested", "approved"],
        Stage::AwaitingSubmission => unreachable!(),
    };
    for viewer in ["requester", "denied"] {
        let f = Facts {
            proposal: "PAGER",
            version: 2,
            visible: viewer != "denied",
            stage,
            order: (!faults.contains(&"missing")).then_some(&order),
            repo: 101,
            target: if faults.contains(&"target") {
                "other"
            } else {
                "main"
            },
            factory_repo: if faults.contains(&"self") { 101 } else { 999 },
            allowed_files: if faults.contains(&"scope") {
                &[]
            } else {
                &["src/pager.ts"]
            },
            head: (!faults.contains(&"base")).then_some(Head {
                base: if faults.contains(&"moved") {
                    "other"
                } else {
                    order["base"].as_str().unwrap()
                },
                observed_at: 100,
                config_matches: true,
            }),
            now: 159,
            next_at: Some(459),
            findings: &findings,
            profile_checked: true,
            reproduction_checked: true,
            plan_checked: true,
        };
        let result = diagnose(&f);
        let diagnostics = result["diagnostics"].as_array().unwrap();
        let codes = diagnostics
            .iter()
            .map(|d| d["code"].as_str().unwrap())
            .collect::<Vec<_>>();
        let next = &result["nextAction"];
        let schedule = match next.get("nextAt") {
            Some(timestamp) => format!("Set({})", timestamp.as_u64().unwrap()),
            None => "Set()".to_owned(),
        };
        let action = |key: &str| next[key].as_str().unwrap_or("");
        let skipped = result["unchecked"]
            .as_array()
            .unwrap()
            .contains(&Value::from("BASE_EXPRESSION"));
        let id = format!("{stage:?}_{}", faults.join("_"));
        writeln!(
            body,
            r#"
          run compare{id}_{viewer}Test = Setup({},{}).then(Diagnose("{viewer}"))
            .expect(and {{
              DisplayStage == {}, Status == {}, gitRead == {},
              CanRequestApproval == {}, CanAdmit == {},
              Diagnostics == {}, Diagnostics.size() == {},
              Unchecked.contains("BASE_EXPRESSION") == {skipped},
              NextAction == ("{}", "{}", "{}"), NextAt(Set(459)) == {schedule}
            }})"#,
            quint_set(ledger),
            quint_set(faults),
            result["stage"],
            result["status"],
            may_inspect(&f),
            result["canRequestApproval"],
            result["canAdmit"],
            quint_set(&codes),
            codes.len(),
            action("code"),
            action("actor"),
            action("trigger")
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires Quint 0.35.1"]
fn individual_diagnoses_match_quint() -> Result<()> {
    let mut body = String::from(
        r#"
        import Readiness.* from "./Readiness"
        action Setup(l: Set[str], f: Set[str]): bool = all {
          route' = "individual", revision' = 2, facts' = f, ledger' = l,
          viewer' = "none", gitRead' = false, checkedRevision' = 0,
        }
    "#,
    );
    let mut count = 0;
    for fault in [
        "missing",
        "malformed",
        "conflict",
        "scope",
        "self",
        "target",
        "base",
        "moved",
        "expression",
        "collision",
        "held",
        "defer",
        "escalate",
        "decline",
        "fixed",
        "regression",
    ] {
        let stage = if matches!(fault, "fixed" | "regression") {
            Stage::Adopted
        } else {
            Stage::Proposed
        };
        compare(&mut body, stage, &[fault])?;
        count += 1;
    }
    for stage in [
        Stage::Proposed,
        Stage::Adopted,
        Stage::SignatureRequested,
        Stage::Approved,
    ] {
        let mut faults = vec!["stop", "pending", "expired", "unavailable"];
        if stage == Stage::Approved {
            faults.push("busy");
        }
        for mask in 0..1 << faults.len() {
            let subset = faults
                .iter()
                .enumerate()
                .filter_map(|(i, &fault)| (mask & (1 << i) != 0).then_some(fault))
                .collect::<Vec<_>>();
            compare(&mut body, stage, &subset)?;
            count += 1;
        }
    }
    assert_eq!(count, 96);
    check(&["domain/admission/Readiness.qnt"], &body, count * 2)?;
    Ok(())
}
