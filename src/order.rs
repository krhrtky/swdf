use serde::{
    Deserializer,
    de::{Error, MapAccess, Visitor},
};
use serde_json::{Map, Value, value::RawValue};

struct Object(usize);

impl<'de> Visitor<'de> for Object {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("object without duplicate keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some((name, raw)) = input.next_entry::<String, &RawValue>()? {
            if object.contains_key(&name) {
                return Err(A::Error::custom("duplicate key"));
            }
            let item = value(raw, self.0).ok_or_else(|| A::Error::custom("invalid value"))?;
            object.insert(name, item);
        }
        Ok(Value::Object(object))
    }
}

fn value(raw: &RawValue, depth: usize) -> Option<Value> {
    let remaining = depth.checked_sub(1)?;
    let text = raw.get();
    match text.as_bytes().first()? {
        b'{' => serde_json::Deserializer::from_str(text)
            .deserialize_map(Object(remaining))
            .ok(),
        b'[' => {
            let items: Vec<&RawValue> = serde_json::from_str(text).ok()?;
            items
                .into_iter()
                .map(|v| value(v, remaining))
                .collect::<Option<Vec<_>>>()
                .map(Value::Array)
        }
        b'0'..=b'9' | b'-' => integer(text).map(Value::from),
        _ => serde_json::from_str(text).ok(),
    }
}

// Both wire schemas are finite and have fewer than 16 nested levels.
pub fn decode(text: &str) -> Option<Value> {
    value(serde_json::from_str(text).ok()?, 16)
}

// Parsing through f64 would accept 101.0000000000000001 as repository 101.
fn integer(token: &str) -> Option<u64> {
    let (mantissa, exponent) = token.split_once(['E', 'e']).unwrap_or((token, "0"));
    let (whole, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{frac}");
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits = digits.trim_start_matches('0');
    let significant = digits.trim_end_matches('0');
    let zeros = i64::try_from(digits.len() - significant.len()).ok()?;
    let power = exponent
        .parse::<i64>()
        .ok()?
        .checked_sub(frac.len() as i64)?
        .checked_add(zeros)?;
    if !(0..=15).contains(&power) {
        return None;
    }
    let n = significant
        .parse::<u64>()
        .ok()?
        .checked_mul(10_u64.pow(power as u32))?;
    (1..=9_007_199_254_740_991).contains(&n).then_some(n)
}

pub fn parse(text: &str) -> Option<Value> {
    let order = decode(text)?;
    (order["target"] != "HEAD" && crate::valid("order", &order)).then_some(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_names_and_preserves_types() {
        assert!(decode(r#"{"a":[{"x":true,"\u0078":false}]}"#).is_none());
        assert!(decode(r#"{"repo":101.0000000000000001}"#).is_none());
        assert_eq!(
            decode(r#"[101.0,"101",true,null]"#).unwrap(),
            serde_json::json!([101, "101", true, null])
        );
    }

    #[test]
    fn exact_repository_id_is_required_before_lookup() {
        for token in ["101", "101.000", "1.01e2", "10100E-2", "0.101E+3"] {
            assert_eq!(integer(token), Some(101), "{token}");
        }
        for token in [
            "0",
            "-10",
            "1e999",
            "1e-10",
            "9007199254740992",
            "101.0000000000000001",
        ] {
            assert_eq!(integer(token), None, "{token}");
        }
    }
}
