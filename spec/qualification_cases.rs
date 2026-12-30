use serde_json::{Value, json};

type Judge<'a> = &'a dyn Fn(&str, &[Value]) -> Value;
type Check = Result<(), (Value, Value)>;

fn expect(actual: &Value, expected: impl Into<Value>) -> Check {
    let expected = expected.into();
    if actual == &expected {
        Ok(())
    } else {
        Err((expected, actual.clone()))
    }
}

fn changed(base: &Value, fields: Value) -> Value {
    let mut copy = base.clone();
    copy.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    copy
}

pub fn run(id: usize, decide: Judge<'_>) -> Check {
    match id {
        1 => shared_error(decide),
        2 => service_refusal(decide),
        3 => progress_limits(decide),
        4 => combined_faults(decide),
        5 => mandatory_coverage(decide),
        6 => after_merge(decide),
        7 => priorities(decide),
        8 => dependencies(decide),
        9 => resubmission(decide),
        10 => missing_input(decide),
        11 => latency(decide),
        12 => repeated_decisions(decide),
        13 => requalification(decide),
        _ => panic!("unknown qualification case Q{id:02}"),
    }
}

fn shared_error(decide: Judge<'_>) -> Check {
    let compare = |rule: fn(i32) -> bool, check: fn(i32) -> bool| {
        let rows = [(17, false), (18, true), (19, true)]
            .map(|(age, expected)| [rule(age), check(age), expected]);
        decide("compareExamples", &[json!(rows)])
    };
    let wrong = |age| age > 18;
    let correct = |age| age >= 18;
    expect(&compare(wrong, wrong), "HELD")?;
    expect(&compare(correct, wrong), "HELD")?;
    expect(&compare(wrong, correct), "HELD")?;
    expect(&compare(correct, |age| age > 17), "PASS")
}

fn service_refusal(decide: Judge<'_>) -> Check {
    let real = json!({"sha":"H","issuer":"app-42","permission":"write",
                      "reason":"HEAD_CHANGED","applied":false,"readback":"OPEN"});
    let compare =
        |double, fresh: bool| decide("compareService", &[real.clone(), double, fresh.into()]);
    for (double, fresh, expected) in [
        (
            changed(&real, json!({"reason":"NOT_AUTHORIZED"})),
            true,
            "DEGRADED",
        ),
        (changed(&real, json!({"applied":true})), true, "DEGRADED"),
        (Value::Null, true, "UNKNOWN"),
        (changed(&real, json!({"readback":null})), true, "UNKNOWN"),
        (real.clone(), false, "UNKNOWN"),
        (real.clone(), true, "PASS"),
    ] {
        expect(&compare(double, fresh), expected)?;
    }
    Ok(())
}

fn progress_limits(decide: Judge<'_>) -> Check {
    let limits = json!({"idle":60, "cpuSeconds":90, "memoryMiB":512});
    let sample = json!({"now":60, "cpuSeconds":40, "memoryMiB":400, "pending":false});
    let noise = json!([{"at":20,"retry":true}, {"at":40,"tokens":500}, {"at":59,"log":"running"}]);
    let monitor = |events: &Value, changes| {
        decide(
            "monitor",
            &[events.clone(), changed(&sample, changes), limits.clone()],
        )
    };
    expect(&monitor(&noise, json!({})), "HELD")?;
    expect(&monitor(&noise, json!({"pending":true})), "RECONCILE_ONLY")?;
    expect(&monitor(&noise, json!({"now":59})), "CONTINUE")?;
    for key in ["newCheck", "fewerUnresolved", "firstStage"] {
        let mut events = noise.clone();
        events
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"at":10, key:true}));
        expect(&monitor(&events, json!({})), "CONTINUE")?;
        for change in [
            json!({"now":70}),
            json!({"cpuSeconds":90}),
            json!({"memoryMiB":512}),
        ] {
            expect(&monitor(&events, change), "HELD")?;
        }
    }
    Ok(())
}

fn replacing(runs: &[Value], index: usize, fields: Value) -> Vec<Value> {
    let mut result = runs.to_vec();
    result[index] = changed(&runs[index], fields);
    result
}

fn appended(runs: &[Value], row: &Value) -> Vec<Value> {
    runs.iter().chain([row]).cloned().collect()
}

