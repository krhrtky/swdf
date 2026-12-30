use crate::{check_contract::receipt_digest, digest, valid};
use serde_json::{Value, json};
use std::sync::LazyLock;

static EXAMPLE: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("example.json")).unwrap());

type Outcome = Result<(), (Value, Value)>;
type Decide<'a> = dyn Fn(&str, &[Value]) -> Value + 'a;

fn expect(expected: impl Into<Value>, actual: Value) -> Outcome {
    let expected = expected.into();
    if expected == actual {
        Ok(())
    } else {
        Err((expected, actual))
    }
}

fn patched(original: &Value, fields: Value) -> Value {
    let mut copy = original.clone();
    copy.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    copy
}

fn remove(object: &mut Value, key: &str) {
    object.as_object_mut().unwrap().remove(key).unwrap();
}

fn pop(list: &mut Value) {
    list.as_array_mut().unwrap().pop().unwrap();
}

struct Cases<'a> {
    fixture: &'a Value,
    decide: &'a Decide<'a>,
}

impl Cases<'_> {
    fn gate(&self, snapshot: &Value, expected: &str) -> Outcome {
        expect(
            expected,
            (self.decide)("gate", std::slice::from_ref(snapshot)),
        )
    }

    fn change(&self, expected: &str, edit: impl FnOnce(&mut Value)) -> Outcome {
        let mut copy = self.fixture.clone();
        edit(&mut copy);
        self.gate(&copy, expected)
    }

    fn inputs(&self, id: usize) -> Outcome {
        match id {
            1 => {
                assert!(valid("root", self.fixture));
                let copy = self.fixture.clone();
                self.gate(&copy, "ALLOW_INTENT")?;
                self.gate(&copy, "ALLOW_INTENT")?;
                assert_eq!(&copy, self.fixture);
            }
            2 => self.change("ALLOW_INTENT", |x| {
                x["proof"]["mutations"].as_array_mut().unwrap().reverse();
                let reports = x["proof"]["reports"].as_array_mut().unwrap();
                reports.reverse();
                for report in reports {
                    report["ran"].as_array_mut().unwrap().reverse();
                }
                let reversed = x["order"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .rev()
                    .map(|(key, v)| format!("{}:{v}", json!(key)))
                    .collect::<Vec<_>>()
                    .join(",");
                x["order"] = serde_json::from_str(&format!("{{{reversed}}}")).unwrap();
            })?,
            3 => self.change("FORMAT", |x| x["order"]["autoMerge"] = json!(true))?,
            4 => self.change("FORMAT", |x| x["order"]["goal"] = json!(" "))?,
            5 => self.change("FORMAT", |x| x["order"]["files"] = json!(["src/../x.ts"]))?,
            6 => self.change("FORMAT", |x| x["order"]["criteria"] = json!([]))?,
            7 => self.change("FORMAT", |x| x["candidate"]["attempt"] = json!(4))?,
            8 => self.change("ORDER", |x| x["order"]["goal"] = json!("Always enable"))?,
            9 => self.change("PLAN", |x| {
                x["order"]["criteria"][1]["id"] = x["order"]["criteria"][0]["id"].clone();
                x["plan"]["orderDigest"] = json!(digest(&x["order"]));
            })?,
            10 => self.change("PLAN", |x| {
                remove(&mut x["plan"]["tests"], "private-AC-2");
                pop(&mut x["proof"]["reports"]);
            })?,
            11 => self.change("SCOPE", |x| {
                x["candidate"]["modified"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("src/other.ts"))
            })?,
            12 => self.change("SCOPE", |x| x["plan"]["allow"] = json!(["src/other.ts"]))?,
            13 => self.change("PARENT", |x| {
                x["candidate"]["parents"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("f".repeat(40)))
            })?,
            14 => self.change("BINDING", |x| {
                x["candidate"]["attempt"] = json!(x["candidate"]["attempt"].as_u64().unwrap() - 1)
            })?,
            15 => self.change("BINDING", |x| x["proof"]["verified"] = json!(false))?,
            16 => self.change("BINDING", |x| {
                x["candidate"]["head"] = json!("f".repeat(40));
                x["live"]["head"] = x["candidate"]["head"].clone();
            })?,
            17 => self.change("REPORTS", |x| pop(&mut x["proof"]["reports"]))?,
            18 => self.change("REPORTS", |x| {
                x["proof"]["reports"][1] = x["proof"]["reports"][0].clone()
            })?,
            19 => self.change("RESULT", |x| x["proof"]["reports"][0]["ran"] = json!([]))?,
            20 => self.change("RESULT", |x| {
                x["proof"]["reports"][0]["ran"][0] = json!("bogus")
            })?,
            21 => self.change("FORMAT", |x| x["plan"]["tests"]["runtime"] = json!([]))?,
            22 => self.change("FORMAT", |x| {
                remove(&mut x["proof"]["reports"][0], "result")
            })?,
            23 => self.change("FORMAT", |x| {
                remove(&mut x["proof"]["reports"][0], "artifact")
            })?,
            24 => self.change("GUARD", |x| {
                x["live"]["policyDigest"] = json!("e".repeat(64))
            })?,
            25 => self.change("GUARD", |x| {
                x["live"]["app"] = json!(x["live"]["app"].as_u64().unwrap() + 1)
            })?,
            26 => self.change("FORMAT", |x| remove(&mut x["live"], "strict"))?,
            27 => self.change("FORMAT", |x| {
                x["proof"]["reports"][0]["ran"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("type"))
            })?,
            _ => unreachable!(),
        }
        Ok(())
    }

    fn reports(&self, id: usize) -> Outcome {
        match id {
            28 => {
                for (i, report) in self.fixture["proof"]["reports"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                {
                    for result in ["FAIL", "SKIP", "ERROR", "TIMEOUT", "FLAKY", "UNKNOWN"] {
                        self.change("RESULT", |x| {
                            x["proof"]["reports"][i]["result"] = json!(result)
                        })?;
                    }
                    for j in 0..report["ran"].as_array().unwrap().len() {
                        self.change("RESULT", |x| {
                            x["proof"]["reports"][i]["ran"]
                                .as_array_mut()
                                .unwrap()
                                .remove(j);
                        })?;
                    }
                }
            }
            29 => {
                for (key, value) in [
                    ("repo", json!(102)),
                    ("target", json!("release")),
                    ("pr", json!(19)),
                    ("base", json!("e".repeat(40))),
                    ("head", json!("f".repeat(40))),
                    ("tree", json!("9".repeat(40))),
                ] {
                    self.change("REF", |x| x["live"][key] = value)?;
                }
            }
            30 => {
                for key in [
                    "protected",
                    "strict",
                    "eligible",
                    "withinBudget",
                    "authorized",
                    "unspent",
                ] {
                    self.change("GUARD", |x| x["live"][key] = json!(false))?;
                }
                for status in [
                    "skipped", "neutral", "pending", "error", "failure", "unknown",
                ] {
                    self.change("GUARD", |x| x["live"]["status"] = json!(status))?;
                }
            }
            31 => paging_oracle(&self.fixture["plan"]["mutations"]),
            32 => self.change("POLICY", |x| {
                pop(&mut x["plan"]["tests"]["runtime"]);
                let report = x["proof"]["reports"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|r| r["id"] == "runtime")
                    .unwrap();
                pop(&mut report["ran"]);
            })?,
            33 => self.change("RECEIPT", |x| {
                x["proof"]["reports"][0]["artifact"] = json!("a".repeat(64))
            })?,
            _ => unreachable!(),
        }
        Ok(())
    }

    fn lookup(&self, id: usize) -> Outcome {
        let order = &self.fixture["order"];
        let lookup = |order: &Value, ledger: &Value| {
            (self.decide)("lookup", &[order.clone(), ledger.clone()])
        };
        if id == 35 {
            expect("INVALID_ORDER", lookup(self.fixture, &json!([])))?;
            for field in ["plan", "candidate", "proof", "live"] {
                let submitted = patched(order, json!({(field):self.fixture[field]}));
                expect("INVALID_ORDER", lookup(&submitted, &json!([])))?;
            }
            return Ok(());
        }
        expect("NEW", lookup(order, &json!([])))?;
        for phase in [
            "BUILD",
            "PUBLISHED",
            "ISSUED",
            "UNKNOWN",
            "HELD",
            "MERGED",
            "INCIDENT",
        ] {
            let result = json!({"phase":phase,"auditRef":"audit-17"});
            let ledger = json!([{"repo":order["repo"],"workId":order["workId"],
                "orderDigest":self.fixture["plan"]["orderDigest"],"result":result}]);
            let original = ledger.clone();
            expect(result.clone(), lookup(order, &ledger))?;
            expect(result, lookup(&order.clone(), &ledger))?;
            let changed = patched(order, json!({"goal":"new goal"}));
            expect("KEY_CONFLICT", lookup(&changed, &ledger))?;
            assert_eq!(ledger, original);
        }
        Ok(())
    }

    fn with_receipt(&self, edit: impl FnOnce(&mut Value)) -> Outcome {
        self.change("CAPABILITY", |x| {
            edit(&mut x["proof"]);
            x["live"]["receiptDigest"] = json!(receipt_digest(&x["proof"]));
        })
    }

    fn evidence(&self, id: usize) -> Outcome {
        match id {
            36 => self.change("PARENT", |x| {
                x["candidate"]["parents"] = json!(["f".repeat(40)]);
                assert_ne!(x["candidate"]["parents"][0], x["order"]["base"]);
            })?,
            37 => {
                for result in ["FAIL", "ERROR", "SKIP", "TIMEOUT", "UNKNOWN"] {
                    self.with_receipt(|proof| proof["positiveControl"] = json!(result))?;
                }
            }
            38 => {
                for outcome in ["SURVIVED", "ERROR", "SKIP", "TIMEOUT", "UNKNOWN"] {
                    self.with_receipt(|proof| proof["mutations"][0]["outcome"] = json!(outcome))?;
                }
            }
            39 => {
                for witness in [
                    Value::Null,
                    json!({"suite":"private-AC-1","caseId":"single"}),
                    json!({"suite":"public-AC-1","caseId":"last-twenty"}),
                ] {
                    self.with_receipt(|proof| proof["mutations"][0]["detectedBy"] = witness)?;
                }
            }
            40 => {
                self.with_receipt(|proof| pop(&mut proof["mutations"]))?;
                self.with_receipt(|proof| proof["mutations"] = json!([]))?;
                self.with_receipt(|proof| proof["mutations"][1] = proof["mutations"][0].clone())?;
                self.with_receipt(|proof| {
                    let extra = patched(&proof["mutations"][0], json!({"id":"extra"}));
                    proof["mutations"].as_array_mut().unwrap().push(extra);
                })?;
            }
            41 => {
                self.change("PLAN", |x| {
                    x["plan"]["mutations"]["bad-boundary"]["caseId"] = json!("missing")
                })?;
                self.change("PLAN", |x| {
                    x["plan"]["mutations"]["always-off"] =
                        x["plan"]["mutations"]["bad-boundary"].clone()
                })?;
                self.change("PLAN", |x| pop(&mut x["plan"]["tests"]["control"]))?;
            }
            42 => {
                for field in ["spec", "tests", "verifier", "dependencies", "environment"] {
                    let mut copy = self.fixture.clone();
                    self.gate(&copy, "ALLOW_INTENT")?;
                    copy["live"]["inputs"][field] = json!("f".repeat(64));
                    self.gate(&copy, "STALE")?;
                    remove(&mut copy["live"]["inputs"], field);
                    self.gate(&copy, "FORMAT")?;
                }
            }
            43 => {
                let mut copy = self.fixture.clone();
                self.gate(&copy, "ALLOW_INTENT")?;
                copy["live"]["epoch"] = json!(copy["live"]["epoch"].as_u64().unwrap() + 1);
                self.gate(&copy, "STALE")?;
            }
            44 => self.change("RECEIPT", |x| {
                x["proof"]["mutations"][0]["artifact"] = json!("d".repeat(64))
            })?,
            45 => {
                self.change("POLICY", |x| {
                    x["plan"]["mutations"]["bad-boundary"]["caseId"] = json!("single")
                })?;
                self.change("POLICY", |x| {
                    x["plan"]["inputs"]["verifier"] = json!("f".repeat(64))
                })?;
                self.change("POLICY", |x| {
                    x["plan"]["epoch"] = json!(x["plan"]["epoch"].as_u64().unwrap() + 1)
                })?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn qualification(&self, id: usize) -> Outcome {
        let q = &self.fixture["plan"]["qualification"];
        let issued = q["issuedAt"].as_u64().unwrap();
        let expires = q["expiresAt"].as_u64().unwrap();
        let gap = q["maxGap"].as_u64().unwrap();
        let health = &self.fixture["live"]["health"];
        let first = &health["runs"][0];
        let second = patched(first, json!({"id":"slot-2","completedAt":1_800_002_099}));
        let check = |expected: &str, fields: Value| {
            self.change(expected, |x| x["live"]["health"] = patched(health, fields))
        };
        let allow = |fields| check("ALLOW_INTENT", fields);
        let block = |fields| check("QUALIFICATION", fields);
        match id {
            46 => {
                allow(json!({"now":issued,"monitorAt":issued,"runs":[]}))?;
                block(json!({"now":issued-1,"monitorAt":issued-1,"runs":[]}))?;
                allow(json!({"now":expires-1,"monitorAt":expires-1,"runs":[first,second]}))?;
                block(json!({"now":expires,"monitorAt":expires-1,"runs":[first,second]}))?;
            }
            47 => {
                block(json!({"trustedClock":false}))?;
                block(json!({"evidenceAuthenticated":false}))?;
                self.change("FORMAT", |x| remove(&mut x["live"]["health"], "monitorAt"))?;
            }
            48 => {
                for generation in [2, 4] {
                    block(json!({"generation":generation}))?;
                }
            }
            49 => {
                let now = health["now"].as_u64().unwrap();
                block(json!({"now":issued,"monitorAt":issued-1,"runs":[]}))?;
                allow(json!({"monitorAt":now-gap+1}))?;
                block(json!({"monitorAt":now-gap}))?;
                block(json!({"monitorAt":now+1}))?;
            }
            50 => {
                let now = q["schedule"][1]["deadline"].as_u64().unwrap();
                allow(json!({"now":now-1}))?;
                block(json!({"now":now}))?;
                block(json!({"now":now,"monitorAt":now-gap}))?;
                allow(json!({"now":now,"runs":[second,first]}))?;
            }
            51 => {
                for fields in [
                    json!({"trigger":"MANUAL"}),
                    json!({"generation":2}),
                    json!({"configDigest":"a".repeat(64)}),
                    json!({"authenticated":false}),
                    json!({"verdict":"FAIL"}),
                    json!({"verdict":"UNKNOWN"}),
                ] {
                    block(json!({"runs":[patched(first,fields)]}))?;
                }
            }
            52 => {
                for state in [
                    "UNQUALIFIED",
                    "REQUALIFYING",
                    "DEGRADED",
                    "UNKNOWN",
                    "SUSPENDED",
                ] {
                    block(json!({"state":state}))?;
                }
            }
            53 => {
                for fields in [
                    json!({"repo":102}),
                    json!({"target":"release"}),
                    json!({"changeClass":"other"}),
                    json!({"configDigest":"f".repeat(64)}),
                ] {
                    block(fields)?;
                }
            }
            54 => {
                let at = |time| patched(first, json!({"completedAt":time}));
                allow(json!({"runs":[at(1_800_000_300)]}))?;
                block(json!({"runs":[at(1_800_000_600)]}))?;
                block(json!({"runs":[at(1_800_000_299)]}))?;
                block(json!({"runs":[first,second]}))?;
                block(json!({"runs":[first,patched(first,json!({"id":"unknown"}))]}))?;
                block(json!({"runs":[first,first]}))?;
            }
            55 => {
                self.change("FORMAT", |x| {
                    x["plan"]["qualification"]["schedule"] = json!([])
                })?;
                self.change("FORMAT", |x| {
                    x["plan"]["qualification"]["maxGap"] = json!(0)
                })?;
                self.change("PLAN", |x| {
                    x["plan"]["qualification"]["schedule"][1]["id"] = json!("slot-1")
                })?;
                self.change("PLAN", |x| {
                    x["plan"]["qualification"]["schedule"][0]["start"] =
                        q["schedule"][0]["deadline"].clone()
                })?;
                self.change("PLAN", |x| {
                    x["plan"]["qualification"]["expiresAt"] = json!(issued)
                })?;
                self.change("POLICY", |x| {
                    x["plan"]["qualification"]["maxGap"] = json!(gap + 1)
                })?;
                self.change("POLICY", |x| {
                    pop(&mut x["plan"]["qualification"]["schedule"])
                })?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}

fn paging_oracle(witnesses: &Value) {
    type Paging = fn(usize, usize) -> bool;
    let domain: Vec<_> = (1..=20)
        .flat_map(|n| (1..=n).map(move |p| (p, n)))
        .collect();
    let errors = |rule: Paging| {
        domain
            .iter()
            .filter(|&&(p, n)| rule(p, n) != (1..=n).contains(&(p + 1)))
            .count()
    };
    let reference: Paging = |p, n| p < n;
    let bad_boundary: Paging = |p, n| p <= n;
    let always_off: Paging = |_, _| false;
    assert_eq!(domain.len(), 210);
    assert_eq!(errors(reference), 0);
    assert_eq!(errors(|p, n| p != n), 0);
    assert_eq!(errors(bad_boundary), 20);
    assert_eq!(errors(always_off), 190);
    assert_eq!(errors(|p, n| !(p == 2 && n == 2)), 19);
    for (name, suite, case, page, expected, mutant) in [
        (
            "bad-boundary",
            "private-AC-1",
            "last-twenty",
            20,
            false,
            bad_boundary,
        ),
        (
            "always-off",
            "private-AC-2",
            "penultimate",
            19,
            true,
            always_off,
        ),
    ] {
        assert_eq!(witnesses[name], json!({"suite":suite,"caseId":case}));
        assert_eq!(reference(page, 20), expected);
        assert_eq!(mutant(page, 20), !expected);
    }
}

pub fn run(id: usize, decide: &Decide<'_>) -> Outcome {
    let cases = Cases {
        fixture: &EXAMPLE,
        decide,
    };
    match id {
        1..=27 => cases.inputs(id),
        28..=33 => cases.reports(id),
        34..=35 => cases.lookup(id),
        36..=45 => cases.evidence(id),
        46..=55 => cases.qualification(id),
        _ => panic!("unknown contract case G{id:02}"),
    }
}
