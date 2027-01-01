use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Readiness<'a> {
    decision: &'a str,
    reasons: Vec<&'a str>,
    missing: Vec<&'a str>,
}

const REVIEW: &[(&str, &str)] = &[
    (
        "TARGET_MISMATCH",
        "対象が委任内容と一致しません。保守者と対象を確認し、`## 対象` のファイル名・関数名と `## 再現手順` の呼び出しをそろえてください。",
    ),
    (
        "CONFLICTING_EXAMPLES",
        "同じ入力に異なる期待値があります。正しい結果を確認し、期待値を一つに統一してください。",
    ),
    (
        "EXPECTATION_MISMATCH",
        "受入例の期待値が委任された仕様と異なります。保守者と仕様を確認し、受入例に反映してください。",
    ),
    (
        "DUPLICATE_SECTION",
        "同じ見出しが複数あります。内容を確認し、見出しごとに一つにまとめてください。",
    ),
    (
        "ADDITIONAL_PERMISSION",
        "追加の権限が申告されています。保守者に必要な権限を確認し、追加が不要な場合だけ `## 必要な権限` に `なし` と書いてください。",
    ),
    (
        "UNRESOLVED_DECISION",
        "未決事項があります。方針を決めて本文に反映し、解決後に `## 未決事項` を `なし` に更新してください。",
    ),
];

const BLOCKERS: &[(&str, &str)] = &[
    (
        "INVALID_FORMAT",
        "本文に未対応の書式があります。`## 目的` など所定の見出しから始め、前置き、コードブロック、HTML コメントを外してください。",
    ),
    (
        "INVALID_REPRODUCTION",
        "再現手順の書式か入力範囲に誤りがあります。`関数名(p, n)` の形で、`1 ≤ p ≤ n ≤ 21` を満たす整数を使った呼び出しを1件書いてください。",
    ),
    (
        "NOT_REPRODUCIBLE",
        "指定の入力では問題を再現できません。現在の結果と期待値が異なる入力を再現手順に使ってください。",
    ),
    (
        "INVALID_EXAMPLE",
        "受入例の書式か入力範囲に誤りがあります。`- (p, n) -> true` または `- (p, n) -> false` の形で、`1 ≤ p ≤ n ≤ 21` を満たす整数を使い、1行に1例ずつ書いてください。",
    ),
    (
        "DECLARED_DEPENDENCY",
        "本文に依存関係が残っています。解消後に `## 依存関係` を `なし` に更新してください。",
    ),
    (
        "OPEN_DEPENDENCIES",
        "GitHub に未解決の先行 Issue があります。依存関係を確認し、先行 Issue の解決を待ってください。",
    ),
];

const MISSING: &[(&str, &str)] = &[
    (
        "goal",
        "`## 目的` に、どの動作をどう改善したいかを書いてください。",
    ),
    (
        "target",
        "`## 対象` に、委任された対象を `ファイルのパス#関数名` の形で1行に書いてください。",
    ),
    (
        "reproduction",
        "`## 再現手順` に、問題を再現する関数呼び出しを `関数名(整数, 整数)` の形で1件書いてください。",
    ),
    (
        "acceptance",
        "受入条件が不足しています。`## 受入条件` に、再現時の入力を含め、`- (p, n) -> true` と `- (p, n) -> false` の例を各1件以上書いてください。入力は `1 ≤ p ≤ n ≤ 21` の整数です。",
    ),
    (
        "trueExample",
        "`## 受入条件` に、期待値が `true` の例を追加してください。",
    ),
    (
        "falseExample",
        "`## 受入条件` に、期待値が `false` の例を追加してください。",
    ),
    (
        "reproductionExample",
        "`## 受入条件` に、再現手順と同じ入力とその期待値を追加してください。",
    ),
    (
        "dependencies",
        "`## 依存関係` が空です。先行する作業を記載し、依存がなければ `なし` と書いてください。",
    ),
    (
        "permissions",
        "`## 必要な権限` が空です。必要な追加権限を記載し、不要なら `なし` と書いてください。",
    ),
    (
        "decisions",
        "`## 未決事項` が空です。決めるべきことを記載し、なければ `なし` と書いてください。",
    ),
];

