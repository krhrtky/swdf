# worker を別端末から観察する TUI

**設計案**　[要件と受入例 R41〜R46](../spec/worker-watch.md)・[ADR 0008](adr/0008-worker-watch.md)・[実装タスク](worker-watch-task.md)。以下は完成後の操作例。現行の CLI は `watch` と `--trace` を受け付けない。

## 1. 二つの端末で使う

同じディレクトリで端末 A から `swdf watch` を開く。記録がなければ「記録なし　記録付き worker の起動を待っています」と表示する。端末 B で `swdf worker --trace --local` を実行する。以前の実行が選ばれていたら、A の実行一覧で新しい行を選ぶ。短い処理なら終了後に A を開いてもよい。

| 目的 | 提案する操作 |
|---|---|
| ローカルの模擬 3 巡を記録 | `swdf worker --trace --local` |
| CLI の 20 入力を記録 | `swdf worker --trace --self` |
| 作業ツリーがクリーンな状態で探索を記録 | `swdf worker --trace --profile examples/rust/swdf.json` |
| 最近の実行を選ぶ、または指定して開く | `swdf watch` または `swdf watch --run <実行ID>` |

調査時の基点は `8ce7590`。`--trace` は `worker` の直後に 1 回だけ許す。残りの引数は表の 3 通りと、保守用の 2 通りに `--apply BASE` を付けた [計 5 通り](../src/main.rs) に限定する。記録用フラグを子に継承させない。`--profile` は [Rust 保守用の入力](adr/0007-self-maintenance.md)を受け取る。[実装タスクの計画](../spec/worker-watch-task.json)は対象外。

**適用時の注意**　`--apply BASE` は記録の有無にかかわらず、実際の送信・マージを許可する。画面から適用を開始する機能は設けない。

### 実行中の子を調べる

Rust の探索で 2 番目の計測が始まった例。設定の `workloads` と同じ順に番号を付ける。[SWDF の設定例](../examples/rust/swdf.json)では #1 が単一ファイル、#2 が複数ファイルのデモに当たる。表示に引数やパスは必要ない。

```text
SWDF   Rust 保守 / 探索 / 適用なし         追従中   最終更新 0.1 秒前
実行 34fae210     worker PID 3501      開始 10:20:00     経過 01:32

現在  計測 #2   子 PID 3815 を待機中         選定  未確定
履歴  基点確認 → 複製 → Clippy → ビルド → 計測 #1 → 計測 #2

直接の子  実行中 1 件  /  終了 13 件
  番号   PID   種別       役割              経過/所要   OS の結果
>   14  3815   target     計測 #2               3.2s    実行中
    13  3762   target     計測 #1               4.3s    終了 0
    12  3644   cargo      計測用ビルド         53.1s    終了 0
    11  3587   cargo      Clippy               28.6s    終了 0

選択  #14   親 3501   開始 +01:28.8   制限 120s
Tab 領域   ↑↓ 選択   Enter 詳細   f 末尾追従   q 画面を閉じる
```

### 子の終了後も親が待っている場合

Rust 保守の CI 照会を終えた直後を示す。数値は表示例。次の照会まで worker は待機し、直前の `gh` は終了している。

```text
SWDF   Rust 保守 / 探索 / 適用あり         追従中   最終更新 0.3 秒前
実行 91ce82fd     worker PID 4210      開始 10:30:00     経過 08:15

現在  CI 待ち   PR #18   次の照会まで 12 秒   確認上限まで 24:52
確定  候補検証済み  →  PR 作成済み           マージ  未確認

直接の子  実行中 0 件  /  終了 193 件
  番号   PID   種別       役割              所要時間    OS の結果
>  193  4512   gh         CI 照会              0.4s    終了 0
   192  4511   gh         CI 照会              0.6s    終了 0
   191  4510   gh         CI 照会              0.3s    終了 0

選択  #193  親 4210   開始 +08:06.6   制限 45s   呼出し完了
履歴  +03:07  PR 作成確認
      +08:07  CI 照会終了   次の確認を予約

Tab 領域   ↑↓ 選択   Enter 詳細   f 末尾追従   q 画面を閉じる
```

