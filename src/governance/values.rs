use serde_json::Value;

pub(crate) fn time(n: u64) -> bool {
    (1..=9_007_199_254_740_991).contains(&n)
}

pub(crate) fn positive(v: &Value) -> bool {
    v.as_u64().is_some_and(time)
}

pub(crate) fn number(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}

pub(crate) fn text(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

pub(crate) fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