fn messages(codes: &[&str], table: &[(&str, &'static str)]) -> Vec<&'static str> {
    table
        .iter()
        .filter_map(|(code, text)| codes.contains(code).then_some(*text))
        .collect()
}

pub(super) fn comment(readiness: &Value, suspended: bool) -> Option<String> {
    readiness.as_object()?;
    let Readiness {
        decision,
        reasons,
        missing,
    } = Readiness::deserialize(readiness).ok()?;
    let review = messages(&reasons, REVIEW);
    let blockers = messages(&reasons, BLOCKERS);
    let fields = messages(&missing, MISSING);
    let has_missing_fields = !missing.is_empty();
    if reasons.is_empty()
        || reasons.contains(&"INCOMPLETE") != has_missing_fields
        || reasons.len() != review.len() + blockers.len() + usize::from(has_missing_fields)
        || missing.len() != fields.len()
    {
        return None;
    }
    let title = match (decision, review.is_empty()) {
        ("BLOCKED", true) => "保留（BLOCKED）",
        ("ESCALATE", false) => "保守者の確認が必要です（ESCALATE）",
        _ => return None,
    };
    let next = if suspended {
        "この Issue の実行を停止しました。修正後に再開するには、保守者による新しい委任が必要です。"
    } else {
        "この Issue への着手を見送りました。次の確認時刻に本文と依存関係を再評価します。変更がなければ確認間隔を延ばします。"
    };
    let fields = if missing.contains(&"acceptance") {
        messages(
            &missing
                .into_iter()
                .filter(|field| *field != "reproductionExample")
                .collect::<Vec<_>>(),
            MISSING,
        )
    } else {
        fields
    };
    let advice = [review, blockers, fields].concat().join("\n- ");
    Some(format!(
        "### swdf の自動判定　{title}\n\n- {advice}\n\n{next}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn incomplete_issue_explains_the_required_edits_and_next_review() {
        let report = json!({"decision":"BLOCKED","reasons":["INCOMPLETE","INVALID_FORMAT"],
            "missing":["acceptance","goal","reproduction","target"]});
        let text = comment(&report, false).unwrap();
        assert!(text.starts_with("### swdf の自動判定　保留（BLOCKED）"));
        for part in [
            "書式",
            "## 目的",
            "## 対象",
            "## 再現手順",
            "## 受入条件",
            "true",
            "false",
            "次の確認時刻",
        ] {
            assert!(text.contains(part), "{part}");
        }
        assert!(!text.contains("新しい委任"));
        assert!(!text.contains("INCOMPLETE"));
    }

    #[test]
    fn suspended_issue_requires_a_new_delegation_even_after_edits() {
        let report = json!({"decision":"ESCALATE",
            "reasons":["TARGET_MISMATCH","INCOMPLETE","OPEN_DEPENDENCIES"],
            "missing":["falseExample","reproductionExample"]});
        let text = comment(&report, true).unwrap();
        for part in [
            "ESCALATE",
            "対象",
            "保守者",
            "先行 Issue",
            "false",
            "再現手順と同じ入力",
            "実行を停止",
            "新しい委任",
        ] {
            assert!(text.contains(part), "{part}");
        }
        assert!(!text.contains("次の確認時刻"));
        assert!(!text.contains('@'));
    }

    #[test]
    fn unrelated_or_unrecognized_diagnostics_do_not_write_comments() {
        for report in [
            json!({"decision":"READY","reasons":[],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["ISSUE_CLOSED"],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["ISSUE_ASSIGNED"],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["GITHUB_ISSUE_UNAVAILABLE"],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["INCOMPLETE"],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["TARGET_MISMATCH"],"missing":[]}),
            json!({"decision":"ESCALATE","reasons":["INVALID_FORMAT"],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["INCOMPLETE"],"missing":["goal","@someone"]}),
            json!({"decision":"ESCALATE","reasons":["TARGET_MISMATCH","secret"],"missing":[]}),
            json!({"decision":"BLOCKED","reasons":["INVALID_FORMAT"],"missing":[],"body":"@someone"}),
            json!(["BLOCKED", ["INVALID_FORMAT"], []]),
            Value::Null,
        ] {
            assert_eq!(comment(&report, false), None);
            assert_eq!(comment(&report, true), None);
        }
    }
}