### 選択と追従

- 実行一覧、直接の子、履歴を `Tab` で移る。実行一覧は開始時刻の降順、同時刻なら実行 ID 昇順。短縮 ID は先頭 8 桁から始め、重複時は識別できるまで桁を増やす。新規起動時は先頭を選択し、選択後は実行 ID を固定。`Enter` で実行を切り替えるか、子・履歴の詳細を開閉する。詳細には完全な実行 ID、日付、開始からの時間、工程、確認済みの事実を表示する。
- 子は未終了を先に、各群で起動番号の降順。履歴は記録順。手動移動中も集計と鮮度を更新し、選択位置を識別子で維持する。`f` で最新に戻る。`q` と Ctrl+C は閲覧だけを終了する。
- `--run` は完全な実行 ID だけを受け取り、パスや短縮 ID は拒否する。指定した実行が未検出ならその ID の待受を続け、他の履歴へ切り替えない。
- ローカルでは先頭に「模擬」、巡回・対象・試行、下段に案件ごとの適用と利用結果を出す。例えば「1 巡目　一覧　試行 2　反映済み　効果確認済み」。子がいない処理は「worker 内」、待機は待ち先を示す。進捗率と残り処理時間は推測しない。
- 80×24 未満では縮小案内と実行 ID、現在工程、鮮度を優先し、復帰後に再描画する。表示幅で切り詰め、色に状態を依存させない。非 TTY は端末制御を開始せず使用条件を表示して終了する。

## 2. 記録と表示を分ける

```mermaid
flowchart LR
  CLI["worker --trace"] --> W["巡回・保守"]
  W --> S["subprocess"]
  W --> L["既存台帳・保守記録"]
  W -. "確定した項目と工程" .-> E["実行専用の観測器"]
  S -. "起動・回収" .-> E
  E --> Q["上限付きキュー"]
  Q --> F["専用スレッドが実行ごとに JSONL を追記"]
  F --> R["watch が検証して状態を復元"]
  R --> V["端末に描画"]
```

[既存の保守記録](../src/autonomy/maintenance.rs) `target/swdf-self/<base>.jsonl` と `target/swdf-worker/<base>.jsonl` は適用対象の決定後に `create_new` で確保し、重複適用を防ぐ。閲覧のための事前作成、追記、削除、過去ログからの推定は禁止する。委任の SQLite 台帳も開かない。[ローカル試験](../src/autonomy/local.rs) は処理後に一時台帳を破棄する。

### 構成と観測点

| 位置 | 最小の変更 |
|---|---|
| [main.rs](../src/main.rs)、[lib.rs](../src/lib.rs) | `watch` の起動を最終 JSON の出力経路から分ける。文法確認後、記録付き worker の呼出しだけを観測器で囲む。成功・早期エラーをともに終端へ変換し、元の結果をそのまま返す |
| `src/monitor.rs`、`src/monitor/record.rs`（新規） | 閉じたイベント型、現在の工程、連番、経過時計、書込先を保持。同期実行のスレッドに限ったスコープとし、終了時に解除する。通常呼出しは無効。OS の子や他のテストに伝播させない |
| [autonomy.rs](../src/autonomy.rs) と [execute.rs](../src/autonomy/execute.rs) | `run` の各 `tick` を巡回で囲む。`select` で選定、枠の確定後に対象を関連付ける。結果は `tick` の戻り値から採る。排他失敗の `WAIT` に次回予定を捏造しない |
| [factory.rs](../src/factory.rs) | `build` で予約確定後の試行番号、`verify`、`publish`、`observe` の呼出し境界を記録する。`drive` の開始時と非 null の戻り値を受けたとき、`build` が予約を確定したときに job を出す。検証から再実装する経路も対象。処理開始と確定結果を区別し、トランザクション内の未確定値を公開しない |
| [local.rs](../src/autonomy/local.rs) | `run_local` が既に読み出す `observations` から確定した利用結果を記録する。元の案件キーに対応する巡回番号を引き、キー原文は保存しない。集計まで未確認と表示する |
| [maintenance.rs](../src/autonomy/maintenance.rs)、[repository.rs](../src/autonomy/maintenance/repository.rs) | `--profile FILE` の設定読込と基点確認前から工程を発行。`build`、`Survey::discover`、`apply`、`wait_for_ci` と再計測を区別。`record` が成功した後に確定区分だけを写す。計測・探索のみの結果も戻り値から記録する |
| [probes.rs](../src/autonomy/maintenance/probes.rs)、[profile.rs](../src/autonomy/maintenance/profile.rs) | 対照・引数・入力の別、プロファイルの workload 番号を呼出し元で設定する。子の stderr は既存の検査対象なので観測に使わない |
| [runner.rs](../src/runner.rs) | `subprocess` で起動試行、`spawn` 成功時の PID、`try_wait` または `kill` 後の `wait`、出力検査までの結果を捕捉。既存の上限、待ち順序、エラー伝播を維持する |
| `src/monitor/view.rs`、`src/monitor/terminal.rs`（新規） | 追記の読取、イベント列からの状態復元、行への変換、端末 I/O を分ける。復元と行の計算は与えられた時刻・選択を使う純粋関数にする |

