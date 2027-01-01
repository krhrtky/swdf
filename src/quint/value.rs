use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum V {
    #[default]
    Undefined,
    Bool(bool),
    Int(i64),
    Str(Arc<str>),
    List(Arc<Vec<V>>),
    Tup(Arc<Vec<V>>),
    Set(Arc<BTreeSet<V>>),
    Rec(Arc<BTreeMap<Arc<str>, V>>),
    Map(
        #[serde(
            serialize_with = "serialize_pairs",
            deserialize_with = "deserialize_pairs"
        )]
        Arc<BTreeMap<V, V>>,
    ),
    Variant(Arc<(Arc<str>, V)>),
}

// JSON のオブジェクトにすると数値やタプルのキーをそのまま復元できない。
fn serialize_pairs<S: Serializer>(map: &BTreeMap<V, V>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(map)
}

fn deserialize_pairs<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Arc<BTreeMap<V, V>>, D::Error> {
    let pairs = Vec::<(V, V)>::deserialize(deserializer)?;
    Ok(Arc::new(pairs.into_iter().collect()))
}

impl From<bool> for V {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for V {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<&str> for V {
    fn from(value: &str) -> Self {
        Self::Str(value.into())
    }
}

impl V {
    pub fn truth(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            _ => panic!("expected a Quint bool, got {self:?}"),
        }
    }

    pub fn tag(&self) -> &str {
        match self {
            Self::Variant(pair) => &pair.0,
            _ => panic!("expected a Quint variant, got {self:?}"),
        }
    }

    pub fn payload(&self) -> Self {
        match self {
            Self::Variant(pair) => pair.1.clone(),
            _ => panic!("expected a Quint variant, got {self:?}"),
        }
    }

    pub fn elements(&self) -> Vec<Self> {
        match self {
            Self::Set(set) => set.iter().cloned().collect(),
            _ => panic!("expected a Quint set, got {self:?}"),
        }
    }

    pub fn record(fields: impl IntoIterator<Item = (String, Self)>) -> Self {
        Self::Rec(Arc::new(
            fields.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        ))
    }

    pub fn field(&self, name: &str) -> Self {
        match self {
            Self::Rec(fields) => fields
                .get(name)
                .unwrap_or_else(|| panic!("unknown Quint field {name}"))
                .clone(),
            _ => panic!("expected a Quint record, got {self:?}"),
        }
    }

    fn set(items: impl IntoIterator<Item = Self>) -> Self {
        Self::Set(Arc::new(items.into_iter().collect()))
    }

    fn powerset(values: &BTreeSet<Self>) -> Self {
        let mut subsets = vec![BTreeSet::new()];
        for element in values {
            for i in 0..subsets.len() {
                let mut more = subsets[i].clone();
                more.insert(element.clone());
                subsets.push(more);
            }
        }
        Self::set(subsets.into_iter().map(|s| Self::Set(Arc::new(s))))
    }

    fn functions(keys: &BTreeSet<Self>, values: &BTreeSet<Self>) -> Self {
        let maps = keys.iter().fold(vec![BTreeMap::new()], |maps, key| {
            maps.into_iter()
                .flat_map(|map| {
                    values.iter().map(move |value| {
                        let mut next = map.clone();
                        next.insert(key.clone(), value.clone());
                        next
                    })
                })
                .collect()
        });
        Self::set(maps.into_iter().map(|map| Self::Map(Arc::new(map))))
    }

    pub fn higher(&self, name: &str, f: impl Fn(Self) -> Self) -> Self {
        let Self::Set(set) = self else {
            panic!("expected a Quint set for {name}, got {self:?}");
        };
        match name {
            "exists" => set.iter().any(|x| f(x.clone()).truth()).into(),
            "forall" => set.iter().all(|x| f(x.clone()).truth()).into(),
            "filter" => Self::set(set.iter().filter(|&x| f(x.clone()).truth()).cloned()),
            "map" => Self::set(set.iter().cloned().map(f)),
            "mapBy" => Self::Map(Arc::new(
                set.iter().map(|x| (x.clone(), f(x.clone()))).collect(),
            )),
            _ => panic!("unsupported Quint higher-order operator {name}"),
        }
    }

