# 何を自律化すべきか

[ソフトウェアファクトリの振る舞い](software-factory.md) に、各資料が扱う範囲の違い、工程ごとの判断と証拠、SWDF の契約との対応をまとめた。ここでは SWDF の設計に採用した理由と留保を記す。

調査基準日 2026-12-30。ここでの Software Factory は、検証可能な目的から変更を生成し、独立した観測で改善を確認し、許された範囲で反映し、失敗を次の検査に戻す仕組みを指す。この定義は本プロジェクトの作業定義である。

**個別承認の設計時の結論**　最初に必要なのは、正しい変更を通し、不良例や評価不能な変更を止め、その判断を後から再現できる一連の工程である。外部イベントからの一斉起動はその後に置く。自律的に任せる操作の上限は、明示的に承認した小さな変更の GitHub PR マージとする。目的の決定、検証基準の変更、運用権限の拡大は人が担う。[第8節](#8-観測から次の仕事を選ぶ) で事前委任による拡張を扱う。

## 読み方と資料の強さ

実際に作った組織の一次報告、講演者本人の発表、版を固定できる公開仕様・実装、サービス提供者の仕様を優先した。本人の経験談と公開リポジトリの挙動は区別した。導入先の障害率や費用を予測できる比較試験としては扱わない。書籍の参照箇所は EPUB の章・節と位置で示す。以下の「採用」は本設計の判断であり、出典の推奨をそのまま要件化したものではない。

## 1. 同じ名称で自律範囲はどう違うか

| 一次資料 | 読み取れる事実 | 採用と留保 |
|---|---|---|
| S1　StrongDM、Justin McCarthy、[Software Factories And The Agentic Moment](https://factory.strongdm.ai/)「From Tests to Scenarios and Satisfaction」「Validating Scenarios in the Digital Twin Universe」 | 人のコードレビューを外し、狭いテストへの過適合に対して外部シナリオを導入。外部依存の振る舞いを模した環境で例外も試す。確率的な結果を満足度で見る | R04 で独立したケースと実動観測を必須化。重大な違反を平均値で相殺しない。全依存の複製は保守費が大きいため、最初は GitHub の障害注入用ダブルと専用検証 repo に絞る |
| S2　[StrongDM Attractor](https://github.com/strongdm/attractor) の仕様 [§3.4](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L461-L478)、[§5.3](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L1096-L1119)、[付録 C](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L2078) | 非対話エージェントの自然言語仕様。工程ごとの保存を規定。ゲート判定の擬似コードは訪問済みの結果を検査し部分成功も許す。既定で無効の `auto_status` は欠落時に成功を補える | 再開点を保存する。R04 では訪問していない必須工程の欠落も検知するため、承認済み一覧と実績を突き合わせる。リポジトリの存在は動作保証にはならない |
| S3　Cloudflare、[Astro の不具合対応事例](https://blog.cloudflare.com/astro-issue-triage/) と [triagebot-action の検査分岐](https://github.com/withastro/triagebot-action/blob/51d30da13c0bd571a3822fc56882de40fead0086/src/handlers/triage.ts#L148-L211) | 再現、診断、修正、プレビューを経て報告者が確認できる。コードはスキップ・再現不可で処理を打ち切る。記事本文は未処理の Issue が約30件まで減った段階を報告 | R03 で修正前の再現を要求。仕様判断が曖昧な場合にも止める。記事タイトルにあるゼロ件を達成実績や品質指標にしない |
| S4　Microsoft、[When coding agents agree](https://commandline.microsoft.com/software-factory-experiment-learning-loop-vs-conversation-loop/)「Experiment 1」「Experiment 2」 | 無益になるよう用意したレビュー指摘にも応じるケースがあった。指摘への反応と指摘自体の質を分けて調べた小規模な実験 | R05、R12 ではレビュー対応数やエージェント同士の合意を品質の証拠から外す。既知正常例への誤検出も測る。報告された割合はこの工場に外挿しない |

## 2. Lauren Tan 氏の実践

本人の [AI Engineer 講演 All Code Is Slop (Except Mine)](https://ai.engineer/talks/O_zcc6Xl12g-all-code-is-slop-except-mine) のスライドと発表記録を基点とした。時刻は主催者ページの目安。公開の pstack は具体的な工程を確認する補助資料であり、講演に登場する社内環境の全ソースは確認していない。

| 根拠 | 工場への適用 |
|---|---|
| L1　[02:07〜02:43 の優先順位](https://www.youtube.com/watch?v=O_zcc6Xl12g&t=127s) はコードベース、静的解析、形式・実行時検証、文章、人による確認を区別する | 何度も指示するルールは、禁止状態を作りにくい型や API、依存方向の検査、テストに移す。文章は理由と適用範囲に使う。R02、R12 |
| L2　[09:38〜10:56 の検証](https://www.youtube.com/watch?v=O_zcc6Xl12g&t=578s) と pstack [検証手順](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/docs/guide/06-verify-and-ship.md#L9-L61)、[形式検証](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/docs/guide/06-verify-and-ship.md#L78-L105) | 受入条件から起動手順・操作・観測・証拠へ辿れるようにする。壊した変種で検査の感度を確かめる。検証不能は明示的に保留する。R04、R05 |
| L3　[15:31〜16:06 の内外のループ](https://www.youtube.com/watch?v=O_zcc6Xl12g&t=931s) | 実装、検証、修正が成立してから、チケット・監視等による自動起動を加える。初期入力は承認済みの依頼一件。後から起動経路を増やしても合否条件を共有する |
| L4　pstack [Benny](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/automations/benny/FOR_AGENTS.md#L7-L36) は重複・既存担当者を確認し Draft PR まで。[Autopilot Full](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/skills/poteto-mode/playbooks/autopilot-full.md#L3-L17) は権限と別担当の検証を前提にマージも扱う | どこまで任せるかは作業単位で明示する。今回は条件付き自動マージが要求されている。実装担当にマージ資格を与えず工場が実行する。R06〜R10 |

## 3. 書籍から引いた制約

広木大地『ソフトウェアダークファクトリー ──AIエージェント時代の設計・実装・運用ハーネス』技術評論社、ISBN 978-4-297-16074-6、電子版初版第2刷、2026-12-25 更新。位置は EPUB 内 `item/xhtml/p-NNN.xhtml` の NNN。紙のページ番号とは異なる。

| 節と位置 | 確認した内容 | 本プロジェクトでの判断 |
|---|---|---|
| B1　§1.2・1.4（006, 008）、§3.6・4.4（022, 028） | 顧客課題から判断基準を作り、情報の食い違いを発見に使う。仕組みが判断できる範囲で人の確認を減らす | R01。目的、現状の証拠、非目標、受入条件を持ち、食い違いを停止理由にする |
| B2　§5.4〜5.6（034〜036）、§6.1・6.5（038, 042） | 要件と実装に共通の識別子を使う。Alloy の例で成立例と反例を区別し、判断を純粋な関数と記録に残す | R04、R08。判定入力を固定し、判定とマージ送信を分ける。競合・応答喪失を時系列で扱うため [Quint から TLA+ に変換して TLC で検査する](adr/0023-quint-models.md) |
| B3　§7.1・7.4〜7.6（044, 047〜049） | 検査を多層化し、期待値を実装から独立させる。変異、既知不良、正常例を使い、探索の上限を決める | R03〜R05。公開・非公開の検査、意図した理由で落ちる対照、正常例の通過をすべて見る |
| B4　§8.3・9.4（053, 061） | 利用者の操作から画面遷移を検討する。探索の失敗を原因ごとに分類して適切な層に戻す | 画面変更なら実操作で観測する。仕様漏れと実装不良で修正先を分ける。R04、R12 |
| B5　§10.3〜10.5（066〜068） | 実行と操作の識別、見逃せない事象の独立判定、結果照会と重複排除、段階的な停止を扱う | R07〜R11。書籍の運用上の原則を PR の公開・マージに応用。照会できない操作を再送しない |
| B6　§11.5・12.4〜12.6（075, 080〜082）、§13.1（085） | 仮説の結果を次の要件に戻し、経験の蓄積と強制ルールの採用を分ける | R12。失敗した例を別件で再生し、承認済みの検査に変える。自動の自己改訂は保留 |

## 4. 実装上の裏付け

- **O1**　OpenAI の [Harness engineering](https://openai.com/index/harness-engineering/) はリポジトリ内の知識を短い案内から辿らせ、境界を lint と構造テストで維持する。ここでは README を入口にし、契約、設計根拠、実行例を分ける。
- **O2**　[Symphony §7.4](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/SPEC.md#L725-L731) と [§9.5](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/SPEC.md#L928-L946) は単一の調停者と作業場所を規定。[§14.3〜15](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/SPEC.md#L1690-L1755) は再起動時の再照会と信頼境界を扱う。今回はマージまで行うため、メモリに加えて外部操作の永続台帳を必須とした。
- **O3**　Stripe の [Minions Part 2「Blueprints」](https://stripe.dev/blog/minions-stripes-one-shot-end-to-end-coding-agents-part-2) はコードで決まる工程とエージェントの裁量を混在させる。実装方針・修正は Codex、送信権・予算・検査集約は決定的な処理に振り分ける。
- **O4**　Anthropic の [Demystifying evals for AI agents](https://www.anthropic.com/research/demystifying-evals-for-ai-agents) はタスク・試行・判定器・結果を区別する。言語モデルによる評価には人との較正が必要なため、自動マージの根拠は観測可能な結果に限定した。
- **O5**　AWS の [Making retries safe with idempotent APIs](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/) は呼出側の識別子、異なる意図、遅延要求、受け手側の原子性を扱う。GitHub の全書込が同じ契約を提供するとは確認できない。結果が不明なとき可用性を下げてでも再送を止める根拠にした。

## 5. GitHub の制約が変えた設計

| 提供者の仕様 | 導いた条件 |
|---|---|
| GH1　[保護ブランチ](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches) と [設定 API](https://docs.github.com/en/rest/branches/branch-protection) で、strict、発行 App、管理者適用が別設定 | 保護の有無だけで判断しない。実効設定と発行元を照合。利用可能な組織・プランを導入先で確認 |
| GH2　[必須チェックの落とし穴](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks) と [commit status の状態](https://docs.github.com/en/rest/commits/statuses) | 条件によってジョブのスキップが成功扱いになる。仮マージ SHA が優先される場合もある。実行証拠を別途照合し、集約結果を専用 App で発行 |
| GH3　[PR マージ API](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request) と [マージ方式](https://docs.github.com/en/pull-requests/reference/pull-request-merges) | 同期 API の sha は head を条件にする。通常の merge commit 方式を選び、親・tree で事後確認する。API が base まで固定するとは解釈しない |
| GH4　[マージキュー](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue) と [非同期 API](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request-asynchronously) | キューは別 SHA と先行 PR を含み得る。非同期 API は GitHub の推奨だが受付・キュー参加・適用の区別が必要。初期の単独 PR からは除外し、必須の導入先では停止 |
| GH5　[Webhook の再送](https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks) と [安全な実行](https://docs.github.com/en/actions/reference/security/secure-use) | 配送は照会のきっかけとして扱う。権限のある環境で候補コードを起動しない |

上記からは、導入先の自動マージ許可、保護ルール、既存 CI の隔離、実タスクでの見逃し率は決まらない。採否を決めるための実験と不合格時の扱いを [受入基準](../verification/acceptance.md) に定める。

## 6. 故障から導く工場の認定条件

各社の報告から、正常な候補を見分ける検査と、検査経路が機能し続けていることの観測を分けた。右列は本設計への適用案。運用事故は自律開発に共通する故障の参考例であり、Agent の事故統計には含めない。

| 一次資料 | 失敗と試行錯誤 | 採用する対策と限界 |
|---|---|---|
| [Anthropic の初期構成](https://www.anthropic.com/research/effective-harnesses-for-long-running-agents)と[評価者の導入](https://www.anthropic.com/research/harness-design-long-running-apps) | 早すぎる完了判断に機能一覧と実動試験を導入。評価者を分けても甘い評価や深い機能の見逃しが残った。モデル更新後に文脈リセットを撤廃した例もある | R17・R20。役割の追加だけで独立性を仮定せず、構成変更前後を再評価する |
| [Cursor の並列開発実験](https://cursor.com/blog/scaling-agents) | ロック待ちで20担当の実効処理量が2〜3担当相当に低下。楽観的並行制御と役割分担を試し、ボトルネックとなった統合役を撤廃 | R19。進捗と待機を区別し、大規模な並列化は保留 |
| [OpenAI の評価問題再監査](https://openai.com/index/why-we-no-longer-evaluate-swe-bench-verified/) | 専門家による選別後も、モデルが安定して解けなかった138問の59.4%にテスト設計または問題文の重大な問題。全500問の不良率ではない | R17・R21。別の正しい解を拒否しないか確認し、未開示例を維持する |
| [Google の変異検査](https://research.google/pubs/practical-mutation-testing-at-scale-a-view-from-google/) | 全変異の実行と確認負荷に対して差分化、選別、件数制限を採用 | R21。探索を絞っても承認済み必須変異を自動削減しない |
| [AWS の S3 障害](https://aws.amazon.com/message/41926/)と[Google SRE の監視手法](https://sre.google/sre-book/monitoring-distributed-systems/) | AWS では障害対象に依存する状態表示の更新も停止。Google は内部観測に外部からの実動観測を併用 | R15・R16。独立した観測と送信側の期限検査を併用する |
| [Cloudflare の障害報告](https://blog.cloudflare.com/details-of-the-cloudflare-outage-on-july-2-2019/) | 判定の正否を調べる検査が CPU 暴走を見逃した。過去の保護を復元し、性能検査と段階展開を改善策に挙げた | R19・R20。機能と資源上限を別々に試験する |
| [GitHub の定期実行の制約](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule) | 高負荷時には予定した実行が遅延・欠落し得る | R16・R18。週次 CI 自身からは未起動を報告できない。実サービスとの契約と期待した完了記録を外部から確認する |

S1 の外部シナリオと B6 の仮説検証を R18・R22 に適用する。初期は GitHub の挙動と対象変更の利用結果を確認し、全依存サービスの複製や自律的なルール変更は保留する。

## 7. 要求を選ぶ判断の検証

Lauren Tan 氏の [プロジェクトに関する投稿](https://x.com/poteto/status/2137749795133354178) と [引用元](https://x.com/poteto/status/2137630422595231887) は、判断に使う原則、全体と各部分の目標、新しい提案の実証を挙げている。投稿本文は [同一 ID の公開ミラー](https://teapawt.net/poteto/status/2137749795133354178) と [引用元のミラー](https://teapawt.net/poteto/status/2137630422595231887) で確認した。以下の仕様は本プロジェクトでの設計判断。公開の pstack と投稿で述べられた新プロジェクトの実装が同一かは未確認。

| 根拠と確認した点 | 設計への適用 |
|---|---|
| 指定 EPUB §3.1〜3.7（017〜023）と §11.5（075）。長期の価値判断と日々の実験では見直す理由が違い、関連原則から変更の影響を辿れる。O1 は原則の一部を静的に強制 | R23・R24。原則の優先順位、目標の依存関係、参照版を明示し、衝突は人に戻す |
| 同 §11.3〜11.5（073〜075）、§12.6（082）。報告の重複、取得不能、重要度の誤分類を区別し、不採用の理由も残す | R25・R26。取得漏れを分類精度の分母から切り分け、不採用も独立評価する。個別承認では外部からの自動収集・起票は保留。委任時の読取条件は第8節に記載 |
| pstack [Prototype](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/skills/poteto-mode/playbooks/prototype.md#L7-L14)、[Hillclimb](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/skills/poteto-mode/playbooks/hillclimb.md#L7-L18)、[Explain the Number](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/skills/principle-explain-the-number/SKILL.md#L7-L14)。隔離した試作、測定器の感度確認と固定、処理省略の排除 | R27。比較条件を事前登録し、測定不能と反証を区別。既知不良は既存の再現例を利用できる |
| S4 は無益な指摘への反応、O4 は行動すべき場合と控える場合の両方を評価。EPUB §12.5（081）は経験を採用済み規則から分ける | R28・R29。4種類の推奨判断を反復して調べ、改善案を人の承認と再認定にかける。4種類・各2回以上は本設計の下限であり実運用の精度保証ではない |
| [Q04 と M29](../verification/acceptance.md#判定器の変異を検出したと認める条件) の反例。既知不良が通過した試行と結果不明の試行を重ねると、欠落を先に処理する判定器は停止理由を失う | R30。R15 の優先順位を反復試験にも適用する。外部事例からの推定ではなく、仕様検査で再現可能な故障 |

## 8. 観測から次の仕事を選ぶ

2026-12-31 追補。人が案件を選ぶたびに待つ工程を、事前に合意した目標と制約から一件を選ぶ工程に変える。書籍については第3節の調査記録 B1・B5・B6 を参照した。

| 参考資料から得た判断材料 | SWDF で採用する条件 | 確認方法 |
|---|---|---|
| L3　[Lauren Tan 氏の講演 15:31〜16:06](https://ai.engineer/talks/O_zcc6Xl12g-all-code-is-slop-except-mine) では実装・検証・修正を安定させ、監視やスケジュール等からの起動を重ねる | R32・R36。定期起動で一件の工場を呼び出す。未起動を独立監視し、個別承認時と同じ検査を通す | A39・A42・A54 |
| O2　[Symphony §8.1〜8.2](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/SPEC.md#L735-L776) は定期処理で実行中の案件を先に照合し、候補の適格性と順序を規定する | R32〜R34。未確定操作を優先し、順位と見送りの根拠を残す。監視からの課題化と同じ目標内での実測影響件数の比較を加える | A43〜A45・A47・A50 |
| L4　[pstack Benny の要件](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/automations/benny/FOR_AGENTS.md#L10-L36) は重複と既存 PR を確認し、不具合を再現して Draft PR までを扱う | R33〜R34。重複・既存担当・再現の確認を採用。マージの可否は SWDF の R06〜R10 で独立に判定する | A45・A46・A49 |
| S1　[StrongDM の外部シナリオ](https://factory.strongdm.ai/) と B1・B6 の利用結果からの再評価 | R35。実装者から独立した観測で、マージ済みの版と目標達成を照合する。未達なら別の仮説を他候補と比較する | A39・A51〜A53 |
| B5 の操作識別・再照会、B6 の経験とルール採用の分離 | R34〜R36。再起動で既発操作を繰り返さない。結果を次の選定に利用し、権限と検査基準の変更は人の審査に戻す | A41・A47〜A48・A50・A53 |

署名済みの委任、独立した案件別認可、観測が確定するまで同一対象の次の一件を待つ制約は、[SWDF の設計判断](adr/0005-delegated-autonomy.md) である。参考事例だけで導入条件を満たしたとは判断せず、[二巡の実証](../verification/acceptance.md#委任による自律運転) を求める。

## 9. Noodle から採る検査

[poteto/noodle](https://github.com/poteto/noodle) の [`82d2921`](https://github.com/poteto/noodle/blob/82d2921c52370f23f29086de81ccfb600939c037/README.md#L1-L3) に固定して、公開の設計・実装・試験を照合した。Noodle はスキルを使ってエージェントの作業を調整する Go 製の基盤。第2節の講演や第7節の投稿と同じ環境で動いたとは仮定しない。下表はコードと文書から確認した範囲で、稼働実績や障害率の評価は含まない。

| 出典で確認できたこと | SWDF での判断と検査 |
|---|---|
| N1　[指示の読込み](https://github.com/poteto/noodle/blob/82d2921c52370f23f29086de81ccfb600939c037/dispatcher/skill_bundle.go#L19-L98)にはスキルの解決結果が `ErrNotFound` なら警告を返す分岐と、Codex 用の容量を超える参照ファイルを省き、その旨を追記する分岐がある | 指示と資料を一緒に扱う。承認条件を含む資料の欠落は実行結果を変え得るので、[I01〜I03](../domain/factory/codex-execution.md#指示と参照資料の固定) で入力の順序と上限を、[I04・I05](../domain/factory/codex-execution.md#実装受入時に照合する観測) で資料の過不足と起動直前の同一性を検査する。上限値は使用先で定める |
| N2　[中断試験](https://github.com/poteto/noodle/blob/82d2921c52370f23f29086de81ccfb600939c037/internal/integration/resilience_test.go#L60-L195)は、中断なしの結果と、台帳確定前・外部成功後・表示更新中からの復旧結果を比較する。外部成功の例では特定の操作を成功済みとして扱っている | [D08・D09](design.md#中断なしの対照と比較する) では送信先の記録と工場から読める証拠を分ける。照合できる場合だけ対照と同じ確定結果を要求し、照合不能なら消費済み・再送0を要求する。[応答喪失の対照試験](../domain/models/Dispatch.model/Dispatch.md#応答を失った経路と対照の比較)で到達可能性も検査する |
| N3　[表示の版の試験](https://github.com/poteto/noodle/blob/82d2921c52370f23f29086de81ccfb600939c037/internal/projection/projection_test.go#L468-L492)は同一、次版、欠落、逆行の4例で再取得の要否を区別する | [D10](design.md#中断なしの対照と比較する) で同じ4例を R38・R40 に適用する。通知から許可を復元しない。画面更新の専用ストレージは導入しない |
| N4　[工程の選定](https://github.com/poteto/noodle/blob/82d2921c52370f23f29086de81ccfb600939c037/docs/concepts/scheduling.md#L3-L16)では現在の作業情報からエージェントが計画を提案し、実行側が検査する。[設計文書](https://github.com/poteto/noodle/blob/82d2921c52370f23f29086de81ccfb600939c037/brain/architecture.md#L100-L104)には工程ごとに main 経由で成果を渡す構成もある | 提案と認可の分離は [R33・R34](../domain/factory/contract.md) にある。順位は固定し、別のスケジューラを追加しない。工程間の統合は R03〜R10 の独立検証・公開前提を崩すため、B から固定した H を一度だけ統合する |

採否の理由と制約は [ADR 0012](adr/0012-factory-boundaries.md#選択) にまとめた。
