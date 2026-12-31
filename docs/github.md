# GitHub への送信と結果の照合

> コミット `dcd3093` 時点の旧実装の記録。本文のソースパスと実行手順は当時の構成に対応する。新しい工場の実装範囲は[再構築の設計](design.md)に従う。

[実装契約 R06〜R10](../spec/factory.md#4-github-と外部操作) の接続部は Rust の Github トレイトと共通処理（`src/github.rs`）で判定する。Rust の送信判定（`src/workflow.rs`）を Factory（`src/factory.rs`）が SQLite の書き込みトランザクション内で呼び出し、送信権と監査を記録する。依頼者や候補プロセスにはアダプタも台帳も渡さない。

## SWDF 自身の PR での照合

GitHub Actions の `pull_request` では、イベントに記録された基点 B、候補 H、仮マージ M を統合検査（`verify.sh`）に渡す。M だけを深さ1で取得すると H がなく、深さ2では Git が H を履歴の端として扱う。ワークフロー（`.github/workflows/verify-spec.yml`）は深さ3で取得し、検査の一時コピーでビルドした実行ファイルから元の Git 履歴を読む。

手元で開いている PR を照合するには、リポジトリのルートで次を実行する。`gh` と `git fetch` が GitHub と通信する。`inspect-merge` は作業ファイルや ref を更新せず、ローカルの Git オブジェクトを読む。

```sh
PR=1  # 開いている PR の番号に置き換える
read -r BASE HEAD_SHA MERGE <<EOF
$(gh api "repos/{owner}/{repo}/pulls/$PR" --jq '[.base.sha, .head.sha, .merge_commit_sha] | @tsv')
EOF
git fetch --no-tags origin "refs/pull/$PR/merge" &&
  test "$(git rev-parse FETCH_HEAD)" = "$MERGE" &&
  ./target/debug/swdf inspect-merge "$BASE" "$HEAD_SHA" "$MERGE"
```

| 結果 | 意味 |
|---|---|
| `base`, `head`, `merge`, `tree` の JSON | H の親が B のみ、M の親が順に B と H、M と H のツリーが一致 |
| `PARENT` | M の親は B と H だが、H が B の直後の1コミットという条件を満たさない。CLI は失敗し、PR の CI はツリー照合の対象外と通知して通常の検査を続ける |
| `TEST_MERGE` | M の親の組み合わせ、順序、ツリーのいずれかが不一致。CI も失敗する |
| `SHA` または `GIT` | SHA の形式が不正、または必要なコミットを読み取れない。仮マージ生成中や PR 更新時は、最新の3件の SHA を取得し直す |

マージ後は M に実際のマージコミットを指定して同じ構造を照合できる。承認、許可ファイル、GitHub の保護設定、マージ主体、対象ブランチへの反映はこのコマンドでは検証しない。

## ローカルで確認する範囲

```sh
cargo test --locked -p swdf --lib github
```

Local（`src/github_local.rs`）は隔離した試験用 Git リポジトリの ref を更新する。作業ツリーのファイルは変更しない。PR と status は SQLite に記録する。通常は利用者の作業場所とは別の一時ディレクトリを使う。Rest のテスト（`src/github_rest.rs`）は reqwest が組み立てた HTTP リクエストを送信直前に取得し、送信先、引数、役割、転送する Git オブジェクトと模擬応答に対する照合結果を検査する。実際の GitHub には接続しない。

未マージの PR では、一覧と詳細の両方で現在の base と head を取得する。模擬マージでは、対象ブランチと PR・主体ごとの確認用 ref `refs/swdf/local-merges/<digest>` を同じ `git update-ref --stdin` で更新する。Git 更新後に SQLite が停止しても、再開後に確認用 ref から M を再取得し、親、tree、対象の履歴を照合できる。確認用 ref はローカル試験だけで使う。中断と復旧の試験（`src/github_local.rs`）では応答喪失後の head 変更と、PR の更新記録を失った模擬マージを検査する。

| 操作 | 送信時の確認 | 適用済みと判定するための再照会 |
|---|---|---|
| `createRef` | B・親・T、既存 PR・専用 ref の有無。保存した H と一致するオブジェクトだけを転送 | 専用 ref が同じ repo の H |
| `createPR` | 専用 ref は H、同じ K または元ブランチに対応する PR は閉じたものも含めて0件 | 作成主体・元と先の repo・元ブランチと H・対象・K・D・証拠参照が一致する PR が1件 |
| `publishStatus` | 仮マージの親が順に B、H で tree が T。仮マージに検査があればその SHA、なければ H を固定。自身の status が未発行で、それ以外の必須検査は同じ SHA で全て成功 | 同じ SHA の `swdf/verified-v1` が1件で、検証 App と証拠参照が一致し明示的に成功 |
| `merge` | PR・保護条件・レビュー・必須検査を再取得。検査対象 SHA の切替、同名重複、未確認の実行記録を拒否 | マージ済み PR、マージ主体、応答の SHA、M の親と tree、現在の履歴に M を含むこと |

確定した拒否は再照会後に停止する。照会不能、404、結果が見つからない場合は未確定を保つ。操作を再送する経路は設けない。成功応答と実際の tree が矛盾する場合などはインシデントとして扱う。

## 送信権を消費する前の CI 待機

委任案件は PR 詳細で仮マージ計算中を確認した場合、または信頼できる必須検査が進行中の場合に限り、`PUBLISHING` または `PUBLISHED` のまま待機する。計算中には `mergeable: null`、`mergeable_state: "unknown"` と `merge_commit_sha` フィールドを要求する。必須検査では発行元と対象を照合した上で、commit status の `pending`、または結論が明示的に null の `queued`、`in_progress`、`pending`、`waiting`、`requested` の check run を進行中とする。個別承認案件はこの待機を使わない。

`CI_WAIT` の監査記録と案件の `ciWait` に対象操作、理由、対象 SHA（未確定の間は null）、仮マージ SHA、必須検査の構成ダイジェスト、次回照会時刻、案件の期限を保存する。次回照会は5秒後と案件期限の早い方とし、期限に達したら停止する。再開時は保護規則と検査結果を再取得し、対象の切替、必須検査の欠落・失敗・重複、証拠不明では停止する。待機中は送信権を消費しない。A49 の HTTP 模擬試験（`src/github_rest/tests/qualification.rs`）は計算中から検査中への移行、担当交代、期限、取消し、対象の切替と成功時の各1回の送信を検査する。

## 認証待ちに停止したときの扱い

保護規則の証明は送信権を消費する時点でも有効でなければならない。信頼時計と HTTP 接続側の時計のいずれかが `expiresAt` に達したら、操作を発行せず `HELD` にする。発行後は、各 POST・PUT の認証情報を取得してから、承認、認定、候補、検証者の受領証、保護規則の期限を再照合する。Git の blob・tree・commit の転送も対象に含める。

発行後の失効では未送信の要求を放棄する。送信権は消費済みのため、結果を照会できなければ `UNKNOWN` のまま維持する。送信済みの要求は適用され得るので、GitHub 側の保護と結果の再照会も必要になる。認定モードの送信試験（`src/github_rest.rs`）で期限切れの証明、Git オブジェクトの転送3回と ref・PR・status・merge の計7回について認証中の取消し、同じ送信権の再利用禁止を検査する。A26 の試験では、ローカルでの head 競合と HTTP の模擬拒否で異なる理由を記録し、409 と 405 を区別できることを確かめる。

## 実リポジトリに必要な設定

Rest::new(dir, config, broker)（`src/github_rest.rs`）には `dir`、数値の `repo`、対象ブランチ `target`、`owner/repository` 形式の `name`、検証 App ID `app`、GitHub 上の作成者・マージ主体・検証者の個別の actor ID `publisher`、`merger`、`statusActor`、信頼する仲介サービスへの接続 `broker` が必要になる。App ID と actor ID の対応を導入先で検証する。リポジトリ名や App を変更するときは実行を停止し、既発操作の結果を確認してから再認定する。

認定する `config.github` に `name, publisher, merger, statusActor` を固定する。仲介サービスは Rust の `Broker` トレイトを実装し、`Box<dyn Broker>` で渡す。認証・権限分離・有効期間を外部で強制し、導入先の認定記録、操作台帳、失効履歴に照らして判断する。ハッシュは digest（`src/lib.rs`）で計算し、時刻は Unix 秒を使う。

- `authorize(scope)` は `repo, name, app, actor, role, method, path, bodyDigest, operationDigest` を照合し、`token, expiresAt, scopeDigest` を返す。書込では直前に消費された操作のダイジェストと一致し、当該操作に必要な引数・Git オブジェクトだけを許すこと。読取りには `reader`、オブジェクト転送・ref・PR には `publisher`、status には `verifier`、同期マージには `merger` の短命な資格を使う。発行後の送信はリダイレクトを追わず1回に限る。
- `attest(facts)` は取得した保護規則、適用される ruleset、操作要求、App と actor の対応を検証する。`factsDigest, expiresAt` と、認定範囲、役割分離、迂回禁止、設定と対象の固定、マージ主体の限定、検査再実行の禁止、既存 CI の隔離、公開内容の確認を返す。フラグは順に `authorized, rolesSeparated, noBypass, fixedProtection, fixedTarget, exclusiveMerger, fixedChecks, isolatedCI, publicSummary`。マージにはさらに `reviews, conversations, extraRules` が必要になる。権限や再実行の制限を強制できなければ許可しない。
- 既存の必須 CI がある場合、`verify_run(repo, sha, run)` は対象・発行 App・実行証拠を照合したときだけ true を返す。追加の commit status に対する `verify_status(repo, sha, status)` は独立した証拠で確認した発行 App ID を `Some(id)` で返す。両関数の既定値はそれぞれ `false` と `None` で、追加の必須検査を通過させない。重複や実行証拠の欠落は停止する。仮マージや保護規則を読み取れない場合も停止する。

実際の仲介サービス、専用の検証 repo、GitHub App、認定値は導入先が管理する。これらが未設定なら実運用は許可しない。[受入試験](../spec/acceptance.md#4-構築後の受入試験) のうち A08、A11〜A12 のサービス側の強制や A26 の実サービスと模擬環境の差異は専用 repo で検証する。

API の対応箇所は GitHub の [ブランチ保護](https://docs.github.com/en/rest/branches/branch-protection#get-branch-protection)、[有効な ruleset](https://docs.github.com/en/rest/repos/rules#get-rules-for-a-branch)、[Git コミット](https://docs.github.com/en/rest/git/commits#create-a-commit)、[commit status](https://docs.github.com/en/rest/commits/statuses)、[check run](https://docs.github.com/en/rest/checks/runs#list-check-runs-for-a-git-reference)、[同期マージ](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request) を参照。
