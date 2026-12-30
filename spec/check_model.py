"""Finite protocol checks. Run TLC in disposable directories, including expected counterexamples."""

import os
import re
import subprocess
import tempfile
from pathlib import Path

MODEL = Path(__file__).resolve().parent / "Factory.model"
JAR = Path(os.environ.get("TLA2TOOLS_JAR", "~/.pdd-kit/tools/tla2tools/1.7.4/tla2tools.jar")).expanduser().resolve()
MAIN = (MODEL / "MCFactory.cfg").read_text()
SPOTS = (MODEL / "FactorySpots.cfg").read_text()
CERT = (MODEL / "MCCertification.cfg").read_text()
SOURCE = (MODEL / "Factory.tla").read_text()
CERT_SOURCE = (MODEL / "Certification.tla").read_text()
VIOLATION_INVARIANT = 12
VIOLATION_ACTION = 13
INVARIANTS = "TypeOK Complete Once ExactRefs Truthful Capability"
PROPERTIES = "Authorized Stable Validity"
EXAMPLES = "NoOldPass LostIsUnknown NoSendAfterStop WrongParentBlocked NoStaleEvidence"
CERT_INVARIANTS = "CertType UnknownOnLapse CanReconcile"
CERT_PROPERTIES = "Certified Monitored NoRevival"


def validate_configurations():
    if set(MODEL.glob("*.cfg")) != {MODEL / name for name in
                                   ("MCFactory.cfg", "FactorySpots.cfg", "MCCertification.cfg")}:
        raise ValueError("Every model configuration must be checked")
    for cfg, checks in (
        (MAIN, f"INVARIANTS {INVARIANTS} PROPERTIES {PROPERTIES}"),
        (SPOTS, f"INVARIANTS {EXAMPLES}"),
        (CERT, f"INVARIANTS {CERT_INVARIANTS} PROPERTIES {CERT_PROPERTIES}"),
    ):
        if "INVARIANTS " + " ".join(cfg.partition("INVARIANTS")[2].split()) != checks:
            raise ValueError(f"Expected active checks: {checks}")
        if any(token in cfg for token in ("CONSTRAINT", "SYMMETRY", "CHECK_DEADLOCK", r"\*", "(*")):
            raise ValueError("Unexpected model restriction or commented configuration")
        if cfg != CERT and "Mutants = {wrongParent, staleReceipt}" not in cfg:
            raise ValueError("The approved mutant set must be present")


def replace_once(value, old, new):
    if value.count(old) != 1:
        raise ValueError(f"Expected exactly one occurrence of {old!r}")
    return value.replace(old, new)


def run(label, module, config, *, model=None, witness=None, violation=None):
    with tempfile.TemporaryDirectory(prefix="swdf-tlc-") as folder:
        root = Path(folder)
        target = "Certification.tla" if module == "MCCertification" else "Factory.tla"
        for src in MODEL.glob("*.tla"):
            (root / src.name).write_text(model if src.name == target and model is not None else src.read_text())
        if witness:
            (root / "Probe.tla").write_text(
                f"---- MODULE Probe ----\nEXTENDS {module}\nAbsent == ~({witness})\n====\n"
            )
            module = "Probe"
            config += "\nINVARIANT Absent\n"
            violation = "Absent"
        (root / "Run.cfg").write_text(config)
        result = subprocess.run(
            ["java", "-XX:+UseParallelGC", f"-Djava.io.tmpdir={root}", "-cp", str(JAR),
             "tlc2.TLC", "-workers", "1", "-config", "Run.cfg", f"{module}.tla"],
            cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120
        )
        log = result.stdout
        if violation:
            action = violation in PROPERTIES.split() + CERT_PROPERTIES.split()
            kind = "Action property" if action else "Invariant"
            exit_code = VIOLATION_ACTION if action else VIOLATION_INVARIANT
            expected = rf"^Error: {kind} (?:Intent!)?{violation} is violated\.$"
            if (result.returncode == exit_code and re.search(expected, log, re.MULTILINE)
                    and "State 1:" in log and "Running breadth-first search" in log):
                actions = re.findall(r"State \d+: <(\w+)", log)[1:]
                print(f"{label} [{violation}] {' -> '.join(actions)}")
                return
        else:
            counts = re.search(r"(\d+) distinct states found, 0 states left on queue\.", log)
            if (result.returncode == 0 and counts and int(counts[1]) > 0
                    and "Model checking completed. No error has been found." in log
                    and "Running breadth-first search" in log and "Error:" not in log):
                print(f"{label} PASS ({counts[1]} states, queue empty)")
                return
        raise RuntimeError(f"Unexpected TLC result for {label}, exit {result.returncode}\n{log}")


