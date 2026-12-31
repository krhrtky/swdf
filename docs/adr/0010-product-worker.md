# ADR 0010　Rust の保守と TypeScript の開発委任でワーカーを共有する

**決定**　[プロファイル](../../README.md#ワーカーのプロファイルを選ぶ)で対象を指定する。課題の選定から反映後の効果判定までを共通化し、変更の許可、検査、外部への送信は対象ごとの実行環境が担う。SWDF 自身も [Rust の一例](../../examples/rust/swdf.json)として扱う。

## 背景と選択肢

[Rust の保守](0007-self-maintenance.md)と[事前委任](0005-delegated-autonomy.md)はどちらも一件を選び、検証した候補をマージして効果を測る。入口だけを統一すると、未確定操作の扱いや観測の判定が実装ごとにずれる。送信権まで統一すると、保守 PR 一件の許可で保護された対象の変更や工場の自己承認が可能になる。このため、処理の順序と判定を共有し、権限を分ける。

## 共有する処理

1. [選定](../../src/autonomy/product.rs)では `PROPOSE` の候補を優先度の昇順、影響件数の降順、初回観測時刻の昇順、識別子の昇順で並べる。選定の根拠をダイジェストで参照し、別の候補への取り違えを防ぐ。
2. [台帳](../../src/ledger.rs)の最新状態を読み、共通の `drive` が [`workflow.step`](../../src/workflow.rs) に従って `BUILD`、`VERIFY`、`PUBLISH`、`OBSERVE` を呼び分ける。`OBSERVE` は発行済み操作の結果照会である。結果が未確定なら同じ操作を再送しない。
3. `MERGED` の後、対象の参照と観測期限、観測値を照合して効果を判定する。マージの確認だけでは `OBSERVED` に進めない。

## 対象ごとの条件

| 対象 | 起動と許可 | 検証と次の処理 |
|---|---|---|
| Rust | `kind` は `rust`。既存設定では省略可。`--apply BASE` で基点を固定し、通常の保守 PR 一件を許可 | 候補の再計測、Clippy、テスト、push と PR の CI、仮マージと反映版の照合を経て再計測。`next` は次候補または `null`。次の PR は作らない |
| TypeScript の試験 | [`mode=local`](../../examples/typescript/local.json) で従来の `--local` と同じ A39 を3巡 | GitHub とモデルは模擬。Git と SQLite を使って二件の修正と残件なしを確認 |
| TypeScript の委任 | [`mode=delegated`](../autonomy.md#実運用のプロファイル) で保護されたホストの `Worker::tick_profile` が署名済み委任を照合 | 独立した署名・検証・観測、費用予約、取消し、CI 待機、復旧を維持。`next` は再開時刻 |

Rust では表記だけを変える診断を選定から除く。既定値の参照を省く回数は指定した入力で実測する。静的診断の減少から処理時間の短縮は推定しない。適用の記録は `target/swdf-worker/<base>.jsonl` と同じディレクトリの `ledger.sqlite` に残す。

TypeScript への `--apply` は拒否する。CLI 単体での実運用は `HOST_REQUIRED` で停止する。Rust は TypeScript の認定・署名・送信権を使用しない。既存のホスト API、CLI 固定例の `--self`、[個別計画](0009-candidate-type-plan.md)の `--plan` は維持する。
