use serde_json::Value;
use std::{env, fmt::Write, fs, path::PathBuf};

fn read(path: &str) -> String {
    println!("cargo:rerun-if-changed={path}");
    fs::read_to_string(path).unwrap()
}

fn main() {
    let production = env!("CARGO_PKG_NAME") == "swdf-mutants";
    let plans = if production {
        let edits: Value = serde_json::from_str(&read("../mutations.json")).unwrap();
        [
            ("../../src/gate.rs", edits["gate"].clone(), 22),
            (
                "../../src/requirements.rs",
                edits["requirements"].clone(),
                20,
            ),
        ]
    } else {
        [
            (
                "check_contract.rs",
                serde_json::from_str(&read("contract_mutations.json")).unwrap(),
                22,
            ),
            (
                "check_qualification.rs",
                serde_json::from_str(&read("qualification_mutations.json")).unwrap(),
                20,
            ),
        ]
    };
    let mut code = String::new();
    let mut dispatch = String::new();
    let mut number = 0;
    for (path, edits, count) in plans {
        let src = read(path);
        let rows = edits.as_array().unwrap();
        assert_eq!(rows.len(), count, "{path}");
        for row in rows {
            number += 1;
            let from = row[0].as_str().unwrap();
            let to = row[1].as_str().unwrap();
            assert_ne!(from, to, "M{number:02}");
            assert_eq!(src.matches(from).count(), 1, "M{number:02} {path} {from}");
            writeln!(
                code,
                "#[allow(dead_code, unused_variables, unused_mut, clippy::all)] mod m{number} {{\n{}\n}}",
                src.replace(from, to)
            ).unwrap();
            let suffix = if production { ".unwrap()" } else { "" };
            writeln!(dispatch, "{number} => m{number}::decide(op,args){suffix},").unwrap();
        }
    }
    writeln!(
        code,
        "fn mutated(number:usize, op:&str, args:&[serde_json::Value]) -> serde_json::Value {{
        match number {{ {dispatch} _=>panic!(\"unknown mutation\") }} }}"
    )
    .unwrap();
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("variants.rs"),
        code,
    )
    .unwrap();
}
