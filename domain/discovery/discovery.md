# 課題の発見と定期巡回

[ADR 0014](../../docs/adr/0014-discovery.md) に従い、1つの台帳で1つの対象、基点、規則集合を扱う。出力は人が審査する課題候補。選定しても案件の承認、費用予約、モデル起動、外部への起票、マージは発生しない。既存のページ送り用の実行台帳とはディレクトリを分ける。

[委任のローカル試験](../autonomy/autonomy.md) は別のディレクトリで実行する。完全性の照合と選定規則を共有し、実行に使う監視元と認可の範囲を試験用の委任に固定する。

## 要件

| ID | 条件と観測できる結果 |
|---|---|
| D11　外部収集 | 固定した取得先を読み、元 ID・改訂・発行者・発生時刻・受領時刻・原本・ハッシュを保存する。GitHub Issues とファイルまたは HTTPS の JSON を扱う。本文を命令として解釈しない |
| D12　完全性 | 期待 ID と改訂の集合、終端、時刻、過去の確定分を照合する。欠落、矛盾、期限切れ、読取失敗では全体を保留し、どの読取位置も進めない。同じ内容の再取得では候補版と影響件数を増やさない |
| D13　定期起動 | 初回起動と次の予定時刻に人手なしで巡回する。前回の予定・開始・期限・結果を永続化する。二重起動を防ぎ、中断した巡回を期限内だけ再試行する。独立した読取で未起動・停滞を検出できる |
| D14　課題化 | チケットがなくても、目標を超える不具合の実測から課題を作る。対象者、現状、目標、非目標、仮説、反証条件、根拠、理由を版付きで残す。解決済み、担当あり、根拠不足、未知の分類を区別する |
| D15　選定 | [R33](../factory/contract.md#r33観測から候補を作り一件を選ぶ) の既存判定に候補集合を渡す。完全性の確認後、目標の優先度、実測影響件数の降順、初出、ID の順で一件だけ推薦する。入力順による違いを許さない |

```mermaid
flowchart TD
    T[起動または予定時刻] --> L{前回の期限内か}
    L -->|いいえ| X[停止を保持]
    L -->|はい| A[開始と期限を台帳に記録]
    A --> F[情報源ごとに一覧と原本を取得]
    F --> C{全件照合できたか}
    C -->|いいえ| H[HELD・次回に全件再取得]
    C -->|はい| G[目標との差と独立した再現記録を比較]
    G --> R[候補と除外理由を生成し順位付け]
    R --> P[原本・読取位置・候補版・選定結果を一括確定]
    H --> W[次回まで待機]
    P --> W
    W --> T
```

## データと判断

```text
key = (source, id, revision)
complete = every source finished before deadline
           AND each manifest == unique received (id, revision)
           AND each previously accepted id is present at a nondecreasing revision
           AND no key has two different contents
commit = complete AND still within the scheduled slot
!commit => cursor' = cursor AND proposals' = proposals AND selected = none
```

同一 ID の最新版だけを集計し、取消しは削除せず解決済みとして送る。累計値の改訂で旧版を加算しない。異なる報告元が同じ事象を転載した場合は同じ発生識別子を使う。原本の一致を確認できない重複は保留する。外部の規則 ID は分類の手掛かりに限る。審査用の目標、閾値、仮説は設定からのみ取得する。

GitHub の取得先は所有者名とリポジトリ名の ASCII 英字の大小を区別しない。`Owner/Product` と `owner/product` の重複指定は取得前に `INVALID_SOURCE` で拒否する。ファイル名や一般の発生識別子にはこの変換を適用しない。

## 手元で再現する

リポジトリのルートで実行する。以下はローカル用の合成データである。初回の選定は `pager`、不正遷移12件、母数100件、候補版1。次の2回は新規改訂0件、同じ候補版。台帳には元記録2件と候補1件が残る。

```sh
set -eu
cargo build --locked
d=$(mktemp -d)
cp domain/discovery/discovery.example.json "$d/config.json"
t=$(date +%s)
start=$((t-86400))
cat > "$d/metrics.json" <<JSON
{"source":"metrics","through":$t,"complete":true,
 "expected":[{"id":"m1","revision":1}],
 "records":[{"id":"m1","revision":1,"issuer":"analytics","occurredAt":$t,
 "rule":"pager","event":{"type":"metric","origin":"list-batch-1","windowStart":$start,"samples":100,"failures":12}}]}
JSON
cat > "$d/checks.json" <<JSON
{"source":"checks","through":$t,"complete":true,
 "expected":[{"id":"c1","revision":1}],
 "records":[{"id":"c1","revision":1,"issuer":"verifier","occurredAt":$t,
 "rule":"pager","event":{"type":"probe","base":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
 "reproduced":true,"controlPassed":true}}]}
JSON
target/debug/swdf scan "$d/state" "$d/config.json"
target/debug/swdf watch "$d/state" "$d/config.json" 2
target/debug/swdf patrol-status "$d/state"
```

## 収集設定

[設定例](discovery.example.json) の `target` は対象の識別名、`base` は再現対象の Git コミット（小文字の16進40桁）。管理者が作成した設定を初回に台帳に固定する。同じディレクトリの設定変更は拒否する。読取先の変更や新しい基点への移行は新しい台帳で審査する。過去の台帳の選定をそのまま再利用しない。

相対パスの取得元が一つでもあれば、設定ファイルの親ディレクトリの実パスも `policyDigest` に含める。同じ内容の設定を別のディレクトリに移すと `POLICY_CHANGED` になる。解決元を記録していない旧台帳では `scan` と `watch` は `UNBOUND_SOURCE_ROOT` で停止する。`patrol-status` で旧台帳を参照できるように保持し、再開時は新しい DIR を指定する。絶対パス・URL・GitHub だけを使う台帳の計算方法は変わらない。

| sources の role | location と内容 |
|---|---|
| `observation` | 設定ファイルからの相対パス、絶対パス、または HTTPS の URL。監視の実測 `metric` と障害報告 `report` |
| `probe` | 同じ読取方式で別の取得先を指定。検証担当が提供する基点での再現と正常対照の記録 `probe` |
| `github` | GitHub.com の `owner/repository`。例は `{"id":"issues","role":"github","location":"example/product"}`。読取用の環境変数 `SWDF_GITHUB_TOKEN` を持つプロセスでだけ使用する |

ネットワーク取得には curl を用いる。設定の URL へ GET し、リダイレクトを追わず HTTP 200 の JSON を受け取る。ローカル試験に限り `http://127.0.0.1:ポート/パス` を使用可能。JSON 配信元への資格転送は行わない。ファイルと各 HTTP 応答はそれぞれ最大8 MiB。発行者名や `complete` の自己申告だけでは真正性を証明できない。運用者が管理している読取先と設定ファイルを使用する。状態ディレクトリには原本や未分類のタイトルも残るため、関係者だけが読める場所を使う。

### GitHub Issues

[GitHub の GraphQL API](https://docs.github.com/en/graphql/guides/forming-calls-with-graphql) に固定の読取クエリを送る。公開中とクローズ済みの Issue を作成順に[カーソルで取得](https://docs.github.com/en/graphql/guides/using-pagination-in-the-graphql-api)する。最初に番号と改訂、次に必要な詳細を50件ずつ読む。両方で終端、総件数、番号の一意性と一致、更新時刻を確認する。エラーを伴う部分応答、取得中の版ずれ、1万件超、1件のラベルが100個超、発行者欠落は保留する。2回の読取で同じ欠落が起きる場合や取得後の変更まで検出できる保証はない。

- 元 ID は番号の十進文字列。改訂は更新時刻、発生は作成時刻、発行者は作成者のログイン名。タイトル、状態、担当の有無、規則の対応を保存する。本文、コメント、リンク先は取得しない。
- `swdf:pager` のような `swdf:` で始まるラベルがちょうど一つあり、対応する規則が登録済みならその課題に分類する。該当なし・複数・未登録なら `unmapped` に原本と `ESCALATE` を記録する。ラベルに起動権はない。
- `CLOSED` は解決済み、担当者のいる `OPEN` は対応中、それ以外の `OPEN` は未対応。影響を報告数で比較する場合は対象規則の `measure` を `reports` に、`minSamples` を必要報告数に設定する。Issue だけでは実装を認可しない。

### 監視・障害・再現記録の JSON

時刻は Unix 秒。数値は非負整数で最大 2⁵³−1。重複キー、未知フィールドを許さない。情報源 ID、規則 ID、目標 ID、元 ID は英数字と `_ . -` の1〜128文字。ファイルは同一ディレクトリで書き上げた後にファイル名を切り替える。

| キー | 条件 |
|---|---|
| `source, through, complete` | 設定の情報源 ID、確定時刻、終端を確認した真偽値。受領・確定時に `0 ≤ now − through < maxAgeSeconds` であり、前回の確定時刻以降。同じ確定時刻の内容変更は拒否 |
| `expected` | 配信元が対象全件から作った `{id,revision}` の一覧。重複禁止。実際の受信結果から一覧を逆算しない |
| `records` | 現在の全記録。各記録に `id, revision, issuer, occurredAt, rule, event` が必要。改訂は1以上で単調増加、発生時刻は1以上かつ確定時刻以下。欠落時は最後の確定位置からやり直す |
| `event.type=metric` | `origin` は重ならない集計単位の識別子。`windowStart` 以上 `occurredAt` 未満の期間に `samples` 件中 `failures` 件が不正。母数を超える不正件数は拒否。同じ目標の全実測で期間が一致すること |
| `event.type=report` | 例は `{"type":"report","origin":"support-19","status":"open","title":"最終ページから空ページに進む"}`。状態は `open, assigned, resolved`。GitHub からの転載は `github:owner/repository#番号` を発生識別子とする |
| `event.type=probe` | `base` は検証したコミット。`reproduced` は不具合を再現できたか、`controlPassed` は正常対照が合格したか。どちらも真偽値。実行は別の検証元が担当する |

## 候補と順位

1. 規則 ID 単位で根拠をまとめる。GitHub の `origin` は所有者名・リポジトリ名を ASCII 小文字にそろえ、正の整数として読み取った Issue 番号と組にして比較する。`#4`、`#04`、`#+4` は同じ番号を指す。原本とハッシュは取得時の綴りを保つ。同一の発生識別子では分類と表記をそろえたイベント全体の一致を要求し、影響は一度だけ数える。タイトルや状態が異なれば `ORIGIN_CONFLICT` で巡回を保留する。独立した利用者の報告には別の ID を付ける。
2. `failures` は観測母数と不正件数を集計し、報告を加算しない。`reports` は未解決の報告数を母数・影響件数とする。同一目標内の測定単位と優先度を固定し、目標間で同じ優先度を許さない。版、優先度、必要母数はいずれも1以上。
3. 同じ基点の再現記録の衝突は `ESCALATE`。担当ありは `DEFER`、報告が解決済みだけで実測なしなら `DECLINE`。母数不足は `DEFER`、影響が `limit` 以下なら `DECLINE`。超過した場合は基点が一致し、再現と正常対照が両方成立した場合だけ `PROPOSE`。記録が不足していれば `DEFER`。検証記録しかない場合は候補を作らない。
4. `selection.decision` は `{"SELECT":"pager"}` などの推薦または `"IDLE"`。除外と根拠は `selection.excluded` と `candidates[].detail` に残る。初出は報告・実測の最も早い発生時刻を保持する。規則 ID が候補 ID。同じ根拠と判断は同じ版、新しい根拠は旧版を参照する次の版となる。

## 巡回の運用

| CLI | 動作 |
|---|---|
| `swdf scan DIR CONFIG` | 直ちに1回収集する。新規の単発実行では次回予定を作らない。既存の定期運転の期限と停止は引き継ぐ |
| `swdf watch DIR CONFIG [COUNT]` | 起動と次回予定で自動巡回し、結果を1行1 JSON で出力する。回数省略時は停止まで継続。回数指定時も次回予定を残すので、監視と未起動の試験に使える |
| `swdf patrol-status DIR` | 最新の確定結果または取得中の状態と、現在時刻での期限超過を読取専用で確認する |
| `swdf monitor DIR` | 巡回開始後に別プロセスで起動する。1秒ごとに台帳を読み変化を表示。保留・停止または監視不能で終了値1。外部通知は送らない |

初回は即時。次回は終了時刻に `intervalSeconds` を加えた時刻。次回予定から `maxDelaySeconds` 以降は未起動、開始時刻から `timeoutSeconds` 以降は巡回失効。前二者は1〜86,400秒、取得期限は1〜3,600秒。時刻の巻き戻り、未起動、巡回失効は `SUSPENDED`。停止後の自動再開は行わない。保守者が障害を調べ、未処理範囲を照合した上で新しい台帳を用意する。通常の取得不全は `HELD` として次回に再試行する。監視用プロセスの再起動と OS 起動時の起動設定はこの CLI では変更しない。

SQLite の `runs` に開始時刻と期限を先に保存する。期限内の再起動は元の枠を引き継ぎ、期限を延長しない。`records` は元記録を改訂単位で保持し、`cursor` は情報源ごとの確定時刻と集合ハッシュ、`proposals` は候補版を持つ。原本・読取位置・候補・判定結果は単一トランザクションで更新する。ロックは同じ台帳の単一ホスト内で有効。

[結合試験](../../tests/discovery.rs) は上の JSON 例を直接読み、D11〜D15、A42 の取得中断・独立監視、A43 の欠落と重複、A45 の空集合などを照合する。[取得試験](../../src/discovery/source.rs) は GitHub の複数ページと不完全応答を模擬する。署名済み委任・本番認定・実装中案件との突合・独立認可は [R31〜R36](../factory/contract.md#9-委任による自律運転) の別の導入条件である。

## 取得漏れを検査する有限モデル

[Discovery.qnt](Discovery.qnt) は期待 ID が a、b、c のとき、重複を許す3回の配送を全27通り列挙する。正しい順列は 3 × 2 × 1 = 6 通り。残り21通りは少なくとも1件を欠く。同一版の内容一致と期限を独立した条件として扱う。推薦の例は他の前提が成立した単一候補に限定する。Rust 側も [a43_only_the_six_permutations_of_the_manifest_can_be_ranked](../../tests/discovery.rs) で全27通りを SQLite の確定まで比較する。

`githubIssues` は取得先の表記から同じリポジトリへの対応を有限の表で受け取る。[照合試験](../../tests/conformance/discovery.rs) は同じ Issue の転載3例、別番号、別リポジトリの計5例で、集合の要素数と `scan` の影響件数を比較する。

```sh
quint typecheck domain/discovery/Discovery.qnt
quint test domain/discovery/Discovery.qnt --backend=typescript --seed=42
cargo test --locked --test discovery
cargo test --locked --lib discovery
```
