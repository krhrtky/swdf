# SWDF の実行と復旧

既定の [Rust の単発委任](../README.md#rust-リポジトリを保守する)は指定した SHA で最大一件を扱う。以下は `--features typescript` を付けてビルドした TypeScript 用ホストの運用手順である。TypeScript の既定は個別承認。事前委任は対象と期間を固定して [Worker](../src/autonomy.rs) で明示的に有効化する。`mode="auto"` だけでは起動しない。

## 事前委任での起動と停止

`mise exec -- cargo run --locked --features typescript -- worker --local` は、[A39](../spec/acceptance.md#委任による自律運転) の3巡を一時環境で試すコマンドである。実環境の接続先は管理側ホストから Rust の API で渡す。

1. 一つの `repo, target` に対して、認定するプロファイルごとに `Factory::open` を使う。`config.delegationProfile` と同じ名前をキーに `BTreeMap<String, Factory>` を作る。全件でモード、台帳、公開鍵集合を共通にする。認定世代は各構成で照合する。委任用の構成とプロファイルは事前に再認定する。
2. [Environment](../src/autonomy.rs) の実装を `Worker::new` に渡す。署名役の `maintainer`、`monitor`、`verifier`、`source`、`authorizer`、`observer` の公開鍵は全て異なるものを用いる。秘密鍵は各サービスが保持する。独立検証者は保護された承認台帳の読取権限も必要になる。
3. `activate` に保守者署名済みの委任を渡す。[設定例](../src/autonomy/local.rs) と [検証条件](../src/autonomy/permit.rs) を参照。`qualification` は専用 repo 用。`auto` では、委任のダイジェスト、A39〜A54 の全結果と対象での読取専用の並行評価に対する監視者の署名を追加で要求する。ローカル例から実運用への昇格経路はない。
4. 信頼するホストが `worker.run(|_| true)` で開始時と次の予定時刻に巡回する。監督プロセスが再起動を担う。外部スケジューラから一巡ずつ呼ぶ場合は `tick()` の `next` を使う。時刻は UTC の Unix 秒。観測期限が短いときはマージ直後に `next` が現在時刻を指すので、待ち時間を加えずに再巡回する。独立した監視者が別途 `check_schedule()` と既存の認定監視を実行する。台帳と同じ場所に、プロセス間の排他用に `.worker` を付けた SQLite ファイルを作る。
5. 対象の委任を止める場合は `cancel(reason)`、同じ台帳上の委任を緊急停止する場合は `emergency_stop(reason)` を呼ぶ。取消し後も巡回を続け、送信済み操作、観測待ち、停止理由を照合する。対象取消しの解除には新しい委任版が必要。緊急停止は同じ台帳の再起動や再署名では解除されない。自動的な解除手段は設けていない。

| 接続口 | ホストで用意するもの |
|---|---|
| `snapshot` | 許可済みの情報源から期間を閉じ、原本 ID 一覧、全件、改訂、担当者・既存 PR との重複、基点 SHA を署名して返す。保護された Git に対象版を同期し、同じ期間の再読を可能にする |
| `authorize` | 原本と順位、費用、対象、認定を独立に確認し、`adoption` と `delegatedApproval` を別々に署名。署名直前にも[原本の完全性と内容](autonomy.md#一件に署名する順序)を照合し、未達の引き継ぎは同じ上位目標の版と最新の判定を確認する。同じ要求への再照会で同じ結果を返す |
| `observe` | 確定したマージと観測計画に対する署名済み実測値を返す。未観測なら空配列を返す。見逃しの後着も取得対象に含める |
| `stopped` | 旧担当が実行を停止し、送信・課金できないことを確認した場合だけ真を返す |

ローカル試験は同一プロセス内の役割別の鍵と模擬サービスを使う。実運用の情報源、資格管理、デプロイ結果の収集、プロセスの分離と監視環境は導入先が提供する。

## 一件をローカルで確かめる

[開発環境の準備](../README.md#開発環境と変更中の検査)に従って Linux または macOS でツールをそろえる。Rust の最低対応版は 1.87。以下は mise をシェルで有効にした場合の手順で、有効にしていない場合は `cargo` の前に `mise exec --` を付ける。

```sh
cargo build --locked --features typescript
./target/debug/swdf gate < spec/example.json
./target/debug/swdf demo
./target/debug/swdf demo --multi
cargo test --locked --features typescript
```

- `gate` は観測済みスナップショットを入力に判定する。仕様例の出力は `"ALLOW_INTENT"`。この結果に書き込み権限はない。`order` は依頼単体の UTF-8 JSON を検査する。
- [デモ](../src/demo.rs) は [単一ファイル](../examples/pager/single.json) と [2ファイル](../examples/pager/multi.json) のプロファイルをビルド時に組み込む。時刻、承認者、監視者、モデル、GitHub は模擬する。実際に候補を Git に固定し、別の Git 保管領域へ復元して API を実行し、2つの SQLite 台帳と署名を照合する。利用者の作業ブランチは変更しない。
- デモは1回目に非公開ケースで失敗し、2回目に合格する。`events` で4操作の発行と照会、`reports` と `mutations` で実測件数と結果を確認する。Git の日時により SHA と監査参照は変動する。終了時に一時台帳を削除する。
- [単体配布の試験](../tests/runtime.rs) は空のディレクトリへ `swdf` をコピーし、環境変数を消して Git へのリンクだけを PATH に置く。両方のデモで各操作が1回ずつ発行され、通常検査が215件と221件で、変異を全件検出して `MERGED` になることを検査する。

## 仕様比較と隔離試験

[統合検査](../verify.sh) は一時コピーで Rust の試験と [既存の仕様検査](../spec/acceptance.md) を行う。Rust のテストで生成した監査行と診断・承認記録を、Quint から変換した5モデルへ投影する。仕様の判定器は本体に依存しない Rust クレート `swdf-spec` に置く。試験用の `swdf-mutants` が同じ入力例と期待値を本体に適用する。TLC は mise が PATH に置く `tla2tools.jar` を使う。`TLA2TOOLS_JAR` を指定した場合はそのファイルを優先する。いずれも実行前に SHA-256 を照合する。

```sh
mise run verify
```

[Docker 接続試験](candidate.md#隔離と-codex-cli-の接続試験) は `./test/docker.sh` で個別に実行する。`cargo test --features typescript` では該当の1件を `ignored` と表示する。検査用 Linux イメージには `cargo build --locked --features typescript` で Linux 向けにビルドした `swdf`、エージェント用にはネイティブの `codex` を置く。試験のモデル用プロキシは Python で固定回答を返す。実運用のモデルと料金上限は別途検証する。

## 配備と役割

実環境の入口は [Rust のライブラリ](../src/factory.rs) の `Factory::open(dir, config, keys, broker, review, services)`。外部から受け取った依頼は `factory.client()` を通す。管理者用の `Factory` と台帳、承認鍵、非公開の検査資料、保護された Git リポジトリを依頼者や候補に公開しない。

| 入力 | 導入先で提供するもの |
|---|---|
| `dir` | 基点と候補 ref を保持する専用の Git リポジトリの絶対パス |
| `config` | `repo, target, owner, allow, app, mode, tests, mutations, profile, runtime, github` を固定した JSON。プロファイルとイメージは[候補の検査](candidate.md)に従う。`runtime.vault` は台帳の絶対パス |
| `config.files` | `spec, tests, verifier, dependencies, environment` ごとの論理名と実体のパス。指示、検証器、イメージ証明、設定など外部資産を読み取り専用にし、変更履歴も別経路で監視する |
| `keys` | `maintainer, monitor, verifier` の各役割で異なる Ed25519 公開鍵を用意する。各値は32バイトの公開鍵を標準 Base64 にした文字列。署名対象は [canonical_json](../src/lib.rs) で直列化した `data` の UTF-8。受け渡す JSON は `{data,signature}` で、署名も標準 Base64 |
| `broker` | [GitHub の操作制限と発行者照合](github.md)を実装する `Box<dyn Broker>`。対象名、actor、App ID と保護設定を固定する |
| `review` | 検証者へ接続する `Box<dyn Review>`。`verify` で独立した実測記録と署名を取得し、`read_receipt` で原本を再確認する |
| `services` | `Rc<dyn Services>` で下記の時計・費用・連続性・認可を提供する |

- `now()` は信頼できる Unix 秒を返す。不明時は0。監視報告より古い時刻や期限到達は許可しない。
- `reserve(payment)` はモデル用プロキシで `reservation, cap, model, deadline` を強制できた場合だけ true。呼出し前に最大額を消費し、応答喪失時にも戻さない。
- `continuity(audit_ref, operation_key)` は外部の耐久記録と突き合わせ、当該操作を初めて発行できると確認した場合だけ true。台帳の復元や欠落が疑われる間は発行しない。
- `authorize(principal, id)` は認証済みの利用者が当該依頼と証拠を参照できる場合だけ true。`id` は `repo/workId`。

### 診断と署名による自動起動

個別承認で自動起動を使う場合は[ホストの接続手順](readiness.md#読取と処理の起動)に従う。ホストが利用者を認証し、対象ごとの閲覧権限を確認してから提案を表示する。利用者の事前照会は `client.diagnose(principal, raw_order)`、採用済みの案件は `client.readiness(principal, work_key)` を使う。対象と基点の事実はホストが `factory.refresh_target(&order)` で取得する。保護された設定 `factoryRepo` に SWDF 自身の数値リポジトリ ID を指定する。省略時は自己変更の明示判定ができない。

自動起動を明記した計画に対して、保守者から受け取った署名を `factory.approve_and_queue(&envelope)` に渡す。起動時・変更通知時・次回時刻には `factory.poll_individual` を呼ぶ。委任を併用するホストは `worker.tick_with_individual` に同じ台帳と対象の個別工場を渡す。常駐、通知配送、チェックポイントの復旧、旧担当が停止したことの確認はホストが担う。

### 従来の個別署名と明示投入

次の例では、信頼済みのホストが設定と接続先を提供する。各呼び出しは同期的に完了する。停止監視は独立した実行主体から行う。

```rust
let factory = swdf::factory::Factory::open(dir, config, keys, broker, review, services)?;
let client = factory.client();
let response = client.submit(principal, raw_order)?;
if let Some(reference) = response["auditRef"].as_str() {
    let audit = client.audit(principal, work_key, reference)?;
    println!("{}", audit["phase"]);
}
```

同じ K と D の再提出では既存の状態と監査参照を返す。異なる D なら `KEY_CONFLICT`、入力形式の違反は `INVALID_ORDER`。PR 本文の証拠 ID または status の受領証ダイジェストは `client.evidence(principal, work_key, reference, suite)` でレポートと署名済み受領証に解決する。生ログや管理用の設定を PR に転載しない。

## 検証者と版の切り替え

[Verifier::new](../src/verifier.rs) には `repo, vault, config, keys, authority` を渡す。検証者は調停者とは別の SQLite 台帳を所有し、署名鍵と保管庫の書き込み権限を他の役割に渡さない。`ReviewAuthority` の `lookup(id)` で有効な署名済み承認と保護資料を `{approval,material}` として返し、`now()` で時刻を確認する。`sign(data)` は受領証の署名済みエンベロープを返す。検証者自身が候補を復元し、検査結果を確定した後に呼び出す。

同じ依頼・計画・試行番号に対して候補は1件に限る。試行の記録だけ残って原本が欠けた場合は停止する。受領証の照会は読み取り専用で、署名鍵は不要。[検証者の試験](../src/demo/validity.rs) で台帳の消失、署名済みの矛盾、試行の再利用、実行中の版変更を確認できる。

[構成の実測](../src/integrity.rs) は現在の実行ファイルと組み込んだ Cargo.lock、スキーマ、対象プロファイル、外部資産を使う。調停者と検証者は同じ実行バイナリ・OS・CPU 構成を使用し、別の権限で起動する。検証中に実行ファイルが置き換わる場合は `RESTART_REQUIRED` で停止する。旧版の台帳と未確定操作を保存し、既発分の照会を終えてから旧担当を停止する。構成の変更後は新世代で再認定し、新しい依頼として再承認する。旧版の署名や合格結果を新しい検証器へ引き継がない。

## 有効化と停止

1. **専用検証**　許可した試験 repo に限り `mode="qualification"` と `testRepository=true` を指定する。保守者の署名対象の report に `dedicatedRepo` と `testOnly=true` を含める。対象プロジェクトの資格を渡さない。ローカルの mode と鍵を本接続に流用しない。
2. **認定**　`factory.auth()` から [Authority](../src/authority.rs) を取得する。`auth.begin()` が払い出す世代と対象区分、期限、検査予定を `auth.certificate(&q)` に渡す。保守者は結果と証拠参照を report に付けて署名する。独立監視者は `type="monitor", scope, generation, configDigest, at, evidence` に署名する。`auth.grant(&grant, &heartbeat)` には両者が必要になる。[認定試験](../tests/governance.rs) で署名対象を確認できる。
3. **監視**　CI と独立した経路から `auth.report(&envelope)` を送る。予定実績の `run` には `id, generation, configDigest, trigger, verdict` を含め、台帳確定時刻と照合する。基盤や監視の異常時は新規操作を止める。管理者は `auth.stop("SUSPENDED", reason, &source)`、個別承認の失効には `auth.revoke(&order, reason)` を使う。監視復帰後も新世代で認定し直す。
4. **要求の審査**　[要求と採否の台帳](governance.md) に原則、目的、仮説、観測方法、人の判断を記録する。`auth.draft(&order, expires_at, &previous)` で基点、計画、実体、費用、権限、世代を確定し、保守者が署名した計画を `auth.approve(&envelope)` で登録する。初回の previous は JSON の null。旧 PR がある場合は未マージのまま閉じ、旧担当を止めて `factory.retire(old_id, stopped)` で照合する。
5. **並行評価と限定有効化**　人が事前に固定した正常・不良・制約違反と新規事例を `authority::shadow_review(&shadow)` に渡す。仮の自動モードの観測値は隔離したコピーを使う。この関数は送信権を作らない。見逃し、誤拒否、判定不明、権限逸脱、人との不一致があれば有効化を見送る。`mode="auto"` には A01〜A38 の実証、独立した証拠、比較、未開示例、要求判断の検査、対象版ごとの審査と保守者の署名を要する。
6. **利用後の確認**　マージ確認と同時に、担当者・期限・観測方法を登録する。`factory.follow_up(id, &observation)` で結果を記録する。新規処理がない期間にも独立監視者が `auth.gov().expansion(scope, change_class, &allow, now)` を実行する。未観測時の範囲拡大と見逃し時の失効は[利用結果の期限と自律範囲](governance.md#利用結果の期限と自律範囲)に従う。

## 障害対応

- `factory.ledger.trace(id)` で版、担当世代、操作、試行、費用を照合する。現担当の停止を実行基盤が確認してから `factory.resume(id, version, owner, stopped)` で引き継ぐ。`stopped(job)` は旧処理が活動できない場合に限り true を返す。モデル呼出しの費用は返却しない。凍結済みの候補と確定済みの証拠があれば再利用する。
- 独立した実行監視から `factory.supervise(id, &sample, stop_worker)` を呼ぶ。sample に `cpuSeconds` と `memoryMiB` を含める。資源上限や進捗の停止を検出したら依頼を止める。ログ出力だけでは進捗と認めない。送信権を消費した操作は照会を続ける。
- `UNKNOWN` は操作キーと時刻を保持する。受付処理は発行直後、5、30、120秒を基準に照会し、より長い待機指定を優先する。`factory.reconcile(id, sleep)` で残りの自動照会を処理できる。未確定なら管理者が `factory.observe(&job, true)` で再照会する。未達の推測で操作を再発行しない。
- `INCIDENT` では対象を止め、監査行から期待と実測、影響範囲、復旧担当を照合する。適用後は [利用結果の記録と再認定](governance.md) に従う。元のマージの記録は維持し、取り消しは別の承認済み PR で行う。

## 受入の証拠と限界

| 契約の範囲 | ローカルの根拠 | 導入先で必要な確認 |
|---|---|---|
| A01〜A07、A17〜A19 | [並行受付・送信・修正・証拠](../src/demo/tests.rs)、[実 Git・変異・隔離](../tests/candidate.rs)、[独立検証](../src/demo/validity.rs)、[G01〜G55](../spec/contract_cases.rs) | 実モデル、費用上限制御、隔離基盤、検証者の独立性、対象プロジェクトの検査と秘密保持 |
| A08〜A16 | [GitHub REST](../src/github_rest.rs)、[認定モードの試験](../src/github_rest/tests/qualification.rs)、[停止・再開](../src/demo/tests.rs)、[モデル再生](../test/tlc/trace.rs) | GitHub 側での適用時の保護、既存 CI の実効権限、管理者の運用、障害時の復旧 |
| A20〜A24 | [版・期限の再照合](../src/demo/validity.rs)、[管理 API](../tests/governance.rs) | 改変履歴、バックアップ復元、時計の連続性、認定者と監視者の独立性、実際の検査未起動 |
| A25〜A38 | [Q01〜Q13](../spec/qualification_cases.rs)、[採否と再認定](../tests/governance.rs)、[進捗監視と停止](../src/demo/tests.rs) | 業務上の正解、実サービスとの差、実負荷、未開示事例、利用後の結果、人による並行評価 |
| A39〜A54 | [選定・実行・観測のローカル試験](../src/autonomy/local)、[CI 待機](../src/github_rest/tests/qualification.rs)、[未確定の照会](../src/demo/tests.rs) | 実際のモデルと専用 repo での二巡、監視と署名主体の独立性、対象での並行評価と停止 |
| A55〜A66 | [事前診断と自動起動の受入](../spec/acceptance.md#提案の診断と個別承認後の起動) | ホスト認可、監視・巡回・配信遅延、障害復旧、実サービスへの接続と権限分離 |

試験 ID の照合は実行漏れを防ぐ検査の一つ。各テストは表に示すローカルの条件だけを扱う。台帳のトリガーはデータベース所有者による置換を防げない。ファイルの再読と更新時刻の照合だけでは監視経路の完全性を証明できない。これらを導入先で実証できない場合は自動マージを有効にしない。
