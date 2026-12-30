use anyhow::{Context, Result};
use serde_json::{Value, json};

const FILE: &str = "src/search.ts";
const PREFIX: &str = "export function isLastResultPage(p: number, n: number): boolean {\n  if (p < 1 || p > n) return false;\n  return ";
const SUFFIX: &str = ";\n}\n";

fn source(expression: &str) -> String {
    format!("{PREFIX}{expression}{SUFFIX}")
}

fn case(page: u64, total: u64, expected: bool) -> Value {
    json!({"method":"isLastResultPage","args":[page,total],"expected":expected})
}

pub(super) fn search() -> Result<Value> {
    let mut fixture: Value =
        serde_json::from_str(include_str!("../../examples/pager/single.json"))?;
    let order = &mut fixture["order"];
    order["workId"] = "SEARCH-17".into();
    order["files"] = json!([FILE]);
    order["problem"] = "検索結果の最終ページで isLastResultPage(2, 2) が false を返す。".into();
    order["goal"] =
        "整数 1 ≤ page ≤ total ≤ 20 で、検索結果の最終ページのときだけ true を返す。".into();
    order["criteria"] = json!([
        {"id":"AC-1","given":"検索結果の最終ページ","when":"isLastResultPage(page,total) を呼ぶ","then":"true を返す"},
        {"id":"AC-2","given":"検索結果の最終ページより前のページ","when":"isLastResultPage(page,total) を呼ぶ","then":"false を返す"}
    ]);
    fixture["base"] = json!({(FILE):source("p > n")});
    let answer = |expression: &str| {
        json!({
            "changes":[{"file":FILE,"content":source(expression)}],
            "criteria":[
                {"id":"AC-1","implementation":"最終ページを識別する","validation":"(2,2) で true を返す"},
                {"id":"AC-2","implementation":"手前のページを除外する","validation":"(1,2) で false を返す"}
            ],
            "unresolved":[]
        })
    };
    fixture["answers"] = json!([answer("p === 2 && n === 2"), answer("p === n")]);

    let config = &mut fixture["config"];
    config["allow"] = json!([FILE]);
    config["tests"]["regression"] = json!(["first-page", "zero", "out-of-range"]);
    config["tests"]["runtime"] = json!(["last-result", "more-results"]);
    config["mutations"] = json!({
        "always-off":{"suite":"private-AC-1","caseId":"last-twenty"},
        "bad-boundary":{"suite":"private-AC-2","caseId":"penultimate"}
    });
    let profile = &mut config["profile"];
    profile["file"] = FILE.into();
    profile["prefix"] = PREFIX.into();
    profile["suffix"] = SUFFIX.into();
    profile["reference"] = source("n - p === 0").into();
    profile["red"]["actual"] = false.into();
    profile["defects"] = json!({
        "always-off":{"anchor":PREFIX,"replacement":"false","actual":false},
        "bad-boundary":{"anchor":PREFIX,"replacement":"p + 1 >= n","actual":true}
    });
    profile["cases"]["regression"] = json!({
        "first-page":case(1,3,false),"zero":case(0,0,false),"out-of-range":case(3,2,false)
    });
    profile["cases"]["runtime"] =
        json!({"last-result":case(3,3,true),"more-results":case(2,4,false)});
    for suite in ["public-AC-1", "public-AC-2", "private-AC-1", "private-AC-2"] {
        for row in profile["cases"][suite]
            .as_object_mut()
            .context("PLAN")?
            .values_mut()
        {
            row["method"] = "isLastResultPage".into();
            row["expected"] = (row["args"][0] == row["args"][1]).into();
        }
    }
    let business = &mut profile["business"];
    business["AC-1"]["source"] = "検索結果が1ページだけなら先頭が末尾でもある".into();
    business["AC-1"]["boundary"] = case(1, 1, true);
    business["AC-1"]["counterexample"] = case(1, 2, false);
    business["AC-2"]["source"] = "次の検索結果ページが存在すれば末尾ではない".into();
    business["AC-2"]["boundary"] = case(19, 20, false);
    business["AC-2"]["counterexample"] = case(20, 20, true);
    Ok(fixture)
}
