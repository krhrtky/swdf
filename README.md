# SWDF — Rust で動かす Software Factory

[設計との差と対応範囲](spec/autonomy.md#設計と実装の差) ・ [設定例](spec/autonomy.example.json) ・ [設計判断](docs/adr/0015-autonomous-host.md)

## 複数案件を自律運転する

Rust 1.87.0、Git、Node.js 26 を使う。`auto-init` は空のローカルディレクトリに、試験用の署名付き委任、監視元、共有 Git リポジトリを用意する。`auto` は対象を観測し、案件を選んで承認・実装・検証・模擬公開・統合後の観測まで進める。既定の設定では外部の資格を使わない。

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

`orders[0].job.merge.head` と `orders[1].job.base` は一致する。各 `mockSends` は `createRef, createPR, publishStatus, merge` の順で各1回。再起動は同じディレクトリを指定する。回数を省略した `target/debug/swdf auto "$lab"` は `IDLE` でも定期巡回を続ける。新しい測定値は [monitor.json の契約](spec/autonomy.md#入力と正解) に沿って配信する。

| 運用操作 | コマンド |
|---|---|
| 初期設定を選ぶ | `swdf auto-init DIR CONFIG`。ファイル、関数、優先度、目標、監視条件を指定。ページ送りのほか在庫警告 `threshold-5` などが使える |
| 巡回・停止を監視する | 別プロセスで `swdf auto-monitor DIR --watch`。`--watch` を省くと1回だけ検査 |
| 委任を取り消す | `swdf auto-stop DIR`。停止理由を保存し、新規の選定・送信を停止する |
| 応答喪失後に照会する | `swdf auto-reconcile DIR`。消費した操作を再送せず、対象の結果だけを照会する |

[在庫警告と検索の設定例](spec/autonomy.md#在庫警告と検索を同じ対象で試す) では、1件目の初回候補にだけ欠陥を入れ、再試行時の判定と費用まで確認できる。

ローカルの `qualification` 専用。承認範囲は登録済みの2引数 TypeScript 関数と比較式に限る。Git と Node.js の実行、SQLite での台帳管理は実物を使う。モデル回答、PR の公開とマージ、課金、CI と運用者の権限分離は模擬する。試験用委任から [実案件 PAGER-17-R2](spec/pager-revision.json) の再承認は発行しない。

### 開発リポジトリごとにインスタンスを分ける

**1つの状態ディレクトリにつき開発対象は1リポジトリ。** 設定の最上位に `"repository": "owner/repo"` を指定する。すべての規則が同じリポジトリのソースと Issue を使う。アプリごとに DIR と `auto` プロセスを分けることで、予算、台帳、停止を独立して管理できる。

- `auto-init` は GitHub.com の `main` を `DIR/product.git` に取得し、リポジトリの数値 ID、ノード ID、コミット SHA を委任に固定する。実リポジトリでは試験用の数値 `repo` を設定例から削除する。残す場合は GitHub の数値 ID と一致する必要がある。
- `auto-status DIR` の `development` で開発対象と初期 SHA を確認できる。`auto` は巡回時と操作前にリモートを再確認する。GitHub の `main` が動いたら新しい委任が必要になる。対象ファイルの欠落は `sourceChecks` に `SOURCE_MISSING`、登録した元の内容との違いは `SOURCE_MISMATCH` と表示する。いずれも該当規則は見送る。
- 同じ HOME で同一リポジトリに有効な登録は1つ。登録は `~/.local/state/swdf/instances/` に保存する。再起動には同じ DIR を使う。別の DIR へ移す場合は `swdf auto-stop DIR` で登録を解放する。期限到達後も引き継げる。別ホスト・別 HOME 間の重複は防止しない。
- 旧設定はアプリごとに分割して新しい DIR で初期化する。`issue.repository` と `report_repository` は開発先と同名の場合のみ指定可能。オフライン試験の数値 `repo` だけの設定からは GitHub を操作できない。[要件と受入条件](spec/autonomy.md#インスタンスと開発対象) ・ [設計判断](docs/adr/0020-single-repository.md)

### GitHub Issue を直接読んで着手と継続を判断する

`profiles[].issue.number` を指定すると、`auto` が開発リポジトリから状態・本文・未解決の依存件数を取得する。別の `watch` プロセスや `monitor.json` への転記は不要。GitHub への書き込みは既定で無効。

[Issue 本文の記入例](spec/autonomy.md#issue-本文の判定) に沿って、目的、対象ファイルと関数、再現手順、真偽両方の入出力例を記載する。本文だけで実行範囲や権限は増えない。

次は一覧のプロファイルだけを残し、このリポジトリの[検証用 Issue #13](https://github.com/krhrtky/swdf/issues/13) を1巡確認する例。未担当の Open 状態で受入条件が欠けていれば、`issues.list.readiness.decision` は `BLOCKED` となり、予約は0件になる。ソースと Issue を読み取れる資格を環境変数 `SWDF_GITHUB_TOKEN` に設定し、`curl` と `jq` を用意する。

```sh
cargo build --locked
run=$(mktemp -d)
jq 'del(.repo) | .repository = "krhrtky/swdf" |
    .profiles = .profiles[:1] | .interval_seconds = 60 |
    .profiles[0].issue = {"number":13}' \
    spec/autonomy.example.json > "$run/config.json"
target/debug/swdf auto-init "$run/state" "$run/config.json"
target/debug/swdf auto "$run/state" 1
target/debug/swdf auto-status "$run/state" | jq '{development,decision,reason,issueStates,issueReads,issues,lastIssueCheck,sourceChecks,excluded,count}'
```

- 検証を終えるときは `target/debug/swdf auto-stop "$run/state"` で登録を解放する。
- 回数の `1` を省くと常駐する。着手前のクローズは `RESOLVED`、担当ありは `ALREADY_ASSIGNED`。適格な候補がない間は `IDLE`、取得できない間は `HELD` で次の巡回を待つ。
- `issues.list.readiness` の `decision` が `READY` なら既存の検査に進む。情報不足や依存未了は `BLOCKED`、委任内容との矛盾や追加権限の要求は `ESCALATE` になる。`reasons` と `missing` を確認し、着手前なら、修正後にその Issue の確認時刻を迎えた巡回で再評価される。
- 着手後は選定時の `issues` と再取得した `lastIssueCheck.issue` を比較する。クローズ、担当の追加、本文の不備、依存の追加、版の変化、取得失敗で `SUSPENDED` となり、再起動しても新しい送信を止める。[判定条件と確認方法](spec/autonomy.md#github-issue-による着手と継続の判定)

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

クローズ済み・担当ありの Issue は、未解決依存があっても `WAITING_FOR_UPDATE` と表示する。未担当の Open になった時点で依存が残っていれば、再確認時に `WAITING_FOR_DEPENDENCIES` に変わる。[全状態の優先順位と復旧条件](spec/autonomy.md#issue-の確定と表示順)

確認間隔の既定値は60秒。本文、状態、担当者数、未解決依存件数に変更がなければ120秒、240秒と倍増し、最大1時間になる。変更を検知しても条件を満たさない場合は初期値に戻る。設定の最上位で `issue_retry_seconds` と `issue_retry_max_seconds` を指定できる。

`nextCheckAt` は再確認できる最初の時刻（Unix 秒）。検知はこの時刻以降の新規選定時になる。全件待機中は最も早い再確認時刻まで巡回を休み、他の候補があれば通常の巡回を続ける。`issueReads` は最新の確定済み選定で実際に読み取った規則 ID の一覧。作業中の Issue は引き続き操作前に確認する。[要件と受入条件](spec/autonomy.md#issue-ごとの待機と再確認) ・ [設計判断](docs/adr/0021-issue-wait.md)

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
    spec/autonomy.example.json > "$apps/store.json"
jq 'del(.repo) | .repository = "example/search" | .profiles = [.profiles[1]] |
    .profiles[0].github_write = "create_and_comment"' \
    spec/autonomy.example.json > "$apps/search.json"
```

運転するときは `auto-init` と `auto` に読取用 `SWDF_GITHUB_TOKEN` を渡す。投稿を許可する `auto` には、対象アプリの Issues への書込権限を持つ `SWDF_GITHUB_WRITE_TOKEN` も渡す。アプリごとにアクセス範囲を絞った資格を使う。資格は設定ファイルに書かない。

`auto-status` の `github[]` に投稿先、リポジトリ ID、投稿結果を表示し、`last.github.error` に直近の投稿エラーを表示する。同じ本文と診断には繰り返しコメントしない。メールやアプリへの配信は起票者の GitHub 通知設定に依存する。[判定条件・再送と復旧](spec/autonomy.md#github-への自動起票とコメント)

## 課題を自動で探す

[課題の発見と定期巡回](spec/discovery.md#手元で再現する) では、GitHub Issues、監視値、障害報告、別の検証元の再現記録を読み、目標との差から審査用の課題を生成する。チケットがなくても実測に基づき推薦できる。[設定例](spec/discovery.example.json) と手順中の JSON でネットワークなしで試せる。

| コマンド | 動作 |
|---|---|
| `swdf scan DIR CONFIG` | 全件を収集し、根拠・除外理由・順位・次の一件を表示 |
| `swdf watch DIR CONFIG` | 起動後に自動巡回。中断した場合も元の期限と確定済みの記録を保持 |
| `swdf patrol-status DIR` ・ `swdf monitor DIR` | 最新結果を確認、または別プロセスで未起動・停滞を監視 |

推薦は `REVIEW_ONLY`。外部課題の登録、実装の起動、マージの権限は与えない。下記の一件用コマンドとは別の状態ディレクトリで動かす。

## 一件を動かす

[改訂依頼 PAGER-17-R2](spec/pager-revision.json) の承認から候補の修正、独立検査、模擬マージ、利用結果の判定までをローカルで再現できる。**実案件は再承認待ち**。旧依頼の上限20を21に広げ、総数22や小数などの範囲外は従来の挙動を守る。[判断の根拠と比較例](docs/adr/0013-pager-revision.md)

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

ローカルでの判定と再開の流れを示す。各操作の厳密な遷移は [R11](spec/factory.md) に従う。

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

`verify` は [許可した戻り式](spec/verification-cases.md#候補式の文法) を Rust で評価する。例として `target/debug/swdf verify 'p < n'` は有効域の231組を通過しても域外42組で失敗し、終了値1になる。式単独の検査では案件を作らない。同じ式を回答として `run` で試すと、`phase=HELD`、`reason=OUTSIDE_CHANGE`、模擬送信0件で基点を維持する。

次は [回答形式](spec/codex-answer.schema.json) に従うファイルを扱う例。例示データの分割に jq を使う。`input` は初回の承認・受付と模擬費用の予約を行い、[標準入力](spec/codex-execution.md#ローカルで再現する改訂依頼)のバイト列を出力する。実モデルは起動しない。

```sh
sample=$(mktemp -d)
target/debug/swdf input "$sample/job" > "$sample/prompt"
target/debug/swdf answers | jq '.[0]' > "$sample/first.json"
target/debug/swdf answers | jq '.[1]' > "$sample/second.json"
target/debug/swdf run "$sample/job" "$sample/first.json" "$sample/second.json"
git --git-dir="$sample/job/product.git" log --oneline --parents main
```

`run` には試行番号順に1〜3ファイルを渡す。修正可能な違反で次の回答がなければ `BUILD` で待つ。`input` で次の指摘を取得し、確定済みの回答を先頭に含めて再度 `run` する。確定分は台帳から復元する。`input` の後に `run` で担当を引き継ぐと、通し実行と比べて担当世代と監査番号が1ずつ増える。費用予約と送信は重複しない。未確定操作は4枠の自動照会後に `reconcile DIR` で同じ操作だけを照会できる。

終了値は正常終了0、拒否・エラー・停止1、回答待ちなどの途中状態2、操作未確定3。効果の達否は `outcome` で確認する。

## 確かめられる範囲

| 境界 | ローカルで動くもの | 実運用に残る条件 |
|---|---|---|
| [入力と判定](src/contract.rs) | 厳密な JSON、署名・世代・期限、受付・公開の判定、[診断](src/readiness.rs) | 認証済みの実台帳、業務上の判断、専用の鍵と権限分離 |
| [候補作成と検証](src/local.rs) | テスト鍵、模擬回答または指定ファイル、実際の Git オブジェクト、[Rust の式評価](src/pager.rs)と [Node.js の API 実行](src/local/checks.rs)の全件照合 | 実モデル、隔離 VM、課金の強制、製品用の型検査・ビルド、未開示例と独立した検証環境 |
| [永続化](src/local/ledger.rs)・[公開](src/local/release.rs) | SQLite の監査履歴、検証原本、模擬 GitHub を別 DB に保存。模擬時計、送信権と照会、実 Git の親・ツリー・履歴 | 実 GitHub への PR 公開、保護と認証の強制、実際の利用結果・監視・障害復旧 |
| [収集と課題化](src/discovery.rs)・[選定](src/assessment/selection.rs)・[観測](src/assessment/observation.rs) | 定期巡回、取得の完全性、目標との比較、順位付け、除外・停止、重複・矛盾・期限の判定 | 外部収集元からの委任実行、実環境での独立認可と監視 |

GitHub のソース取得と Issue の収集には [読取資格](spec/discovery.md#github-issues) を使う。起票・コメントは明示したプロファイルで専用の書込資格を使う。実装・統合はローカル試験環境で動かす。テスト鍵は公開情報から再現できる。本番の署名鍵や秘密を状態ディレクトリに置かない。試験環境で取り扱えるソースだけを指定する。[導入条件](spec/acceptance.md#5-段階的な導入と解除) を満たした扱いにはできない。

## Rust の試験

書式と静的解析には Rust の `rustfmt` と `clippy` コンポーネントを使う。

```sh
cargo test --locked
cargo test --locked --test mutations -- --ignored --nocapture
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

通常試験は [複数案件の CLI 試験](tests/autonomy.rs)、[委任の中断・停止](src/local/autonomy/tests.rs)、[G・Q の347入力](tests/decisions.rs)、Q04 の4,096通りを2順、選定の全120順列、[中断・競合・改ざんの例](src/local/tests.rs) を含む。時間のかかる [M01〜M42 の変異試験](tests/mutations.rs) は上記2行目、Java が必要な [監査履歴の再生](tests/replay.rs) は下記で明示実行する。変異試験は一時コピーで判定を1か所ずつ変更し、指定したテストだけが想定の値で失敗することを要求する。

## 設計を確認する

まず [全体設計](docs/design.md) で実装範囲と未決事項を確認する。[ページ送りの例](docs/software-factory.md#ページ送りの不具合を一巡させる) では、「最終ページでも『次へ』が押せる」という報告から、候補の修正、模擬マージ、修正版の利用結果までを追える。

| 確認したいこと | 読む箇所 |
|---|---|
| どの工程を SWDF に任せるか | [参照仕様と SWDF の対応](docs/software-factory.md#swdf-との対応) ・ [振る舞いの例 F01〜F48](docs/software-factory.md#gherkin-仕様) |
| 何を根拠に進め、どこで止めるか | [実装契約 R01〜R36](spec/factory.md) ・ [診断と起動 R37〜R40](spec/readiness.md) |
| 誰が承認し、Codex に何を渡すか | [署名と起動経路](spec/approval.md) ・ [Codex の入力と回答](spec/codex-execution.md) |
| 正常な候補と不良を区別できるか | [候補の検査例](spec/verification-cases.md#正常例と不良例を区別できるか) ・ [判定データの読み方](spec/acceptance.md#2-一件の具体例) |
| 応答を失っても二重に送信しないか | [再開時の判定](docs/design.md#再開時に照合する例) ・ [中断なしの対照との比較](docs/design.md#中断なしの対照と比較する) |
| 何をどの順で実装し、どう確かめるか | [実装順](docs/design.md#6-実装順と受入条件) ・ [受入基準](spec/acceptance.md) |
| この設計を選んだ理由 | [ADR 0012](docs/adr/0012-factory-boundaries.md) ・ [調査資料と採否](docs/research.md) |

## 形式仕様を検査する

モデル単独の検査と実装の履歴再生を分ける。実モデルの起動や GitHub への書き込みは発生しない。

### Quint の型検査とシナリオ

Quint 0.35.1 を用意し、リポジトリのルートで実行する。状態遷移5モデルと[改訂依頼の有限集合](spec/Factory.model/Pager.qnt)を型検査し、[状態遷移10件](spec/Factory.model/Scenarios.qnt)とページ送り5件に加え、[複数案件のモデル](spec/Factory.model/Campaign.qnt)の24試験と最大30遷移の500系列を検査する。

```sh
(
  set -eu
  for model in MCFactory MCCertification MCReadiness MCAdmission MCAutonomy Pager Campaign; do
    quint typecheck "spec/Factory.model/$model.qnt"
  done
  quint test spec/Factory.model/Scenarios.qnt --backend=typescript --seed=42
  quint test spec/Factory.model/Pager.qnt --backend=typescript --seed=42
  quint test spec/Factory.model/Campaign.qnt --backend=typescript --seed=42
  quint run spec/Factory.model/Campaign.qnt --backend=typescript --seed=42 --max-samples=500 --max-steps=30 --invariant=Safe --verbosity=1
)
```

### TLA+ の結合検査と復旧の比較

Java 21 と TLA+ tools 1.7.4 を用意する。[受付と公開の結合検査](spec/Dispatch.model/Dispatch.md#結合検査の再現) では性質違反がないことを確認する。[応答を失った4経路と対照の比較](spec/Dispatch.model/Dispatch.md#応答を失った経路と対照の比較) では、各経路が期待した結果に到達することを反例で確認する。

`TLA2TOOLS_JAR` に JAR の絶対パスを設定後、以下でローカルの SQLite 履歴を [Dispatch](spec/Dispatch.model/Dispatch.md#履歴との接続) に投影する。実行した一件は8状態目に到達し、統合確認を抜いた履歴は到達できないことを要求する。全実行経路について実装との同値性を示す検査ではない。

```sh
cargo test --locked --test replay -- --ignored
```
