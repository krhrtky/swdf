mod value;
pub use value::V;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition<S> {
    pub actions: Vec<(&'static str, Vec<V>)>,
    pub state: S,
}

pub trait Machine: Clone + Default + Sized {
    const VARIABLES: &'static [&'static str];
    const ACTIONS: &'static [&'static str];
    fn initial() -> Vec<Self>;
    fn transitions(&self) -> Vec<Transition<Self>>;
    fn snapshot(&self) -> serde_json::Value;
}

type Paths<S> = Vec<Transition<S>>;

fn start<S: Clone>(state: &S) -> Paths<S> {
    vec![Transition {
        actions: Vec::new(),
        state: state.clone(),
    }]
}

fn branch<S: Clone, I: IntoIterator>(
    paths: &mut Paths<S>,
    choices: I,
    apply: impl Fn(&mut Paths<S>, I::Item),
) {
    let original = std::mem::take(paths);
    for choice in choices {
        let mut alternative = original.clone();
        apply(&mut alternative, choice);
        paths.extend(alternative);
    }
}

macro_rules! action {
    ($name:ident, $apply:ident, $label:literal, |$this:ident, $paths:ident $(, $arg:ident)*| $body:block) => {
        pub fn $name(&$this, $($arg: V),*) -> Vec<Self> {
            let mut paths = start($this);
            $this.$apply(&mut paths, $($arg),*);
            paths.into_iter().map(|path| path.state).collect()
        }

        fn $apply(&$this, $paths: &mut Paths<Self>, $($arg: V),*) {
            if !matches!($label, "init" | "step") {
                for path in &mut *$paths {
                    path.actions.push(($label, vec![$($arg.clone()),*]));
                }
            }
            $body
        }
    };
}

macro_rules! machine {
    ($init:ident, $step:ident, [$($label:literal),*], $($field:ident: $original:literal),+ ) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        pub struct State {
            $(#[serde(rename = $original)] pub $field: V),+
        }

        impl Machine for State {
            const VARIABLES: &'static [&'static str] = &[$($original),+];
            const ACTIONS: &'static [&'static str] = &[$($label),*];

            fn initial() -> Vec<Self> {
                Self::default().$init()
            }
            fn transitions(&self) -> Vec<Transition<Self>> {
                let mut paths = start(self);
                self.$step(&mut paths);
                paths
            }
            fn snapshot(&self) -> serde_json::Value {
                serde_json::json!({ $($original: self.$field.json()),+ })
            }
        }
    };
}

#[rustfmt::skip]
mod generated;
pub use generated::*;

impl replay::State {
    pub const TRACE: &[(&str, i64, i64)] = &[
        ("EMPTY", 0, 0),
        ("READY", 0, 0),
        ("CHECKING", 1, 0),
        ("READY", 1, 0),
        ("CHECKING", 2, 0),
        ("HANDED_OFF", 2, 1),
        ("MERGED", 2, 1),
        ("OBSERVED", 2, 1),
    ];

    pub fn trace(&self) -> V {
        let rows = Self::TRACE.iter().map(|&(phase, attempt, handoffs)| {
            V::op("Tup", vec![phase.into(), attempt.into(), handoffs.into()])
        });
        V::op("List", rows.collect())
    }
}
