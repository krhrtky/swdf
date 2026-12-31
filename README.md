# SWDF — 承認された変更を検証し、GitHub PR をマージする工場

SWDF は、観測した課題から一件を選び、修正・検証・PR・マージを経て、反映後の効果を確かめる。既定で [Rust リポジトリの開発と保守](#rust-リポジトリを保守する)を扱う。SWDF 自身にも同じワーカーを使う。

TypeScript の開発を委任するには Cargo の `typescript` 機能を有効にする。[ローカルの模擬試験](#ローカルで自律運転を試す)で二件の修正と残件確認を試せる。実運用は[保護されたホスト](docs/operation.md)での個別承認が既定で、[事前委任](docs/autonomy.md)には署名が必要になる。`mode=auto` の指定だけでは起動しない。

[本体](src/lib.rs)は外部連携を含めて Rust で実装している。ビルド、ローカルの模擬実行、通常の CI に Node.js と npm は不要。TypeScript の `qualification` と `auto` では[静的検査用イメージ](docs/candidate.md)に Node.js と TypeScript 5.9.3 を用意する。

## 開発環境と変更中の検査

[mise](https://mise.jdx.dev/installing-mise.html)、Git、C コンパイラ、リンカーを用意する。[mise.toml](mise.toml) を確認し、初回はリポジトリのルートで次を実行する。CI も同じファイルから Rust 1.97.1、Python 3.11.18、Temurin 21.0.13.1、Quint 0.35.1、Apalache 0.62.4、TLA+ tools 1.7.4 を導入する。

```sh
mise trust mise.toml
mise install
mise run spec
```

| タイミング | コマンド | 検査範囲 |
|---|---|---|
| モデルを編集したら | `mise run quick` | Quint 5モデルの型検査、送信・失効・受付の10シナリオ、主・認定モデルの正常系と障害系各100回のシミュレーションと到達判定 |
| 実装前 | `mise run spec` | `quick` に加えて独立仕様の G01〜G55・Q01〜Q13 と自律選定・観測の判定例を検査し、TLC で7設定を全探索 |
| 仕様を確定する前 | `mise exec -- ./spec/verify.sh` | 一時コピーで全探索・成立例の反例検査・変異試験を実行し、検査対象のハッシュを照合 |
| 実装中 | `mise run check` | 上記に加えて本体にも同じ68件を適用し、書式と Clippy を検査 |
| 保存するたび | `mise run watch` | 起動時と保存後に `check` を実行。検査中の変更は終了後に再検査。Ctrl+C で停止 |
| マージ前 | `mise run verify` | CI と同じ全検証。変異、履歴再生、検査対象のハッシュ照合を含む |

`quick` は [通常の遷移で到達すべき状態](spec/acceptance.md#quick-で必須とする到達状態) を検査する。正常系は全100回でマージと4操作の照会が完了し、障害系は失効・応答喪失・未達・拒否などの指定状態にそれぞれ1回以上到達する必要がある。到達数はモデルと環境ごとに表示する。

モデルの正本は [Quint](spec/Factory.model) の `.qnt` ファイル。全探索では `quint compile --target=tlaplus` が生成した TLA+ を使う。5モデルの生成物を実装の履歴再生にも使う。変換は一時ディレクトリで行う。[ADR 0004](docs/adr/0004-quint.md) に検査の分担と移行の判断基準を記載した。

仕様を変えるときは、先に [契約の判定例](spec/contract_cases.rs)・[認定の判定例](spec/qualification_cases.rs) や [Quint の性質](spec/Factory.model/MCFactory.qnt)・[送信・失効・受付のテスト](spec/Factory.model/Scenarios.qnt) に期待結果を加える。`spec` で仕様の整合性を確認し、`check` で本体の不一致を再現してから実装を直す。個別の Rust テストは `mise exec -- cargo test --locked --features typescript -p swdf a13` のように絞り込める。

`watch` は初回に watchexec 2.10.0 を取り込む。Git フックの登録は不要。変更中の検査は Cargo のビルド成果物を再利用する。別の作業ツリーで作った実行ファイルの再利用を避けるため、`CARGO_TARGET_DIR` はツリーごとに分ける。[全検証](#検証を実行する)は毎回新しいディレクトリでビルドする。

## ビルドと判定

mise をシェルで有効にしていない場合は、以下の `cargo` コマンドの前に `mise exec --` を付ける。既定のビルドには SQLite を組み込む。TypeScript の解析と実行に使う Oxc と QuickJS は `--features typescript` を指定すると加わる。

```sh
cargo build --locked
./target/debug/swdf worker --capabilities
./target/debug/swdf gate < spec/example.json
```

`worker --capabilities` は既定で `{"default":"rust","languages":["rust"]}` を返す。`gate` の仕様例の出力は `"ALLOW_INTENT"`。このコマンドは観測済みのスナップショットを評価するだけで、送信権の発行も通信も行わない。`cargo run --locked -- order` は標準入力に依頼単体の UTF-8 JSON を受け取り、受理できる形式なら整形した JSON を返す。

## ワーカーのプロファイルを選ぶ

`worker --profile FILE` に対象の JSON を渡す。Rust と TypeScript で[順位付け・選定・台帳に基づく実行・観測判定](src/autonomy/product.rs)と[割当・予約・承認後の受付・精算](src/autonomy/delegation.rs)を共有する。[ADR 0011](docs/adr/0011-rust-delegation.md) に権限の違いを記す。

| 対象 | 起動方法と権限 |
|---|---|
| [Rust の開発・保守](#rust-リポジトリを保守する) | `worker --profile examples/rust/swdf.json` で探索。`--apply BASE` で指定した SHA に対し最大一件、一試行の開発を委任する |
| [TypeScript のローカル試験](#ローカルで自律運転を試す) | `typescript` 機能を有効にして `worker --profile examples/typescript/local.json` で A39 を3巡。外部への書き込みなし |
| [TypeScript の実運用](docs/autonomy.md#実運用のプロファイル) | 保護されたホストが署名済みの委任を照合し、`Worker::tick_profile` で一巡する。機能を有効にしても CLI 単体では `HOST_REQUIRED` で停止 |

TypeScript のプロファイルは機能が無効なら `TYPESCRIPT_DISABLED` で停止する。`--apply` は Rust のプロファイル専用。`--self` は従来の CLI 診断用、`--plan` は個別の変更計画をローカルで検証する補助手順である。

## 別の端末でワーカーを見る

Unix では `--record` を先頭に付けると、ワーカーの実行を記録できる。例えばリポジトリのルートで次を実行する。

```sh
./target/debug/swdf --record worker --self
```

同じユーザー、同じ起動ディレクトリの別の端末で `./target/debug/swdf tui` を開く。実行中でも終了後でも閲覧できる。特定の記録を開くには `swdf tui <実行ID>` に小文字の16進数32桁を渡す。

- `Tab` で領域を移動し、`↑` `↓` で選択する。`Enter` で実行を切り替えるか詳細を開く。`f` で末尾の追従に戻る。`q` または `Ctrl+C` で画面だけを閉じる。
- `--self` では対照確認・引数検査・入力検査の結果を追える。`--record worker --profile examples/rust/swdf.json` では探索の工程や直接起動した子の PID・役割・終了結果を確認できる。委任時には CI 待ちとマージの確認も表示する。
- 記録先は `$HOME/.local/state/swdf/watch/<起動ディレクトリのSHA-256>/<実行ID>.jsonl`。引数や環境変数、コマンドの入出力は保存しない。記録は1実行あたり最大16 MiB で、不要になった終了済みのファイルは手動で削除できる。
- 保存先の権限に問題がある場合もワーカーは実行を続ける。記録が途切れたら、結果はワーカーの出力や台帳、GitHub で確認する。[観測範囲と制約](docs/adr/0008-worker-watch.md)を参照。

## Rust リポジトリを保守する

`worker --profile` は、指定した Cargo パッケージの実行結果と Clippy の診断から一件を選ぶ。SWDF 自身も他の Rust プロジェクトと同じ手順で [JSON プロファイル](examples/rust/swdf.json)を渡す。

**信頼できる基点とプロファイルを選ぶ。** 探索だけでも対象の Rust コードをホスト上でビルド・実行する。Unix 環境で Git、Clippy とオフラインでビルドできる依存一式を用意し、変更のない作業ツリーのルートから実行する。

### 改善箇所を探す

SWDF での実行例を示す。ローカルの `HEAD` を一時ディレクトリにクローンし、Cargo をオフラインで使う。探索時は Codex を呼び出さず、GitHub に書き込まない。

```sh
mise exec -- cargo run --locked --offline -- worker --profile examples/rust/swdf.json
```

[探索処理](src/autonomy/development/repository.rs)は、[受入例](src/autonomy/development/acceptance.rs)の期待値と異なる出力を優先する。次に、許可ファイル内の一か所を置換できる Clippy の診断を比較する。SWDF の設定例では `worker --capabilities` を実行し、`/default` と `/languages` が保たれることを確認する。さらに Rust ソースを指定した依頼を `order` に渡し、対象・ファイル・受入条件を照合する。

| 出力 | 読み方 |
|---|---|
| `result` | `SELECT` なら `selected` が今回の候補。適格な候補がなければ `IDLE`。計測できなければエラーで停止 |
| `base`、`profile` | 探索したコミット SHA と、読み込んだプロファイルのダイジェスト |
| `before.goals` | 受入例ごとの実測値 `actual`、期待値 `expected`、一致の有無 `met` |
| `before.sites`、`before.profile.counters` | 同じ順序で参照箇所と実測値を記録。`some` は既に値があった回数、`fallback` は既定値を評価した回数 |
| `before.candidates` | `reason` が `PROPOSE` の候補を順位付けする。`rationale` は提案または保留の理由。セミコロンの位置や数値の桁区切りなど表記だけの変更は除外する |
| `before.ranking` | 未達の受入例を先に選ぶ。Clippy の候補では省ける評価回数が多いものを優先する。同順位なら候補 ID の昇順 |

[JSON 参照の計測](src/autonomy/development/profile.rs)では、指定した入力で既定値の評価が何回減ったかを実測する。ほかの Clippy 修正では対象の静的診断が一件減ったことと、指定した出力が保たれたことを確認する。どちらも実運用の処理時間の短縮を保証しない。

### 他の Rust リポジトリで使う

ビルド済みの `swdf` を使い、対象リポジトリのルートで `swdf worker --profile <プロファイルのパス>` を実行する。[設定例](examples/rust/swdf.json)の各項目を対象に合わせる。[設定の検査](src/autonomy/development/config.rs)も参照。

| 項目 | 指定内容 |
|---|---|
| `kind` | `"rust"`。従来の Rust 設定では省略可 |
| `package`、`binary` | Cargo のパッケージ名と、計測時に実行するバイナリ名 |
| `files` | 変更を許可する `src/` 配下の既存 `.rs` ファイルをリポジトリ相対パスで一つずつ列挙。重複、シンボリックリンク、`tests/` 配下、`tests.rs`、`*_tests.rs` は許可しない |
| `workloads` | 実行例を1〜16件。各例に引数配列 `args` と比較対象の JSON Pointer 配列 `fields` を指定。任意の文字列 `stdin` を標準入力として各例で `binary` を実行 |
| `goals` | 任意の受入例を最大16件。`file` は `files` 内の既存ファイルを指定する |
| `lazyJsonLookups` | 省略時は `false`。`true` にすると、型が `serde_json::Value` と確認できる既定値の参照を遅延させる修正も候補に加える |
| `github` | `repo` に `owner/repository`、`id` に数値のリポジトリ ID、`branch` に依頼の `target` と同じ形式の既定ブランチ（英数字で始まる英数字・`_`・`-` の1〜64文字、`HEAD` を除く）、`workflow` に数値のワークフロー ID、`path` に `.github/workflows/` 配下のファイルのパス、`job` に検査ジョブ名を指定 |

`workloads` は修正後も維持する対照である。`fields` が空なら空でない標準出力全体をバイト単位で比較する。JSON Pointer を指定した場合は全項目が存在し、各値が `null` でないことを求める。各実行例は正常終了し、計測用の出力を除き標準エラーが空でなければならない。

### 期待する動作を指定する

例えば、ページ番号と最終ページを引数にとる Rust 製の CLI で、最終ページに次のページがないことを検査するには、プロファイルに次の `goals` を加える。`workloads` には維持したい動作を指定し、変更したい出力は比較対象から外す。

```json
{
  "goals": [
    {
      "id": "last-page",
      "file": "src/main.rs",
      "title": "最終ページで次のページを案内しない",
      "args": ["2", "2"],
      "stdin": "",
      "pointer": "/hasNext",
      "expected": false
    }
  ]
}
```

`id` と `args`・`stdin`・`pointer` の組をそれぞれ一意にする。`args` と `stdin` は省略時に空になる。`binary` の標準出力を JSON として読み、`pointer` の値を `expected` と比較する。空の `pointer` は JSON 全体を表す。実行失敗、標準エラーへの出力、JSON の解析失敗、指定項目の欠落は計測エラーとして停止する。

受入例の修正対象は、ファイル直下に定義した、整数または `bool` を引数と戻り値に使う関数である。本体が一つの式で、置換前後の式が各512バイト以内であることを求める。引数、整数・真偽値、括弧、比較、論理演算、加減乗算を使える。関数呼び出しや代入は許可しない。

### 保守 PR 一件の公開とマージを許可する

**`--apply` を指定すると実際に GitHub へ書き込む。** [適用条件と制約](docs/adr/0011-rust-delegation.md)を確認し、手元の `HEAD` と対象ブランチの先端が一致し、並行更新がない状態で実行する。SWDF の例では `krhrtky/swdf` の `main` が対象になる。

```sh
mise exec -- cargo run --locked --offline -- worker --profile examples/rust/swdf.json --apply "$(git rev-parse HEAD)"
```

指定した基点で再び探索し、一位の候補を一件だけ修正する。受入例が未達なら、Codex が指定した既存ファイル内の純粋な式の置換を提案する。対象の実測値が期待値と一致し、ほかの受入例の実測値・診断・対照が変わらないことを検査する。Clippy の `MachineApplicable` は置換案を直接適用し、`clippy::or_fun_call` は副作用のない JSON 参照の遅延に限り Codex の回答と Clippy の提案の一致を求める。

候補を再計測し、対象パッケージで `cargo check --all-targets`、`cargo clippy --all-targets`、`cargo test` を通過したら PR を公開する。候補ブランチの `push` と `pull_request` の両方で CI の成功を確認する。仮マージと実際のマージの親・ツリーをそれぞれ照合し、反映版の再計測が候補と一致すると `OBSERVED` を返す。`next` は残った候補の一位で、候補がなければ `null`。一回の適用で次の PR は作成しない。

`target/swdf-worker/` が Git の無視対象ならその中に、対象外なら `git rev-parse --git-path swdf-worker` の下に、基点ごとの記録 `<base>.jsonl` と台帳 `ledger.sqlite` を残す。送信結果が不明なら `RECONCILE` で停止する。再送せず、記録を残したまま GitHub と照合する。反映後の再計測値が候補と異なる場合は `REEVALUATE`、計測不能または期限外なら `UNVERIFIED` を記録する。マージ確認後の観測期限は1時間である。中断して結果が残らなかった場合は、適用を繰り返さず台帳と反映版を確認する。

### 計画を指定して候補の型判定を修正する

Unix のリポジトリ直下で [型判定の計画](docs/candidate-type-plan.md) を `--plan` に渡す。現在扱えるのは `candidate-type-v1` の1件で、対象は `src/candidate.rs` と `tests/candidate.rs`。計画モードから GitHub への書き込みは行わない。

```sh
plan=docs/candidate-type-plan.md
base=$(git rev-parse HEAD)
mise exec -- cargo build --locked --offline
mise exec -- ./target/debug/swdf worker --plan "$plan"
```

`SELECT` で基点、対象、計画のダイジェストを確認する。この段階ではモデルを呼ばない。型の移行と検査の追加を確認できる基点では `IDLE` を返し、`--base` を指定してもモデルを呼ばない。

`SELECT` の場合、次のコマンドは読み取り専用の `codex exec` に計画本文と基点の2ファイルを渡し、置換案を1回取得する。ログイン済みの Codex CLI が必要で、モデルの利用料が発生し得る。

```sh
mise exec -- ./target/debug/swdf worker --plan "$plan" --base "$base"
```

用意済みの置換案を使う場合は同じコマンドの末尾に `--edits FILE` を付ける。モデル呼び出しを省き、JSON `{"edits":[{"file":"対象パス","old":"元の文字列","new":"置換後の文字列"}]}` を読み込む。各 `old` は基点で一意かつ互いに重ならないこと。テストは既存の関数内への行の挿入だけを扱う。

`PROPOSED` の `patch` にある差分を読み、信頼できる基点・変更内容であることを確認する。検証は一時クローンで行うが、ビルドとテストはホストの権限で動く。確認後、返された `review` の64桁を指定する。

```sh
review='<確認した review の値>'
mise exec -- ./target/debug/swdf worker --plan "$plan" --base "$base" --verify "$review"
```

基点とテスト追加後の `cargo test --all-features --test candidate`、全変更後の `./verify.sh` が通ると `REVIEW_READY` を返す。実行には開発用ツールとオフラインで使える Cargo 依存が必要。結果と差分は `target/swdf-plan/<review>/report.json` と `candidate.patch` に保存する。

**作業ツリーへ反映する場合**は検証コマンドの末尾に `--write` を付ける。検証をすべて実行し、成功後に2ファイルを更新して `WRITTEN` を返す。ステージングとコミットは行わない。基点・計画・差分が変わった場合や対象にローカル変更がある場合は停止する。対象外の未コミット変更は検証に含まれない。[判断の背景と制約](docs/adr/0009-candidate-type-plan.md)

### SWDF 自身の CLI を計測する

従来の `worker --self` は、SWDF の CLI に不正な UTF-8 を渡す固定例との互換性のために残している。`worker --profile` の選定や計測にはこの固定例を使わない。

```sh
mise exec -- cargo run --locked -- worker --self
```

`before.arguments` は `inspect-merge` の9例、`before.input` は `order` と `gate` の計6例のうち、期待どおりに拒否できなかった件数。`before.controls` は対照5件の成功数。失敗件数が多い方を選び、同数で1件以上なら `arguments` を優先する。両方が0なら `IDLE` を返す。

`--self` は診断専用。`--self --apply BASE` は `SELF_APPLY_REMOVED` で停止する。開発を委任するときは [Rust のプロファイル](#rust-リポジトリを保守する)を使う。

## SWDF 自身の PR を検査する

このリポジトリの PR では、CI がビルドした SWDF で GitHub の仮マージの親が基点・候補の順になっているかを調べる。候補が基点の直後の1コミットなら、ファイル内容とモードを含む Git ツリーも候補と照合する。同じ検査はローカルでも実行できる。

```sh
./target/debug/swdf inspect-merge "$BASE" "$HEAD_SHA" "$MERGE"
```

3つの引数は順に基点、候補、仮マージの完全なコミット SHA。[取得手順と結果の読み方](docs/github.md#swdf-自身の-pr-での照合)を参照。この照合で承認や送信権は発行しない。SWDF 自身の変更は通常の PR で扱う。

## ローカルで自律運転を試す

```sh
mise exec -- cargo run --locked --features typescript -- worker --profile examples/typescript/local.json
```

[設定例](examples/typescript/local.json) は `{"kind":"typescript","mode":"local"}`。従来の `worker --local` でも同じ試験を実行できる。一時リポジトリに、一覧と検索の最終ページで起きる二つの不具合を用意する。[ローカルの接続例](src/autonomy/local.rs) は時刻、監視データ、モデル回答、GitHub を模擬し、署名、SQLite、Git のコミット、対象版の API 実行を実際に検査する。利用者の作業ツリーや GitHub のブランチは更新しない。

| JSON の出力 | 正常時の確認点 |
|---|---|
| `cycles` | `listing`、`search` の順で `MERGED`、3巡目は `IDLE`。1件目の `merge` が2件目の `base` に一致 |
| `cycles[].candidates` | 1巡目は影響12件の一覧が1位、5件の検索が2位。2巡目は一覧が処理済みで検索が1位。3巡目は両方が `PROCESSED` で `rank` は null。選んだ候補だけ `selected` が true |
| `observations` | 各件で `OBSERVED`、`failures` は0。ref・PR・status・merge の各操作が1回。各 `merge` で `confirmedAt ≤ observedAt ≤ receivedAt < deadline` が成立 |
| `usage` | 2件着手、費用40、予約残額0。費用は試験用の単位 |

試験は3巡で終了し、一時リポジトリと台帳を削除する。実運用のスケジュール登録や資格発行は行わない。継続実行と接続先の責務は [運用手順](docs/operation.md#事前委任での起動と停止) に記す。

## ローカルで一件を試す

デモには `typescript` 機能と Git が必要。デモはビルド済みの実行ファイルだけを別の場所にコピーしても動作する。[単体配布の試験](tests/runtime.rs) では、空のディレクトリに実行ファイルと Git へのリンクだけを置いて両方の例を実行する。

```sh
cargo build --locked --features typescript
./target/debug/swdf demo
./target/debug/swdf demo --multi
cargo test --locked --features typescript
```

`demo` は一時ディレクトリ内に台帳と Git リポジトリを作る。1回目は公開例だけに合わせた案が非公開例で失敗する。2回目の合格後に ref、PR、status、merge を各1回発行し、模擬マージの確認後に `MERGED` と各 SHA を出力する。終了時に一時データを削除する。GitHub の認証情報やモデル利用料は不要。

`--multi` ではページ送りに残りページ数の計算を加え、2ファイルを1コミットで変更する。通常検査221件と必須変異3件を実行する。モデルの回答と GitHub を模擬し、Git の実オブジェクト、別台帳の証拠、API の実測値を照合する。

## 最初に読む箇所

| 目的 | 入口 |
|---|---|
| Rust の開発を委任する | [設定例](examples/rust/swdf.json)・[共通の委任処理](src/autonomy/delegation.rs)・[ADR 0011](docs/adr/0011-rust-delegation.md) |
| TypeScript の実行や復旧の手順を確認する | [運用手順](docs/operation.md)・[候補の検査](docs/candidate.md)・[GitHub 接続](docs/github.md) |
| 採否、利用後の結果、再認定を扱う | [要求と認定の管理](docs/governance.md)・[ADR 0003](docs/adr/0003-runtime.md) |
| 調査から設計までの根拠を追う | [書籍・Lauren Tan 氏・公開事例・公式仕様の比較](docs/research.md) → [ADR 0001](docs/adr/0001-autonomous-merge.md)・[ADR 0002](docs/adr/0002-verification.md) |
| 実装の契約と受入条件を確認する | [実装契約 R01〜R36](spec/factory.md) → [構築後の受入試験 A01〜A54](spec/acceptance.md#4-構築後の受入試験) |
| 個別の指示なしで課題を選ぶ条件を確認する | [事前委任の決定](docs/adr/0005-delegated-autonomy.md) → [設計](docs/autonomy.md)・[選定と観測の判定例](spec/autonomy.rs)・[受入試験 A39〜A54](spec/acceptance.md#委任による自律運転) |
| 提案を診断し、保守者の署名で自動起動する | [R37〜R40 と受入試験 A55〜A66](spec/readiness.md)・[R37〜R40 の形式検証](spec/readiness.md#実装前の形式検証)・[実装設計](docs/readiness.md)・[ADR 0006](docs/adr/0006-approval-readiness.md) |
| 入力と判断結果を確かめる | [ページ送りの不具合例](spec/example.json) → [JSON Schema](spec/contract.schema.json) → [判定テスト G01〜G55](spec/contract_cases.rs) |
| 二重送信や古い証拠の流用を検討する | [状態遷移](spec/Factory.model/Factory.qnt) → [求める性質](spec/Factory.model/MCFactory.qnt) → [反例検査](spec/check_model.py) |
| 工場が外部へ書き込める条件を確認する | [認定・期限・監視と送信の競合](spec/Factory.model/Certification.qnt) → [認定の性質](spec/Factory.model/MCCertification.qnt)・[要求と工場の判定例 Q01〜Q13](spec/qualification_cases.rs) |
| 検証を再実行する | [依存関係・コマンド・期待結果・限界](spec/acceptance.md) |

[工場の認定と自動停止](spec/factory.md#7-工場の認定と自動停止)では、検査の未起動、認定期限切れ、環境差異、要求と期待値の共通の誤りを扱う。[要求を選ぶ判断と検証](spec/factory.md#8-要求を選ぶ判断と検証)では、原則と目標に基づく提案と採否の根拠を扱う。ローカル試験と実環境の認定は別に管理する。

## 検証を実行する

```sh
mise run verify
```

[統合検査](verify.sh) は一時コピーで既定の依存関係に Oxc と QuickJS が含まれないことを確認する。既定と全機能の両方でビルド、Clippy、テストを実行し、全機能の試験結果で件数と A01〜A66 の網羅を検査する。既存の判定例との比較、Quint モデルへの履歴再生、[仕様単体の検査](spec/verify.sh) も行う。仕様だけの全検証は `mise exec -- ./spec/verify.sh` で実行できる。必要なツールを用意済みなら `./verify.sh` でも実行できる。専用イメージが必要な [Docker 接続試験](docs/candidate.md#隔離と-codex-cli-の接続試験) は通常テストの対象から外し、`./test/docker.sh` で個別に実行する。

[受入基準と実行環境](spec/acceptance.md) に従い、一時コピーで契約テスト55件、認定などの判定例13件、[判定式の変異42件](spec/lib.rs)、送信遷移を外す試験2件、Quint モデル7設定の全探索・成立例49件・モデルの変異77件を検査する。このうち [R37〜R40](spec/readiness.md#実装前の形式検証) は3設定・成立例24件・変異44件を占める。[GitHub Actions](.github/workflows/verify-spec.yml) は PR、push、手動、毎週月曜 12:17（日本時間）に同じ入口を使う。実行中に必須検査が欠けたら不合格とする。CI 自体の未起動は独立した監視報告と検査予定の期限で検知する。

- **R13 検証能力の保証**　正常対照の成功に加え、必須の変異が指定した理由で全て検出されることを要求する。例えば G36 は親が1個でも承認した基点と異なれば拒否し、M04 で親の個数だけを比べる判定器に差し替えると失敗する。
- **R14 検証結果の有効性の保証**　公開・送信前に候補、仕様、テスト、検証器、依存、環境、承認世代と証拠を再照合する。変更を元に戻しても一度失効した合格は使えない。
- **R15〜R16 工場の認定**　予定した検査の完了記録と、独立した監視者の報告に別々の期限を設ける。事前確認後に一方でも期限に達したら未消費の送信権を使わない。発行済みの操作は結果を照会する。
- **R17〜R22 要求・検証環境の妥当性**　検査と仕様に共通の誤りを独立した業務例で調べ、実環境との違い、停滞、構成変更、未開示例の漏えい、利用後の結果を再評価する。
- **R23〜R29 要求の選定**　原則と目標の版を固定し、入力の欠落と分類漏れを別々に測る。Agent は仮説を検証して提案する。個別承認では人が採否を決める。規則の変更は常に人が決める。
- **R30 複合障害**　別試行の不明や欠落で、確認済みの不良通過を覆わない。Q04 では6試行の全4,096通りを通常順と逆順で調べる。
- **R31〜R36 事前委任**　5候補の全120順列、処理済みの除外、観測の期限・矛盾などを独立仕様で検査する。本体のローカル試験で A39〜A54 を扱い、専用環境での受入証拠と分けて管理する。
- **R37〜R40 個別承認と診断**　[A55〜A66](spec/readiness.md#受入例) で、診断の読取専用性、署名と受付待ちの同時保存、通知欠落・競合・失効、利用結果と次の対応を確認する。ローカルの試験は模擬 GitHub、試験鍵、実際の Git と SQLite を使う。

[仕様の判定器](spec/check_contract.rs)・[認定の判定器](spec/check_qualification.rs) と [本体](test/mutants/main.rs) に同じ G01〜G55、Q01〜Q13 を適用する。[変異試験](spec/build.rs) は Rust ソースの指定箇所だけを変更した M01〜M42 を試験専用の実行ファイルにコンパイルし、検出したケースと理由を照合する。[履歴の再生](test/tlc/trace.rs)では、成功、競合、応答喪失を主・認定モデルに、A59 の診断から利用結果までを追加の3モデルに投影する。専用 repo での強制と [A01〜A38 と委任時の A39〜A54](spec/acceptance.md#4-構築後の受入試験) の受入は別途必要になる。

## 個別承認した一件の流れ

```mermaid
flowchart TD
  start["人が目的・非目標・検査計画を承認"] --> intake{"同じ依頼があるか"}
  intake -->|同一内容| existing["現在の状態と結果を返す"]
  intake -->|内容が違う| stop["停止して根拠を提示"]
  intake -->|新規| before["修正前の不具合を確認"]
  before -->|再現| build["Codex が実装して候補を固定"]
  before -->|不明| stop
  build --> test{"実物・全ケース・正常対照・必須変異を検査"}
  test -->|修正可能で予算内| build
  test -->|不明・上限到達| stop
  test -->|全件合格| health{"認定・監視・予定実績は有効か"}
  health -->|いいえ・不明| stop
  health -->|各書込で確認| pr["GitHub PR と必須ステータスを作成"]
  pr --> gate{"対象・証拠・承認世代・認定・保護・権限を再照合"}
  gate -->|不一致| stop
  gate -->|一致| once["失効がないことを確認して送信権を一度だけ消費しマージ要求"]
  once --> read{"GitHub で適用を確認"}
  read -->|親と内容が一致| done["MERGED と証拠を保存"]
  read -->|不明| unknown["UNKNOWN のまま再送を禁止"]
  read -->|拒否・矛盾| stop
```

例えば最終ページで「次へ」を無効にする依頼に対し、常に無効にする変更も、最終ページだけを試せば合格する。[例題](spec/acceptance.md#2-一件の具体例) では有効な210通りを列挙し、その変更が190通りで間違うことを示す。工場は事前に正常系・境界例・既知不良を用意し、検査そのものが欠陥を検出できることも確かめる。

## 実装の変更と導入の順序

1. R01〜R40 を規範、JSON Schema を既存の依頼・判定の形式、判定テストを期待例、Quint を限定した競合モデルとして読む。調査資料の事例から権限を追加しない。相互に食い違ったら、反例と影響する要件 ID を示して該当箇所の実装を止める。テストを弱めて合わせない。
2. 最初に依頼の受理・重複検出と純粋な合否判定を作る。G01〜G55 と Q01〜Q13 と同じ入出力を本体でも確かめる。検証済みフラグは保護された証拠から導出し、依頼者に指定させない。
3. 次に隔離した実装・修正・検証と、永続台帳、模擬 GitHub を接続する。並行実行、クラッシュ、応答喪失を再現し、実装トレースと状態モデルの対応を確かめる。
4. その後、専用の検証リポジトリで実際の Codex と GitHub を接続する。対象プロジェクトでは事前に受入試験と並行評価を行い、認定した範囲でのみ自動マージを有効にする。委任には [追加の導入条件](spec/acceptance.md#5-段階的な導入と解除) を適用する。

**導入前に確定すべき環境値**は、対象 repo とブランチ、許可ファイルと影響範囲、固定したビルド・検査・既知不良の一式、承認者、モデルと費用上限、証拠保管先、App と保護ルール、認定の対象・期限、独立監視の経路・予定・期限、判断原則、上位と個別の目標、比較条件、利用後の確認方法である。例の数値や識別子を導入先に流用しない。未設定でもローカルの模擬検証は可能。実環境への書込は有効化しない。

## 保証範囲

- **解釈と整合性**　入力を構造化し、成功・拒否・保留の実例を持つ。要件の意味が正しいかは承認と独立した期待値に依存する。
- **冪等性**　同じ依頼の再送では既存結果を返す。一度使った外部操作の送信権は再発行しない。障害時に処理が止まる場合がある。
- **偽陰性**　欠陥がある変更を合格させる見逃しを指す。既知不良が意図した理由で落ち、正常例が通ることを要求する。未知の欠陥をすべて排除したという意味ではない。
