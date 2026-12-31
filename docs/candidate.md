# 実装候補を固定して検証する

[Candidate](../src/candidate.rs) は [R02〜R04、R13、R17](../spec/factory.md) に従い、既存の TypeScript ファイルの指定した関数を変更する。Oxc で構文木を読み、対象関数の戻り式の型と許可範囲を調べる。実行検査には Rust 実行ファイルに組み込んだ QuickJS を使う。`qualification` と `auto` では独立検証者が隔離環境で TypeScript の静的検査も実行する。

## 変更できる範囲

- 通常ファイルの UTF-8 テキストを各64 KiB まで扱う。変更できる式は各ファイル1か所、最長512文字。プロファイルに登録した数値引数、整数、真偽値、加減算、比較、論理演算を許可する。呼出し、代入、依存の追加、式の前後の変更を拒否する。
- 単一ファイルは `profile.file` にパスを指定し、真偽値を返す式を変更する。
- 複数ファイルは `profile.modules` のキーに `order.files` の完全なパスを使う。値は `method`、数値引数名の配列 `parameters`、`returnType`（`boolean` または `number`）、固定部分の `prefix` と `suffix`、既知正常なソース `reference` を持つ。先頭の関数宣言を登録された引数、戻り型と照合する。
- 複数ファイルのケース、業務例、変異には対象の `file` を指定する。各ファイルに回帰・実行・公開・非公開ケースと変異を要求し、独立した API として検査する。整数の入力・期待値・観測値には JavaScript の安全な整数だけを使う。
- 実行時は各ソースの関数宣言を TypeScript として解析し、数値引数と真偽値・数値の戻り型の注釈を構文木の位置から取り除く。生成したモジュールを新しい QuickJS 環境へ読み込み、指定したエクスポート関数を呼ぶ。モジュール間に依存のある変更、型や範囲を判断できない変更は停止する。

## ローカルで確認する

```sh
cargo test --locked --features typescript --lib candidate::
cargo test --locked --features typescript --lib r04_type_error_in_a_repair
cargo test --locked --features typescript --test candidate
cargo run --locked --features typescript -- demo
cargo run --locked --features typescript -- demo --multi
```

[単一ファイルの例](../examples/pager/single.json) のページ送り仕様では、ページ番号の一覧に次の番号があるときだけ次へ進める。整数 `1 ≤ page ≤ total ≤ 20` の210組のうち公開2組と非公開208組を検査する。模擬エージェントの最初の回答は公開例にだけ合わせており、非公開の最終ページ19組で失敗する。次の回答では全210組のうち190組が次へ進める。回帰検査には範囲外の (3, 2) を含め、実行検査では `next` API の返す遷移先を観測する。ブラウザの表示・操作は対象外。

[複数ファイルの例](../examples/pager/multi.json) は `src/pager.ts` と `src/remaining.ts` を扱う。残りページ数を整数で返す AC-3 を追加し、通常検査で221件、3種類の変異でも各221件を実行する。例の非公開ケースは教材としてリポジトリで閲覧できる。実運用ではプロファイルを実装者に開示しない。

## 計画から証拠まで

1. 承認前に `validate_plan` で各 AC の根拠、決定者、境界例、反例、検査一覧とプロファイルの対応を確認する。ファイル、メソッド名、引数が同じ入力を公開例と非公開例の両方に登録すると、別の AC やケース名でも `PRIVATE_OVERLAP` で停止する。同じ入力に異なる期待値がある場合は `CONTRADICTION` とする。
2. `preflight` は計画を再検査し、基点 B で既存の回帰検査と指定した失敗・実測値の再現を確認する。独立した既知正常例で境界例、反例、回帰・実行・公開・非公開ケースをすべて実行する。期待値に合わなければ `BASIS` で停止し、モデルの費用を予約しない。
3. `build` は B の対象ファイル、公開例、前候補、失敗した要件 ID などをモデルに渡す。回答には AC ごとの実装方針と検査方法、変更するファイルの全文、未解決点を求める。差分は毎回 B から再構成し、[専用の Git インデックス](../src/candidate_git.rs) で親が B だけのコミット H を1件作る。`refs/swdf/candidates/<D>/<a>` を新規作成し、再開時は `recover` で保存した H と依頼の対応を照合する。
4. `inspect` は保存した Git オブジェクトを再読し、親、ツリー全体のパス、モード、種別、変更内容を照合する。独立した検証者は対象の ref と親をローカルの一時 bare リポジトリへ取得し、候補を復元する。
5. `verify` は `preflight` をやり直し、H から復元したファイルを使う。検査側にはソース、メソッドと引数、実行上限を渡し、実測値は外側で期待値と比較する。通常検査に失敗した場合は再現性を確認し、一致した候補の失敗だけを修正対象にする。成功後に R13 の正常対照として既知正常例で改めて全ケースを実行する。変異ごとの隔離コピーでも他のファイルを含む全ケースを実行し、指定された検査・ケース・誤った実測値まで一致した変異だけを `KILLED` とする。受領証の署名は独立した検証者が担う。