各フックは処理の開始直前または既存結果の確定後に限定する。工程は呼出しスコープで一時的に上書きし、復帰時は元の工程を再提示する。子には開始時の工程を固定する。プロセスの役割を付けるために、コマンド全体を文字列化しない。

## 3. 観測イベント v1

UTF-8 の JSON Lines。すべての行に `v=1`、`run`（乱数 128 bit の小文字 16 進 32 桁）、`seq`（1 起点で連続）、`ms`（発生時点の開始からの単調経過ミリ秒）、`type` を持たせる。数値は非負整数。時刻の前後比較は同じ実行内で行う。壁時計は開始表示専用で、模擬時刻とは混ぜない。下表の `?` は項目の省略を表す。

| type | 追加項目 | 意味 |
|---|---|---|
| `start` | `atMs, pid, mode, apply` | 先頭 1 回だけ。Unix ミリ秒、worker PID、`local / self / profile`、適用指定の真偽。local では false。mode は起動時の指定から決め、既存の結果 JSON の mode は書き換えない |
| `step` | `id, stage, cycle?, profile?, attempt?` | 工程の開始。id は発行元で付ける 1 起点の工程番号。巡回と試行は 1 起点、対象は `listing / search`。次の工程または終端まで続き、工程変更だけでは成功を意味しない |
| `child` | `id, step, program, role, workload?, limitMs, pid` | 起動成功。親は start の pid。id は実行内で 1 起点の起動試行番号。step は開始時の工程 ID |
| `spawn_error` | `id, step, program, role, workload?, limitMs` | 起動できなかった試行。PID、終了行なし |
| `exit` | `id, code?, signal?, error?, durationMs?` | 対応する子につき 1 回。回収済みなら code と signal の片方と、起動成功から回収までの durationMs。出力検査時間を含めない。未確認なら両方なしで `STOP_UNKNOWN`。OS の結果と別に `TIMEOUT / OUTPUT / IO / STOP_UNKNOWN` を記録できる |
| `wait` | `for, nextMs, deadlineMs` | `CI / CONFIRM` の次の照会予定とループの上限。両方とも run 開始からの値。次の step で解除。上限後の適用結果は推定しない |
| `mark` | `state, pr?, reason?` | 既存の保守記録確定後の区分。PR 番号は取得後だけ。確定済みの履歴を保持する |
| `measurement` | `choice, arguments?, input?, controls?, candidates?` | self は各失敗数、対照成功数と `arguments / input / none`。profile は適格件数と `ranked / none` のみで、`ranked` は 1 位を示す |
| `job` | `cycle, profile, attempt, phase, pending?` | ローカルの確定した案件状態。phase は [既存の列挙値](../src/workflow.rs)。予約前の attempt は 0。pending は照会対象の `createRef / createPR / publishStatus / merge` のみ |
| `cycle` | `cycle, result, profile?, attempt?, reason?` | 巡回終了。結果は [案件の phase](../src/workflow.rs) または `WAIT / RECONCILE / IDLE` |
| `outcome` | `cycle, result` | 対応する案件の利用結果。`OBSERVED / REEVALUATE / SUSPENDED / OVERDUE` |
| `beat` | なし | 書込側の定期更新。工程の開始時刻は変えない |
| `end` | `result, reason?` | worker の戻り。ローカル完走は `COMPLETED`、保守は `SELECT / IDLE / OBSERVED`、保留記録後は `HELD`、その他のエラーは `ERROR`。プロセス終了の OS 通知とは区別する |
| `gap` | `reason` | `QUEUE_FULL / SIZE_LIMIT`。以降は記録しない。終端の代用にはしない |