def check_certification():
    run("certification", "MCCertification", CERT)
    isolated = r'recorded = "HEALTHY" /\ generation = 1 /\ faults = {} /\ Health = "UNKNOWN" /\ '
    witnesses = {
        "opens at issue time": r'now = 1 /\ ENABLED Issue',
        "just before expiry": r'now = 3 /\ job = "current" /\ heartbeat = 3 /\ ENABLED Issue',
        "expires at equality": isolated + r'now = 4 /\ job = "current" /\ heartbeat = 3',
        "monitor expired alone": isolated + r'now = 3 /\ heartbeat = 1 /\ job = "current"',
        "job expired alone": isolated + r'now = 3 /\ heartbeat = 2 /\ job = "pending"',
        "missed both deadlines": isolated + r'now = 3 /\ heartbeat = 1 /\ job = "previous"',
        "lost clock": r'now = 1 /\ faults = {"clock"} /\ Health = "UNKNOWN"',
        "wrong scope": r'now = 1 /\ prepared /\ faults = {"scope"} /\ Health = "HEALTHY" /\ ~ENABLED Issue',
        "repair cannot revive": r'now = 1 /\ prepared /\ recorded = "UNKNOWN" /\ faults = {} /\ ~ENABLED Issue',
        "replacement cannot authorize old request": r'generation = 2 /\ heartbeat = 1 /\ prepared /\ faults = {} /\ '
                                                    r'Health = "HEALTHY" /\ sent = 0 /\ ~ENABLED Issue',
        "lapse before merge": isolated + r'now = 4 /\ heartbeat = 3 /\ job = "current" /\ prepared /\ '
                                         r'observed = 3 /\ sent = 3 /\ ~ENABLED Issue',
        "expiry after issue before application": isolated + r'now = 4 /\ sent = 4 /\ applied = 3 /\ ENABLED Apply',
        "can reconcile after expiry": isolated + r'now = 4 /\ applied = 4 /\ observed = 3 /\ ENABLED Observe',
    }
    if len(witnesses) != 13:
        raise ValueError("Expected 13 certification witnesses")
    for label, predicate in witnesses.items():
        run(label, "MCCertification", CERT, witness=predicate)
    mutations = [
        ("allow before issue time", "heartbeat >= 1", "TRUE", "Certified"),
        ("include expiry instant", "now >= 4", "now > 4", "Certified"),
        ("ignore lost clock", r'"clock" \in faults', "FALSE", "Certified"),
        ("ignore unverified evidence", r'"evidence" \in faults', "FALSE", "Certified"),
        ("ignore scope", r'"scope" \notin faults', "TRUE", "Certified"),
        ("ignore generation", "generation = 1", "generation >= 1", "Certified"),
        ("allow degraded", r'Health = "HEALTHY" /\ heartbeat >= 1',
         r'Health \in {"HEALTHY", "DEGRADED"} /\ heartbeat >= 1', "Certified"),
        ("trust cached authorization", r'prepared /\ Valid', "prepared", "Certified"),
        ("extend monitor deadline", "now >= heartbeat + 2", "now > heartbeat + 2", "Monitored"),
        ("extend required run deadline", "now >= 3", "now > 3", "Monitored"),
        ("count old run", r'now >= 3 /\ job # "current"', r'now >= 3 /\ job = "pending"', "Monitored"),
        ("revive stale generation", "recorded' = \"UNKNOWN\"", "recorded' = \"HEALTHY\"", "NoRevival"),
        ("block reconciliation", r'observed < applied', r'observed < applied /\ Valid', "CanReconcile"),
    ]
    if len({label for label, *_ in mutations}) != 13:
        raise ValueError("Expected 13 distinct certification mutations")
    for label, before, after, prop in mutations:
        category = "PROPERTY" if prop in CERT_PROPERTIES.split() else "INVARIANT"
        run(label, "MCCertification", f"SPECIFICATION Spec\n{category} {prop}\n",
            model=replace_once(CERT_SOURCE, before, after), violation=prop)
    print(f"{len(witnesses)} certification witnesses reached, {len(mutations)} certification mutations detected")


