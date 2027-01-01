use serde_json::{Value, json};
use std::collections::BTreeSet;
use swdf::{assessment, contract};

fn patch(input: &mut Value, operations: &Value) {
    for op in operations.as_array().unwrap() {
        let (path, key) = op["path"].as_str().unwrap().rsplit_once('/').unwrap();
        let key = key.replace("~1", "/").replace("~0", "~");
        let parent = input.pointer_mut(path).unwrap();
        let value = || op.get("value").unwrap().clone();
        match (op["op"].as_str().unwrap(), parent) {
            ("add", Value::Object(map)) => {
                map.insert(key, value());
            }
            ("replace", Value::Object(map)) => *map.get_mut(&key).unwrap() = value(),
            ("remove", Value::Object(map)) => {
                map.remove(&key).unwrap();
            }
            (action, Value::Array(xs)) => {
                let index = if key == "-" {
                    xs.len()
                } else {
                    key.parse().unwrap()
                };
                match action {
                    "add" => xs.insert(index, value()),
                    "replace" => xs[index] = value(),
                    "remove" => {
                        xs.remove(index);
                    }
                    _ => panic!("unsupported patch {op}"),
                }
            }
            _ => panic!("invalid patch {op}"),
        }
    }
}

fn compare(prefix: char, expected_calls: usize, ids: BTreeSet<String>) {
    let groups: Vec<Value> = serde_json::from_str(include_str!(
        "../verification/fixtures/decision-examples.json"
    ))
    .unwrap();
    let mut seen = BTreeSet::new();
    let mut calls = 0;
    let mut failures = Vec::new();
    for group in groups {
        let operation = group["operation"].as_str().unwrap();
        let base = match group.get("baseFile") {
            None => group["base"].clone(),
            Some(file) => {
                assert_eq!(file, "example.json");
                json!([serde_json::from_str::<Value>(include_str!(
                    "../verification/fixtures/example.json"
                ))
                .unwrap()])
            }
        };
        for (i, case) in group["cases"].as_array().unwrap().iter().enumerate() {
            let id = case["id"].as_str().unwrap();
            assert!(id.starts_with(['G', 'Q']));
            if !id.starts_with(prefix) {
                continue;
            }
            let mut input = base.clone();
            patch(&mut input, &case["patch"]);
            let args = input.as_array().unwrap();
            let actual = match operation {
                "gate" => json!(contract::gate(&args[0])),
                "lookup" => contract::lookup(args),
                _ => assessment::assess(operation, args).unwrap(),
            };
            let expected = match (case.get("expected"), case.get("fields")) {
                (Some(expected), None) => expected,
                (None, Some(fields)) if !fields.as_object().unwrap().is_empty() => fields,
                _ => panic!("missing or ambiguous oracle {case}"),
            };
            let passed = if case.get("fields").is_some() {
                expected
                    .as_object()
                    .unwrap()
                    .iter()
                    .all(|(k, v)| actual.get(k) == Some(v))
            } else {
                actual == *expected
            };
            if !passed {
                failures.push(format!(
                    "{id} {operation}[{i}] expected {expected}, got {actual}"
                ));
            }
            calls += 1;
            seen.insert(id.to_owned());
        }
    }
    assert_eq!(calls, expected_calls);
    assert_eq!(seen, ids);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn gate_examples() {
    compare(
        'G',
        229,
        (1..=55)
            .filter(|i| *i != 31)
            .map(|i| format!("G{i:02}"))
            .collect(),
    );
}

#[test]
fn assessment_examples() {
    compare('Q', 118, (1..=13).map(|i| format!("Q{i:02}")).collect());
}
