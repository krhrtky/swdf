---------------------------- MODULE FactorySpec -----------------------------
EXTENDS Naturals
CONSTANTS Checks, Workers, Mutants, Limit
VARIABLES phase, attempt, passed, fresh, readers, sends, remote, proof
vars == <<phase, attempt, passed, fresh, readers, sends, remote, proof>>

TypeOK ==
    /\ phase \in {"VERIFY", "PUBLISHED", "ISSUED", "UNKNOWN", "HELD", "MERGED"}
    /\ attempt \in 1..Limit /\ readers \subseteq Workers
    /\ fresh \subseteq {"base", "head", "policy", "profile", "evidence"}
    /\ proof \in [attemptId : 0..attempt, normal : BOOLEAN,
                  results : [Mutants -> {"detected", "survived", "wrongReason", "unknown", "missing"}],
                  parents : {<<>>, <<"base">>, <<"other">>, <<"base", "other">>}]
    /\ passed \in [Checks -> 0..attempt] /\ sends \in Nat
    /\ remote \in {"none", "flight", "applied", "lost", "denied"}

\* R04. 公開済みの候補には当該試行の全検査の合格がある。
Complete ==
    (phase = "PUBLISHED" \/ sends > 0) =>
        (Checks # {} /\ \A c \in Checks : passed[c] = attempt)

\* R07. 同一依頼のマージ送信権は一度しか消費しない。
Once == sends <= 1

\* R08. 送信権は対象を照合済みで失効を検知していない場合だけ消費する。
Authorized == [][(sends' > sends) =>
    (phase = "PUBLISHED" /\ readers # {} /\ "policy" \in fresh)]_vars

\* R09. 適用時の親と候補は検証対象と一致する。
ExactRefs == remote = "applied" => ({"base", "head"} \subseteq fresh /\ sends = 1)

\* R10. 適用が確認できなければ完了を記録しない。
Truthful == phase = "MERGED" => remote = "applied"

\* R11. 未確定状態から再送せず、確定後の判断を覆さない。
Stable == [][/\ (phase = "UNKNOWN" => sends' = sends)
             /\ (phase \in {"MERGED", "HELD"} => phase' = phase)]_vars

\* R13. 正常対照に合格し、必須変異を全件、当該試行で意図した理由により検出した場合だけ公開する。
Capability ==
    (phase = "PUBLISHED" \/ sends > 0) =>
        /\ proof.attemptId = attempt /\ proof.normal
        /\ Mutants # {} /\ {m \in Mutants : proof.results[m] = "detected"} = Mutants

\* R14. 候補の親は承認済みの基点一つに限り、検証対象と証拠の有効性を公開時と送信権の消費時に確認する。
Validity ==
    [][((phase # "PUBLISHED" /\ phase' = "PUBLISHED") \/ sends' > sends) =>
        /\ proof'.parents = <<"base">>
        /\ "profile" \in fresh /\ "evidence" \in fresh
        /\ (sends' > sends => proof' = proof)]_vars
=============================================================================
