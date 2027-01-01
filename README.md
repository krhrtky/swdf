# SWDF — Rust で動かす Software Factory

[設計との差と対応範囲](domain/autonomy/autonomy.md#設計と実装の差) ・ [設定例](domain/autonomy/autonomy.example.json) ・ [設計判断](docs/adr/0015-autonomous-host.md) ・ [Quint と Rust の全遷移照合](#quint-と-rust-の全遷移照合)

## 複数案件を自律運転する

Rust 1.87.0、Git、Node.js 26 を使う。`auto-init` は空のローカルディレクトリに、試験用の署名付き委任、監視元、共有 Git リポジトリを用意する。`auto` は対象を観測し、案件を選んで承認・実装・検証・模擬公開・統合後の観測まで進める。既定の設定では外部の資格を使わない。

**既存の台帳を使っている場合**　署名対象が変わった[旧委任](domain/autonomy/autonomy.md#設計と実装の差)と、相対パスの解決元を記録していない[旧監視台帳](domain/discovery/discovery.md)は、新規着手の前に移行手順を確認する。旧 DIR は監査・照会用に残す。起動後に回答が確定しないまま中断した試行は、費用を保持して `HELD` で停止する。候補固定前の中断に続けて新しい試行を予約した履歴は [Application](domain/application/application-contract.md#一件の有限モデル) で再生できない。

```sh
cargo build --locked
lab=$(mktemp -d)
target/debug/swdf auto-init "$lab"
target/debug/swdf auto "$lab" 3
target/debug/swdf auto-status "$lab"
git --git-dir="$lab/product.git" log --oneline --parents --first-parent main
```

| 巡回 | 期待する結果 | 累計予約 | 累計支出 |
|---|---|---:|---:|
| 1 | 影響12件の `list` を統合し `OBSERVED` | 15 | 5 |
| 2 | 1件目のマージを基点に、影響5件の `search` を統合し `OBSERVED` | 30 | 10 |
| 3 | 2件とも処理済みで `IDLE`。追加送信なし | 30 | 10 |

`orders[0].job.merge.head` と `orders[1].job.base` は一致する。各 `mockSends` は `createRef, createPR, publishStatus, merge` の順で各1回。再起動は同じディレクトリを指定する。回数を省略した `target/debug/swdf auto "$lab"` は `IDLE` でも定期巡回を続ける。新しい測定値は [monitor.json の契約](domain/autonomy/autonomy.md#入力と正解) に沿って配信する。

| 運用操作 | コマンド |
|---|---|
| 初期設定を選ぶ | `swdf auto-init DIR CONFIG`。ファイル、関数、優先度、目標、監視条件を指定。ページ送りのほか在庫警告 `threshold-5` などが使える |
| 巡回・停止を監視する | 別プロセスで `swdf auto-monitor DIR --watch`。`--watch` を省くと1回だけ検査 |
| 委任を取り消す | `swdf auto-stop DIR`。停止理由を保存し、新規の選定・送信を停止する |
| 応答喪失後に照会する | `swdf auto-reconcile DIR`。消費した操作を再送せず、対象の結果だけを照会する |

[在庫警告と検索の設定例](domain/autonomy/autonomy.md#在庫警告と検索を同じ対象で試す) では、1件目の初回候補にだけ欠陥を入れ、再試行時の判定と費用まで確認できる。

ローカルの `qualification` 専用。承認範囲は登録済みの2引数 TypeScript 関数と比較式に限る。Git と Node.js の実行、SQLite での台帳管理は実物を使う。モデル回答、PR の公開とマージ、課金、CI と運用者の権限分離は模擬する。試験用委任から [実案件 PAGER-17-R2](verification/fixtures/pager-revision.json) の再承認は発行しない。

### 開発リポジトリごとにインスタンスを分ける

**1つの状態ディレクトリにつき開発対象は1リポジトリ。** 設定の最上位に `"repository": "owner/repo"` を指定する。すべての規則が同じリポジトリのソースと Issue を使う。アプリごとに DIR と `auto` プロセスを分けることで、予算、台帳、停止を独立して管理できる。

- `auto-init` は GitHub.com の `main` を `DIR/product.git` に取得し、リポジトリの数値 ID、ノード ID、コミット SHA を委任に固定する。実リポジトリでは試験用の数値 `repo` を設定例から削除する。残す場合は GitHub の数値 ID と一致する必要がある。
- `auto-status DIR` の `development` で開発対象と初期 SHA を確認できる。`auto` は巡回時と操作前にリモートを再確認する。GitHub の `main` が動いたら新しい委任が必要になる。対象ファイルの欠落は `sourceChecks` に `SOURCE_MISSING`、登録した元の内容との違いは `SOURCE_MISMATCH` と表示する。いずれも該当規則は見送る。
- 同じ HOME で同一リポジトリに有効な登録は1つ。登録は `~/.local/state/swdf/instances/` に保存する。再起動には同じ DIR を使う。別の DIR へ移す場合は `swdf auto-stop DIR` で登録を解放する。期限到達後も引き継げる。別ホスト・別 HOME 間の重複は防止しない。
- 旧設定はアプリごとに分割して新しい DIR で初期化する。`issue.repository` と `report_repository` は開発先と同名の場合のみ指定可能。オフライン試験の数値 `repo` だけの設定からは GitHub を操作できない。[要件と受入条件](domain/autonomy/autonomy.md#インスタンスと開発対象) ・ [設計判断](docs/adr/0020-single-repository.md)

### GitHub Issue を直接読んで着手と継続を判断する

`profiles[].issue.number` を指定すると、`auto` が開発リポジトリから状態・本文・未解決の依存件数を取得する。別の `watch` プロセスや `monitor.json` への転記は不要。GitHub への書き込みは既定で無効。

[Issue 本文の記入例](domain/autonomy/autonomy.md#issue-本文の判定) に沿って、目的、対象ファイルと関数、再現手順、真偽両方の入出力例を記載する。本文だけで実行範囲や権限は増えない。

次は一覧のプロファイルだけを残し、このリポジトリの[検証用 Issue #13](https://github.com/krhrtky/swdf/issues/13) を1巡確認する例。未担当の Open 状態で受入条件が欠けていれば、`issues.list.readiness.decision` は `BLOCKED` となり、予約は0件になる。ソースと Issue を読み取れる資格を環境変数 `SWDF_GITHUB_TOKEN` に設定し、`curl` と `jq` を用意する。

```sh
cargo build --locked
run=$(mktemp -d)
jq 'del(.repo) | .repository = "krhrtky/swdf" |
    .profiles = .profiles[:1] | .interval_seconds = 60 |
    .profiles[0].issue = {"number":13}' \
    domain/autonomy/autonomy.example.json > "$run/config.json"
target/debug/swdf auto-init "$run/state" "$run/config.json"
target/debug/swdf auto "$run/state" 1
target/debug/swdf auto-status "$run/state" | jq '{development,decision,reason,issueStates,issueReads,issues,lastIssueCheck,sourceChecks,excluded,count}'
```

- 検証を終えるときは `target/debug/swdf auto-stop "$run/state"` で登録を解放する。
- 回数の `1` を省くと常駐する。着手前のクローズは `RESOLVED`、担当ありは `ALREADY_ASSIGNED`。適格な候補がない間は `IDLE`、取得できない間は `HELD` で次の巡回を待つ。
- `issues.list.readiness` の `decision` が `READY` なら既存の検査に進む。情報不足や依存未了は `BLOCKED`、委任内容との矛盾や追加権限の要求は `ESCALATE` になる。`reasons` と `missing` を確認し、着手前なら、修正後にその Issue の確認時刻を迎えた巡回で再評価される。
- 着手後は選定時の `issues` と再取得した `lastIssueCheck.issue` を比較する。クローズ、担当の追加、本文の不備、依存の追加、版の変化、取得失敗で `SUSPENDED` となり、再起動しても新しい送信を止める。[判定条件と確認方法](domain/autonomy/autonomy.md#github-issue-による着手と継続の判定)

### SWDF 内で Issue ごとの待機状態を確認する

`auto` は実行できない Issue の判定と次回確認時刻を `DIR/factory.db` に保存する。同じ DIR で再起動すると待機を引き継ぐ。待機のために GitHub のラベル、担当者、Open・Closed を変更する必要はない。

```sh
target/debug/swdf auto-status "$run/state" |
  jq '{issue: .issueStates["13"], wait: .issueWaits.list, issueReads, next}'
```

| `issueStates["13"].state` | 次に確認すること |
|---|---|
| `UNREAD` | 初回取得の前。取得できない場合は `reason` を確認 |
| `WAITING_FOR_UPDATE` | `issues.list.readiness` の不足事項、担当、Open・Closed を確認 |
| `WAITING_FOR_DEPENDENCIES` | GitHub の未解決依存件数、または本文の「依存関係」を確認 |
| `WAITING_FOR_SOURCE` | 本文は適格。対象ファイルと登録した元のコードを `sourceChecks` で確認 |
| `READY`、`IN_PROGRESS`、`COMPLETED` | Issue の条件充足、作業中、処理済み |
| `SUSPENDED` | インスタンスの停止理由を `reason` で確認 |

クローズ済み・担当ありの Issue は、未解決依存があっても `WAITING_FOR_UPDATE` と表示する。未担当の Open になった時点で依存が残っていれば、再確認時に `WAITING_FOR_DEPENDENCIES` に変わる。[全状態の優先順位と復旧条件](domain/autonomy/autonomy.md#issue-の確定と表示順)

確認間隔の既定値は60秒。本文、状態、担当者数、未解決依存件数に変更がなければ120秒、240秒と倍増し、最大1時間になる。変更を検知しても条件を満たさない場合は初期値に戻る。設定の最上位で `issue_retry_seconds` と `issue_retry_max_seconds` を指定できる。

`nextCheckAt` は再確認できる最初の時刻（Unix 秒）。検知はこの時刻以降の新規選定時になる。全件待機中は最も早い再確認時刻まで巡回を休み、他の候補があれば通常の巡回を続ける。`issueReads` は最新の確定済み選定で実際に読み取った規則 ID の一覧。作業中の Issue は引き続き操作前に確認する。[要件と受入条件](domain/autonomy/autonomy.md#issue-ごとの待機と再確認) ・ [設計判断](docs/adr/0021-issue-wait.md)

### Issue の起票者に保留理由を知らせる

`auto-status` の `guidance` に、保留・要確認の理由、修正方法、再確認を待てばよいか新しい委任が必要かを規則別に表示する。例えば上の実行例では `target/debug/swdf auto-status "$run/state" | jq -r '.guidance.list'` で確認できる。

通知を保留したときは `last.github.error` を確認する。選定後に巡回が中断しても、同じ DIR から再開すれば元の通知結果を復元する。復旧時に読み取りも失敗した場合は `last.recheckError` に表示する。取消しが先に確定した場合は新しい投稿を行わない。送信権の確定後に取り消した場合は、取得済みの1回が届く可能性がある。

**報告先はインスタンスの開発リポジトリに固定される。** 書き込みを有効にした規則では実際に GitHub に投稿する。

| `profiles[].github_write` | 動作 |
|---|---|
| 省略 | 投稿は行わない。`issue` があれば読み取りと判定だけを行う |
| `"comment"` | `issue.number` で指定した既存 Issue に保留理由と修正方法を返信する |
| `"create_and_comment"` | `issue` を省く。監視値が目標未達で再現・選定の条件を満たすと検証用 Issue を作成する。次の巡回からその Issue を取得して判定・通知する。初期監視値も判定対象になる |

次の例は、ストアの既存 Issue に返信する設定と、検索アプリに新しく起票する設定を別々に作る。投稿は行わない。

```sh
apps=$(mktemp -d)
jq 'del(.repo) | .repository = "example/store" | .profiles = [.profiles[0]] |
    .profiles[0] += {"github_write":"comment","issue":{"number":42}}' \
    domain/autonomy/autonomy.example.json > "$apps/store.json"
jq 'del(.repo) | .repository = "example/search" | .profiles = [.profiles[1]] |
    .profiles[0].github_write = "create_and_comment"' \
    domain/autonomy/autonomy.example.json > "$apps/search.json"
```

運転するときは `auto-init` と `auto` に読取用 `SWDF_GITHUB_TOKEN` を渡す。投稿を許可する `auto` には、対象アプリの Issues への書込権限を持つ `SWDF_GITHUB_WRITE_TOKEN` も渡す。アプリごとにアクセス範囲を絞った資格を使う。資格は設定ファイルに書かない。

`auto-status` の `github[]` に投稿先、リポジトリ ID、投稿結果を表示し、`last.github.error` に直近の投稿エラーを表示する。同じ本文と診断には繰り返しコメントしない。メールやアプリへの配信は起票者の GitHub 通知設定に依存する。[判定条件・再送と復旧](domain/autonomy/autonomy.md#github-への自動起票とコメント)

## SWDF 本体の保守差分を検証して監視する

`swdf maintenance-watch SOURCE DIR BASE SHA256` は保守者が指定した差分を1回だけ適用し、検証後も常駐する。[保守用の実行範囲](docs/adr/0008-worker-watch.md#保守差分の検証)に従い、`auto` の委任や `scan` の推薦からは起動しない。

- `SOURCE` は信頼するローカル Git リポジトリ、`BASE` はそのコミットの40桁の ID。`DIR` はリポジトリ外の新しい専用ディレクトリ。確認済みの Git 差分を `DIR/change.patch` に置き、ファイルの SHA-256 を小文字16進で渡す。
- `DIR/checkout` に複製し、リモートを削除してから指定コミットに差分を適用する。`cargo test --locked --offline` の出力は `DIR/test.log` に残る。テストは実行ユーザーの権限で動くため、ソースと差分の両方を事前に確認する。
- `DIR/status.json` の `VERIFIED` はテスト合格と候補の一致を示す。以後30秒ごとにコミット、ステージしたツリー、作業ツリーの変更と未追跡ファイル（Git の除外対象を除く）を確認し、確認時刻 `at` を更新する。変更を検出すると `FAILED` で終了する。
- 監視を終えるには `DIR/stop` を作成する。実行中のテストは終了まで待つ。次の差分には新しい `DIR` を使う。元の作業ツリーへの適用、コミット、プッシュは行わない。

## 課題を自動で探す

[課題の発見と定期巡回](domain/discovery/discovery.md#手元で再現する) では、GitHub Issues、監視値、障害報告、別の検証元の再現記録を読み、目標との差から審査用の課題を生成する。チケットがなくても実測に基づき推薦できる。[設定例](domain/discovery/discovery.example.json) と手順中の JSON でネットワークなしで試せる。

| コマンド | 動作 |
|---|---|
| `swdf scan DIR CONFIG` | 全件を収集し、根拠・除外理由・順位・次の一件を表示 |
| `swdf watch DIR CONFIG` | 起動後に自動巡回。中断した場合も元の期限と確定済みの記録を保持 |
| `swdf patrol-status DIR` ・ `swdf monitor DIR` | 最新結果を確認、または別プロセスで未起動・停滞を監視 |

推薦は `REVIEW_ONLY`。外部課題の登録、実装の起動、マージの権限は与えない。下記の一件用コマンドとは別の状態ディレクトリで動かす。

## 一件を動かす

[改訂依頼 PAGER-17-R2](verification/fixtures/pager-revision.json) の承認から候補の修正、独立検査、模擬マージ、利用結果の判定までをローカルで再現できる。**実案件は再承認待ち**。旧依頼の上限20を21に広げ、総数22や小数などの範囲外は従来の挙動を守る。[判断の根拠と比較例](docs/adr/0013-pager-revision.md)

Rust 1.87.0、Git、Node.js 26 を使う。動作確認環境は macOS。作業先には自分が管理する空のローカルディレクトリを指定する。下記の `mktemp` はリポジトリ外で独立した試験環境を一つ作る。

```sh
cargo build --locked
work=$(mktemp -d)
target/debug/swdf demo "$work"
target/debug/swdf inspect "$work"
target/debug/swdf observe "$work" 100 0 true
```

- `demo` の初回候補は公開例に合うが、最終位置20件と実動1件で失敗する。2回目は動的検査4,360件と対照・変異を通過する。`mockSends` は `createRef, createPR, publishStatus, merge` が順に各1回。`phase=MERGED`、利用結果は `outcome=WAIT` となる。
- `inspect` は保存した承認、受領証、検査原本と確定済みの操作を再照合する。同じディレクトリで `demo` を再実行しても完了済みの仕事は増えない。別の空ディレクトリは別の試験環境であり、二重実行の防止はディレクトリ内に限る。
- `observe` は観測期限に、期限前に届いた修正版の集計を模擬する。引数は最終ページ表示数、無効遷移数、途中からの移動成功。`100 0 true` で `OBSERVED`、`99 0 true` だけなら `NO_EXPANSION`、`100 1 true` だけなら `REEVALUATE`。検査原本の欠落や観測対象のマージ先の不一致があれば、既存の統合記録を保って報告を拒否する。達成・未達の確定報告が衝突すれば `REVIEW`。最後が `false` なら `SUSPENDED` で既存の統合記録を保持する。

ローカルでの判定と再開の流れを示す。各操作の厳密な遷移は [R11](domain/factory/contract.md) に従う。

```mermaid
flowchart TD
    A["改訂依頼・模擬署名を照合"] --> B["基点で不具合を再現"]
    B --> C["試行を予約・入力を固定"]
    C --> D["回答を検査し候補を Git に固定"]
    D --> E{"独立検査と対照"}
    E -->|"修正可能・残枠あり・同じ失敗の反復なし"| C
    E -->|"範囲外を変更・不明・上限到達"| F["停止"]
    E -->|"全件合格"| G["受領証と検査原本を照合"]
    G --> H["次の操作の権利を消費し一度だけ送信"]
    H --> I{"送信先で適用を確認"}
    I -->|"未確定"| J["UNKNOWN・照会のみ"]
    J -->|"照会結果"| I
    I -->|"拒否・矛盾"| F
    I -->|"適用済み・残りあり"| G
    I -->|"マージを確認"| K["MERGED・効果は WAIT"]
    K --> L["証拠と対象版を再照合し利用結果を判定"]
```

### 回答案を検査する

`verify` は [許可した戻り式](verification/pager/verification-cases.md#候補式の文法) を Rust で評価する。例として `target/debug/swdf verify 'p < n'` は有効域の231組を通過しても域外42組で失敗し、終了値1になる。式単独の検査では案件を作らない。同じ式を回答として `run` で試すと、`phase=HELD`、`reason=OUTSIDE_CHANGE`、模擬送信0件で基点を維持する。

次は [回答形式](domain/factory/codex-answer.schema.json) に従うファイルを扱う例。例示データの分割に jq を使う。`input` は初回の承認・受付と模擬費用の予約を行い、[標準入力](domain/factory/codex-execution.md#ローカルで再現する改訂依頼)のバイト列を出力する。実モデルは起動しない。

```sh
sample=$(mktemp -d)
target/debug/swdf input "$sample/job" > "$sample/prompt"
target/debug/swdf answers | jq '.[0]' > "$sample/first.json"
target/debug/swdf answers | jq '.[1]' > "$sample/second.json"
target/debug/swdf run "$sample/job" "$sample/first.json" "$sample/second.json"
git --git-dir="$sample/job/product.git" log --oneline --parents main
```

`run` には試行番号順に1〜3ファイルを渡す。修正可能な違反で次の回答がなければ `BUILD` で待つ。`input` で次の指摘を取得し、確定済みの回答を先頭に含めて再度 `run` する。確定分は台帳から復元する。`input` の後に `run` で担当を引き継ぐと、通し実行と比べて担当世代と監査番号が1ずつ増える。費用予約と送信は重複しない。未確定操作は自動照会の残り枠数にかかわらず、自動枠を消費せずに `reconcile DIR` で同じ操作だけを照会できる。

終了値は正常終了0、拒否・エラー・停止1、回答待ちなどの途中状態2、操作未確定3。効果の達否は `outcome` で確認する。

## 確かめられる範囲

| 境界 | ローカルで動くもの | 実運用に残る条件 |
|---|---|---|
| [入力と判定](src/contract.rs) | 厳密な JSON、署名・世代・期限、受付・公開の判定、[診断](src/readiness.rs) | 認証済みの実台帳、業務上の判断、専用の鍵と権限分離 |
| [候補作成と検証](src/local.rs) | テスト鍵、模擬回答または指定ファイル、実際の Git オブジェクト、[Rust の式評価](src/pager.rs)と [Node.js の API 実行](src/local/checks.rs)の全件照合 | 実モデル、隔離 VM、課金の強制、製品用の型検査・ビルド、未開示例と独立した検証環境 |
| [永続化](src/local/ledger.rs)・[公開](src/local/release.rs) | SQLite の監査履歴、検証原本、模擬 GitHub を別 DB に保存。模擬時計、送信権と照会、実 Git の親・ツリー・履歴 | 実 GitHub への PR 公開、保護と認証の強制、実際の利用結果・監視・障害復旧 |
| [収集と課題化](src/discovery.rs)・[選定](src/assessment/selection.rs)・[観測](src/assessment/observation.rs) | 定期巡回、取得の完全性、目標との比較、順位付け、除外・停止、重複・矛盾・期限の判定 | 外部収集元からの委任実行、実環境での独立認可と監視 |

GitHub のソース取得と Issue の収集には [読取資格](domain/discovery/discovery.md#github-issues) を使う。起票・コメントは明示したプロファイルで専用の書込資格を使う。実装・統合はローカル試験環境で動かす。テスト鍵は公開情報から再現できる。本番の署名鍵や秘密を状態ディレクトリに置かない。試験環境で取り扱えるソースだけを指定する。[導入条件](verification/acceptance.md#5-段階的な導入と解除) を満たした扱いにはできない。

## Rust の試験

書式と静的解析には Rust の `rustfmt` と `clippy` コンポーネントを使う。

```sh
cargo test --locked
cargo test --locked --test mutations -- --ignored --nocapture
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

通常試験は [ADR 0023 のファイル構成と検査設定](#adr-0023-の準拠検査)、[複数案件の CLI 試験](tests/autonomy.rs)、[委任の中断・停止](src/local/autonomy/tests.rs)、[G・Q の347入力](tests/decisions.rs)、Q04 の4,096通りを2順、選定の全120順列、[中断・競合・改ざんの例](src/local/tests.rs) を含む。時間のかかる [M01〜M42 の変異試験](tests/mutations.rs) は上記2行目、Java が必要な [監査履歴の再生](tests/replay.rs) は下記で明示実行する。変異試験は一時コピーで判定を1か所ずつ変更し、指定したテストだけが想定の値で失敗することを要求する。

## 設計を確認する

まず [全体設計](docs/design.md) で実装範囲と未決事項を確認する。[ページ送りの例](docs/software-factory.md#ページ送りの不具合を一巡させる) では、「最終ページでも『次へ』が押せる」という報告から、候補の修正、模擬マージ、修正版の利用結果までを追える。

| 確認したいこと | 読む箇所 |
|---|---|
| どの工程を SWDF に任せるか | [参照仕様と SWDF の対応](docs/software-factory.md#swdf-との対応) ・ [振る舞いの例 F01〜F48](docs/software-factory.md#gherkin-仕様) |
| 何を根拠に進め、どこで止めるか | [実装契約 R01〜R36](domain/factory/contract.md) ・ [診断と起動 R37〜R40](domain/admission/readiness.md) |
| 承認した一件と公開する候補がどう結び付くか | [アプリケーション契約とモデル間の対応](domain/application/application-contract.md) ・ [形式モデルの設計判断](docs/adr/0024-application-contract.md) |
| 誰が承認し、Codex に何を渡すか | [署名と起動経路](domain/admission/approval.md) ・ [Codex の入力と回答](domain/factory/codex-execution.md) |
| 正常な候補と不良を区別できるか | [候補の検査例](verification/pager/verification-cases.md#正常例と不良例を区別できるか) ・ [判定データの読み方](verification/acceptance.md#2-一件の具体例) |
| 応答を失っても二重に送信しないか | [再開時の判定](docs/design.md#再開時に照合する例) ・ [中断なしの対照との比較](docs/design.md#中断なしの対照と比較する) |
| 何をどの順で実装し、どう確かめるか | [実装順](docs/design.md#6-実装順と受入条件) ・ [受入基準](verification/acceptance.md) |
| この設計を選んだ理由 | [ADR 0012](docs/adr/0012-factory-boundaries.md) ・ [調査資料と採否](docs/research.md) |

## 形式仕様を検査する

状態遷移と性質は [Quint で記述する](docs/adr/0023-quint-models.md)。たとえば受付の遷移は [Dispatch.qnt](domain/application/Dispatch.qnt)、守るべき性質と成立例は [MCDispatch.qnt](domain/application/MCDispatch.qnt)、全探索の定数と検査項目は [MCDispatch.cfg](domain/application/MCDispatch.cfg) にある。TLA+ は TLC を実行する際に一時ディレクトリへ生成する。

### Quint と Rust の全遷移照合

状態と操作の正本は Quint。各 `var` から [Rust の State フィールド](src/quint/generated.rs) を一つ、各 `action` から同名のスネークケースのメソッドを一つ生成する。例えば [Application](domain/application/Application.qnt) の `failedTrees` は `failed_trees`、`Receive(r)` は `receive(r)` に対応する。[案件の実行](src/local/application.rs) と再起動時の監査履歴の再生では、生成した `step` が列挙した遷移のうち、操作と実際の観測に対応する次状態を選ぶ。

通常のビルドにはリポジトリにある生成済み Rust を使う。モデルを変更したら、Python 3.10 以降と PATH 上の Quint 0.35.1 で再生成する。通常試験でも、生成に使った入力と現在のファイルの違いを検出する。

```sh
python3 tools/quint/generate.py
cargo test --locked --test adr_0023
```

全遷移を照合するには [TLC の環境](#tlc-による全探索) と JDK 21 の `javac` を用意する。次のコマンドは生成内容の再現性も検査する。

```sh
cargo test --locked --test adr_0023 -- --include-ignored --nocapture
```

[宣言の検査](tests/adr_0023/quint.rs) で各モデルの変数名・操作名と重複の有無を確認する。[照合検査](tests/adr_0023/graph.rs) は Rust と [TLC](tools/quint/Graph.java) の両方で初期状態から探索する。各状態から許される操作名、引数、呼出順、遷移先の全変数を比較する。一方でしか許可されない操作、別の遷移先、余分な自己遷移、欠落した状態があれば失敗し、差のある状態と辺を表示する。

| 有限設定 | 到達状態数 | 操作・引数別の遷移数 |
|---|---:|---:|
| Factory | 5,561 | 13,467 |
| FactorySpots | 3,216 | 7,629 |
| Certification | 27,652 | 108,942 |
| Readiness | 926 | 3,554 |
| Admission | 2,455 | 7,403 |
| Autonomy | 1,610 | 3,727 |
| Dispatch | 2,077 | 21,777 |
| Release | 9,745 | 106,451 |
| Application | 14,387 | 61,683 |
| IssueWait | 11,784 | 34,817 |
| Transactions | 168 | 378 |
| Campaign | 259 | 945 |
| Replay（外部定数 Trace に8件、通常の step） | 4,266 | 34,927 |
| **13設定の合計** | **84,106** | **405,700** |

遷移数は遷移元、引数を含む操作の呼出列、遷移先の組で数え、同じ組は一度だけ数える。モデルや設定間で状態は重なる。対象は各設定の `init` から到達できる全状態と `step` の全選択肢。補助操作単体への任意の引数、実際の外部操作・並行実行は別に検査する。[生成規則と限界](docs/adr/0026-quint-rust.md) を参照。

### ドメインと実装の照合

Rust 1.87.0、Git、Node.js 26 と、PATH 上に Quint 0.35.1 を用意する。次のコマンドで [判定の比較](tests/conformance/main.rs) と [Issue 待機の履歴照合](src/local/autonomy/tests.rs) を実行する。実際の GitHub へのアクセスは発生しない。

```sh
cargo test --locked --lib --test conformance -- --ignored
```

| モデル | Rust と照合する観測 |
|---|---|
| [Discovery](domain/discovery/Discovery.qnt) | 96条件で巡回の確定、SQLite に残る ID、推薦と選定。別途5条件で GitHub Issue の影響件数 |
| [Readiness](domain/admission/Readiness.qnt) | 個別提案96条件 × 閲覧可否2通りで、工程・状態、理由、次の担当と契機・予定時刻、基点の読取可否、申請・受付可否 |
| [Application](domain/application/Application.qnt) | 2試行目の証拠10件と、マージ権の消費前の観測18件で、引き渡し・送信権取得の可否 |
| [Certification](domain/factory/Certification.qnt) | 288条件で認定世代、監視間隔、予定実績、時計・対象・証拠の異常による書込可否 |
| [Pager](verification/pager/Pager.qnt) | 端数と NaN を含む66 × 66組で正常候補の真偽値 |
| [IssueWait](src/local/IssueWait.model/IssueWait.qnt) | 2件の Issue の初期状態と11巡。待機・読取対象・予約・停止を実際の台帳と比較 |

不一致、検査の欠落、Quint の起動・解析失敗はエラーになる。通常の `cargo test --locked` では外部ツールを使う照合を省略する。[全遷移照合の環境](#quint-と-rust-の全遷移照合)も用意すれば、`cargo test --locked -- --include-ignored` で通常試験、上記の照合、全探索、SQLite 履歴再生、Rust の変異試験をまとめて実行できる。[照合の範囲と限界](docs/adr/0025-domain-conformance.md) を参照。

### ADR 0023 の準拠検査

[準拠検証器](tests/adr_0023/main.rs) は Rust の通常試験に含まれる。以下でファイルと設定の検査だけを実行できる。Quint と Java は不要。

```sh
cargo test --locked --test adr_0023
```

- リポジトリ内の `.tla`、モデル・性質・設定の欠落、未登録の検査用モデルや設定を検出する。`.git` と `target` は走査しない。
- `INIT init` と `NEXT step` の変更や重複、必須の不変条件・遷移性質・活性条件の削除やコメントアウトを検出する。Release に Dispatch の全検査を、Application に両方の全検査を要求する。

[全遷移照合の実行環境](#quint-と-rust-の全遷移照合) も用意したら、次の1コマンドで [Quint の定義と依存関係](tests/adr_0023/quint.rs)、全探索、Rust との全遷移照合、[SQLite の履歴再生](#sqlite-の履歴再生) まで検査する。ツールの起動失敗や探索の中断は検査失敗になる。

```sh
cargo test --locked --test adr_0023 --test replay -- --include-ignored --nocapture
```

Quint の解析結果から状態や操作と検査項目の定義場所を確認し、応答喪失の5経路と履歴再生が通常の遷移を絞る形になっているかを調べる。性質が要求を十分に表しているかは、[成立例と変異](verification/acceptance.md#対象と期待結果) や [復旧経路の照合](domain/application/Dispatch.md#応答を失った経路と対照の比較) でも確認する。

### Quint の型検査とシナリオ

Quint 0.35.1 を用意し、リポジトリのルートで実行する。全ファイルを型検査し、状態遷移16件・ページ送り5件・複数案件24件・[課題発見](domain/discovery/discovery.md)4件を試験する。最後のコマンドは [Campaign](domain/autonomy/Campaign.qnt) の最大30遷移を500系列サンプリングする。

```sh
(
  set -eu
  for model in domain/*/*.qnt verification/Scenarios.qnt verification/pager/*.qnt src/local/*.model/*.qnt; do
    quint typecheck "$model"
  done
  for suite in verification/Scenarios.qnt verification/pager/Pager.qnt \
               domain/autonomy/Campaign.qnt domain/discovery/Discovery.qnt; do
    quint test "$suite" --backend=typescript --seed=42
  done
  quint run domain/autonomy/Campaign.qnt --backend=typescript --seed=42 --max-samples=500 --max-steps=30 --invariant=Safe --verbosity=1
)
```

### TLC による全探索

Quint に加えて Java 21、TLA+ tools 1.7.4、`unzip` を用意し、環境変数 `TLA2TOOLS_JAR` に `tla2tools.jar` の絶対パスを設定する。[変換スクリプト](tools/compile.sh) は Quint から Apalache 0.62.4 を呼び出す。Quint は `localhost:8822` のサーバーを再利用するため、起動済みなら同じ版を使う。初回はダウンロードが必要になる場合がある。標準モジュールの取得元が `~/.quint/apalache-dist-0.62.4/apalache/lib/apalache.jar` と異なる場合は `APALACHE_JAR` にその絶対パスを設定する。

[準拠検査](#adr-0023-の準拠検査) は10モデルの標準設定と [FactorySpots](domain/factory/FactorySpots.cfg) の計11設定を一時ディレクトリで全探索する。各回で120秒以内の正常終了、違反なし、残キュー0を要求し、生成数・到達数を下表の期待値と自動照合する。拡張設定、成立例、変異は別に実行する。

| 対象 | 期待値と追加検査 |
|---|---|
| Factory、Certification、Readiness、Admission、Autonomy | [到達条件・成立例・変異](verification/acceptance.md#対象と期待結果) |
| Dispatch、Release | [受付と公開の結合](domain/application/Dispatch.md#結合検査の再現) ・ [応答喪失4経路と対照の比較](domain/application/Dispatch.md#応答を失った経路と対照の比較) |
| Application | [承認・試行・証拠と送信条件の全探索](domain/application/application-contract.md#全探索と成立例) |
| IssueWait、Transactions | [待機・予約・確定境界の全探索と旧方式の反例](domain/autonomy/autonomy.md#issue-状態とトランザクションの検査) |

### SQLite の履歴再生

通常試験の [A59](src/local/tests/a59.rs) は診断・署名と、受付待ちから観測までの監査を Readiness・Admission・Autonomy で再生する。承認登録に対応する行を欠く履歴では受付前の読取を拒否する。

全探索と同じ環境で、ローカルの SQLite 履歴を [Dispatch](domain/application/Dispatch.md#履歴との接続) に投影する。実行した一件は8状態目に到達し、統合確認を抜いた履歴は到達できないことを要求する。全実行経路について実装との同値性を示す検査ではない。Codex の起動や GitHub への書き込みは発生しない。

```sh
cargo test --locked --lib a59_
cargo test --locked --test replay -- --ignored
```