**表示用の語彙**　保存前に型で絞り、読取時にも未知の項目・値を拒否する。文字列の切り詰めや正規表現による秘密の除去には依存しない。

- 工程は `SETUP / SELECT / BUILD / VERIFY / PUBLISH / OBSERVE / CHECKOUT / CLONE / COMPILE / PROBE / SCAN / PROFILE / IMPLEMENT / PUSH / OPEN_PR / CI / PREVIEW / MERGE / CONFIRM / REMEASURE / SUMMARIZE`。巡回の観測と適用直後の確認は対象と工程で区別する。
- プログラムは `swdf / git / cargo / rustfmt / gh / codex / docker / target / other`。役割は上記工程名、または `CONTROL / ARGUMENT / INPUT / WORKLOAD / TEST / FORMAT`。プロファイルの実行対象は `target`、役割は `WORKLOAD`、workload は設定順の 1 起点の番号とする。固定の呼出し箇所から割り当て、未知の実行ファイル名を転記しない。
- 保守の state は [record の呼出し](../src/autonomy/maintenance.rs)にある `SELECT / IMPLEMENTED / VERIFIED / PUSH / OPEN_PR / PR_CREATED / CI_PASSED / MERGE / MERGE_RESPONSE / MERGED / MEASURED / OBSERVED / HELD` に限定する。`PUSH / OPEN_PR / MERGE` は送信前、`MERGE_RESPONSE` は応答、`MERGED` は反映確認、`MEASURED` は比較前。直近の 1 値で履歴を上書きしない。
- 理由は既知の `CHECKOUT / RUN_EXISTS / CONTROLS / CLIPPY / PROFILE_WORKLOAD / CI_FAILED / CI_TIMEOUT / MERGE_UNCONFIRMED / POST_MERGE_REGRESSION / QUALIFICATION / BUSY / LIMIT / INACTIVE` と exit の異常に限定し、ほかは `OTHER`。照合不能時は「理由不明」。保守の確認先は適用記録がある場合に保守記録と PR、事前失敗は実行元の CLI と示す。

### 短い記録例

同一 PID を別の起動で使うことがあるため、終了行は子の番号を参照する。これは先頭 4 行だけの例であり、親の合否はまだ確定していない。

```jsonl
{"v":1,"run":"91ce82fd000000000000000000000001","seq":1,"ms":0,"type":"start","atMs":1798680600000,"pid":4210,"mode":"self","apply":false}
{"v":1,"run":"91ce82fd000000000000000000000001","seq":2,"ms":1,"type":"step","id":1,"stage":"PROBE"}
{"v":1,"run":"91ce82fd000000000000000000000001","seq":3,"ms":2,"type":"child","id":1,"step":1,"program":"swdf","role":"CONTROL","limitMs":10000,"pid":4211}
{"v":1,"run":"91ce82fd000000000000000000000001","seq":4,"ms":23,"type":"exit","id":1,"code":1,"durationMs":21}
```

この時点の表示は「CLI 検査中、子 #1 は対照確認、終了 1、所要 21 ms」。[検査側](../src/autonomy/maintenance/probes.rs)が期待した拒否かどうかを判断する。

