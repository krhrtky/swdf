# 要求の採否、工場の再認定、履歴の照合

> コミット `dcd3093` 時点の旧実装の記録。本文のソースパスと実行手順は当時の構成に対応する。新しい工場の実装範囲は[再構築の設計](design.md)に従う。

以下は個別承認の手順である。[事前委任](../spec/factory.md#9-委任による自律運転) では自律運転の処理（`src/autonomy/execute.rs`）が署名済みの採用と案件別承認を順に照合する。委任の開始と停止は [運用手順](operation.md#事前委任での起動と停止) を参照。

[実装契約](../spec/factory.md) に従い、候補の正否を判定する処理と、要求・検査計画を選ぶ人の判断を分離する。Rust の判定関数（`src/requirements.rs`）は副作用を持たず、Governance（`src/governance.rs`）は承認資料・比較・利用後の観測を工場と同じ SQLite に追記する。呼出元は権限を分離した管理側に限る。依頼者向けの入口は `order` のみ。SQLite ファイルの所有者や管理 API の呼出元を、このライブラリだけでは認証できない。

## 一件の要求を決める

[ページ送りの入力](../examples/pager/single.json) を使う保存・失効の試験（`tests/governance.rs`）は、Authority（`src/authority.rs`）の `auth.gov()` から台帳を開き、`seed_proposal(&gov, &order, now)` で人の採用判断を模擬する。実際の運用では次の手順で審査する。時刻は UTC の Unix 秒とする。

1. `gov.plan_experiment(&proposal, &plan)` で候補 ID・版ごとに仮説、現状、代替案、反証条件、測定版・対象・件数・単位・反復数、基準値、許容誤差、予算、停止条件を固定する。試行ごとに返されたダイジェスト、試行番号、費用、実測値、測定感度、回帰の有無、証拠参照を記録する。件数、測定版、ダイジェスト、観測値に不足・不一致があれば `INSUFFICIENT` になる。所要時間または失敗件数の減少幅が許容誤差を超え、全回で回帰がなければ `SUPPORTED` になる。
2. `gov.submit(&proposal)` は元資料、取得時点、利用者、原則、上位目標と機能目標、比較結果、理由、再検討条件、利用後の観測計画を保存する。原則ごとの優先順位・禁止違反・同順位の衝突を判定する。依存を `roots` から `parents` へ辿れない場合は `ESCALATE` になる。提案の推奨判断は `gov.get(&proposal)?["recommendation"]` から取得できる。
3. `gov.decide(&decision)` で人が採否を決める。候補の `id`・`version`、判断 `decision`、決定者 `owner`、時刻 `at`、根拠 `reason` を記録する。`ACCEPT` の場合だけ対応する一件の `order` を添える。`DECLINE` と `DEFER` も理由とともに保存する。同じ ID・版に異なる内容を再提出すると `CONFLICT` になる。改訂版は `previous` で直前の版番号を指定する。
4. `gov.material(&order)` は採用済みの同じ内容の依頼について、保護された計画に固定する資料を返す。採用は R01 の審査へ進める条件である。権限・実行条件の承認には別途保守者の署名が必要になる。`gov.change(id, reason)` は依存する判断を列挙し、対応する承認を同じトランザクションで失効させる。値が元に戻っても、変更した原則・目標の版を進めて再承認する。
5. マージ後、`factory.follow_up(key, &observation)` に観測時刻 `at`、根拠 `evidence`、達成有無 `met`、検査の見逃し `missed` を渡す。目的未達なら `REEVALUATE`、未観測なら `NO_EXPANSION` となる。元のマージ記録は保持する。再提案には観測の `id` を元資料として使用できる。

初期入力は人が提供した資料と利用結果に限る。取得した ID の不足や照合不能は `call("auditInput", &[input])` で、重要な要求の分類漏れや対象外の誤選択と別々に把握できる。重要度は事前に人が確定する。自動収集・自動採用は行わない。

## 利用結果の期限と自律範囲

`MERGED` の記録と同じトランザクションで `gov.track` が M、確認時刻、変更区分、当時の許可ファイル、観測期限・方法・担当者を固定する。`gov.get(&proposal)?` の `tracking` で計画を、`observations` で各報告と期限到達の記録を取得できる。報告は観測時刻と台帳受領時刻を別々に記録する。期限内の評価には `confirmedAt ≤ at ≤ recordedAt < deadline`、証拠参照、明示的な真偽値が必要になる。

| 観測 | 記録・処理 |
|---|---|
| 期限内で結果が確定 | `ON_TIME`。達成時は `OBSERVED`、未達なら要求を再評価する |
| 期限までに評価が確定しない | 初回の照合時に `DEADLINE` を1回記録し、範囲拡大を保留する |
| 観測が期限以降、または受領だけが期限以降 | それぞれ `LATE`、`LATE_RECEIPT`。後着資料を保存する。期限内の未評価は残す |
| 確認・観測・受領時刻が不明、未来、または巻き戻った | `UNVERIFIED`。確認したマージの事実を保持し、拡大を保留する |
| 検査の見逃し | 時刻や原因の不足があっても `SUSPENDED` を優先し、観測の追記と同時に対象の承認を失効させる。原因区分 `cause`、再現条件 `reproduction`、実測 `actual`、根拠に不足があれば `needsDetails` を残し、改善案の `details` で補う |

`gov.expansion(scope, change_class, &allow, now)` は同じリポジトリ・ブランチ・変更区分で、保留事由のある適用時の許可集合に含まれないファイルを `holds[].added` に列挙する。追加があれば `HELD`、同じ範囲や縮小、別区分ならこの判定は `REVIEW` になる。未観測の間は期限前でも拡大を保留する。見逃しや期限超過の履歴は正常報告の再送で消えない。自動モードの認定・再照合時と結果受領時に期限を検査する。これらの呼出しがない期間は独立した監視者が期限を照合する必要がある。

## 構成変更を評価する

- 自動モードでは、保守者が認定時に署名する `report.shadow` に、受入条件の全文 `criteria`、各例の群・対象 AC・期待判定を固定した `plan`、観測値と人の判定・根拠を含む `samples` を保存する。認定試験の例（`tests/governance.rs`）では、各例の `snapshot.order` と `snapshot.plan` が対象 repo・ブランチ、受入条件、構成版、変更区分、世代、期限と監視予定、プロファイル、許可ファイル、App、試験項目、変異、検証器・依存・環境の計測値に対応する。認定時にこれらを照合する。制約違反を試す場合は、対象の計画を固定したまま `snapshot.live` の世代や権限を変えられる。
- 自動モードの依頼は、並行評価した受入条件と ID・前提・操作・期待値が一致する場合に承認できる。条件の列挙順は問わない。内容の変更には新たな評価と認定が必要になる。全モードで承認案の作成時と署名済みの承認の登録時に `validate_plan` が業務根拠と境界例・反例、検査項目の対応を調べる。
- R18 の比較は署名対象の `report.services` に1件以上記録する。各行に GitHub とテストダブルの実測値 `real`・`double`、照合済みの印 `fresh: true`、観測時刻 `observedAt`、失効時刻 `expiresAt` を含める。時刻は UTC の Unix 秒で正の安全な整数に限る。自動モードの認定時と各 `auth.health()` 呼出し時に `observedAt ≤ now < expiresAt` を照合する。差異があれば `DEGRADED`、時刻や観測の不明・期限切れは `UNKNOWN` とする。認定後の失効を検出した場合は対応する承認も失効させ、時計が戻っても旧世代を再開しない。
- `authority::shadow_review(&shadow)` では人が固定した正常・不良・制約違反の各群を照合する。各 AC に正常例と違反例が必要で、欠測、拒否理由の不一致、人との判断のずれが残る場合は保留する。見逃しと誤拒否の率は分母がゼロなら `null` になる。
- `gov.evaluate_config(&target, &baseline, &runs)` は対象、構成版、認定世代、発行者を固定し、各試験・試行の予算、合否、費用、所要時間、介入数を照合する。入力は認証経路で発行者を検証した実績に限る。認証できない記録は `authenticated: false` として残す。認証済みの不良通過があれば他の試行が不明でも `SUSPENDED` を維持する。`gov.assessment(receipt)` は実績、判定理由、当該集計後に新たな実績がないかを返す。
- `call("qualifyAgent", &[plan, rounds])` は採否の4判断、根拠、実際の操作、費用を同じ構成で各2回以上照合する。全件一致でも `REVIEW` なので人の審査が必要になる。
- `gov.improve(&change)` は事象、変更案、原因、範囲、評価、再生例、承認を記録する。元の失敗・類似の正常・適用外の3例、比較、必須回帰の維持、承認がそろって初めて `REQUALIFYING` になる。元記録は `gov.improvement(&change)` で取得できる。`gov.accepts_coverage(scope, &coverage, receipt)` は既知の見逃しの ID を必須変異・回帰の両方に要求し、該当集計での改善案の審査を照合する。漏えいした未開示例は回帰に移し、新たな未開示例を補充する。

## 検証方法

`cargo test --locked --test governance` は、ローカルの SQLite 台帳、試験用の Ed25519 鍵と制御した時計で審査・承認・失効を再現する。`r18_expiry_at_approval_invalidates_existing_work_across_restart` は比較の期限ちょうどで新たな承認を拒否し、再起動後も旧承認が失効していることを確認する。`a15_a30_recording_a_miss_and_revoking_existing_work_share_a_transaction` は SQLite のトリガーで失効記録の挿入を拒否し、見逃し記録だけが残らないことを調べる。GitHub、運用鍵、実際の監視者との接続は導入先で別途確認する。

## A16 の履歴再生

再生テスト（`test/tlc/trace.rs`）は工場の監査行を次のように [Factory](../spec/Factory.model/Factory.qnt) と [Certification](../spec/Factory.model/Certification.qnt) に投影する。全探索で使用した2つの生成済みモジュールを使い、TLC でそれぞれの履歴を照合する。

| 監査行 | 主モデル | 認定モデル |
|---|---|---|
| `ADMIT`、最初の `RESERVE`、`FREEZE` | 最初の検証可能な試行を初期状態とする | 有効な初期認定を `BeginQualification → Grant → Tick → Report` で表す |
| 追加の `RESERVE` | 試行番号に対応する `Repair` | 対象外 |
| `VERIFIED` | 合格レポートごとに `Report`。必須集合は AC から再構成する | 対象外 |
| `ISSUE` | merge で同じ版の読取り数だけ `Read` し、勝者の `Issue` を1回実行する | 4操作それぞれの `Read → Issue` と認定の有効性を照合する |
| 成功した `RESPONSE` | merge の `Apply` | 該当操作の `Apply` |
| `TIMEOUT` | merge が初めて未確定になった時の `Timeout` | 結果は未観測のまま |
| 適用を確認した `OBSERVE` | status で `Publish` し、親・試行・正常対照・変異の検出結果を照合する。merge で `Observe` を実行する | 該当操作の `Observe` |

成功応答が残らない場合は、再照会で適用を確認できた時点に `Apply` と `Observe` を順に対応させる。実際の適用時刻は確定できない。担当世代の交代は監査行の連続性で照合する。対象は修正後の成功、2担当の競合、応答喪失から照会で確定する履歴。最後の応答より先に `Observe` を移した反例は、モデル上で適用前の観測となりデッドロックする。

各工程で指定したアクションと Quint モデルの `step` の両方が成立することを求め、最後の行を消費した時点だけ同じ状態に留まれるようにした。TLC の正常終了、遷移数に1を足した状態数、残キュー0を検査する。実時刻の追従、認定審査そのもの、全実行の同値性はこの照合の対象外である。
