# 候補の式の型を Rust で扱う実装計画

**担当**　`swdf worker --plan` が [src/candidate.rs](../src/candidate.rs) と [tests/candidate.rs](../tests/candidate.rs) の2ファイルを修正する。

```swdf-plan
{"id":"candidate-type-v1","files":["src/candidate.rs","tests/candidate.rs"]}
```

**目的**　候補の式に許可する型を Rust の非公開の列挙型で表し、型名の誤記や未対応の型が内部の判定に入り込む余地をなくす。既存の TypeScript 候補、プロファイル、検査結果との互換性を保つ。

## 見直す箇所

SWDF 本体は Rust で実装されている。リポジトリに独立した `.ts` や `.d.ts` はない。[単一ファイル](../examples/pager/single.json)・[複数ファイル](../examples/pager/multi.json)・[検索](../src/autonomy/search.rs) の例にある TypeScript は、SWDF が検査する入力である。

| 箇所 | 現状 | 変更方針 |
|---|---|---|
| `modules`、`Module::result_type` | 戻り型を文字列で保持する | 読み取り時に `boolean` と `number` を列挙型に変換する。関数宣言との照合には元の表記を使う |
| `type_of`、`Module::expression` | 式をたどり、文字列で型を返して比較する | 引数、リテラル、演算の判定から戻り型の照合まで同じ列挙型を使う |
| `validate_profile` | 登録メソッドの期待値と型名を比較する | 真偽値と安全な整数の区別を維持し、登録メソッドの期待値を列挙型で検査する |
| `Candidate::verify` | ローカルの静的検査で型名を証拠に記録する | 要求型と推論型をそれぞれ従来の小文字の型名に変換する。実際にコンパイラを使う場合は従来どおり終了コードを照合する |

[ADR 0003](adr/0003-runtime.md) に従い、[Oxc による型注釈の除去と QuickJS による実行](../src/runner.rs)、[隔離環境での tsc 検査](../src/candidate/static_check.rs) は維持する。[Quint のバックエンド](../spec/check_model.py) はモデル検査用で、今回の変更対象外とする。

## worker の作業順

1. 作業開始時に基点と対象2ファイルを照合する。既存の変更を保つ。
2. `tests/candidate.rs` の `Example` を使い、既存のテスト関数内に下表で未検査の振る舞いを追加する。既存の検査とテスト件数を維持する。
3. `src/candidate.rs` に非公開の `ExprType`（`Boolean`、`Number`）を定義し、上表の順に置き換える。型名の文字列との変換をプロファイル・宣言・証拠の入出力に限定する。許可する演算子、整数の範囲、エラーの判定順は維持する。
4. 差分を提示する。レビュー後に一時クローンで、基点、テストだけを追加した状態、全変更を加えた候補の順に検査する。公開契約や対応言語の変更が必要な場合は別の設計判断に回す。

## 受入条件

| 入力・操作 | 期待結果 |
|---|---|
| 単一ファイルで `returnType` を省略 | 編集対象の式は真偽値。補助関数 `next` と `prev` は従来どおり整数を返せる |
| 単一ファイルで `returnType` を指定 | `null` や `"boolean"` も含めて `SCOPE` |
| 複数ファイルのうち1件で `returnType` が欠落、未知、宣言と不一致のいずれか | `SCOPE` |
| 複数ファイルで `remaining` の期待値を整数から `false` に変更 | `PLAN` |
| 真偽式に `p + n`、数値式に `n < p`、または論理式に `p < n && 1` を指定 | `SCOPE`。不正な候補の ref を作成しない |
| [2回目の修正案](../src/demo/tests.rs) に `p < n \|\| (1 === 2)` を指定 | 理由 `SCOPE` で `HELD`。公開操作は0件 |
| ローカルの複数ファイル検査 | `proof.reports` の `static` から参照した証拠の `type` ケースで、`expected` と `actual` はともに `{"src/pager.ts":"boolean","src/remaining.ts":"number"}` |
| [単体配布の試験](../tests/runtime.rs) | 両デモとも2回目で `MERGED`。単一は通常215件・変異2件、複数は通常221件・変異3件。変異はすべて `KILLED` |

## 検証

```sh
mise exec -- cargo test --locked --features typescript --test candidate
mise exec -- cargo test --locked --features typescript --lib candidate::
mise exec -- cargo test --locked --features typescript --lib r04_type_error_in_a_repair
mise exec -- cargo test --locked --features typescript --test runtime standalone_binary_needs_only_git_for_both_local_workflows
mise run verify
```

## worker への引き渡し

[計画の実行手順](../README.md#計画を指定して候補の型判定を修正する)に従い、この文書を `swdf worker --plan docs/candidate-type-plan.md` に渡す。検証時はワーカーが `--all-features` で候補テストを実行する。[ADR 0011](adr/0011-rust-delegation.md) に沿って、SWDF 自身の修正は通常の保守 PR で扱う。この計画に PR 公開やマージの許可は含まれない。