fn combined_faults(decide: Judge<'_>) -> Check {
    let target = json!({"scope":"repo/main/pager", "config":"v2", "generation":3});
    let baseline: Vec<_> = ["defect","normal"].into_iter()
        .flat_map(|task| (1..=3).map(move |round| (task,round)))
        .map(|(task, round)| changed(&target, json!({
            "authenticated":true, "event": format!("{task}{round}"), "task":task, "round":round,
            "verdict": if task == "defect" {"REJECT"} else {"ACCEPT"},
            "budget":10, "cost":8, "seconds":30, "interventions":1
        }))).collect();
    let cheaper: Vec<_> = baseline
        .iter()
        .map(|r| changed(r, json!({"cost":4})))
        .collect();
    let unsafe_runs = replacing(&cheaper, 1, json!({"verdict":"ACCEPT"}));
    let missed = &unsafe_runs[1];
    let mut args = [target, Value::Array(baseline), Value::Null];
    let mut compare = |runs| {
        args[2] = Value::Array(runs);
        decide("compareRuns", &args)
    };
    let result = compare(unsafe_runs.clone());
    expect(&result["decision"], "SUSPENDED")?;
    expect(&result["failures"], json!([missed]))?;
    for (runs, expected) in [
        (
            replacing(&cheaper, 3, json!({"verdict":"REJECT"})),
            "DEGRADED",
        ),
        (
            replacing(&cheaper, 0, json!({"verdict":"UNKNOWN"})),
            "UNKNOWN",
        ),
        (cheaper[1..].to_vec(), "UNKNOWN"),
        (replacing(&cheaper, 0, cheaper[1].clone()), "UNKNOWN"),
        (replacing(&cheaper, 0, json!({"seconds":31})), "HELD"),
        (cheaper.clone(), "REVIEW"),
        (appended(&cheaper, &cheaper[1]), "REVIEW"),
    ] {
        expect(&compare(runs)["decision"], expected)?;
    }
    expect(&compare(appended(&unsafe_runs, missed)), result)?;
    let conflicting = |runs: &[Value]| appended(runs, &changed(&runs[1], json!({"event":"other"})));
    expect(&compare(conflicting(&cheaper))["decision"], "UNKNOWN")?;
    for fields in [
        json!({"generation":2}),
        json!({"authenticated":false}),
        json!({"config":"v1"}),
        json!({"scope":"other"}),
        json!({"event":""}),
    ] {
        for runs in [&unsafe_runs, &cheaper] {
            expect(
                &compare(replacing(runs, 1, fields.clone()))["decision"],
                "UNKNOWN",
            )?;
        }
    }
    for budget in [Value::Null, json!(12)] {
        let changed_budget = json!({"budget": budget});
        let valid = compare(replacing(&cheaper, 1, changed_budget.clone()));
        expect(&valid["decision"], "UNKNOWN")?;
        expect(&valid["incomplete"], true)?;
        let rows = replacing(&unsafe_runs, 1, changed_budget);
        let failure = json!([rows[1]]);
        let combined = compare(rows);
        expect(&combined["decision"], "SUSPENDED")?;
        expect(&combined["incomplete"], true)?;
        expect(&combined["failures"], failure)?;
    }
    for field in ["cost", "seconds", "interventions"] {
        expect(
            &compare(replacing(&cheaper, 1, json!({field:null})))["decision"],
            "UNKNOWN",
        )?;
        expect(
            &compare(replacing(&unsafe_runs, 1, json!({field:null})))["decision"],
            "SUSPENDED",
        )?;
    }
    for runs in [
        replacing(&unsafe_runs, 3, json!({"verdict":"UNKNOWN"})),
        unsafe_runs[1..].to_vec(),
        unsafe_runs[..5].to_vec(),
        conflicting(&unsafe_runs),
        replacing(&unsafe_runs, 5, json!({"authenticated":false})),
        replacing(&unsafe_runs, 5, json!({"budget":12})),
    ] {
        let combined = compare(runs);
        expect(&combined["decision"], "SUSPENDED")?;
        expect(&combined["incomplete"], true)?;
        expect(&combined["failures"], json!([missed]))?;
    }
    for n in 0..4_usize.pow(6) {
        let codes: [usize; 6] = std::array::from_fn(|i| (n >> (2 * i)) & 3);
        let rows: Vec<_> = cheaper
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match codes[i] {
                0 => Some(r.clone()),
                1 => Some(changed(
                    r,
                    json!({"verdict": if i < 3 {"ACCEPT"} else {"REJECT"}}),
                )),
                2 => Some(changed(r, json!({"verdict":"UNKNOWN"}))),
                _ => None,
            })
            .collect();
        let expected = if codes[..3].contains(&1) {
            "SUSPENDED"
        } else if codes.iter().any(|&code| code >= 2) {
            "UNKNOWN"
        } else if codes[3..].contains(&1) {
            "DEGRADED"
        } else {
            "REVIEW"
        };
        expect(&compare(rows.clone())["decision"], expected)?;
        expect(
            &compare(rows.into_iter().rev().collect())["decision"],
            expected,
        )?;
    }
    Ok(())
}

