# 受付から効果判定までの有限モデル

[Dispatch.qnt](Dispatch.qnt) が一件の状態遷移を、[MCDispatch.qnt](MCDispatch.qnt) が独立に要求する性質を定義する。モデル単独の探索と、[実装の監査記録を使う再生](#履歴との接続)を分けて検査する。

承認、回答、検証証拠から `Submit`、`Decide`、公開操作の可否を導く条件は [アプリケーション契約](application-contract.md) に従う。[Application](Application.qnt) は本モデルと Release の操作を共有する。

最初に [標準2設定の検査](#結合検査の再現) で性質違反がないことを確認する。次に [対照と応答喪失4経路の比較](#応答を失った経路と対照の比較) で、期待する結果に到達できることを確かめる。後者は到達を否定した命題に対する反例が必要になる。

```mermaid
stateDiagram-v2
    [*] --> EMPTY
    EMPTY --> READY: Submit 署名照合済み
    READY --> HELD: RejectBase または Expire
    READY --> CHECKING: Start 試行予約
    CHECKING --> READY: 修正可能かつ3回未満
    CHECKING --> HELD: 期限切れ・検証不能・再試行不可
    CHECKING --> HANDED_OFF: 現候補の全証拠と内部引き渡しを同時確定
    HANDED_OFF --> MERGED: Confirm 統合を再照会で確認
    MERGED --> OBSERVED: 達成
    MERGED --> UNMET: 未達・有害
    MERGED --> INCONCLUSIVE: 判定材料が不足
    MERGED --> REVIEW: 判定が矛盾
    INCONCLUSIVE --> OBSERVED: 期限内の達成報告
    INCONCLUSIVE --> UNMET: 未達・有害
    INCONCLUSIVE --> REVIEW: 判定が矛盾
    OBSERVED --> REVIEW: 期限内の判定が矛盾
    UNMET --> REVIEW: 期限内の判定が矛盾
```

## 操作と実装の対応

| 操作 | 外部から与える事実と遷移の条件 |
|---|---|
| `Submit(c,d,approved)` | 読取認可済みの呼出元 `c` が同じ一意キー K に内容 D を提出する。新規の場合だけ K・D・基点・計画・世代・期限を含む承認の照合結果を使う。受付前の拒否は `REFUSED` で未登録を維持する。登録後は同じ D なら `EXISTING`、異なる D なら `KEY_CONFLICT`。いずれも行を変更しない |
| `RejectBase`、`Start` | 基点の回帰・不具合の再現・正常対照を確認できなければ試行を増やさず停止。確認できたら Codex の呼出し前に試行を1増やす。前回の合格を持ち越さない |
| `Decide(a,result,complete)` | 試行番号 `a` は固定された一候補を表す。実装で照合する値は K・D・P・a・H・T と発行者。判定段階に必要な証拠の重複や不足があれば `complete=false`。`PASS` には検査・実行ケース・対照・変異の全件を求めて内部引き渡しを許す。`FAIL` は通常検査で再現した修正可能な違反の証拠を求め、上限内で再試行する。判定不能 `UNKNOWN`、変異生存 `SURVIVED`、同じ候補と失敗の再出現 `REPEATED` は停止する |
| `Expire` | 受付後から引き渡し前までに権限・時間制限の失効を検出したときの停止。以後同じ K では開始しない。引き渡し後は [Release](Release.qnt) の `Revoke` を使う |
| `Confirm(a,verified)` | 同じ候補について [R10](../factory/contract.md) の統合証拠を満たす場合のみ受け入れる。結合モデルの [Release.Record](Release.qnt) は4操作を順に照合したときだけこれを呼ぶ。公開を行わない場合は `HANDED_OFF` に留まる。外部操作の未確定・拒否・事故は Release の `stage` を併記する |
| `Observe(a,outcome)` | 統合した試行 a の報告を再集計し、現在の判定を一件保持する。別試行では更新しない。再評価でも統合証拠・引き渡し回数・観測対象を変えない |
| `Read` | 読取、履歴再生、再起動時に状態を保持できる。再起動で試行数や送信権を回復させない |

[報告の照合と期限判定](../../src/assessment/observation.rs) を経た集計結果を `Observe` に渡す。期限内に受領した報告で判定不能が解消すれば更新する。個別承認で達成と未達が競合するときは `REVIEW` に進み、後の報告で逆の判定に上書きしない。委任の相反報告は [R35](../factory/contract.md#r35適用結果を測定し次の選定に戻す) に従い停止する。見逃しは期限後も停止対象とする。初回または判定不能のときは `UNMET` を記録し、既に達否や矛盾を記録した場合はその判定を保つ。どちらも同じ監査行で有効な送信資格を `Revoke` し、利用者には `SUSPENDED` を返す。

`Row` が永続化する値、`input` が直近の呼出しと応答の観測値。複数の受付は一意制約による確定順で直列化できると仮定する。TLC は鍵や署名、実時刻、基点の実物、検査器の精度、台帳の原子性、外部サービスの実挙動を検証しない。公平性は仮定せず、完了までの時間や進行を保証しない。

承認と照合結果は信頼する側で確定した事実に限る。旧担当から届いた結果は監査だけに使う。`Decide` で扱う版不一致は、現担当が判断に使おうとした証拠の取り違えを指す。候補固定前の中断から新しい試行へ進む条件は [Codex 実行契約](../factory/codex-execution.md) で扱い、この有限モデルの再試行に含めない。

## 再現手順と期待値

[全探索の準備](../../README.md#tlc-による全探索) を済ませ、リポジトリのルートから実行する。以下では一時ディレクトリに Quint のソースと設定を複製し、[変換手順](../../tools/compile.sh) で TLC 用のファイルを生成する。

```sh
work=$(mktemp -d)
cp domain/application/*.qnt domain/application/*.cfg "$work/"
sh tools/compile.sh "$work" "$work/MCDispatch.qnt"
(cd "$work" && java -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config MCDispatch.cfg MCDispatch.tla)
```

[MCDispatch.cfg](MCDispatch.cfg) は K が1件、呼出元2人、D が2種類、上限3試行。不変条件5件と遷移性質5件を検査する。期待値は [結合検査の表](#結合検査の再現) の `MCDispatch` 行を参照する。深さの打切り、状態制約、対称性削減は用いない。

**成立例**　同じ一時ディレクトリで [MCDispatch.qnt](MCDispatch.qnt) の否定命題を一つずつ指定する。各回で指定名の不変条件違反と状態列が必要。例として修正を経た達成への到達を確認する。

```sh
(
  cd "$work" || exit 1
  head -n 3 MCDispatch.cfg > Probe.cfg
  echo 'INVARIANT NoRepair' >> Probe.cfg
  java -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config Probe.cfg MCDispatch.tla
)
```

| 否定する命題名 | 反例に現れるべき事実 |
|---|---|
| `NoRepair` | 2試行目に合格し、一度だけ引き渡し、統合と達成を確認 |
| `NoThird` | 3試行目の完全な失敗報告で停止 |
| `NoReplay`、`NoConflict` | 呼出元2の再提出で、統合済みなら既存行を返す例と、引き渡し後に別内容を拒否する例 |
| `NoGap` | 同じ試行の PASS でも証拠不足で停止 |
| `NoUnmet`、`NoUncertain` | 統合を確認してから未達・判定不能のそれぞれを記録 |

**変異**　毎回、元の [Dispatch.qnt](Dispatch.qnt) を一時ディレクトリに複製し、一つの故障だけを入れて `sh tools/compile.sh "$work" "$work/MCDispatch.qnt"` を再実行する。`Probe.cfg` の最終行を下表の条件一つに置き換える。下表の15件と上の成立例7件で各々指定した違反を確認した。異なる性質の違反、解析失敗、途中終了は検出に数えない。

| 操作と故障 | 必要な違反 | 件数 |
|---|---|---:|
| Submit で初回登録の承認条件を外す | `PROPERTY Approval` | 1 |
| Submit で異なる D にも EXISTING を返す | `PROPERTY Idempotent` | 1 |
| Start で試行を2増やす | `PROPERTY Trial` | 1 |
| Decide で3試行目の FAIL を再試行、UNKNOWN を再試行 | 順に `INVARIANT Bounded`、`PROPERTY Decision` | 2 |
| Decide で引き渡し回数を2増やす | `INVARIANT Once` | 1 |
| Decide で試行番号の照合を外す、完全性の照合を外す、SURVIVED・UNKNOWN・FAIL のいずれかを合格にする | `INVARIANT CurrentProof` | 5 |
| Confirm で照合結果または候補版を無視する | `INVARIANT MergeEvidence` | 2 |
| Observe で候補版を無視する、HANDED_OFF から直接記録する | 順に `INVARIANT Version`、`PROPERTY Order` | 2 |

## 履歴との接続

[実装からの再生](../../tests/replay.rs) は [README の手順](../../README.md#sqlite-の履歴再生) で実行する。台帳の確定順から、受付前、受付、初回検査、修正待ち、再検査、引き渡し、マージ、観測の8状態を復元する。2回目の費用予約では前回の失敗記録を要求し、修正待ちと再検査を分ける。送信と確定の4操作は種別、本文ハッシュ、順序を模擬送信先の記録と照合する。TLC が末尾に到達でき、マージを除いた7状態では到達できないことを求める。

[Replay.qnt](Replay.qnt) は状態を `Visible = (phase, attempt, handoffs)` に投影する。初期状態を含め、同じ K の確定順に並べる。`ReplayNext` は通常の `DispatchNext` で次の記録に一致する遷移と、位置を進めない停留だけを許す。次の合成例はリポジトリのルートから実行する。二つの入力を一緒に変換し、TLC が使う `Trace` だけを切り替える。

```sh
(
  set -eu
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cp domain/application/Dispatch.qnt domain/application/Replay.qnt "$work/"
  cat > "$work/Recorded.qnt" <<'QUINT'
module Recorded {
  import Replay.* from "./Replay"
  export Replay.*
  pure val Complete = [
    ("EMPTY",0,0), ("READY",0,0), ("CHECKING",1,0), ("READY",1,0),
    ("CHECKING",2,0), ("HANDED_OFF",2,1), ("MERGED",2,1), ("OBSERVED",2,1),
  ]
  pure val WithoutMerge = Complete.slice(0, 6).append(Complete.nth(7))
}
QUINT
  sh tools/compile.sh "$work" "$work/Recorded.qnt"
  cd "$work"
  for recording in Complete WithoutMerge; do
    printf '%s\n' 'CONSTANT Clients = {1, 2}' "CONSTANT Trace <- $recording" \
      'INIT init' 'NEXT ReplayNext' 'INVARIANT Unfinished' > Recorded.cfg
    result=0
    java -XX:+UseParallelGC -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config Recorded.cfg Recorded.tla > result.log 2>&1 || result=$?
    if [ "$recording" = Complete ]; then
      test "$result" -eq 12
      grep -Fx 'Error: Invariant Unfinished is violated.' result.log
      grep -Fx '/\ i = 8' result.log
    else
      test "$result" -eq 0
      grep -F 'Model checking completed. No error has been found.' result.log
      grep -F ' 0 states left on queue.' result.log
    fi
  done
)
```

`Unfinished` 違反で最後の状態に到達した履歴だけが適合する。`Complete` は8状態目に到達する。`MERGED` を除いた `WithoutMerge` は違反なしで探索が終了し、履歴は不適合。非空の列と初期状態の一致を要求し、入力不正や探索中断は未検証とする。投影に含まれない署名、内容、拒否理由、各送信の順序は別途照合が必要。

## 公開操作を接続する

[Release](Release.qnt) は `HANDED_OFF` の後に許す `Confirm` を、4操作の適用を全て確認した `Record` に限定する。ほかの時点では Dispatch を呼び、同じ受付・試行・証拠・観測の性質を再検査する。新しい状態は公開担当に引き渡した一件の詳細を表す。Rust 側の案件台帳を二つ作る指示ではない。

| [R11](../factory/contract.md) の案件 | モデルへの写像 |
|---|---|
| 未受付、`ADMITTED`、`BUILD`・`VERIFY` | 順に `EMPTY`、`READY`、試行予約から判定までの `CHECKING`。再修正待ちの `BUILD` は次の予約まで `READY` |
| `PUBLISHING`・`PUBLISHED` | `HANDED_OFF`。確定済みの `confirmed` が先頭から0〜2操作なら公開中、3操作なら公開済み。公開前の検証合格は送信権を付与しない |
| `ISSUED`、`UNKNOWN`、`HELD`、`INCIDENT` | 4番目の消費後の `CLAIMED`・`FLIGHT` が案件の `ISSUED`。各操作の未確定・停止・事故は `stage` の同名の値を優先。引き渡し前の保留は `phase=HELD` |
| `MERGED` と効果判定 | `merge.verified` が真。`MERGED` は判定待ち。`OBSERVED` は達成、`UNMET` は未達または有害、`INCONCLUSIVE` は判定不能・観測期限超過、`REVIEW` は判定の矛盾。実案件では R22・R35・R40 の効果と認定状態を分け、統合記録を保持 |

```mermaid
stateDiagram-v2
    [*] --> IDLE
    IDLE --> PREPARED: Prepare 対象を再読
    PREPARED --> CLAIMED: Claim 送信権を消費
    CLAIMED --> FLIGHT: Transmit 資格取得後も有効
    CLAIMED --> UNKNOWN: 送信前の中断
    FLIGHT --> UNKNOWN: 応答喪失
    FLIGHT --> IDLE: Record 適用を照合
    UNKNOWN --> IDLE: Record 遅れて適用を照合
    FLIGHT --> HELD: 拒否確定
    UNKNOWN --> HELD: 拒否確定
    FLIGHT --> INCIDENT: 矛盾
    UNKNOWN --> INCIDENT: 矛盾
    IDLE --> INCIDENT: 候補・先行操作の矛盾
    PREPARED --> INCIDENT: 送信権消費前の矛盾
    CLAIMED --> INCIDENT: 送信直前の矛盾
    IDLE --> HELD: 公開途中に失効
    PREPARED --> HELD: 消費前に失効
```

`Resolve` は送信後に外部の結果が決まる操作。`UNKNOWN` になった後にも起こり得る。`Record` ではその結果を新たに照会する。不可視・未達を `APPLIED` にしない。`Revoke` はこの案件が以後の送信資格を失った事実で、適用済みの照会を妨げない。4操作の照合後は `IDLE` に戻っても公開操作を増やせない。

別主体・親・本文や先行操作との矛盾は失効中でも `stage=INCIDENT`、`live=false` にする。送信後は `Resolve` と `Stop`、自分の送信を確認できない場合は `DetectConflict` を使う。後者は `UNKNOWN` で `remote=NONE` の場合も消費・送信・確定の列を変えず、再送も後続の送信も許さない。引き渡し前の回答や候補の矛盾では Dispatch の `phase=HELD` と併せて事故を記録し、案件には `INCIDENT` を表示する。

台帳の再生には監査の確定順だけを使う。既に消費した各操作の種別・本文ハッシュ・権利消費時刻が後続行で変わった場合は履歴を拒否する。`CLAIM` 後に `SENT` がなければ、担当交代時点では `Uncertain` により `UNKNOWN` とし、送信先の現在の記録から `sent` を補わない。送信の有無が不明なときは、同一要求の適用または拒否を照会で確定した監査行（`CONFIRM` または `DENIED`）で初めて、消費時点から `Transmit`、`Uncertain` を経た経路を復元して結果を反映する。復元のために外部への書込みや照会枠の消費は行わない。送信直前の再検査で送信を止めた記録がある場合、その操作に対する外部の結果は同一本文でも矛盾として扱う。

[MCRelease.qnt](MCRelease.qnt) の `Ordered` は消費・送信・確定の列が順にそれぞれ `[createRef,createPR,publishStatus,merge]`・消費列・送信列の先頭部分と一致し、未確定が最大1件であることを要求する。`Applied` は全件確定と統合事実の対応、`Authorized` は消費・送信の直前条件、`NoResend` は再送禁止と外部の結果に対応した状態を検査する。

### 結合検査の再現

[全探索の準備](../../README.md#tlc-による全探索) を済ませ、リポジトリのルートから二つの設定を一時ディレクトリで検査する。

```sh
(
  set -eu
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cp domain/application/*.qnt domain/application/*.cfg "$work/"
  sh tools/compile.sh "$work" "$work/MCDispatch.qnt" "$work/MCRelease.qnt"
  cd "$work"
  java -XX:+UseParallelGC -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config MCDispatch.cfg MCDispatch.tla
  java -XX:+UseParallelGC -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config MCRelease.cfg MCRelease.tla
)
```

TLC 2.19 の幅優先探索を使う。上のコマンドで実行するのは表の先頭2行（標準設定）である。いずれも終了コード0、`Model checking completed. No error has been found.`、生成数・到達数の一致、残キュー0を要求する。

| 検査 | 設定 | 呼出元 | 生成数 | 到達数 | 残キュー |
|---|---|---:|---:|---:|---:|
| 標準 | [MCDispatch](MCDispatch.cfg)（単体） | 2 | 21,778 | 2,077 | 0 |
| 標準 | [MCRelease](MCRelease.cfg)（公開操作と結合） | 2 | 106,452 | 9,745 | 0 |
| 拡張 | MCDispatch | 3 | 43,472 | 3,001 | 0 |
| 拡張 | MCRelease | 3 | 210,084 | 14,077 | 0 |

拡張時は一時コピーの各設定で `Clients` だけを `{1, 2, 3}` に変え、上の `java` コマンド2行を再実行する。以下の成立例、変異、応答喪失の比較には標準の設定を使う。

**到達を要求する5例**　前のコマンドの丸括弧内で、通常探索の後に毎回 `MCRelease.cfg` を `Probe.cfg` に複製し、次表の指定を1行だけ末尾に加えて `java -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config Probe.cfg MCRelease.tla` を実行する。各指定名の違反と、その状態列を確認した。TLC の不変条件違反は終了値12、遷移性質の違反は13。構文エラー、起動失敗、異なる性質の違反では合格にしない。

| [MCRelease.qnt](MCRelease.qnt) の否定命題 | 見つかる経路 |
|---|---|
| `INVARIANT NoSuccess` | 2試行目で合格し、全4操作を照合して達成 |
| `INVARIANT NoUnsent` | 最初の権利を消費した直後に中断、送信0件のまま不明 |
| `INVARIANT NoLostMerge` | 4回目の送信後、権限を失い、外部で適用済みだが未確認 |
| `PROPERTY NoLateMerge` | 権限失効かつ未確定の状態から、照会で統合を確認 |
| `INVARIANT NoIncident` | 4回目の送信後に結果が矛盾し事故扱い |

**誤った仕様を検出する10例**　前のコマンドで `cp` と `sh tools/compile.sh` の間に、[Release.qnt](Release.qnt) の一時コピーだけを変更する処理を加える。毎回1件の変更を入れて変換し、通常の `MCRelease.cfg` で指定の性質に違反することを確認する。

| 各1件として注入する変更 | 違反 | 件数 |
|---|---|---:|
| `Claim` から `live` の照合を除く、`Transmit` から同条件を除く | `Authorized` | 2 |
| `Transmit` を `UNKNOWN` からも許す、`Record` を `PENDING` でも許す | `Authorized` | 2 |
| `Ops` の PR と status の順を逆にする | `Ordered` | 1 |
| `Record` で3操作目に `Confirm` を呼ぶ | `Applied` | 1 |
| `Uncertain` が `PREPARED` に戻る | `NoResend` | 1 |
| `Stop` が矛盾を常に保留にする、失効時だけ保留にする、矛盾時に `live` を維持する | `NoResend` | 3 |

### 応答を失った経路と対照の比較

[D08](../../docs/design.md#中断なしの対照と比較する) のうち、外部適用後、記録前に応答を失う例を検査する。[MCRelease](MCRelease.qnt) の `Follow(cut)` は `step` に含まれる遷移に限定し、同じ一件が初回に合格し、全ての操作が適用され、照会可能で、失効しない場合を選ぶ。`cut=0` が対照、1〜4 が応答を失う操作の番号。試験側が結果を書き込む経路は設けない。

リポジトリのルートから次を実行する。`NoExpectedResult` は「規定の結果には到達しない」という否定命題。通常の安全性検査には加えない。各回でこの命題の違反を確認し、TLC 2.19 のログから全状態の `stage`、`remote`、消費・送信・確定の操作列を `awk` で照合する。期待する中断位置は経路名の順で決める。終点が同じでも中断位置のずれや中断の省略は不合格になる。

```sh
(
  set -eu
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cp domain/application/*.qnt domain/application/MCRelease.cfg "$work/"
  sh tools/compile.sh "$work" "$work/MCRelease.qnt"
  cd "$work"
  cut=0
  for scenario in Direct AfterRef AfterPR AfterStatus AfterMerge; do
    sed "s/^NEXT step$/NEXT $scenario/" MCRelease.cfg > "$scenario.cfg"
    echo 'INVARIANT NoExpectedResult' >> "$scenario.cfg"
    result=0
    java -XX:+UseParallelGC -cp "$TLA2TOOLS_JAR" tlc2.TLC -workers 1 -config "$scenario.cfg" MCRelease.tla > "$scenario.log" 2>&1 || result=$?
    test "$result" -eq 12 || exit 1
    grep -Fxq 'Error: Invariant NoExpectedResult is violated.' "$scenario.log" || exit 1
    awk -v cut="$cut" '
      /^State [0-9]+:/ { ++n; if ($2 != n ":") bad = 1 }
      /^\/\\ / {
        if ($3 != "=" || (n,$2) in v) bad = 1
        v[n,$2] = substr($0, index($0, " = ") + 3)
      }
      function check(s,r,a,b,c) {
        ++t
        if (v[t,"stage"] != "\"" s "\"" || v[t,"remote"] != "\"" r "\"" ||
            v[t,"issued"] != seq[a] || v[t,"sent"] != seq[b] || v[t,"confirmed"] != seq[c]) {
          print FILENAME, "unexpected state", t
          exit 1
        }
      }
      END {
        split("createRef createPR publishStatus merge", op)
        seq[0] = "<<>>"
        for (i=1; i<=4; i++) check("IDLE","NONE",0,0,0)
        for (i=1; i<=4; i++) {
          names = names (i>1 ? ", " : "") "\"" op[i] "\""
          seq[i] = "<<" names ">>"
          check("PREPARED","NONE",i-1,i-1,i-1)
          check("CLAIMED","NONE",i,i-1,i-1)
          check("FLIGHT","PENDING",i,i,i-1)
          check("FLIGHT","APPLIED",i,i,i-1)
          if (i == cut) check("UNKNOWN","APPLIED",i,i,i-1)
          check("IDLE","NONE",i,i,i)
        }
        if (bad || n != t) exit 1
        print FILENAME, n, "states OK"
      }' "$scenario.log" || exit 1
    cut=$((cut+1))
  done
)
```

| 経路 | 初期を含む状態数 | `UNKNOWN` での消費・送信・確定数 |
|---|---:|---|
| `Direct` | 24 | `UNKNOWN` なし |
| `AfterRef` | 25 | 1・1・0 |
| `AfterPR` | 25 | 2・2・1 |
| `AfterStatus` | 25 | 3・3・2 |
| `AfterMerge` | 25 | 4・4・3 |

各中断例で `UNKNOWN` は1回。直前は `FLIGHT`、外部は既に `APPLIED`。次の状態は `IDLE` で確定数だけが1増える。5経路とも最後の `Row` と `Network` は同じ規定値。内容1、試行1、完全な合格、内部引き渡し1、統合確認済み、観測前。消費・送信・確定は各々4操作の順序列と一致する。

**経路の取り違え**　上の変換前に、一時コピーの `MCRelease.qnt` で `temporal AfterPR = Follow(2)` を `temporal AfterPR = Follow(0)` に変える。TLC は同じ否定命題に反例を返すが、照合は `AfterPR.log unexpected state 14` で失敗する。`Follow(1)` に置き換えた場合は PR より先に ref の応答を失うため、9状態目で失敗する。

**見逃しの検査**　変換前に [Release.qnt](Release.qnt) の一時コピーで `action Record = all {` の直下に `not(stage == "UNKNOWN" and sent.length() == 2),` を1行加える。PR 作成の応答喪失時だけ記録不能になる。通常の `MCRelease.cfg` は9,745状態で違反なしだが、生成数は106,452から106,344に減る。上のループは `AfterPR` で期待した反例がなく失敗する。各設定を個別に調べると `AfterPR` は14状態、残キュー0、終了値0で到達不能、残り4経路は表どおり。これにより、再送禁止を保ったまま照会後に進めなくなる欠陥を区別できる。

この比較での中断は `Uncertain` による応答の喪失に限る。実際の永続化、入力バイト列、[D09 の照会不能と D10 の表示再構成](../../docs/design.md#中断なしの対照と比較する) は別途、実装試験で確かめる。

**保証の境界**　呼出元は受付者。担当交代の競合や複数案件にまたがる停止の伝播を検査していない。`live` は署名・認定・期限等の再照合、`APPLIED` は同じ操作の正しい外部証拠を抽象化する。HTTP の再送制御、保護の強制、Git の実物、4回の照会間隔は [R06〜R11](../factory/contract.md) と [A08〜A14](../../verification/acceptance.md) で別途確認する。`Read` で停留できるため、デッドロックなしを進行の根拠にしない。成立例は到達可能性を示す。全ての経路の成功や実装との同値性は主張しない。