## 4. 記録が失われた場合の表示

1. `$HOME/.local/state/swdf/watch/<scope>/<run>.jsonl` を専用スレッドが新規作成する。scope は起動ディレクトリの正規化した絶対パスの Unix バイト列の SHA-256（小文字 16 進 64 桁）。他の Rust リポジトリでも Git のクリーン判定を変えないため、作業ツリー外に置く。HOME が不明、または記録先が起動ディレクトリ配下なら記録しない。watch 以下のディレクトリは所有者本人の 0700、ファイルは 0600。HOME からディレクトリ FD を使い、リンクを辿らず、所有者、種別、権限を開いた FD で確認する。読取時は開く前にもリンクを辿らず種別と所有者を検査する。通常ファイルかつリンク数 1 のみを非ブロッキングで開き、FD の再検査後だけ内容を読む。既存物の上書きや権限変更は行わない。閲覧側は作成しない。
2. worker は型付きの小さなイベントを 1,024 件のキューに非同期で渡す。書込側は受信順に seq を採番し、1 行ごとに改行まで書く。書込側が 1 秒ごとに beat を出す。beat の ms だけは書込時の値であり、キュー内のイベントと時計が前後し得る。start の前や end・gap の後には beat を出さない。順序は seq を使い、ms の単調性は beat を除いて検査する。画面の経過表示には既読の最大 ms を使う。各行は改行込み 1 KiB、1 実行は 16 MiB まで。末尾 1 KiB は gap 用に残す。満杯時は最初の欠落で受付を止め、既に受けた行を排出して可能なら gap を書く。
3. 保存・書込不能なら記録だけを停止する。画面では「記録なし」または「更新途絶」とする。記録なしの案内に保存先の規則と権限の確認方法を添える。処理中の I/O 待ちは行わず、結果確定後の終了処理で書込完了を最大 100 ms 待つ。未完のまま打ち切った場合、終端が残らないことがある。書込失敗で既存の処理を再度呼ばない。
4. 閲覧側は選択したファイルを先頭から検査し、以後 250 ms ごとに追記分だけを読む。実行一覧は 1 秒ごとに再走査。改行前の末尾は次回に持ち越す。run、seq、経過の単調性、工程参照、子の対応、終了の一意性を検査する。child に対応する exit が欠けた end（`STOP_UNKNOWN` の exit は有効）、終端後の行、上限超過、欠番、ファイルの縮小・同一性喪失、読取不能は不完全とし、その位置以降は反映しない。壊れた行や元のエラーは描画しない。
5. 初回読込に終端があれば「終了」、なければ「生存未確認」。以後の新しい完全行で「追従中」、閲覧側の単調時計で最終受信から 3 秒以上なら「更新途絶」、有効な追記で復帰する。途絶中の子は「最終確認時に実行中」。終了・途絶・不完全では経過を最終記録で止め、待機のカウントダウンは消す。不完全を他の表示より優先する。
6. CI の次回は [wait_for_ci](../src/autonomy/maintenance.rs) の sleep 開始から 20 秒、ループ上限は開始から 1,800 秒。反映確認は 3 秒間隔、応答後 60 秒が上限。照会自体の所要時間で超過し得るので予定と表示する。判定を画面でやり直さない。

保存先は保守者が管理し、観測記録を監査の代わりに使わない。初版では自動削除せず、保守者は終了済みの実行 ID に対応する観測ファイルだけを削除できる。保守原本のある `target/` とは連動しない。1 実行あたりの上限とは別に総容量は実行数に伴い増える。

## 5. 端末の扱い

Unix で [Cargo.lock](../Cargo.lock) にある `rustix` の端末・イベント・ファイル操作と `unicode-width` を直接の依存として利用する案。依存の有効化とロック更新は[事前準備](worker-watch-task.md)で固定する。入力はポーリングで読み、代替画面・カーソル・端末属性をガードで管理する。通常終了、Ctrl+C、描画エラー、巻き戻し可能なパニックで復元する。強制終了は保証外。端末制御列は描画器の固定値のみとする。