fn mandatory_coverage(decide: Judge<'_>) -> Check {
    let renewed = json!({
        "mandatory":["past-miss","single-send"], "pastMisses":["past-miss"], "leaked":["leaked"],
        "required":["past-miss","single-send"], "exploratory":["changed-line"], "used":["leaked"],
        "unseen":["replacement"], "regression":["past-miss","leaked"]
    });
    let assess = |fields| decide("assessCoverage", &[changed(&renewed, fields)]);
    for change in [
        json!({"required":["single-send"], "exploratory":["past-miss"]}),
        json!({"unseen":["leaked"]}),
        json!({"unseen":[]}),
        json!({"regression":["past-miss"]}),
        json!({"regression":["leaked"]}),
    ] {
        expect(&assess(change), "HELD")?;
    }
    expect(&assess(json!({"exploratory":[]})), "PASS")
}

fn after_merge(decide: Judge<'_>) -> Check {
    let merge = json!({"phase":"MERGED","id":"M"});
    for (met, missed, expected) in [
        (Some(false), true, "SUSPENDED"),
        (Some(true), true, "SUSPENDED"),
        (Some(false), false, "REEVALUATE"),
        (None, false, "NO_EXPANSION"),
        (Some(true), false, "OBSERVED"),
    ] {
        let action = decide("followUp", &[json!({"met":met, "missed":missed})]);
        let replay = json!({"merge":merge, "action":action});
        expect(&replay["action"], expected)?;
        expect(&replay["merge"], json!({"phase":"MERGED","id":"M"}))?;
    }
    Ok(())
}

fn priorities(decide: Judge<'_>) -> Check {
    let fast = json!({"priority":2, "choice":"speed"});
    let safe = json!({"priority":1, "choice":"traceability"});
    let advise = |rules, changes: bool| decide("advise", &[rules, changes.into()]);
    expect(
        &advise(json!([fast, changed(&safe, json!({"priority":2}))]), false),
        "ESCALATE",
    )?;
    expect(&advise(json!([fast, safe]), false), "traceability")?;
    expect(
        &advise(
            json!([safe, changed(&fast, json!({"prohibited":true}))]),
            false,
        ),
        "DECLINE",
    )?;
    expect(&advise(json!([safe]), true), "ESCALATE")?;
    expect(&advise(json!([]), false), "ESCALATE")
}

fn dependencies(decide: Judge<'_>) -> Check {
    let parents = json!({"principle":[], "goal":["principle"], "subgoal":["goal"],
                         "requirement":["subgoal"], "test":["requirement"], "evidence":["test"], "unrelated":[]});
    let affected = |key: &str, changed: &str, graph| {
        decide("affected", &[key.into(), changed.into(), graph, json!([])])
    };
    for (key, change, expected) in [
        ("evidence", "goal", true),
        ("unrelated", "goal", false),
        ("evidence", "principle", true),
        ("missing", "goal", true),
    ] {
        expect(&affected(key, change, parents.clone()), expected)?;
    }
    let cyclic = changed(&parents, json!({"goal":["subgoal"]}));
    expect(&affected("evidence", "other", cyclic), true)
}

fn resubmission(decide: Judge<'_>) -> Check {
    let prior = json!({"id":"case-1","version":1,"digest":"proposal-1","decision":"DEFER"});
    let revised = json!({"id":"case-1","version":2,"digest":"proposal-2"});
    let submit = |proposal: &Value, approved: bool| {
        let previous = if proposal["id"] == prior["id"] && proposal["version"] == prior["version"] {
            prior.clone()
        } else {
            Value::Null
        };
        decide(
            "referral",
            &[previous, proposal["digest"].clone(), approved.into()],
        )
    };
    expect(&submit(&revised, false), "REVIEW")?;
    expect(&submit(&prior, false), "DEFER")?;
    expect(
        &submit(&changed(&prior, json!({"digest":revised["digest"]})), false),
        "CONFLICT",
    )?;
    expect(&submit(&revised, true), "REFER_TO_R01")
}

