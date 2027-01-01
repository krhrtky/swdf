# SWDF のアプリケーション契約

SWDF が公開できるのは、承認した依頼と計画に対して独立検証者が当該試行で合格を確認した候補だけである。送信担当は操作ごとにその根拠と現在の権限を照合する。必須の事実に欠落・不明・矛盾があれば新規操作を止める。既発の操作は照会を続ける。

[実装契約](../factory/contract.md) に基づき、担当が交代しても引き継ぐ事実を示す。JSON Schema は各入口の形を定める。原本の出所、別の入力との一致、失効履歴は受け取る側が確認する。Quint はその確認結果を使って、どの状態から何を許すかを表す。

## 同じ案件、同じ試行、同じ証拠を識別する

[署名とハッシュの正規化](../admission/approval.md#署名するバイト列)、[D・P・E と受領証の計算](../factory/contract.md#3-検証と合否)、[再開に使うキー](../../docs/design.md#一意性と再開点) に従う。

| 引き継ぐ事実 | 次の工程で要求する一致 |
|---|---|
| 案件 `K = (repo, workId)` | `B = order.base` は受付時の保護ブランチ先端。`D = hash(order) = plan.orderDigest`。閲覧権を確認した再提出では同じ K・D なら既存状態と監査参照だけを返し、同じ K で別 D なら `KEY_CONFLICT` |
| 検査計画 `P = plan.policyDigest` | `hash([D,profileDigest,allow,app,tests,mutations,inputs,epoch,qualification])` を再計算する。仕様・検査・検証器・依存関係・実行環境の5群ごとに `plan.inputs[g] = hash(lists[g])` と一覧にある実体の一致を確認する |
| 試行 `(K,a)` | K・D・B・P を固定したまま、試行番号 a ごとに標準入力全体のハッシュを費用予約と同時に記録する。起動と候補コミット H の固定はそれぞれ高々1回 |
| 検証対象 `E = hash([D,P,a,H,T])` | T は H のツリー。`proof.binding = E`。同じ T でも a が変われば証拠を使い回さない。検証者は全報告・正常対照・変異結果を含む `receiptDigest` を求め、`{type:"receipt",binding:E,receiptDigest}` に署名する |
| 外部操作 `(K,kind)` | 対象と要求本文のハッシュを固定する。試行、担当、通信結果が変わっても同じ操作の送信権を再発行しない |

## 各工程で何を許すか

### 依頼と計画を承認し、受け付ける

依頼者が提出できるのは [依頼スキーマ](contract.schema.json) の `#/$defs/order` だけ。ホストは保護された `plan` と照合し、対象ファイルが許可範囲内で、各受入条件（AC）に一意の ID、公開・非公開の検査と必須変異があることを確認する。[個別承認](../admission/approval.schema.json) では保守者の登録鍵で `data` 全体の署名を検証し、最新の申請全文と照合する。診断の `READY`、採用、通知には起動権がない。

- 個別は署名対象の `start` がなければ明示投入を待つ。`start="onApproval"` なら承認と受付待ちを同時に記録する。委任では選定者から独立した認可者が委任と選定根拠を照合し、一件ずつ署名する。`start` は起動契機だけを決め、`mode` の許可範囲は変えない。
- 受付時に原本、基点、世代、失効、期限、認定、予算、実行枠を再確認する。同じリポジトリ・ブランチで同時に外部変更できるのは一件に限る。承認不足の新規案件は業務上 `HELD`、実行枠では `REFUSED` で未登録。受付待ちで枠だけが競合すれば待機し、期限到達なら試行0で停止する。要件・基点・計画の変更には旧案件の終了条件を確認し、新しい K と署名を要求する。

根拠は [R01・R02](../factory/contract.md#2-受付と実装)、[R34](../factory/contract.md#r34選んだ一件を認可し既存の実行経路へ渡す)、[R37〜R39](../admission/readiness.md)、[署名と起動経路](../admission/approval.md)。[署名の検証](../../src/contract.rs) と [登録・受付の判定](../../src/readiness.rs) を分ける。

### 試行を予約し、Codex の回答から候補を固定する

独立検証者が B で回帰成功、指定した理由での不具合再現、既知正常例の成功を確認するまで、実装費用を予約しない。初回込み最大3試行。受付の1,800秒後と、承認・認定・該当する委任の各期限のうち最も早い時刻に失効する。実行監督は起動権の消費前に、固定指示・許可資料・[公開入力](../factory/codex-execution.md#2-公開入力と隔離)を結合した標準入力の長さとハッシュを照合する。非公開検査、署名鍵、送信資格は Codex に渡さない。

[回答](../factory/codex-answer.schema.json) に含められるのは `changes`、`criteria`、`unresolved` だけ。調停者は現試行の認証済み経路と正常終了を確認し、最終回答を一つだけ受け取る。`unresolved` が空でなければ採用しない。全 AC と全対象ファイルがそれぞれ一度ずつ現れ、変更後の全文が許可された編集に収まる場合だけ、毎回 B から H を作る。親列を厳密に `[B]` とし、ツリー全体の変更パス集合を `order.files` と一致させる。回答中の `validation` に合否を決める効力はない。

交代前の担当から遅れて届いた回答は監査専用とする。起動権の未消費を証明できれば同じ予約で続け、確定済みの回答や H があればそれを復元する。起動後、回答未確定で中断した場合は、環境停止と課金経路の閉鎖を確認し、消費分を戻さず [中断復旧条件](../factory/codex-execution.md#4-障害と独立判定) に従う。

根拠は [R03](../factory/contract.md#2-受付と実装)、[公開入力と回答の受理](../factory/codex-execution.md)。[ローカル実行](../../src/local.rs) の `reserve`、`build`、`binding` が予約から候補の照合までを扱う。

### 独立検証の結果を公開担当へ渡す

独立検証者は候補を別環境で復元し、同じ E に対する証拠を保管する。[`candidate` と `proof`](contract.schema.json) を照合し、原本の内容と発行者を確認した場合だけ `proof.verified=true` とする。合格には計画と報告の検査 ID、実行ケース集合が重複も過不足もなく一致し、全件と正常対照が `PASS`、全必須変異が指定の検査・ケースと理由で `KILLED` であることを要求する。調停者は検証者の受領証署名と保管庫原本を再照合し、証拠参照と引き渡しを同時に確定する。

同じ H からの再開では同じ E の未完分だけを続ける。公開前に正常な環境で再現した修正可能な違反は、承認・B・予算が有効で同じ T と失敗 ID 集合の組が未出の場合だけ、新しい a で全件再検査する。別試行の合格、変異生存、判定不能では引き渡さない。

根拠は [R04](../factory/contract.md#3-検証と合否)、[R13・R14](../factory/contract.md#6-検証能力と検証結果の有効性)、[受領証](../admission/approval.md)。[調停者](../../src/local.rs) の `verify`、`proof` が原本と署名を照合する。

### 現在の権限と対象を照合し、一操作ずつ送る

PR 作成者が `createRef`、`createPR`、検証専用 App が `publishStatus`、マージ実行者が `merge` を順に行う。各操作の前に確定済みの対象、先行結果、承認、証拠、予算、認定と監視を再取得する。資産の変更履歴 `revision`、承認世代 `epoch`、認定世代 `generation`、担当世代、状態版、試行番号を区別する。入力を元に戻しても失効済みの承認は復活しない。

各書込で、認定対象と世代が一致し、信頼できる時計と認証済みの証拠で `HEALTHY` を確認する。`issuedAt ≤ now < expiresAt`、`issuedAt ≤ monitorAt ≤ now`、`now − monitorAt < maxGap` を満たし、完了期限を迎えた予定には同世代・同構成の期限内の `SCHEDULED`・`PASS` が一件ずつ必要になる。承認が有効でも監視や予定実績の欠落を補えない。

[内部スナップショット](contract.schema.json) 全体を使うのはマージ直前。依頼者からは受け付けない。`candidate.pr` は PR 作成後に確定する。送信担当が収集した `live` で repo・target・B・H・T・PR、実測した入力5群、承認世代、P、`receiptDigest`、発行 App と全必須検査の明示的な `success` を照合する。仮マージが検査対象なら親列 `[B,H]` とツリー T を要求する。`strict`・`protected`・`eligible`・`authorized`・`withinBudget`・`unspent` が全て真であることも必要になる。

[判定](../../src/contract.rs) の `ALLOW_INTENT` は送信権の比較更新を試せるという意味に限る。操作ごとに最新の版・世代・期限・停止状態と未消費を一括照合して権利を消費し、資格取得後も有効な勝者だけが固定した要求を一度送れる。消費後の中断や応答喪失は `UNKNOWN` とし、失効後も同一操作の照会だけを許す。操作の拒否が確定したら `HELD`、矛盾は `INCIDENT`。マージは PR の `merged=true`、対象と実行主体を再照会し、統合コミット M の親列 `[B,H]`、ツリー T、対象履歴への包含を確認して確定する。利用結果は別に判定する。

根拠は [R06〜R10](../factory/contract.md#4-github-と外部操作)、[R11](../factory/contract.md#5-状態停止改善)、[R15・R16](../factory/contract.md#7-工場の認定と自動停止)。[模擬送信](../../src/local/release.rs) の `eligible`、`claim`、`transmit`、`poll` が判定・消費・送信・照会を分ける。権利の消費前と送信前に `recheck_write` で入力5群、権限、証拠と先行結果を再照合する。

## モデル間で受け渡す判断

次の表は同じ一件について、各モデルが扱う判断を対応付ける。

| 業務上の判断 | Quint での対応 | 取り違えた場合の例 |
|---|---|---|
| 受付 | [Readiness](../admission/Readiness.qnt) の診断後、[Admission](../admission/Admission.qnt) の `Register` と `Admit` を分ける。[Dispatch](Dispatch.qnt) の `Submit` に渡す `approved` は新規受付の照合結果 | 診断後に基点が移動すれば以前の `READY` は使えない。承認を付けて提出した依頼は `INVALID_ORDER` |
| 試行 | [Autonomy](../autonomy/Autonomy.qnt) の `Preflight`・`Reserve` に対し、Dispatch は `RejectBase` または `Start` を使う。予約から検証判定までが `CHECKING` | 回答に `verified=true` を加えれば形式違反。AC の重複は形式に合っても受理不可 |
| 内部引き渡し | [Factory](../factory/Factory.qnt) の `Report`・`PublishFrom` は検査、対照、変異と親列を扱う。[Dispatch](Dispatch.md#操作と実装の対応) は現試行の完全な合格を `Decide(a,"PASS",true)` に集約し、`HANDED_OFF` に進む | a だけを旧試行に戻せば `BINDING`。全件合格でも証拠の差し替えは `RECEIPT` |
| 外部操作 | [Certification](../factory/Certification.qnt) の `Valid` は [Release](Release.qnt) の `Claim` で照合すべき条件の一つ。`Prepare`・`Claim`・`Transmit` を分け、4操作目の `Record` だけが Dispatch の `Confirm` を呼ぶ | 実体復元後も承認世代が異なれば `STALE`。監視間隔が上限ちょうどなら `QUALIFICATION`。送信済みなら失効後も適用を確認し得る |

判定例は [G01〜G55](../../verification/acceptance.md#受付送信認定の判定例) と [回答の受理条件](../factory/codex-execution.md#3-回答の受理と固定) を参照。モデル上の `proof.version` は a、`Release.live` は操作の許可が存続するかを表す真偽値である。引き渡し後の案件状態は、[公開操作の写像](Dispatch.md#公開操作を接続する) に従って `phase`、`stage`、`confirmed` から読み取る。

## 未定義・未実証の範囲

- 委任専用の `delegatedApproval` に対応する JSON Schema は未定義。[試験用の委任](../../src/local/autonomy/policy.rs) は `type=approval`、`owner=authorizer`、`mode=qualification` を使う。個別入口は [承認契約](../admission/approval.md#起動経路を決める) に従い `delegatedApproval` を拒否する。
- Codex への公開入力、署名済み受領証、PR 作成前の候補には専用の JSON Schema がない。各工程の意味条件は [Codex 実行契約](../factory/codex-execution.md) と [署名契約](../admission/approval.md) に従う。
- [個別試験](../../src/local/profile.rs) では実行中の仕様と組込み資産から入力5群を再計算し、SQLite に一件だけある署名済み承認を読み直して世代を得る。[委任試験](../../src/local/autonomy/policy.rs) では固定資産を再計算して照合し、委任台帳の `settings.version` を世代に使う。実環境の依存物や実行イメージの測定、独立した承認台帳の世代更新・失効履歴の照合はこの試験からは確認できない。
- [ローカル試験](../../README.md#確かめられる範囲) では回答、資格、監視、GitHub への候補公開を模擬する。実モデルの隔離・課金制御、原本の独立性、実サービスでの保護の強制と照会は [導入先での実証](../../verification/acceptance.md#5-段階的な導入と解除) を要する。
- 起動後に回答を確定せず中断した履歴は、有限モデルで新しい試行を予約できない。ローカル実行は費用を保持し、`Expire` で `HELD` に移る。環境の停止と課金経路の閉鎖を確認して新規試行に進む復旧手順はこのモデルの範囲外である。

## 一件の有限モデル

[Application.qnt](Application.qnt) は [Dispatch](Dispatch.qnt) の受付と試行、[Release](Release.qnt) の公開操作を直接使う。例えば、通常の検査が全件合格しても、送られた受領証の T が固定候補と異なれば `Verify` は `Decide(a,"PASS",false)` を選ぶ。完全性を満たさないため、引き渡しは0件で `HELD` になる。

```mermaid
flowchart TD
    A["Admit 署名・D・B・P の照合"] -->|Submit が NEW| R["Reserve 試行 a の予約"]
    A -->|REFUSED| N["未登録"]
    R --> L["Launch 入力を照合して一度だけ起動"]
    L --> C["Receive 当該試行の回答を受理"]
    C --> F["Freeze 親 B の H・T を固定"]
    F --> V["Verify 証拠の E と受領証を照合"]
    F --> X["Violation 修正可能な違反"]
    X -->|未出かつ残枠あり| R
    X -->|反復または上限| H["HELD"]
    V -->|不一致・不足・変異生存| H
    V -->|現試行の完全な合格| D["HANDED_OFF"]
    D --> G["Recheck 準備・消費・送信の各時点で再照合"]
    G -->|送信済み| Q["適用結果の照会"]
    Q -->|先行操作を確定| G
    Q -->|4操作目を確定| M["MERGED"]
    M --> O["Observe 利用結果の判定"]
```

`Launch`・`Receive`・`Freeze` の成功は Dispatch の `Read` に写る。試行内の記録は変わるが `phase=CHECKING` を維持する。入力不一致は起動せず停止し、不適格な回答や候補は証拠不十分として停止する。公開中の拒否、応答喪失、失効後の照会は [Release の復旧経路](Dispatch.md#公開操作を接続する) に従う。

### 何を有限化したか

- 案件は個別承認の K 一件、提出者一人。承認対象の D を1、別内容を2、B を10とする。P は D、保護資産5群を代表する値、承認世代、認定世代の組で区別する。最新原本への署名と有効性の照合結果を `signer` と `current` に集約する。
- 初回込み3試行、入力の一致を a、不一致を0で表す。回答中の `trial` と `authenticated` は監督側で確認する事実であり、回答スキーマに加える欄ではない。変更内容を2種類の T で表し、同じ T でも a ごとに異なる H を割り当てる。再現する違反の検査 ID 集合は1種類に固定し、既出の T を記録する。
- E は D・P・a・H・T の組で照合する。各 E の合格報告一式は1種類とし、受領証の再計算値に `100 + H` という識別値を割り当てる。署名側と保管側の値を独立に入れ替え、両者が一致しても再計算値と異なる例も含める。実際のハッシュ計算や署名検証は [署名例](../admission/approval.md#照合用データ) と [判定例](../../verification/acceptance.md#受付送信認定の判定例) で検査する。
- `snapshot.operation` は確定済み操作数、`atStage` は照合した時点を記録するモデル内の値。各操作の準備・消費・実送信で、正常な観測または1項目の取り違えを選ぶ。PR 番号は PR 確定後、必須ステータスの発行 App・成功・PR 適格性はマージ時に照合する。失効後も送信済みの要求は適用され得る。
- 認定と監視、権限、予算、保護の照合結果は真偽値で与える。時間の経過と検査予定は Certification、複数担当の競合は Admission、委任による選定と費用は [Campaign](../autonomy/Campaign.qnt) で別に検査する。[ADR 0024](../../docs/adr/0024-application-contract.md) に従い、それらの状態空間の直積、実環境との同値性、処理の終了は保証しない。

### 守るべき性質

[MCApplication.qnt](MCApplication.qnt) は [DispatchSpec](MCDispatch.qnt) の10項目と [ReleaseSpec](MCRelease.qnt) の4項目を継承する。[標準設定](MCApplication.cfg) で次の7項目を加え、不変条件11件、遷移性質10件を検査する。

| 性質 | 要求すること |
|---|---|
| `BoundApproval` | 登録済みなら、信頼する署名者、D、B、計画と世代が原本に一致する |
| `CurrentAnswer` | 採用した回答は当該試行の起動と入力に対応し、認証済みで未決事項がなく、AC・ファイルともに完全である |
| `FrozenCandidate` | 固定候補の親・範囲・内容が承認済みの基点と受理した回答に対応する |
| `VerifiedHandoff` | 引き渡した候補は E の全項目、発行元、全検査、対照、変異、受領証と保管原本が一致する |
| `PinnedTrial` | 受付後の承認、同一試行の回答・候補、引き渡し後の証拠を維持する。起動は試行順に一度だけ許す |
| `Repairable` | 違反履歴を次試行へ引き継ぎ、同じ候補と違反の反復で修正待ちへ戻らない |
| `FreshWrite` | 準備・消費・実送信時に、当該操作と時点に対応する観測で権限、候補、証拠、認定、先行結果を確認する |

## 全探索と成立例

[検査環境](../../README.md#tlc-による全探索) を用意し、ルートから実行する。標準設定の期待値は初期状態1、生成61,684、到達14,387、残キュー0、最大深さ40。最初の実行は違反なし、続く9回はそれぞれ到達を否定した命題に対して、指定した違反と状態列を要求する。

```sh
(
  set -eu
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cp domain/application/*.qnt domain/application/MCApplication.cfg "$work/"
  sh tools/compile.sh "$work" "$work/MCApplication.qnt"
  cd "$work"
  java -XX:+UseParallelGC -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config MCApplication.cfg MCApplication.tla
  for check in NoWrongSigner NoUnresolved NoStaleProof NoWrongTree NoRepeated \
               NoEpochChange NoUnsentClaim NoRepairSuccess NoLateRecord; do
    kind=INVARIANT code=12 label=Invariant
    if [ "$check" = NoLateRecord ]; then
      kind=PROPERTY code=13 label="Action property"
    fi
    cp MCApplication.cfg Probe.cfg
    echo "$kind $check" >> Probe.cfg
    result=0
    java -XX:+UseParallelGC -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config Probe.cfg MCApplication.tla > "$check.log" 2>&1 || result=$?
    test "$result" -eq "$code"
    grep -Fx "Error: $label $check is violated." "$check.log"
    grep -q '^State 1:' "$check.log"
  done
)
```

| 否定命題 | 要求する経路 |
|---|---|
| `NoWrongSigner` | Codex 名義の承認を拒否し、未登録を維持 |
| `NoUnresolved` | 未決事項を含む回答で候補を固定せず停止 |
| `NoStaleProof`、`NoWrongTree` | 2試行目に旧試行の証拠を提示、または同試行の別ツリーの証拠を提示して停止 |
| `NoRepeated` | 同じ T と違反が2試行目に再現して停止 |
| `NoEpochChange` | 準備後に入力値が同じまま承認世代だけが異なり、送信資格を失う |
| `NoUnsentClaim` | 最初の送信権を消費し、未送信のまま失効して結果未確定 |
| `NoRepairSuccess` | 2試行目に合格し、4操作の確定を経て達成を観測 |
| `NoLateRecord` | マージ結果が未確定で失効済みの状態から、適用確認で統合を確定 |

### 欠陥を入れた検査

一時ディレクトリに複製した [Application.qnt](Application.qnt) だけに、下表の変更を毎回一つずつ入れる。上の `sh tools/compile.sh` から標準設定の実行までを繰り返し、不変条件は終了値12、遷移性質は13で指定名の違反を要求する。別の性質の違反、変換失敗、探索中断は検出に数えない。

| 操作と変更 | 検出する性質 | 件数 |
|---|---|---:|
| `Admit` の `m.policy == P` を外す | `BoundApproval` | 1 |
| `Launch` で入力不一致でも起動する | `PinnedTrial` | 1 |
| `Receive` の `r.resolved` を外す | `CurrentAnswer` | 1 |
| `Freeze` の親の照合を外す | `FrozenCandidate` | 1 |
| `Verify` で E の tree だけを無視、発行者を無視、受領証の再計算を省略、保管庫との比較を省略 | `VerifiedHandoff` | 4 |
| `Violation` で反復を通常の失敗として扱う、または `Reserve` で過去の違反を消す | `Repairable` | 2 |
| `Recheck` の承認世代、操作主体、発行 App の照合を個別に外す | `FreshWrite` | 3 |
| `step` に `all { Claim, keepWork, snapshot' = snapshot }` または同じ形の `Transmit` を加え、前回の照合結果を流用する | `FreshWrite` | 2 |
