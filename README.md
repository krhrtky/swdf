# SWDF — Software Factory の設計と仕様

SWDF は、署名で承認した要求を一件ずつ Codex に渡し、独立検証に合格した候補を GitHub の保護ブランチに統合する仕組みを目指す。**マージできたか**と**利用者の課題が解決したか**を別々に判定する。

**設計確認待ち。** このリポジトリには設計文書、形式仕様、スキーマ、判定例を収めている。設計確認後に Rust で実装する。実モデルの起動や GitHub への書き込みには別途許可が必要になる。

## 設計を確認する

まず [全体設計](docs/design.md) で実装範囲と未決事項を確認する。[ページ送りの例](docs/software-factory.md#ページ送りの不具合を一巡させる) では、「最終ページでも『次へ』が押せる」という報告から、候補の修正、模擬マージ、修正版の利用結果までを追える。

| 確認したいこと | 読む箇所 |
|---|---|
| どの工程を SWDF に任せるか | [参照仕様と SWDF の対応](docs/software-factory.md#swdf-との対応) ・ [振る舞いの例 F01〜F48](docs/software-factory.md#gherkin-仕様) |
| 何を根拠に進め、どこで止めるか | [実装契約 R01〜R36](spec/factory.md) ・ [診断と起動 R37〜R40](spec/readiness.md) |
| 誰が承認し、Codex に何を渡すか | [署名と起動経路](spec/approval.md) ・ [Codex の入力と回答](spec/codex-execution.md) |
| 正常な候補と不良を区別できるか | [候補の検査例](spec/verification-cases.md#正常例と不良例を区別できるか) ・ [判定データの読み方](spec/acceptance.md#2-一件の具体例) |
| 応答を失っても二重に送信しないか | [再開時の判定](docs/design.md#再開時に照合する例) ・ [中断なしの対照との比較](docs/design.md#中断なしの対照と比較する) |
| 何をどの順で実装し、どう確かめるか | [実装順](docs/design.md#6-設計確認後の実装順と受入条件) ・ [受入基準](spec/acceptance.md) |
| この設計を選んだ理由 | [ADR 0012](docs/adr/0012-factory-boundaries.md) ・ [調査資料と採否](docs/research.md) |

## 形式仕様を検査する

工場の実装がなくても、次の検査はローカルで実行できる。実モデルの起動や GitHub への書き込みは発生しない。

### Quint の型検査とシナリオ

Quint 0.35.1 を用意し、リポジトリのルートで実行する。[5モデル](spec/Factory.model) の型検査が成功し、[10シナリオ](spec/Factory.model/Scenarios.qnt) が全て通れば合格。

```sh
(
  set -eu
  for model in MCFactory MCCertification MCReadiness MCAdmission MCAutonomy; do
    quint typecheck "spec/Factory.model/$model.qnt"
  done
  quint test spec/Factory.model/Scenarios.qnt --backend=typescript --seed=42
)
```

### TLA+ の結合検査と復旧の比較

Java 21 と TLA+ tools 1.7.4 を用意する。[受付と公開の結合検査](spec/Dispatch.model/Dispatch.md#結合検査の再現) では性質違反がないことを確認する。[応答を失った4経路と対照の比較](spec/Dispatch.model/Dispatch.md#応答を失った経路と対照の比較) では、各経路が期待した結果に到達することを反例で確認する。

有限モデルで確認できる範囲には限りがある。永続化や外部サービスの挙動は、[構築後の受入試験](spec/acceptance.md#4-構築後の受入試験) で確かめる。