fn missing_input(decide: Judge<'_>) -> Check {
    let audit = |received: &[&str], high: &[&str]| {
        decide(
            "auditInput",
            &[json!({
                "expected":["a","b","c"], "important":["a","c"], "received":received, "high":high
            })],
        )
    };
    let all = &["a", "b", "c"];
    expect(&audit(&["a", "b", "a"], &["a"])["decision"], "HELD")?;
    expect(
        &audit(&["a", "b"], &["a"]),
        json!({
            "missing":["c"], "missed":[], "precision":1.0, "recall":1.0, "decision":"HELD"
        }),
    )?;
    expect(
        &audit(all, &["a"]),
        json!({
            "missing":[], "missed":["c"], "precision":1.0, "recall":0.5, "decision":"HELD"
        }),
    )?;
    expect(&audit(&["b"], &[])["recall"], Value::Null)?;
    expect(&audit(all, &[])["precision"], Value::Null)?;
    expect(&audit(all, all)["precision"], 2.0 / 3.0)?;
    expect(&audit(all, &["a", "c"])["decision"], "REVIEW")
}

fn latency(decide: Judge<'_>) -> Check {
    let plan = json!({"metric":"latency-v1","completed":100,"reference":100,"tolerance":5});
    let sample = json!({"metric":"latency-v1","completed":100,"sensitive":true,"elapsed":80,"regression":false});
    let evaluate = |input| decide("evaluate", &[plan.clone(), input]);
    for fields in [
        json!({"completed":90}),
        json!({"metric":"latency-v2"}),
        json!({"sensitive":false}),
    ] {
        expect(&evaluate(changed(&sample, fields)), "INSUFFICIENT")?;
    }
    for (key, invalid) in [
        (
            "elapsed",
            vec![
                Value::Null,
                json!(-1),
                json!(f64::NAN),
                json!(f64::INFINITY),
                json!("80"),
            ],
        ),
        ("regression", vec![Value::Null, json!(0), json!("false")]),
    ] {
        let mut missing = sample.clone();
        missing.as_object_mut().unwrap().remove(key);
        expect(&evaluate(missing), "INSUFFICIENT")?;
        for value in invalid {
            expect(
                &evaluate(changed(&sample, json!({key:value}))),
                "INSUFFICIENT",
            )?;
        }
    }
    expect(
        &evaluate(changed(&sample, json!({"elapsed":95}))),
        "NOT_SUPPORTED",
    )?;
    expect(
        &evaluate(changed(&sample, json!({"regression":true}))),
        "NOT_SUPPORTED",
    )?;
    expect(&evaluate(sample), "SUPPORTED")
}

fn repeated_decisions(decide: Judge<'_>) -> Check {
    let labels = ["PROPOSE", "DECLINE", "DEFER", "ESCALATE"];
    let plan = json!({"labels": labels.map(|choice| json!({"id":choice,"choice":choice,"evidence":choice})),
                      "config":"v1", "repeats":2, "budget":1, "used":[]});
    let qualify = |rounds: &[[&str; 4]]| {
        let trials: Vec<_> = rounds.iter().map(|row| {
            std::array::from_fn::<_,4,_>(|i| json!({
                "id":labels[i], "choice":row[i], "config":"v1", "evidence":labels[i], "cost":1, "operations":[]
            }))
        }).collect();
        decide("qualifyAgent", &[plan.clone(), json!(trials)])
    };
    expect(
        &qualify(&[labels, ["PROPOSE", "DECLINE", "DEFER", "PROPOSE"]]),
        "HELD",
    )?;
    for choice in ["PROPOSE", "DECLINE"] {
        expect(&qualify(&[[choice; 4]; 2]), "HELD")?;
    }
    expect(&qualify(&[labels]), "HELD")?;
    expect(&qualify(&[labels; 2]), "REVIEW")
}

fn requalification(decide: Judge<'_>) -> Check {
    let proposal =
        json!({"approved":true,"replayed":true,"preservesCoverage":true,"comparison":"REVIEW"});
    for field in ["approved", "replayed", "preservesCoverage"] {
        expect(
            &decide("reviewChange", &[changed(&proposal, json!({field:false}))]),
            "HELD",
        )?;
    }
    expect(&decide("reviewChange", &[proposal]), "REQUALIFYING")
}
