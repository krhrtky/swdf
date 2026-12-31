# 複数案件の自律運転

[設計判断](../docs/adr/0015-autonomous-host.md) ・ [委任条件 R31〜R36](factory.md#9-委任による自律運転) ・ [受入 A39〜A54](acceptance.md#委任による自律運転) ・ [実行手順](../README.md#複数案件を自律運転する)

## 設計と実装の差

| 境界 | 従来の実装で欠けていた処理 | ローカルで確認できる処理 | 残る制約 |
|---|---|---|---|
| R31 権限 | 個別の PAGER-17-R2 だけを承認 | [設定](autonomy.example.json)を試験鍵で固定。委任の版・認定世代・期限・変更範囲・プロファイルと選定の根拠を別の認可者が案件別に照合 | 鍵は公開の試験用。認可者と実装者の OS 上の分離は未実証 |
| R32 収集 | [scan と watch](discovery.md) は推薦まで | [委任用収集](../src/discovery/delegated.rs)で監視記録、元 ID 一覧、重複、改訂、鮮度を照合。起動予定と中断した巡回を保存 | 委任では信頼するローカルファイル一つ。外部サービスの発行者認証は模擬 |
| R33 選定 | 順位の純粋関数と実装経路が分離 | 最新の共有基点で再現し、全候補・除外理由・順位・原本を記録。チケットがなくても目標未達から選定 | 新しい目的、仮説、検査の生成は登録プロファイルの範囲内 |
| R34 受付と実装 | 案件キー、ファイル、関数、PR 番号が固定。ツリーは1ファイル | [ホスト](../src/local/autonomy.rs)が選定・予算・案件キーを一括確保。[実行経路](../src/local.rs)を個別案件と共用し、別ファイルを保持。CI 待機、送信、照会を再開 | ローカル Git の main に限定。モデル、仮マージ、CI、PR、資格、送信先は模擬 |
| R35 観測 | 観測値を人が入力 | [独立した観測](../src/local/autonomy/execution.rs)で確定した統合版から API を復元し、署名した実測を記録。結果を精算して次の巡回を予約 | API の再実行を観測条件とした試験。利用者・配備先での効果は未測定 |
| R36 停止 | 案件をまたぐ失効と停止がない | [親台帳](../src/local/autonomy/store.rs)に取消し、期限、巡回の欠落、検査失敗、後着の見逃しを保持。完了案件の証拠を再照合 | 1ホスト・1対象・1委任に限定。複数ホストの排他、失効後の新世代への移行、災害復旧は対象外 |

## 巡回と中断

`auto-init` は最初の基点、設定と試験用委任、初期監視記録だけを準備する。実行には `auto` を使う。新規選定は1巡あたり最大1件。未確定操作・進行中の案件・観測待ちがあれば、その復旧だけで1巡を終える。通常の巡回時刻は前の終了時刻に `interval_seconds` を加えた時刻。CI・結果照会・観測により早い期限があればそちらを優先する。

```mermaid
flowchart TD
    T["起動・予定到達"] --> W["時計・期限・停止・完了案件の原本を確認"]
    W --> A{"進行中の案件"}
    A -->|"送信結果が不明"| Q["同じ操作の結果だけ照会"]
    A -->|"マージ確定"| O["対象 M の API を実行し観測"]
    A -->|"選定済み・実行中"| R["選定を原本から再計算し権限を再照合"]
    A -->|"なし"| S{"新規着手できるか"}
    S -->|"停止・失効"| H["SUSPENDED"]
    S -->|"許可"| F["元 ID 集合・改訂・影響・再現を確認"]
    F --> D{"選定"}
    D -->|"不完全・上限"| L["HELD"]
    D -->|"適格候補なし"| I["IDLE"]
    D -->|"1件"| K["K と予算を一括確保"]
    K --> R
    R -->|"一致"| B["案件別署名・受付・実装・検証"]
    R -->|"失効・矛盾"| H
    B --> P["ref → PR → CI 照合 → status → merge"]
    P -->|"中断・待機"| N["実行状態を保存"]
    P -->|"M を確認"| O
    Q -->|"マージを確認"| O
    Q -->|"それ以外"| N
    O -->|"達成・未達・待機"| N
    O -->|"見逃し・観測期限到達"| H
    L --> N
    I --> N
    N --> X["精算・巡回結果・次回時刻を一括確定"]
    X --> T
```

| 保存先 | 一意性と検証条件 |
|---|---|
| `factory.db` の `scope, slots, stops` | 委任1件。予定・開始・期限・完了・次回時刻を保存。停止理由は追記のみ。期限はすべて上端を含まない |
| `scans, orders` | 選定証拠とそのハッシュ、原本、読み取り時刻、重複数、除外、順位、委任、基点、選択を保存。選定と同じトランザクションで一意な案件・予約を作る。進行中は最大1行 |
| `jobs/<workId>/ledger.db` | 選定ハッシュを含む案件別承認と受付待ちを同時保存。試行、入力ハッシュ、費用、送信権、照会枠、観測計画、署名観測を確定順に保存 |
| 案件別 `evidence.db, github.db` | 試行・候補・計画に結び付く検証原本と模擬送信先を分離。業務操作ごとに送信は最大1回 |
| `product.git` | 全案件で共有。候補 H の唯一の親は B。差分は許可ファイルだけ。統合 M の親は順に B、H でツリーは H と同一。次の基点は M |

```text
K = (repo, "job-" + number + "-" + first16(hex(SHA256(canonical(selection)))))
reserved = 15 × 着手件数
spent = 5 × 全案件の予約済み試行数
0 ≤ spent ≤ reserved ≤ budget
active ≤ 1
next_order ⇒ active = 0 ∧ stops = ∅ ∧ complete ∧ fresh ∧ reserved + 15 ≤ budget
            ∧ count < max_orders ∧ eligible ≠ ∅ ∧ verified_history
```

案件別の費用は予約段階で消費とみなす。親の `spent` は巡回確定時の集計で、親の更新前に中断したときは案件台帳が先行する。15単位の枠は解放しない。確定済みの案件を親に反映するときは同じ K で再読する。精算・次回予定の確定を失敗させる試験は `a47_crash_between_job_observation_and_scheduler_commit_is_recoverable`。DB の削除・復元で停止を解除しない。

## 入力と正解

`auto-init DIR CONFIG` の [CONFIG 例](autonomy.example.json) は UTF-8 JSON。必須項目は [Settings と Entry](../src/local/autonomy/policy.rs) に一致させる。未知のキー、重複キー、安全範囲外の整数を拒否する。対象は `qualification`、正整数の repo、main。委任の版と認定世代は正整数。目標と優先度は一対一。小さい優先度が先で、次に重複を除いた影響件数の降順、初出時刻の昇順、規則 ID の ASCII 昇順。原因の単位は規則 ID、同じ委任での着手上限は各1回。

各プロファイルは別の `src/<英数字・ハイフン・下線>.ts` で、関数名と `behavior` を固定する。`p,n` の2引数、戻り値は boolean。[比較式の制約と66代表値](verification-cases.md#候補式の文法)を適用する。整数 `1 ≤ p ≤ n ≤ 21` の231組と域外4,125組を分ける。全格子4,356組、実動2件、静的4件、対照4件の計4,366件。個別の PAGER-17-R2 とは固定部分と回帰の内訳が異なる。

| behavior | 独立に作る期待値 | 実動・統合後の観測例 |
|---|---|---|
| `next` | ページ列に次の番号が存在する | (2,2) は偽、(1,2) は真 |
| `last` | 列の末尾である | (2,2) は真、(1,2) は偽 |
| `first` | 列の先頭である | (2,2) は偽、(1,2) は真。全格子で next と区別する |
| `threshold-N` | 容量 n に対する残数 p が先頭 N 個の数に含まれる。N は2〜19、先頭0なし | 容量21で N は警告あり、N+1 はなし。N−1、N+1 の誤実装を検出 |

域外は基点の挙動を維持する。`next` の基点は固定ガード後 `p <= n`、その他は偽。検査時には変更前の失敗、別解の成功、指定した二つの変異を所定の非公開区分で検出したことを要求する。検査データはローカルで閲覧でき、実運用の未開示例には数えない。

`monitor.json` は初期値 `initial` から作成し、以後の各巡で読み直す。試験環境で信頼する発行者は `source`。`at` は Unix 秒。配信全体は `0 ≤ now − at < max_age_seconds`、同じ時刻の内容の差し替えは禁止。各記録の `at` は初出時刻であり改訂後も保持する。過去の元 ID は削除せず `resolved` を使う。新規配信は同じディレクトリで一時ファイルからアトミックに置き換える。

```json
{
  "source": "lab-monitor",
  "at": 1800000100,
  "complete": true,
  "expected": [{"id":"event-list","revision":1}],
  "records": [{"id":"event-list","revision":1,"rule":"list","at":1800000100,
    "publisher":"lab-monitor","samples":100,"failures":12,"assigned":false,"resolved":false}]
}
```

この例は初回配信の形を示す。欠落・矛盾時は `HELD` として読取位置を維持する。進行中に根拠が変わると後続送信を止める。承認や送信をファイルの内容だけで生成できない。元 ID の初出や規則が同じで、版と配信時刻が進んだ場合にだけ訂正を認める。

## 在庫警告と検索を同じ対象で試す

`jq` を使って一覧の設定だけを倉庫の設定に差し替える。目標ごとの優先度は在庫1、検索2。`bad_first` で在庫警告の初回候補に境界違反を一つ入れる。失敗を再現した場合だけ、公開可能な AC の指摘を添えて次の試行に進む。案件別の費用は在庫10、検索5、累計予約30。送信は各案件4操作のままである。

```sh
set -eu
sandbox=$(mktemp -d)
jq '.repo = 305 |
    .profiles[1].rule.priority = 2 |
    .profiles[0] = {
      "rule":{"id":"stock","goal":"inventory","priority":1,"min_samples":100,"limit":0,
        "audience":"倉庫担当者","hypothesis":"残数5以下で在庫警告を表示",
        "refute":"残数5で警告なし、または6で警告"},
      "api":{"file":"src/stock.ts","method":"lowStock","behavior":"threshold-5"},
      "initial":{"samples":250,"failures":6}
    }' spec/autonomy.example.json > "$sandbox/settings.json"
target/debug/swdf auto-init "$sandbox/run" "$sandbox/settings.json"
echo '{"bad_first":"stock"}' > "$sandbox/run/simulation.json"
target/debug/swdf auto "$sandbox/run" 3
target/debug/swdf auto-status "$sandbox/run" | jq -e '
  .decision=="IDLE" and .spent==15 and .reserved==30 and
  [.orders[].id]==["stock","search"] and
  [.orders[0].job.trials[].failures]==[1,0] and
  .orders[0].job.merge.head==.orders[1].job.base and
  all(.orders[]; .job.outcome=="OBSERVED" and (.job.mockSends|length)==4)'
```

## 停止と再開を試す

`simulation.json` の初期値は `{}`。試験する条件だけを指定する。結果は [障害試験](../src/local/autonomy/tests.rs) と [CLI 結合試験](../tests/autonomy.rs) で確認する。

| 模擬条件 | 期待値 |
|---|---|
| `{"ci_delay":5}` | PR までは各1回。5秒後以降、同じ SHA と期限内の成功を再確認して公開。`failed_ci` または `changed_sha` が真なら送信停止 |
| `{"lose_reply":"merge"}` | 送信を記録した後に中断。次の巡回で同じ操作だけを照会。適用済みなら観測に進み、マージ再送0回 |
| `{"missing_observation":true}` | マージ確定を保持し観測待ち。期限到達で `OVERDUE` と対象の停止。遅着した成功では解除しない |
| `{"unmet":"list"}` | API 検査成功かつ目標未達を模擬。`REEVALUATE` で元 K を閉じ、同一目標の異なる手段・仮説で別に適格な候補にだけ `referrals` を保存。選定を経ずに開始しない |
| `{"failed_qualification":true}` または `late_miss` に統合済みの `key` を設定 | 監視または巡回が停止理由を永続化。条件を戻しても停止を維持 |

`auto-monitor DIR --watch` は独立したプロセスで毎秒監視する。`auto-stop DIR` は当該ディレクトリの委任を取り消す。新規の選定・送信は停止し、既発の照会と観測は続行できる。自動照会は直後・5・30・120秒の各枠を最大1回消費する。未確定が続く場合は `auto-reconcile DIR` で同じ操作だけを再照会する。停止解除・本番用権限への昇格コマンドは提供しない。

[Campaign.qnt](Factory.model/Campaign.qnt) は選定、署名、送信、照会、観測、予算、停止を有限集合で表す。A39 の2件と見送り、誤った基点、同じ支出の再計上、未確定時の追い越しを検査する。[再現手順](../README.md#quint-の型検査とシナリオ) のサンプリングは全探索ではない。実際の Git、SQLite、Node.js の正しさは結合試験で検査する。

## 受入条件ごとの照合先

[受入基準の全条件](acceptance.md#委任による自律運転)のうち、次の範囲を手元で確認できる。実際の認定判断は導入先ごとに行う。

| 受入 | 再現するもの | この試験が保証しないもの |
|---|---|---|
| A39 | [共有履歴の2巡と見送り](../tests/autonomy.rs)。最終ツリーの両関数を復元し、各231組を独立に照合 | 非公開製品の修正能力、実利用者の改善 |
| A40・41 | [委任の差し替え、期限一致、取消し後のマージ照会](../src/local/autonomy/tests.rs) | 実サービスの署名鍵の保護、全ての命令境界における同時取消し |
| A42・43 | 未起動・期限切れの維持、[元 ID 集合と改訂の完全性](../src/discovery/delegated.rs)、再通知と新規測定 | OS によるプロセス再起動、外部監視元が返した一覧そのものの正しさ |
| A44・45 | [全120順列・除外の優先度](../src/assessment/selection.rs)、実行順が設定で変わる3件の結合試験 | 自由文の原則衝突や重複を自動解決する能力 |
| A46・47 | 照会後に解決済みになった候補の拒否、同時起動、精算トランザクションの障害、再実行で同じ K と支出 | マシン破損、ファイルシステム全体の巻き戻しからの復旧 |
| A48・49 | 残額14と15、再試行、CI の5秒待機、期限一致と SHA 差し替え | 実課金、外部 CI や必須レビューの強制 |
| A50・51 | 送信結果不明、4照会後の手動照会、観測期限直前の再起動、[対象違いと相反報告](../src/assessment/observation.rs) | 送信先と Git が同時に故障した場合の自動復旧。根拠がなければ未確定で止まる |
| A52・53 | 元 K の保持、模擬未達、同じ目標の別案への引き継ぎ、後着の見逃しと認定失敗の停止 | 行動変容の因果推定、実際の発行者からの新しい仮説の取得 |
| A54 | 完了済み案件の証拠欠落、委任取消し後の書込停止と再起動 | 専用 repo の実証、権限なしの並行評価とその審査 |