    pub fn op(name: &str, args: Vec<Self>) -> Self {
        use V::*;
        match (name, args.as_slice()) {
            ("Set", _) => Self::set(args),
            ("List", _) => List(Arc::new(args)),
            ("Tup", _) => Tup(Arc::new(args)),
            ("Rec", fields) if fields.len() % 2 == 0 => {
                let entries = fields.chunks_exact(2).map(|pair| {
                    let [Str(key), value] = pair else {
                        panic!("invalid Quint field {pair:?}");
                    };
                    (key.clone(), value.clone())
                });
                Rec(Arc::new(entries.collect()))
            }
            ("Map", pairs) => {
                let entries = pairs.iter().map(|pair| {
                    let Tup(t) = pair else {
                        panic!("invalid Quint pair {pair:?}");
                    };
                    let [key, value] = t.as_slice() else {
                        panic!("invalid Quint pair {pair:?}");
                    };
                    (key.clone(), value.clone())
                });
                Map(Arc::new(entries.collect()))
            }
            ("variant", [Str(tag), value]) => Variant(Arc::new((tag.clone(), value.clone()))),
            ("field", [record, Str(key)]) => record.field(key),
            ("with", [Rec(fields), Str(key), value]) => {
                let mut updated = (**fields).clone();
                *updated.get_mut(key).expect("unknown Quint field") = value.clone();
                Rec(Arc::new(updated))
            }
            ("get", [Map(map), key]) => map
                .get(key)
                .unwrap_or_else(|| panic!("unknown Quint key {key:?}"))
                .clone(),
            ("set", [Map(map), key, value]) => {
                let mut updated = (**map).clone();
                *updated.get_mut(key).expect("unknown Quint key") = value.clone();
                Map(Arc::new(updated))
            }
            ("eq", [a, b]) => Bool(a == b),
            ("neq", [a, b]) => Bool(a != b),
            ("not", [Bool(b)]) => Bool(!b),
            ("or", xs) => Bool(xs.iter().any(Self::truth)),
            ("and", xs) => Bool(xs.iter().all(Self::truth)),
            ("igt", [Int(a), Int(b)]) => Bool(a > b),
            ("igte", [Int(a), Int(b)]) => Bool(a >= b),
            ("ilt", [Int(a), Int(b)]) => Bool(a < b),
            ("ilte", [Int(a), Int(b)]) => Bool(a <= b),
            ("iadd", [Int(a), Int(b)]) => Int(a.checked_add(*b).expect("Quint addition overflow")),
            ("imul", [Int(a), Int(b)]) => {
                Int(a.checked_mul(*b).expect("Quint multiplication overflow"))
            }
            ("isub", [Int(a), Int(b)]) => {
                Int(a.checked_sub(*b).expect("Quint subtraction overflow"))
            }
            ("iuminus", [Int(a)]) => Int(a.checked_neg().expect("Quint negation overflow")),
            ("to", [Int(start), Int(end)]) => Self::set((*start..=*end).map(Int)),
            ("contains", [Set(s), v]) => Bool(s.contains(v)),
            ("subseteq", [Set(a), Set(b)]) => Bool(a.is_subset(b)),
            ("union", [Set(a), Set(b)]) => Self::set(a.union(b).cloned()),
            ("intersect", [Set(a), Set(b)]) => Self::set(a.intersection(b).cloned()),
            ("exclude", [Set(a), Set(b)]) => Self::set(a.difference(b).cloned()),
            ("size", [Set(s)]) => Int(s.len() as i64),
            ("powerset", [Set(s)]) => Self::powerset(s),
            ("setOfMaps", [Set(keys), Set(values)]) => Self::functions(keys, values),
            ("length", [List(xs)]) => Int(xs.len() as i64),
            ("indices", [List(xs)]) => Self::set((0..xs.len() as i64).map(Int)),
            ("item", [Tup(t), Int(i)]) if *i > 0 => t
                .get((i - 1) as usize)
                .expect("Quint tuple index out of bounds")
                .clone(),
            ("nth", [List(xs), Int(i)]) if *i >= 0 => xs
                .get(*i as usize)
                .expect("Quint list index out of bounds")
                .clone(),
            ("append", [List(xs), value]) => {
                let mut updated = (**xs).clone();
                updated.push(value.clone());
                List(Arc::new(updated))
            }
            _ => panic!("unsupported Quint call {name}({args:?})"),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Self::Undefined => Value::Null,
            Self::Bool(b) => json!(b),
            Self::Int(i) => json!(i),
            Self::Str(s) => json!(s),
            Self::List(xs) | Self::Tup(xs) => Value::Array(xs.iter().map(Self::json).collect()),
            Self::Rec(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.json()))
                    .collect(),
            ),
            Self::Set(s) => json!({"#set": s.iter().map(Self::json).collect::<Vec<_>>()}),
            Self::Map(map) => {
                json!({"#map": map.iter().map(|(k,v)| [k.json(),v.json()]).collect::<Vec<_>>()})
            }
            Self::Variant(pair) => json!({"tag": pair.0, "value": pair.1.json()}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_sets_and_functions_preserve_empty_cases() {
        let empty = V::op("to", vec![2.into(), 1.into()]);
        let keys = V::op("Set", vec![2.into(), 1.into(), 2.into()]);
        assert_eq!(keys, V::op("to", vec![1.into(), 2.into()]));
        assert_eq!(V::op("powerset", vec![keys.clone()]).elements().len(), 4);
        let functions = V::op("setOfMaps", vec![keys.clone(), keys.clone()]);
        assert_eq!(functions.elements().len(), 4);
        let identity = keys.higher("mapBy", |k| k);
        assert!(V::op("contains", vec![functions, identity]).truth());
        assert_eq!(
            V::op("setOfMaps", vec![empty.clone(), keys.clone()]),
            V::op("Set", vec![V::op("Map", vec![])])
        );
        assert_eq!(V::op("setOfMaps", vec![keys, empty.clone()]), empty);
    }

    #[test]
    fn persisted_values_retain_typed_keys_and_indexing() {
        let tuple = V::op("Tup", vec![1.into(), 2.into()]);
        let list = V::op("List", vec![1.into(), 2.into()]);
        let entries = V::op("Map", vec![V::op("Tup", vec![tuple.clone(), list])]);
        let row = V::op("Rec", vec!["entries".into(), entries]);
        let value = V::op("variant", vec!["Row".into(), row]);
        let loaded: V = serde_json::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(loaded, value);
        assert_eq!(loaded.tag(), "Row");
        assert_eq!(
            loaded.json(),
            json!({"tag":"Row", "value":{"entries":{"#map":[[[1,2],[1,2]]]}}})
        );
        let list = V::op(
            "get",
            vec![loaded.payload().field("entries"), tuple.clone()],
        );
        assert_ne!(tuple, list);
        assert_eq!(V::op("item", vec![tuple, 1.into()]), 1.into());
        assert_eq!(V::op("nth", vec![list, 1.into()]), 2.into());
    }

    #[test]
    #[should_panic(expected = "unknown Quint key")]
    fn map_set_cannot_add_a_key() {
        V::op("set", vec![V::op("Map", vec![]), 7.into(), true.into()]);
    }
}
