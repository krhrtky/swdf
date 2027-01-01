use super::*;
use serde_json::Value;

#[test]
fn g31_and_nc13_to_nc17_use_the_original_210_inputs() -> Result<()> {
    let cases = [
        ("p < n", [0, 0, 0, 0]),
        ("p !== n", [0, 0, 0, 0]),
        ("p <= n", [20, 0, 0, 1]),
        ("false", [0, 190, 1, 1]),
        ("!(p === 2 && n === 2)", [19, 0, 0, 1]),
    ];
    for (expression, expected) in cases {
        let expr = Expression::parse(expression)?;
        let can_next = |p: i32, n: i32| p >= 1 && p <= n && expr.eval(p.into(), n.into());
        let next = |p, n| if can_next(p, n) { p + 1 } else { p };
        let mut last = 0;
        let mut earlier = 0;
        let mut inputs = 0;
        for n in 1..=20 {
            for p in 1..=n {
                let has_next = (1..=n).contains(&(p + 1));
                let following = p + 1;
                assert_eq!(has_next, following <= n);
                let result = can_next(p, n);
                last += i32::from(!has_next && result);
                earlier += i32::from(has_next && !result);
                inputs += 1;
            }
        }
        assert_eq!(inputs, 210);
        let regression = i32::from(!can_next(1, 3)) + i32::from(can_next(3, 2));
        let runtime = i32::from(next(3, 3) != 3) + i32::from(next(2, 4) != 3);
        assert_eq!(
            [last, earlier, regression, runtime],
            expected,
            "{expression}"
        );
    }
    Ok(())
}

#[test]
fn r2_matches_the_revised_domain_and_case_counts() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../verification/fixtures/pager-revision.json"
    ))
    .unwrap();
    let plan = &fixture["plan"];
    let values = representatives();
    assert_eq!(values.len(), 66);
    assert!(values[65].is_nan());
    assert!(values[..65].windows(2).all(|w| w[0] < w[1]));
    let mut counts = [0, 0, 0];
    for &p in &values {
        for &n in &values {
            match acceptance(p, n) {
                Some(false) => counts[0] += 1,
                Some(true) => counts[1] += 1,
                None => counts[2] += 1,
            }
        }
    }
    assert_eq!(counts, [21, 210, 4125]);
    assert_eq!(plan["counts"]["private-AC-1"], counts[0] - 1);
    assert_eq!(plan["counts"]["private-AC-2"], counts[1] - 1);
    assert_eq!(plan["counts"]["regression"], counts[2] + 2);
    assert_eq!(
        plan["mutations"]["bad-boundary"]["caseId"],
        "last-twenty-one"
    );
    assert_eq!(plan["mutations"]["always-off"]["caseId"], "penultimate");
}

#[test]
fn r2_accepts_equivalent_expressions_and_preserves_fractions_and_nan() -> Result<()> {
    let excluded = (1..=21).map(|n| format!("p !== {n}")).collect::<Vec<_>>();
    let alternate = format!("n >= p && (!(p === n) || ({}))", excluded.join(" && "));
    for source in [good_expression(), alternate] {
        let result = verify(&source)?;
        assert!(result.passed());
        assert!(!result.repairable());
        let expr = Expression::parse(&source)?;
        assert!(!expr.eval(21., 21.));
        assert!(expr.eval(20., 21.));
        assert!(expr.eval(22., 22.));
        assert!(expr.eval(1.5, 1.5));
        assert!(expr.eval(f64::INFINITY, f64::INFINITY));
        assert!(!expr.eval(f64::NAN, 21.));
        assert!(!expr.eval(21., f64::NAN));
    }
    Ok(())
}

