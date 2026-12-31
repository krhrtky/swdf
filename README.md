# SWDF — Software Factory の設計と仕様

SWDF は、署名で承認した一件の要求を Codex に渡し、独立した検証に合格した候補を GitHub の保護ブランチに統合する工場を目指す。マージの成否と、利用者の課題が解決したかを別々に判定する。

**現在は設計確認の段階。** このツリーには文書、形式仕様、スキーマ、判定例を収めている。工場の実装と CI は含まない。設計確認後に Rust で構築する。実モデルの起動や GitHub への書き込みには別途許可が必要になる。

## 設計を確認する

[全体設計](docs/design.md) から読み始める。人が決める範囲、実装の依存順、各段階の受入条件を示している。[ADR 0012](docs/adr/0012-factory-boundaries.md) に設計判断と制約、[調査資料](docs/research.md) に書籍、Lauren Tan 氏の実践、Noodle などの出典と採否をまとめた。

| 確認したいこと | 参照先 |
|---|---|
| 工場が何をどこまで行うか | [工程と権限](docs/software-factory.md)、[振る舞いの例 F01〜F48](spec/features) |
| 判定と停止の根拠 | [共通契約 R01〜R36](spec/factory.md)、[事前診断と起動 R37〜R40](spec/readiness.md) |
| 依頼・署名・起動の境界 | [承認と署名例](spec/approval.md)、[Codex への入力と回答](spec/codex-execution.md) |
| 不良を見逃さず、正常な候補を通せるか | [受入基準](spec/acceptance.md)、[判定データ](spec/decision-examples.json)、[ページ送りの正常例・反例](spec/verification-cases.md) |
| 再起動や応答喪失で二重に実行しないか | [復旧時の比較](docs/design.md#中断なしの対照と比較する)、[形式検査の再現手順](spec/Dispatch.model/Dispatch.md) |

## 形式仕様を検査する

[Quint モデル](spec/Factory.model) は認定、受付、委任などを扱う。Quint 0.35.1 で、リポジトリのルートから次を実行する。型検査5件が成功し、[シナリオ](spec/Factory.model/Scenarios.qnt) 10件が全て通ることを確認する。

```sh
(
  set -eu
  for model in MCFactory MCCertification MCReadiness MCAdmission MCAutonomy; do
    quint typecheck "spec/Factory.model/$model.qnt"
  done
  quint test spec/Factory.model/Scenarios.qnt --backend=typescript --seed=42
)
```

[TLA+ の結合検査](spec/Dispatch.model/Dispatch.md#結合検査の再現) では Java 21 と TLA+ tools 1.7.4 を使う。[応答を失った4経路と対照の比較](spec/Dispatch.model/Dispatch.md#応答を失った経路と対照の比較) は別に実行する。有限モデルの検査だけでは、永続化や外部サービスの動作は保証できない。

## 旧実装の参照

[旧 CLI と検証手順](docs/legacy-runtime.md) は履歴資料である。削除前の実装や設定例は `git show dcd3093:src/lib.rs` や `git show dcd3093:examples/pager/single.json` で確認できる。旧実装の挙動を新しい要件の根拠にはしない。