## 静的検査の実行と証拠

全モードで候補の作成時と再読時に Oxc が許可式を検査する。`===` と `!==` の左右が異なる値の数値リテラル同士または真偽値リテラル同士なら、括弧の有無を問わず `SCOPE` で停止する。例えば `p < n || (1 === 2)` はページ送りの全入力で期待値を返すが、2回目の修正でこの式を出した場合も `HELD` となり、公開操作は0件となる。

`qualification` と `auto` は `profile.staticImage` を必須とする。[静的検査器](../src/candidate/static_check.rs) に H のツリーから復元した登録対象の全ソースを渡す。正常対照と各変異も個別の隔離環境で同じ検査を行う。実行対象は依存のない登録モジュール群に限定し、リポジトリの設定ファイル、パッケージのスクリプト、追加の依存は読み込まない。検査器はファイル名を連番の `module0.ts` などに置き換え、参照指示 `///` と診断抑制を含む `@ts-` を拒否する。

| 工程 | TypeScript 5.9.3 の実行条件 |
|---|---|
| 共通 | `--strict --target es2022 --module es2022 --lib es2022 --noResolve --typeRoots empty --pretty false`。空の型定義ディレクトリと検査対象ファイルを明示する |
| 型 | `--noEmit` |
| lint | `--noEmit --noUnusedLocals --noUnusedParameters --noImplicitReturns --noFallthroughCasesInSwitch --allowUnreachableCode false` |
| ビルド | `--noEmitOnError --outDir build`。全ソースについて空でない JavaScript が生成されることを確認する |

検査器が見つからない、版が違う、いずれかの工程で終了値が0以外、診断出力がある、成果物が欠ける場合は検査を通さない。検証者は `static`、`control`、各変異の証拠に `toolchain` としてイメージ、コンパイラの版、全引数、終了値、各入力と生成物のダイジェストを記録する。[受領時](../src/evidence.rs) に対象のソース、固定した検査条件、各工程の成功、全ファイルの出力記録を再照合する。候補の H と T は `static` に記録し、全証拠を同じ E に結び付ける。

`local` で `staticImage` を指定しない場合は、登録された署名と変更式の型、構文木、QuickJS での全ケース実行を使って検査を模擬する。この結果は実環境の静的検査証拠として受理しない。単体配布のデモに Node.js や TypeScript は不要。

## 隔離と接続の条件

`Candidate::fixture` は信頼済みのローカル例専用で、固定回答と同一プロセス内の QuickJS を使う。実運用では `Candidate::new` が[実行アダプタ](../src/runner.rs) を通じて次の3種類の使い捨てコンテナを起動する。

| 実行対象 | イメージの要件 | 通信 |
|---|---|---|
| 候補と対照 | PATH 上に Linux 用 `swdf` と必要な共有ライブラリを用意する。`swdf execute` が標準入力の JSON から `source`、`calls`、`limits` を読み、観測した値の配列を標準出力へ書く | ネットワークなし |
| 静的検査 | 検証者と同じビルドの `swdf` と同じディレクトリに `node` と TypeScript 5.9.3 の `bin/tsc` へのリンク `tsc` を置き、必要なライブラリを同梱する。`swdf static-check` はパスをキー、ソースを値とする JSON オブジェクトを標準入力から受け取る。検査器は環境変数を全て消去し、絶対パスで `node` と `tsc` を指定する | ネットワークなし |
| Codex | PATH 上に Linux ネイティブの `codex` を置く。`codex exec` を読取り専用・一時セッションで起動し、`/home/codex` を一時ホームとする | モデル用プロキシ `swdf-model` だけが参加する Docker 内部ネットワーク |

