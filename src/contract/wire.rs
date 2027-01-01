use std::{fmt, sync::LazyLock};

use anyhow::Result;
use jsonschema::{Registry, Validator};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

const MAX_INTEGER: u64 = (1 << 53) - 1;
const CONTRACT_URI: &str = "https://swdf.invalid/spec/application/contract.schema.json";
const CONTRACT_INPUT_URI: &str = "https://swdf.invalid/spec/application/input.json";

struct Strict(Value);
struct JsonVisitor;

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        input.deserialize_any(JsonVisitor)
    }
}

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON with safe integers and unique ASCII keys")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Strict, E> {
        Ok(Strict(value.into()))
    }

    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }

    fn visit_str<E>(self, value: &str) -> Result<Strict, E> {
        Ok(Strict(value.into()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Strict, E> {
        if value > MAX_INTEGER {
            return Err(E::custom("unsafe integer"));
        }
        Ok(Strict(value.into()))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Strict, E> {
        if value.unsigned_abs() > MAX_INTEGER {
            return Err(E::custom("unsafe integer"));
        }
        Ok(Strict(value.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            items.push(value);
        }
        Ok(Strict(Value::Array(items)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if !key.is_ascii() || fields.contains_key(&key) {
                return Err(de::Error::custom("duplicate or non-ASCII key"));
            }
            fields.insert(key, map.next_value::<Strict>()?.0);
        }
        Ok(Strict(Value::Object(fields)))
    }
}

pub fn parse(bytes: &[u8]) -> Result<Value> {
    Ok(serde_json::from_slice::<Strict>(bytes)?.0)
}

fn property_index(key: &str) -> u32 {
    if (key.len() > 1 && key.starts_with('0')) || key.starts_with('+') {
        return u32::MAX;
    }
    key.parse().unwrap_or(u32::MAX)
}

fn encode(value: &Value, bytes: &mut Vec<u8>) {
    match value {
        Value::Object(object) => {
            bytes.push(b'{');
            let mut entries: Vec<_> = object.iter().collect();
            entries.sort_unstable_by_key(|(name, _)| (property_index(name), *name));
            for (i, (name, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    bytes.push(b',');
                }
                serde_json::to_writer(&mut *bytes, name).expect("string to buffer");
                bytes.push(b':');
                encode(item, bytes);
            }
            bytes.push(b'}');
        }
        Value::Array(array) => {
            bytes.push(b'[');
            for (i, item) in array.iter().enumerate() {
                if i > 0 {
                    bytes.push(b',');
                }
                encode(item, bytes);
            }
            bytes.push(b']');
        }
        _ => serde_json::to_writer(bytes, value).expect("JSON primitive to buffer"),
    }
}

pub fn canonical(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode(value, &mut bytes);
    bytes
}

pub fn hash(value: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical(value)))
}

static CONTRACT: LazyLock<Value> = LazyLock::new(|| {
    parse(include_bytes!(
        "../../domain/application/contract.schema.json"
    ))
    .expect("contract schema")
});

fn compile(schema: &Value, base_uri: &str) -> Validator {
    let registry = Registry::new()
        .add(CONTRACT_URI, CONTRACT.clone())
        .expect("contract registry")
        .prepare()
        .expect("contract references");
    jsonschema::options()
        .with_registry(&registry)
        .with_base_uri(base_uri)
        .build(schema)
        .expect("embedded input schema")
}

pub(super) static SNAPSHOT: LazyLock<Validator> =
    LazyLock::new(|| compile(&CONTRACT, CONTRACT_INPUT_URI));
pub(super) static APPROVAL: LazyLock<Validator> = LazyLock::new(|| {
    compile(
        &parse(include_bytes!(
            "../../domain/admission/approval.schema.json"
        ))
        .expect("approval schema"),
        "https://swdf.invalid/spec/admission/approval.schema.json",
    )
});
static ANSWER: LazyLock<Validator> = LazyLock::new(|| {
    compile(
        &parse(include_bytes!(
            "../../domain/factory/codex-answer.schema.json"
        ))
        .expect("answer schema"),
        "https://swdf.invalid/spec/factory/codex-answer.schema.json",
    )
});
static ORDER: LazyLock<Validator> = LazyLock::new(|| {
    compile(
        &json!({"$ref": "contract.schema.json#/$defs/order"}),
        CONTRACT_INPUT_URI,
    )
});

pub fn valid_answer(value: &Value) -> bool {
    ANSWER.is_valid(value)
        && value["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|change| change["content"].as_str().unwrap().len() <= 65536)
}

pub fn valid_order(value: &Value) -> bool {
    ORDER.is_valid(value)
        && value["repo"].is_u64()
        && value["v"].is_u64()
        && value["target"] != "HEAD"
}

pub(super) fn valid_ledger_key(row: &Value) -> bool {
    static ID: LazyLock<Validator> =
        LazyLock::new(|| compile(&CONTRACT["$defs"]["id"], CONTRACT_INPUT_URI));
    row["repo"]
        .as_u64()
        .is_some_and(|id| (1..=MAX_INTEGER).contains(&id))
        && ID.is_valid(&row["workId"])
}

pub(super) fn valid_ledger_digest(value: &Value) -> bool {
    static DIGEST: LazyLock<Validator> =
        LazyLock::new(|| compile(&CONTRACT["$defs"]["digest"], CONTRACT_INPUT_URI));
    DIGEST.is_valid(value)
}

pub(super) fn safe_numbers(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().all(safe_numbers),
        Value::Object(fields) => fields.values().all(safe_numbers),
        Value::Number(n) => n.as_i64().is_some_and(|i| i.unsigned_abs() <= MAX_INTEGER),
        _ => true,
    }
}

pub(super) fn valid_health(qualification: &Value, health: &Value) -> bool {
    static QUALIFICATION: LazyLock<Validator> = LazyLock::new(|| {
        compile(
            &json!({"$ref": "contract.schema.json#/$defs/qualification"}),
            CONTRACT_INPUT_URI,
        )
    });
    static HEALTH: LazyLock<Validator> = LazyLock::new(|| {
        compile(
            &json!({"$ref": "contract.schema.json#/$defs/health"}),
            CONTRACT_INPUT_URI,
        )
    });
    QUALIFICATION.is_valid(qualification)
        && HEALTH.is_valid(health)
        && safe_numbers(qualification)
        && safe_numbers(health)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_raw_inputs_fail_before_schema_validation() {
        for bytes in [
            br#"{"a":1,"a":2}"#.as_slice(),
            br#"[{"a":1,"\u0061":2}]"#,
            br#"{"\u00e9":1}"#,
            br#""\ud800""#,
            br#""\udfff""#,
            b"{}[]",
            b"-9007199254740992",
            b"9007199254740992",
            b"1e99999",
            b"1.00000000000000000001",
            b"\"\xff\"",
        ] {
            assert!(parse(bytes).is_err(), "{bytes:?}");
        }
        assert_eq!(
            parse(br#"["\ud83d\ude00",null,true,-9007199254740991]"#).unwrap(),
            json!(["😀", null, true, -9007199254740991_i64])
        );
    }

    #[test]
    fn index_keys_precede_ascii_keys_at_every_depth() {
        let value = json!({"4294967295":0, "4294967294":0, "0":0, "01":0, "+1":0,
            "a":[{"10":1,"2":2,"01":0}, "ガ", "カ\u{3099}"]});
        let expected = r#"{"0":0,"4294967294":0,"+1":0,"01":0,"4294967295":0,"a":[{"2":2,"10":1,"01":0},"ガ","ガ"]}"#;
        assert_eq!(canonical(&value), expected.as_bytes());
    }
}
