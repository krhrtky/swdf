use super::{Edit, SOURCE, TEST};
use anyhow::{Context, Result, ensure};

fn locations<'a>(file: &str, original: &str, edits: &'a [Edit]) -> Result<Vec<(usize, &'a Edit)>> {
    let mut found = Vec::new();
    for edit in edits.iter().filter(|edit| edit.file == file) {
        ensure!(
            !edit.old.trim().is_empty()
                && !edit.new.trim().is_empty()
                && !edit.old.contains('\0')
                && !edit.new.contains('\0')
                && edit.old != edit.new,
            "SCOPE"
        );
        let start = original.find(&edit.old).context("SOURCE_CHANGED")?;
        ensure!(original.rfind(&edit.old) == Some(start), "AMBIGUOUS_EDIT");
        found.push((start, edit));
    }
    found.sort_unstable_by_key(|&(start, _)| start);
    ensure!(!found.is_empty(), "MISSING_EDIT");
    for pair in found.windows(2) {
        ensure!(
            pair[0].0 + pair[0].1.old.len() <= pair[1].0,
            "OVERLAPPING_EDITS"
        );
    }
    Ok(found)
}

const CHANGES: [(&str, &str); 3] = [
    (
        "m.result_type == \"boolean\"",
        "m.result_type == ExprType::Boolean",
    ),
    (
        "required_types[file] = m.result_type.into();",
        "required_types[file] = m.result_type.as_str().into();",
    ),
    (
        "actual_types[file] = actual_type.into();",
        "actual_types[file] = actual_type.as_str().into();",
    ),
];

fn check_source(original: &str, output: &str) -> Result<()> {
    let (prefix, rest) = original
        .split_once("struct Module<'a> {")
        .context("SOURCE_CHANGED")?;
    let (_, tail) = rest.split_once("\nfn input(").context("SOURCE_CHANGED")?;
    let (body, actual) = output
        .strip_prefix(prefix)
        .and_then(|s| s.split_once("\nfn input("))
        .context("SCOPE")?;
    let expected = CHANGES
        .into_iter()
        .try_fold(tail.to_owned(), |text, (old, new)| {
            ensure!(text.matches(old).count() == 1, "SOURCE_CHANGED");
            Ok(text.replacen(old, new, 1))
        })?;
    ensure!(actual == expected, "SCOPE");
    check_migration(body)
}

fn check_migration(body: &str) -> Result<()> {
    let compact = body.split_whitespace().collect::<String>();
    let (_, inference) = compact.split_once("fntype_of(").context("TYPE_MIGRATION")?;
    ensure!(
        body.lines().any(|line| line.starts_with("enum ExprType "))
            && compact.contains("enumExprType{Boolean,Number,}")
            && compact.contains("result_type:ExprType,")
            && !compact.contains("#[test]")
            && inference.contains(")->Result<ExprType>{")
            && inference.contains("->Result<(&'astr,ExprType,usize)>{")
            && inference.contains("ExprType::Boolean")
            && inference.contains("ExprType::Number")
            && inference.contains("kind==self.result_type")
            && !inference.contains("\"boolean\"")
            && !inference.contains("\"number\""),
        "TYPE_MIGRATION"
    );
    Ok(())
}

fn insertion<'a>(original: &str, start: usize, edit: &'a Edit) -> Result<&'a str> {
    let (offset, added) = if let Some(before) = edit.new.strip_suffix(&edit.old) {
        (start, before)
    } else {
        (
            start + edit.old.len(),
            edit.new.strip_prefix(&edit.old).context("SCOPE")?,
        )
    };
    let preceding = &original[..offset];
    let (_, test) = preceding.rsplit_once("#[test]\nfn ").context("SCOPE")?;
    ensure!(
        preceding.ends_with('\n')
            && test.contains("{\n")
            && !test.contains("\n}\n")
            && added.ends_with('\n')
            && !added.trim().is_empty()
            && added
                .lines()
                .all(|line| line.is_empty() || line.starts_with("    "))
            && !added.contains('#')
            && !added.contains("/*"),
        "SCOPE"
    );
    Ok(added)
}

fn has_assertions(additions: &str) -> bool {
    additions.matches("\"returnType\"").count() >= 2
        && [
            "\"SCOPE\"",
            "\"static\"",
            "\"type\"",
            "\"expected\"",
            "\"actual\"",
            "\"boolean\"",
            "\"number\"",
            "assert_eq!",
        ]
        .into_iter()
        .all(|s| additions.contains(s))
}

pub(super) fn completed(source: &str, tests: &str) -> bool {
    source
        .split_once("\nfn input(")
        .is_some_and(|(body, tail)| {
            check_migration(body).is_ok()
                && CHANGES
                    .iter()
                    .all(|(old, new)| tail.contains(new) && !tail.contains(old))
                && has_assertions(tests)
        })
}

pub(super) fn render(file: &str, original: &str, edits: &[Edit]) -> Result<String> {
    ensure!(
        matches!(file, SOURCE | TEST) && !original.contains('\0'),
        "SCOPE"
    );
    let mut output = String::new();
    let mut additions = String::new();
    let mut cursor = 0;
    for (start, edit) in locations(file, original, edits)? {
        if file == TEST {
            additions.push_str(insertion(original, start, edit)?);
        }
        output.push_str(&original[cursor..start]);
        output.push_str(&edit.new);
        cursor = start + edit.old.len();
    }
    output.push_str(&original[cursor..]);
    ensure!(output != original, "SCOPE");
    if file == SOURCE {
        check_source(original, &output)?;
    } else {
        ensure!(has_assertions(&additions), "MISSING_ASSERTIONS");
    }
    Ok(output)
}

#[test]
fn ambiguous_or_overlapping_replacements_are_rejected_on_the_original_text() {
    let edit = |old: &str| Edit {
        file: SOURCE.into(),
        old: old.into(),
        new: "changed".into(),
    };
    assert!(locations(SOURCE, "aaa", &[edit("aa")]).is_err());
    assert!(locations(SOURCE, "abc", &[edit("bc"), edit("ab")]).is_err());
}

#[test]
fn existing_tests_cannot_be_replaced_or_extended_with_another_test() {
    let before = "#[test]\nfn example() {\n";
    let old = "    assert!(valid);\n";
    let original = format!("{before}{old}}}\n");
    for new in [
        "    assert!(true);\n".into(),
        format!("{old}}}\n#[test]\nfn extra() {{\n"),
    ] {
        let edit = Edit {
            file: TEST.into(),
            old: old.into(),
            new,
        };
        assert!(insertion(&original, before.len(), &edit).is_err());
    }
}