イメージをあらかじめ用意し、`runtime.runnerImage`、`profile.staticImage`、`runtime.agentImage` に `名前@sha256:ダイジェスト` を指定する。自動 pull は無効。UID と GID は65534、ルートは読取り専用、作業場所は一時ファイルシステムで、候補と静的検査の `/tmp` は `noexec` とする。ホストのディレクトリ、ソケット、検証者の署名鍵を渡さない。コンテナはホストのカーネルを共有する。導入先では専用 VM 等の実行基盤で隔離を実証する。

`profile.limits` に1実行の無進捗時間上限 `idle`（秒）、CPU 上限 `cpuSeconds`（秒）、メモリ上限 `memoryMiB` を固定する。Codex 用に `profile.agentLimits` を指定できる。`runtime.network` は64桁のネットワーク ID、`runtime.model` は許可モデル、`runtime.cap` は1回の最大費用、`runtime.budget` は総費用とする。

Codex の接続先を `http://swdf-model:8080/v1` に固定し、プロバイダーの自動再接続を無効にする。`SWDF_RESERVATION` には `swdf-<reservation>-<cap>` を渡す。プロキシは別経路で受け付けた予約、依頼元、モデル、期限、上限と照合し、予約の使い回しや予算超過を防ぐ。予約 ID だけで利用を許可しない。実サービスの認証、課金、応答品質は導入先で調べる。接続試験の実行条件と方法は[運用手順](operation.md)を参照する。

## 隔離と Codex CLI の接続試験

[専用スクリプト](../test/docker.sh)は [Docker の試験](../src/demo/docker.rs) だけを `--ignored --exact` で起動する。`cargo test --features typescript` と `./verify.sh` ではこの試験は `ignored` になる。テストバイナリを一時ディレクトリにコピーして実行するため、並行ビルドで検証中の実行ファイルが置き換わらない。

ホスト側には Cargo、Git、Docker、Python 3 と、オフラインでビルドできる Cargo 依存が必要。Docker に次の3つのイメージを用意する。検査用の `swdf` は `cargo build --locked --features typescript` で Linux 向けにビルドする。試験用の `swdf-model` というコンテナ名が使用中なら試験は開始しない。

- 検査用に同じソースから Linux 用にビルドした `swdf` を置く。
- エージェント用に Linux ネイティブの Codex CLI を置く。
- [固定プロキシ](../test/docker/proxy.py)用にはローカルの `python:3.11-slim` を使う。`SWDF_PROXY_IMAGE` で別の Python 3 イメージも指定できる。

Linux arm64 では静的リンクした `swdf` と Codex CLI 0.180.0 をそれぞれ `FROM scratch` のイメージへコピーして確認した。前者には `COPY swdf /usr/local/bin/swdf`、後者には `COPY codex /usr/local/bin/codex` を使う。試験専用イメージを使い、各イメージの `docker image inspect` にある `RepoDigests` から完全な参照名を設定して、リポジトリのルートで実行する。

```sh
export SWDF_RUNNER_IMAGE="$(docker image inspect --format '{{index .RepoDigests 0}}' swdf-runner)"
export SWDF_AGENT_IMAGE="$(docker image inspect --format '{{index .RepoDigests 0}}' swdf-agent)"
./test/docker.sh
```

試験は実行中の検査コンテナの UID、ネットワーク、読取り専用ルート、`noexec`、CPU・メモリ・プロセス数の上限と、ホストの識別値を継承していないことを確認する。停止しない関数を使って CPU と経過時間の上限も検査する。専用の内部ネットワーク上で固定プロキシがモデル名・予約・公開例と非公開例の混入を検査し、実際の Codex CLI に1件だけ回答を返す。2ファイルの通常検査221件、正常対照、3変異の検出、模擬マージの親とツリーまでを照合する。試験用プロキシとネットワークは終了時に削除する。実モデルへの接続、課金、実 GitHub への書込みは行わない。
