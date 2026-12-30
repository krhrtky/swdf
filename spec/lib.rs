pub mod autonomy;
pub mod check_contract;
pub mod check_qualification;
pub mod contract_cases;
pub mod qualification_cases;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::{LazyLock, mpsc},
    thread,
    time::Duration,
};

pub fn digest(input: &Value) -> String {
    fn canonical(value: &Value) -> String {
        match value {
            Value::Array(items) => format!(
                "[{}]",
                items.iter().map(canonical).collect::<Vec<_>>().join(",")
            ),
            Value::Object(fields) => {
                // JSON.stringify enumerates array indices first, even after sorting object names.
                let mut entries: Vec<_> = fields.iter().collect();
                entries.sort_by_key(|(name, _)| {
                    let index = name.parse::<u32>().ok().filter(|v| v.to_string() == **name);
                    (index.unwrap_or(u32::MAX), name.as_str())
                });
                let pairs = entries
                    .into_iter()
                    .map(|(key, v)| {
                        format!("{}:{}", serde_json::to_string(key).unwrap(), canonical(v))
                    })
                    .collect::<Vec<_>>();
                format!("{{{}}}", pairs.join(","))
            }
            _ => value.to_string(),
        }
    }
    format!("{:x}", Sha256::digest(canonical(input)))
}

fn check_keywords(schema: &Value) {
    // Draft 2020-12 treats misspelled constraints as annotations.
    let Some(object) = schema.as_object() else {
        return;
    };
    for (key, value) in object {
        match key.as_str() {
            "$defs" | "properties" => value.as_object().unwrap().values().for_each(check_keywords),
            "anyOf" => value.as_array().unwrap().iter().for_each(check_keywords),
            "items" | "additionalProperties" | "propertyNames" => check_keywords(value),
            "$schema" | "$ref" | "title" | "type" | "enum" | "const" | "required"
            | "minProperties" | "minItems" | "uniqueItems" | "pattern" | "maxLength"
            | "minimum" | "maximum" => (),
            _ => panic!("unknown schema keyword {key}"),
        }
    }
}

pub fn valid(name: &str, input: &Value) -> bool {
    static SCHEMAS: LazyLock<[jsonschema::Validator; 2]> = LazyLock::new(|| {
        let root: Value = serde_json::from_str(include_str!("contract.schema.json")).unwrap();
        jsonschema::draft202012::meta::validate(&root).unwrap();
        check_keywords(&root);
        let order = json!({"$defs": root["$defs"], "$ref":"#/$defs/order"});
        [&root, &order].map(|schema| jsonschema::draft202012::new(schema).unwrap())
    });
    match name {
        "root" => SCHEMAS[0].is_valid(input),
        "order" => SCHEMAS[1].is_valid(input),
        _ => panic!("unknown schema {name}"),
    }
}

type Decision = fn(&str, &[Value]) -> Value;
type Case = fn(usize, &dyn Fn(&str, &[Value]) -> Value) -> Result<(), (Value, Value)>;
type Mutation = fn(usize, &str, &[Value]) -> Value;

fn exercise(
    group: char,
    label: &str,
    decide: impl Fn(&str, &[Value]) -> Value + Send + 'static,
) -> Vec<(String, Value, Value)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (total, run): (usize, Case) = match group {
            'G' => (55, contract_cases::run),
            'Q' => (13, qualification_cases::run),
            _ => unreachable!(),
        };
        let failures: Vec<_> = (1..=total)
            .filter_map(|id| {
                let (expected, actual) = run(id, &decide).err()?;
                Some((format!("{group}{id:02}"), expected, actual))
            })
            .collect();
        tx.send(failures).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|error| panic!("{group} {label} failed to complete: {error}"))
}

#[test]
fn specification_examples() {
    verify_baseline(check_contract::decide, check_qualification::decide);
}

pub fn verify_baseline(gate: Decision, qualification: Decision) {
    for (group, baseline) in [('G', gate), ('Q', qualification)] {
        let failures = exercise(group, "baseline", baseline);
        assert!(
            failures.is_empty(),
            "{group} baseline failures (id, expected, actual): {failures:?}"
        );
    }
    println!("G01-G55 and Q01-Q13 passed");
}

pub fn verify(gate: Decision, qualification: Decision, mutated: Mutation) {
    verify_baseline(gate, qualification);
    let mut number = 0;
    for (group, plan, count) in [
        ('G', include_str!("contract_mutations.json"), 22),
        ('Q', include_str!("qualification_mutations.json"), 20),
    ] {
        let rows: Vec<Vec<Value>> = serde_json::from_str(plan).unwrap();
        assert_eq!(rows.len(), count);
        for row in rows {
            number += 1;
            let ids = row[2].as_str().unwrap();
            let actual = row.get(4).cloned().unwrap_or_else(|| json!("ALLOW_INTENT"));
            let expected: Vec<_> = ids
                .split_whitespace()
                .map(|id| (id.to_owned(), row[3].clone(), actual.clone()))
                .collect();
            let failures = exercise(group, &format!("M{number:02}"), move |op, args| {
                mutated(number, op, args)
            });
            assert!(!failures.is_empty(), "SURVIVED M{number:02}");
            assert_eq!(failures, expected, "M{number:02} (id, expected, actual)");
            println!("KILLED M{number:02} by {ids}");
        }
    }
    assert_eq!(number, 42);
    println!("Decision mutants: {number}/42 killed");
}
