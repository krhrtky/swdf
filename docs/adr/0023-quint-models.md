# ADR 0023　形式モデルの正本を Quint に統一する

**状態**　採用。[ADR 0004](0004-quint.md) の方針を全モデルに適用し、[ADR 0012](0012-factory-boundaries.md) のうち結合モデルを直接 TLA+ で記述する決定を置き換える。

## 背景と選択肢

Factory は Quint、受付と公開の結合・Issue の待機と確定境界は TLA+ で記述していた。たとえば承認の失効を変更すると、担当者は二つの言語で遷移を変更し、型検査の対象と履歴再生の入力を別々に確認する必要があった。

| 選択肢 | 判断 |
|---|---|
| Quint で記述し TLC で検査する | 採用。状態変数と操作の引数を型検査できる。受付の操作と性質を公開モデルから再利用でき、既存のシナリオと全探索を維持できる。変換には Apalache とローカル通信が必要 |
| TLA+ を直接記述する | 変換が不要になる。Quint の型検査と操作順を固定した試験を代替する仕組みが必要 |
| 言語をモデルごとに選ぶ | 既存の検査をそのまま使える。型検査の範囲と、正本を編集する手順がモデルごとに異なる |

## 記述と検査の規約

- 全探索するモデルでは、`<名前>.qnt` に状態と操作を、`MC<名前>.qnt` に独立に要求する性質と成立例を置く。`MC<名前>.cfg` は定数・検査項目を選び、標準の入口を `INIT init` と `NEXT step` にする。[Dispatch](../../domain/models/Dispatch.model/Dispatch.qnt) と [MCDispatch](../../domain/models/Dispatch.model/MCDispatch.qnt) が一例である。
- [MCRelease](../../domain/models/Dispatch.model/MCRelease.qnt) は受付単体と同じ性質を検査する。応答喪失の比較は通常の遷移を `Follow` で絞る。[履歴再生](../../domain/models/Dispatch.model/Replay.qnt) は `ReplayNext` で次の状態と記録の一致を要求する。どちらも試験専用の成功経路を加えない。
- 操作順を指定する試験、有限集合の列挙、サンプリングも Quint で記述する。全探索した範囲は [TLC の設定](../../README.md#tlc-による全探索) ごとに示す。
- [変換](../../tools/compile.sh) は一時ディレクトリで行う。生成した TLA+ は編集せず、リポジトリに保存しない。変異は遷移を定義した Quint の一時コピーだけに入れ、再変換する。

## 規約の検査

[準拠検査の実行手順](../../README.md#adr-0023-の準拠検査) を使う。通常の Rust 試験ではファイル構成、標準の入口、設定で有効な検査項目を確認する。Quint・TLC を使う試験では定義の配置、モデル間の参照、全探索の件数を照合する。

- [検査対象と期待値](../../tests/adr_0023/main.rs) の `CASES` は設定ファイルと独立に持つ。モデルや検査項目を追加・変更する場合は、根拠となる仕様と一緒に期待値を更新する。`MCRelease` は `MCDispatch` の項目を、[MCApplication](0024-application-contract.md) は両方の項目を継承するため、追加の性質だけを記載する。`FactorySpots.cfg` は `MCFactory.qnt` を使う追加設定である。
- [Quint の構文検査](../../tests/adr_0023/quint.rs) では `Follow` と `ReplayNext` に `step` との論理積を求める。再生では `next(Visible)` と `Trace.nth(next(i) - 1)` の一致を検査する。同値な別の書き方を採用する場合も、通常の遷移を迂回できないことを確認して検証器と試験を更新する。

## 検証の範囲

[受付と公開](../../domain/models/Dispatch.model/Dispatch.md#結合検査の再現) と [Issue の待機と確定](../../domain/autonomy/autonomy.md#issue-状態とトランザクションの検査) では、移行前後の標準設定で初期状態・到達状態・遷移を照合した。成立例や欠陥を入れた検査では、指定した性質に対する反例を要求する。照合結果は記載した有限の設定に限る。SQLite、外部サービス、実装の全実行履歴への適合性は別に検査する。