#[test]
fn r2_rejects_domain_regressions_that_pass_all_231_acceptance_cases() -> Result<()> {
    for (source, outside) in [
        ("p < n", 42),
        ("p !== n", 171),
        ("p <= n && (p !== n || n > 21)", 40),
    ] {
        let report = verify(source)?;
        assert_eq!(report.ac1_failures + report.ac2_failures, 0);
        assert_eq!(report.outside_failures, outside);
        assert!(!report.passed() && !report.repairable());
    }
    let report = verify("false")?;
    assert_eq!(report.ac2_failures, 210);
    assert_eq!(report.outside_failures, 1785);
    assert_eq!(report.regression_failures, 1786);
    assert_eq!(report.runtime_failures, 1);
    assert!(!report.passed() && !report.repairable());
    Ok(())
}

#[test]
fn r2_nc19_only_reproduced_in_scope_failures_are_repairable() -> Result<()> {
    let report = verify("p <= n && !(p === 2 && n === 2)")?;
    assert_eq!(report.ac1_failures, 20);
    assert_eq!(report.ac2_failures + report.outside_failures, 0);
    assert_eq!(report.runtime_failures, 1);
    assert!(report.repairable() && !report.passed());
    let unstable = Report {
        reproduced: false,
        ..report
    };
    assert!(!unstable.repairable() && !unstable.passed());
    let nan_failure = verify("!(p === 2 && n === 2)")?;
    assert_eq!(nan_failure.outside_failures, 129);
    assert!(!nan_failure.repairable());
    Ok(())
}

#[test]
fn nc22_and_nc23_failed_or_missing_controls_block_acceptance_and_repair() -> Result<()> {
    for missing in 0..5 {
        let mut report = verify(&good_expression())?;
        let evidence = report.controls.as_mut().unwrap();
        match missing {
            0 => evidence.red_before = false,
            1 => evidence.good_reference = false,
            2 => evidence.bad_boundary = false,
            3 => evidence.always_off = false,
            _ => report.controls = None,
        }
        assert!(!report.passed() && !report.repairable());
    }
    Ok(())
}

#[test]
fn nc24_same_counts_do_not_mask_different_inputs_or_result_types() -> Result<()> {
    let report = verify(&good_expression())?;
    let values = representatives();
    let mut samples = Vec::new();
    for &p in &values {
        for &n in &values {
            let terminal = (1..=21).any(|i| (p, n) == (f64::from(i), f64::from(i)));
            samples.push(Value::Bool(1. <= p && p <= n && !terminal));
        }
    }
    samples.extend([Value::Bool(true), 1.into(), 3.into(), 21.into()]);
    assert!(report.agrees(&samples));
    assert!(!report.agrees(&samples[1..]));
    samples.swap(2 * 66 + 2, 2 * 66 + 5);
    assert!(!report.agrees(&samples));
    samples.swap(2 * 66 + 2, 2 * 66 + 5);
    samples[4356] = Value::from(1);
    assert!(!report.agrees(&samples));
    Ok(())
}

#[test]
fn only_the_bounded_boolean_grammar_can_reach_evaluation() {
    for source in [
        "",
        " ",
        BASE,
        "false;",
        "true || process.exit()",
        "true //",
        "p <= n\n",
        "p <= n/*x*/",
        "!p === n",
        "p == n",
        "p <= n <= 2",
        "p < 0",
        "p < 01",
        "p < 22",
        "p < 1.5",
        "p < 1e1",
        "p + 1 <= n",
        "p < n ||",
        "truefalse",
        "(true",
        "true)",
        "p < n\u{2028}",
        "true\0",
        "p === n ? true : false",
        "p = n",
    ] {
        assert!(verify(source).is_err(), "unexpectedly accepted {source:?}");
    }
    assert!(verify(&format!("{}true", "!".repeat(64))).is_ok());
    assert!(verify(&format!("{}true", "!".repeat(65))).is_err());
    let deep = format!("{}true{}", "(".repeat(65), ")".repeat(65));
    assert!(verify(&deep).is_err());
    assert!(verify(&format!("{}true", " ".repeat(1020))).is_ok());
    assert!(verify(&format!("{}true", " ".repeat(1021))).is_err());
    assert!(
        Expression::parse(" true\t|| false && false ")
            .unwrap()
            .eval(1., 1.)
    );
}