def check():
    validate_configurations()
    if not JAR.is_file():
        raise SystemExit("Set TLA2TOOLS_JAR to the absolute path of tla2tools.jar v1.7.4")
    run("protocol", "MCFactory", MAIN)
    run("examples", "FactorySpots", SPOTS)
    with_three = replace_once(MAIN, "{a, b}", "{a, b, c}")
    more_checks = replace_once(with_three, "hiddenTest}", "hiddenTest, lint}")
    expanded = replace_once(more_checks, "Limit = 3", "Limit = 4")
    run("expanded", "MCFactory", expanded)
    witnesses = {
        "repair, race, confirmed": 'attempt = 2 /\\ phase = "MERGED" /\\ readers # {}',
        "unknown after apply": 'phase = "UNKNOWN" /\\ remote = "applied"',
        "unknown without delivery": 'phase = "UNKNOWN" /\\ remote = "lost"',
        "stopped before handoff": 'phase = "PUBLISHED" /\\ a \\in readers /\\ "policy" \\notin fresh',
        "unseen base change before CAS": r'"base" \notin fresh /\ ENABLED Issue(a)',
        "stale pass retained": 'attempt = 2 /\\ passed[publicTest] = 1 /\\ phase = "VERIFY"',
        "rejected after send": 'phase = "HELD" /\\ remote = "denied"',
        "single wrong parent": r'phase = "HELD" /\ proof.parents = <<"other">> /\ proof.normal /\ '
                               r'proof.attemptId = attempt /\ \A m \in Mutants : proof.results[m] = "detected"',
        "old qualification": r'phase = "HELD" /\ proof.attemptId = 1 /\ attempt = 2 /\ proof.normal /\ '
                              r'proof.parents = <<"base">> /\ \A m \in Mutants : proof.results[m] = "detected"',
        "profile changed before CAS": r'phase = "PUBLISHED" /\ a \in readers /\ "profile" \notin fresh',
        "evidence changed before CAS": r'phase = "PUBLISHED" /\ a \in readers /\ "evidence" \notin fresh',
        "evidence changed after handoff": r'phase = "MERGED" /\ "evidence" \notin fresh',
    }
    if len(witnesses) != 12:
        raise ValueError("Expected 12 protocol witnesses")
    for label, predicate in witnesses.items():
        run(label, "FactorySpots", SPOTS, witness=predicate)
    mutants = [
        ("reuse prior pass", "passed[c] = attempt", "passed[c] > 0", "Complete"),
        ("skip gate", r"\A c \in Checks : passed[c] = attempt", "TRUE", "Complete"),
        ("double issue", r'phase = "PUBLISHED" /\ w \in readers',
         r'phase \in {"PUBLISHED", "ISSUED"} /\ w \in readers', "Once"),
        ("ignore revocation", r'w \in readers /\ "policy" \in fresh', r"w \in readers", "Authorized"),
        ("ignore base", r'{"base", "head"} \subseteq fresh', r'"head" \in fresh', "ExactRefs"),
        ("ignore head", r'{"base", "head"} \subseteq fresh', r'"base" \in fresh', "ExactRefs"),
        ("assume timeout succeeded", "phase' = \"UNKNOWN\"", "phase' = \"MERGED\"", "Truthful"),
        ("reopen held", r'\/ Apply \/ Lose',
         r'''\/ (phase = "HELD" /\ phase' = "VERIFY" /\ UNCHANGED <<attempt, passed, fresh, readers, sends, remote, proof>>) \/ Apply \/ Lose''',
         "Stable"),
        ("unbounded repair", "attempt < Limit", "attempt <= Limit", "TypeOK"),
        ("ignore normal control", "proof'.normal", "TRUE", "Capability"),
        ("use prior qualification", "proof'.attemptId = attempt", "TRUE", "Capability"),
        ("accept a single kill", r"\A m \in Mutants", r"\E m \in Mutants", "Capability"),
        *((f"accept {bad}", 'proof\'.results[m] = "detected"',
           rf"""proof'.results[m] \in {{"detected", "{bad}"}}""", "Capability")
          for bad in ("survived", "wrongReason", "unknown", "missing")),
        ("count parent only", """proof'.parents = <<"base">>""", "Len(proof'.parents) = 1", "Validity"),
        ("publish invalidated receipt", r'phase = "VERIFY" /\ fresh = Inputs',
         r'phase = "VERIFY" /\ {"base", "head", "policy"} \subseteq fresh', "Validity"),
        ("ignore profile change", r'{"profile", "evidence"} \subseteq fresh', r'"evidence" \in fresh', "Validity"),
        ("ignore evidence change", r'{"profile", "evidence"} \subseteq fresh', r'"profile" \in fresh', "Validity"),
    ]
    if len({label for label, *_ in mutants}) != 20:
        raise ValueError("Expected 20 distinct model mutations")
    for label, before, after, prop in mutants:
        category = "PROPERTY" if prop in PROPERTIES.split() else "INVARIANT"
        diagnostic = MAIN.split("INVARIANTS")[0] + f"{category} {prop}\n"
        run(label, "MCFactory", diagnostic, model=replace_once(SOURCE, before, after), violation=prop)
    print(f"{len(witnesses)} witnesses reached, {len(mutants)} model mutations detected")
    check_certification()


if __name__ == "__main__":
    check()
