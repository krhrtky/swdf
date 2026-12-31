"""Check Quint designs with the simulator and exhaustive TLC searches."""

import argparse
import hashlib
import os
import re
import shutil
import socket
import subprocess
import tempfile
import time
import zipfile
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

MODEL = Path(__file__).resolve().parent / "Factory.model"
FACTORY = "MCFactory"
CERTIFICATION = "MCCertification"
MAIN = (MODEL / "MCFactory.cfg").read_text()
SPOTS = (MODEL / "FactorySpots.cfg").read_text()
CERT = (MODEL / "MCCertification.cfg").read_text()
INVARIANTS = "TypeOK Complete Once ExactRefs Truthful Capability"
PROPERTIES = "Authorized Stable Validity"
EXAMPLES = "NoOldPass LostIsUnknown NoSendAfterStop WrongParentBlocked NoStaleEvidence"
CERT_INVARIANTS = "CertType UnknownOnLapse CanReconcile"
CERT_PROPERTIES = "Certified Monitored NoRevival"
VIOLATION_INVARIANT = 12
VIOLATION_ACTION = 13
SAMPLES = 100
SIMULATIONS = {
    "NormalFactory": (FACTORY, SAMPLES, ("Published", "Issued", "Merged")),
    "NormalCertification": (CERTIFICATION, SAMPLES, ("Prepared", "Issued", "Completed")),
    "FaultFactory": (FACTORY, 1, ("Revoked", "ReplyLost", "Undelivered", "Rejected")),
    "FaultCertification": (CERTIFICATION, 1, ("LapsedBeforeIssue", "LapsedInFlight", "Reconciled")),
}

WITNESSES = {
    "repair, race, confirmed": "Witness01",
    "unknown after apply": "Witness02",
    "unknown without delivery": "Witness03",
    "stopped before handoff": "Witness04",
    "unseen base change before CAS": "Witness05",
    "stale pass retained": "Witness06",
    "rejected after send": "Witness07",
    "single wrong parent": "Witness08",
    "old qualification": "Witness09",
    "profile changed before CAS": "Witness10",
    "evidence changed before CAS": "Witness11",
    "evidence changed after handoff": "Witness12",
}

MUTATIONS = [
    ("reuse prior pass", "passed.get(c) == attempt", "passed.get(c) > 0", "Complete"),
    ("skip gate", "Checks.forall(c => passed.get(c) == attempt)", "true", "Complete"),
    ("double issue", 'phase == "PUBLISHED", readers.contains(w)',
     'Set("PUBLISHED", "ISSUED").contains(phase), readers.contains(w)', "Once"),
    ("ignore revocation", 'readers.contains(w), fresh.contains("policy")', "readers.contains(w)", "Authorized"),
    ("ignore base", 'Set("base", "head").subseteq(fresh)', 'fresh.contains("head")', "ExactRefs"),
    ("ignore head", 'Set("base", "head").subseteq(fresh)', 'fresh.contains("base")', "ExactRefs"),
    ("assume timeout succeeded", 'Move("UNKNOWN")', 'Move("MERGED")', "Truthful"),
    ("reopen held", "Apply, Observe,", 'all { phase == "HELD", Move("VERIFY") }, Apply, Observe,', "Stable"),
    ("unbounded repair", "attempt < Limit", "attempt <= Limit", "TypeOK"),
    ("ignore normal control", "normal, receipt ==", "true, receipt ==", "Capability"),
    ("use prior qualification", "receipt == attempt", "true", "Capability"),
    ("accept a single kill", "Mutants.forall(m =>", "Mutants.exists(m =>", "Capability"),
    *((f"accept {bad}", 'results.get(m) == "detected"',
       f'Set("detected", "{bad}").contains(results.get(m))', "Capability")
      for bad in ("survived", "wrongReason", "unknown", "missing")),
    ("count parent only", 'parents == ["base"]', "parents.length() == 1", "Validity"),
    ("publish invalidated receipt", 'phase == "VERIFY", fresh == Inputs',
     'phase == "VERIFY", Set("base", "head", "policy").subseteq(fresh)', "Validity"),
    ("ignore profile change", 'Set("profile", "evidence").subseteq(fresh)', 'fresh.contains("evidence")', "Validity"),
    ("ignore evidence change", 'Set("profile", "evidence").subseteq(fresh)', 'fresh.contains("profile")', "Validity"),
]

CERT_WITNESSES = {
    "opens at issue time": "Witness01",
    "just before expiry": "Witness02",
    "expires at equality": "Witness03",
    "monitor expired alone": "Witness04",
    "job expired alone": "Witness05",
    "missed both deadlines": "Witness06",
    "lost clock": "Witness07",
    "wrong scope": "Witness08",
    "repair cannot revive": "Witness09",
    "replacement cannot authorize old request": "Witness10",
    "lapse before merge": "Witness11",
    "expiry after issue before application": "Witness12",
    "can reconcile after expiry": "Witness13",
}

CERT_MUTATIONS = [
    ("allow before issue time", "heartbeat >= 1", "true", "Certified"),
    ("include expiry instant", "now >= 4", "now > 4", "Certified"),
    ("ignore lost clock", 'faults.contains("clock")', "false", "Certified"),
    ("ignore unverified evidence", 'faults.contains("evidence")', "false", "Certified"),
    ("ignore scope", 'not(faults.contains("scope"))', "true", "Certified"),
    ("ignore generation", "generation == 1 and", "generation >= 1 and", "Certified"),
    ("allow degraded", 'Health == "HEALTHY" and heartbeat >= 1',
     'Set("HEALTHY", "DEGRADED").contains(Health) and heartbeat >= 1', "Certified"),
    ("trust cached authorization", "prepared and Valid", "prepared", "Certified"),
    ("extend monitor deadline", "now >= heartbeat + 2", "now > heartbeat + 2", "Monitored"),
    ("extend required run deadline", "now >= 3", "now > 3", "Monitored"),
    ("count old run", 'now >= 3 and job != "current"', 'now >= 3 and job == "pending"', "Monitored"),
    ("revive stale generation", "recorded' = \"UNKNOWN\"", "recorded' = \"HEALTHY\"", "NoRevival"),
    ("block reconciliation", "observed < applied", "observed < applied and Valid", "CanReconcile"),
]


READINESS_WITNESSES = {
    "draft order required": "Witness01",
    "unproven base blocks inspection": "Witness02",
    "denied read hides approval": "Witness03",
    "revised individual proposal ready for signature request": "Witness04",
    "delegated request waits for authorizer": "Witness05",
    "stop dominates four other findings": "Witness06",
    "old assessment after revision": "Witness07",
    "approved and ready for admission": "Witness08",
}

READINESS_MUTATIONS = [
    ("adopt without delegated reservation", 'Set("reserved", "adopted")', 'Set("adopted")', "ReadinessType"),
    ("inspect unproven base", '"target", "base", "moved", "unavailable"',
     '"target", "moved", "unavailable"', "AccessBounded"),
    ("publish private evidence", "Evidence.intersect(Reasons)", "Evidence", "AccessBounded"),
    ("show denied stage", 'if (Visible) Stage else "REDACTED"', "Stage", "AccessBounded"),
    ("omit pending reason", "facts.map(f => reason(f))",
     'facts.exclude(Set("pending")).map(f => reason(f))', "EveryReason"),
    ("poll before stop", 'if (Reasons.contains("QUALIFICATION"))',
     'if (Reasons.contains("QUALIFICATION") and not(Reasons.contains("PENDING_OPERATION")))', "AdviceCorrect"),
    ("request on missing evidence", 'DisplayStage == "APPROVAL" and Status == "READY"',
     'DisplayStage == "APPROVAL" and Set("READY", "UNKNOWN").contains(Status)', "StageBounded"),
    ("reuse stale assessment", "checkedRevision == revision", "checkedRevision > 0", "FreshAssessment"),
    ("reserve on diagnosis", "ledger' = ledger,", "ledger' = ledger.union(Set(\"reserved\")),", "DiagnosisReadOnly"),
    ("never diagnose new proposals", 'action Inspect = Diagnose("requester")',
     'action Inspect = all { viewer != "none", Diagnose("requester") }', "ReadinessProgress"),
]

ADMISSION_WITNESSES = {
    "scheduled recovery without hints": "Witness01",
    "two reads before individual admission": "Witness02",
    "invalidation after read": "Witness03",
    "expiry at equality after read": "Witness04",
    "stop during delegated operation with individual waiting": "Witness05",
    "registered individual survives another signature": "Witness06",
    "pending signature superseded by a new epoch": "Witness07",
    "manual signature leaves the slot free": "Witness08",
}

ADMISSION_MUTATIONS = [
    ("advance beyond final tick", "now < 2, now' = now + 1", "now <= 2, now' = now + 1", "AdmissionType"),
    ("request before adoption", 'ticket.phase == "adopted", valid', 'ticket.phase == "proposal", valid',
     "BoundSignature"),
    ("register unsigned approval", 'Set("auto", "manual").contains(s)',
     'Set("auto", "manual", "unsigned").contains(s)', "BoundSignature"),
    ("register a different order", 'Set("auto", "manual").contains(s)',
     'Set("auto", "manual", "wrongOrder").contains(s)', "BoundSignature"),
    ("accept superseded signature", 'ticket.epoch == epoch, valid', 'valid', "BoundSignature"),
    ("omit ready record", 'with("queued", s == "auto")', 'with("queued", false)', "QueueAtomic"),
    ("queue legacy approval", 'with("queued", s == "auto")', 'with("queued", true)', "QueueAtomic"),
    ("trust read after invalidation", 'not(changed), now < 2, not(occupied)', 'now < 2, not(occupied)',
     "ValidAdmission"),
    ("admit on expiry", 'now < 2, not(occupied)', 'now <= 2, not(occupied)', "ValidAdmission"),
    ("double admit", 'ticket.phase == "signed", admitted == 0,', 'ticket.phase == "signed",', "AdmitOnce"),
    ("claim active individual slot", 'valid, not(active), not(waiting', 'valid, not(waiting', "Exclusive"),
    ("overtake queued individual", ', not(active), not(waiting)', ', not(active)', "DelegatedOrder"),
    ("skip delegated adoption", 'delegation == "adopted", valid', 'delegation == "reserved", valid',
     "DelegatedOrder"),
    ("sign expired delegation", 'delegation == "adopted", valid', 'delegation == "adopted"', "DelegatedOrder"),
    ("retire manual approval automatically", 'and ticket.queued and admitted', 'and admitted', "JustifiedHold"),
    ("stop polling after revocation", 'delegation == "pending", Delegate',
     'delegation == "pending", valid, Delegate', "PendingReadable"),
    ("postpone scan on notification", 'if (now < due) now else due', 'now + 1', "ScanDeadline"),
    ("close waiting approval on contention", 'waiting, not(valid), Move', 'waiting, occupied, Move',
     "JustifiedHold"),
    ("ignore scheduled scan", 'valid, due <= now', 'valid, due == 0', "ScanProgress"),
    ("never retire expired approval", 'not(valid), Move("held")', 'not(valid), Move("signed")',
     "QueueProgress"),
]

AUTONOMY_WITNESSES = {
    "failed preflight before reservation": "Witness01",
    "unresolved after repair and inquiry": "Witness02",
    "late miss after observed success": "Witness03",
    "conflicting delegated outcomes": "Witness04",
    "individual overdue limits expansion": "Witness05",
    "delegated overdue blocks selection": "Witness06",
    "individual reproposal needs human": "Witness07",
    "new alternative after comparison": "Witness08",
}

AUTONOMY_MUTATIONS = [
    ("allow fourth attempt", "cost < 3,", "cost <= 3,", "AutonomyType"),
    ("reserve before preflight", 'phase == "ADMITTED" and checked', 'phase == "ADMITTED"', "CostAfterCheck"),
    ("repair platform failure", 'phase == "VERIFY" and verdict == "REPAIRABLE"',
     'phase == "VERIFY" and Set("REPAIRABLE", "PLATFORM").contains(verdict)', "RepairOnly"),
    ("resend unresolved merge", 'phase == "VERIFY", verdict == "PASS"',
     'Set("VERIFY", "UNKNOWN").contains(phase), verdict == "PASS"', "PendingReadOnly"),
    ("merge implies success", "outcome' = \"WAIT\", expired'", "outcome' = \"OBSERVED\", expired'", "OutcomeEvidence"),
    ("late success reopens selection", 'entry == "LATE") outcome', 'entry == "LATE") "OBSERVED"', "OutcomeEvidence"),
    ("ignore late miss", 'result == "MISS" or outcome', 'entry == "MISS" or outcome', "HaltOnMiss"),
    ("ignore delegated conflict", 'route == "delegation") "SUSPENDED"', 'route == "delegation") "REVIEW"', "HaltOnMiss"),
    ("choose same method again", 'proof.contains("differentMethod"), ', '', "AlternativeOnly"),
    ("drop previous reports", "reports.union(Set(entry))", "Set(entry)", "FixedOutcome"),
    ("omit manual handoff", '"MANUAL_INQUIRY"', '"RECONCILE"', "NextResponse"),
    ("omit inquiry count", "Lookup(polls + 1)", "Lookup(polls)", "PendingReadOnly"),
    ("reset inquiry count", "Lookup(polls + 1)", "Lookup(if (polls == 1) 0 else polls + 1)", "QueryProgress"),
    ("leave observation overdue", 'if (outcome != "WAIT") outcome', 'if (true) outcome', "ObservationProgress"),
]


@dataclass(frozen=True)
class ModelChecks:
    invariants: str
    actions: str
    progress: str
    states: int
    generated: int
    witnesses: dict
    mutations: list
    paths: int
    defects: int


# Keep the acceptance bounds independent of the files under test.
ADDITIONS = {
    "MCReadiness": ModelChecks(
        "ReadinessType AccessBounded EveryReason AdviceCorrect StageBounded FreshAssessment",
        "DiagnosisReadOnly", "ReadinessProgress",
        926, 3601, READINESS_WITNESSES, READINESS_MUTATIONS, 8, 10,
    ),
    "MCAdmission": ModelChecks(
        "AdmissionType QueueAtomic AdmitOnce Exclusive PendingReadable",
        "BoundSignature ValidAdmission DelegatedOrder ScanDeadline JustifiedHold", "ScanProgress QueueProgress",
        2455, 7404, ADMISSION_WITNESSES, ADMISSION_MUTATIONS, 8, 20,
    ),
    "MCAutonomy": ModelChecks(
        "AutonomyType CostAfterCheck HaltOnMiss OutcomeEvidence NextResponse AlternativeOnly",
        "RepairOnly PendingReadOnly FixedOutcome", "QueryProgress ObservationProgress",
        1304, 3438, AUTONOMY_WITNESSES, AUTONOMY_MUTATIONS, 8, 14,
    ),
}
CONFIGS = {name: (MODEL / f"{name}.cfg").read_text() for name in ADDITIONS}
ACTION_CHECKS = set(PROPERTIES.split() + CERT_PROPERTIES.split()).union(
    *(m.actions.split() for m in ADDITIONS.values())
)
LIVENESS = {prop for m in ADDITIONS.values() for prop in m.progress.split()}


def replace_once(value, old, new):
    if value.count(old) != 1:
        raise ValueError(f"Expected exactly one occurrence of {old!r}")
    return value.replace(old, new)


def validate_configurations():
    expected = {FACTORY, "FactorySpots", CERTIFICATION, *ADDITIONS}
    if {p.stem for p in MODEL.glob("*.cfg")} != expected:
        raise ValueError("Every model configuration must be checked")
    for name, model in ADDITIONS.items():
        checks = f"INVARIANTS {model.invariants} PROPERTIES {model.actions} {model.progress}"
        if " ".join(CONFIGS[name].split()) != f"INIT init NEXT step {checks}":
            raise ValueError(f"Unexpected configuration or inactive checks: {name}")
        required = set((model.invariants + " " + model.actions + " " + model.progress).split())
        if {prop for *_, prop in model.mutations} != required:
            raise ValueError(f"Expected mutation coverage of every check in {name}")
    for cfg, limit, checks in (
        (MAIN, 3, f"INVARIANTS {INVARIANTS} PROPERTIES {PROPERTIES}"),
        (SPOTS, 2, f"INVARIANTS {EXAMPLES}"),
        (CERT, None, f"INVARIANTS {CERT_INVARIANTS} PROPERTIES {CERT_PROPERTIES}"),
    ):
        bounds = (f'Checks = {{"publicTest", "hiddenTest"}} Workers = {{"a", "b"}} '
                  f'Mutants = {{"wrongParent", "staleReceipt"}} Limit = {limit} ') if limit else ""
        if " ".join(cfg.split()) != f'INIT init NEXT step CONSTANTS environment = "all" {bounds}{checks}':
            raise ValueError(f"Unexpected bounds, restrictions or inactive checks: {cfg}")
    for witnesses, mutations, paths, defects in (
        (WITNESSES, MUTATIONS, 12, 20), (CERT_WITNESSES, CERT_MUTATIONS, 13, 13),
        *((m.witnesses, m.mutations, m.paths, m.defects) for m in ADDITIONS.values()),
    ):
        if len(witnesses) != paths or len(set(witnesses.values())) != paths:
            raise ValueError(f"Expected {paths} distinct witnesses")
        if len(mutations) != defects or len({label for label, *_ in mutations}) != defects:
            raise ValueError(f"Expected {defects} distinct mutations")


def simulate(root, profile):
    module, minimum, required = SIMULATIONS[profile]
    result = subprocess.run(
        ["quint", "run", root / f"{module}.qnt", f"--main={profile}", "--backend=typescript",
         "--init=init", "--step=step", "--invariant=Simulation", "--seed=42",
         f"--max-samples={SAMPLES}", "--max-steps=30", "--verbosity=2"],
        env={**os.environ, "NO_COLOR": "1"}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, timeout=30,
    )
    if result.returncode:
        raise RuntimeError(f"{profile} failed\n{result.stdout}")
    # Quint 0.35.1 exits successfully even when a declared observation was never reached.
    counts = {name: int(hits) for name, hits in re.findall(
        rf"^(\w+) was observed in (\d+) trace\(s\) out of {SAMPLES} explored ", result.stdout, re.MULTILINE
    )}
    if set(counts) != set(required) or any(hits > SAMPLES for hits in counts.values()):
        raise RuntimeError(f"{profile}: expected observations {required}, got {counts}")
    print(profile, " ".join(f"{name}={counts[name]}/{SAMPLES}" for name in required), flush=True)
    return {name: counts[name] for name in required if counts[name] < minimum}


def quick():
    for module in (FACTORY, CERTIFICATION, *ADDITIONS):
        subprocess.run(["quint", "typecheck", MODEL / f"{module}.qnt"], check=True, timeout=30)
    tests = subprocess.run(["quint", "test", MODEL / "Scenarios.qnt", "--backend=typescript", "--seed=42"],
                           env={**os.environ, "NO_COLOR": "1"}, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, timeout=30)
    print(tests.stdout, flush=True)
    tests.check_returncode()
    required = {
        "noSecondIssueTest", "revokedTest", "lostReplyTest", "lapseBeforeIssueTest", "lapseAfterIssueTest",
        "legacyApprovalTest", "admissionRaceTest", "expiryBeforeAdmissionTest", "lostNotificationTest",
        "staleRequestTest",
    }
    passed = set(re.findall(r"^\s*ok (\w+) passed ", tests.stdout, re.MULTILINE))
    if required != passed:
        raise RuntimeError(f"Unexpected scenario coverage: {passed ^ required}")
    for profile in SIMULATIONS:
        if missing := simulate(MODEL, profile):
            raise SystemExit(f"{profile}: step did not reach required coverage for {', '.join(missing)}")


def check_issue_coverage():
    for profile, before, after, completion in (
        ("NormalFactory", "any { Read(w), Issue(w) }", "Read(w)", "Merged"),
        ("NormalCertification", "Read, Issue, Apply, Observe", "Read, Apply, Observe", "Completed"),
    ):
        module = SIMULATIONS[profile][0]
        design = module.removeprefix("MC") + ".qnt"
        with tempfile.TemporaryDirectory(prefix="swdf-no-issue-") as folder:
            root = Path(folder)
            shutil.copy(MODEL / f"{module}.qnt", root)
            (root / design).write_text(replace_once((MODEL / design).read_text(), before, after))
            print(f"Checking {profile} with Issue removed from step", flush=True)
            if simulate(root, profile) != {"Issued": 0, completion: 0}:
                raise RuntimeError(f"{profile}: expected only Issued and {completion} to be unreachable")


@contextmanager
def compiler(root):
    # Reuse one private compiler for all mutants. Never attach to a developer's default server.
    binary = Path(shutil.which("apalache-mc") or "apalache-mc").resolve(strict=True)
    with zipfile.ZipFile(binary.parents[1] / "lib/apalache.jar") as jar:
        for name in ("Apalache.tla", "Variants.tla"):
            (root / name).write_bytes(jar.read(f"tla2sany/StandardModules/{name}"))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    log = root / "compiler.log"
    with log.open("w") as output, subprocess.Popen(
        [binary, "server", f"--port={port}"], cwd=root, stdout=output, stderr=subprocess.STDOUT
    ) as server:
        try:
            deadline = time.monotonic() + 30
            while "The Apalache server is running" not in log.read_text():
                if server.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"Apalache startup failed\n{log.read_text()}")
                time.sleep(0.05)
            yield f"127.0.0.1:{port}"
        finally:
            server.terminate()


def compile_model(root, endpoint, module, mutation=None):
    design = module.removeprefix("MC") + ".qnt"
    source = (MODEL / design).read_text()
    (root / design).write_text(replace_once(source, *mutation) if mutation else source)
    shutil.copyfile(MODEL / f"{module}.qnt", root / f"{module}.qnt")
    subprocess.run(["quint", "compile", f"{module}.qnt", "--target=tlaplus",
                    f"--server-endpoint={endpoint}", f"--out={module}.tla"],
                   cwd=root, check=True, timeout=60)


def run(root, jar, label, module, config, *, states=None, generated=None, witness=None, violation=None):
    with tempfile.TemporaryDirectory(prefix="tlc-", dir=root) as folder:
        work = Path(folder)
        for name in ("Apalache.tla", "Variants.tla", f"{module}.tla"):
            shutil.copyfile(root / name, work / name)
        if witness:
            (work / "Probe.tla").write_text(
                f"---- MODULE Probe ----\nEXTENDS {module}\nAbsent == ~({witness})\n====\n"
            )
            module = "Probe"
            config += "\nINVARIANT Absent\n"
            violation = "Absent"
        (work / "Run.cfg").write_text(config)
        result = subprocess.run(
            ["java", "-XX:+UseParallelGC", f"-Djava.io.tmpdir={work}", "-cp", jar,
             "tlc2.TLC", "-workers", "1", "-config", "Run.cfg", f"{module}.tla"],
            cwd=work, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120
        )
        log = result.stdout
        if violation:
            # TLC omits the name on a temporal counterexample. Isolate a single property.
            if violation in LIVENESS:
                if (config.split() == ["INIT", "init", "NEXT", "step", "PROPERTY", violation]
                        and result.returncode == VIOLATION_ACTION
                        and "Error: Temporal properties were violated." in log.splitlines()
                        and "State 1:" in log and "Running breadth-first search" in log
                        and (loop := re.search(r"^(State \d+: Stuttering|Back to state \d+:)", log, re.MULTILINE))):
                    actions = re.findall(r"State \d+: <(\w+)", log)[1:]
                    print(f"{label} [{violation}] {' -> '.join(actions + [loop.group(1)])}")
                    return
                raise RuntimeError(f"Expected a temporal counterexample for {label}\n{log}")
            action = violation in ACTION_CHECKS
            kind = "Action property" if action else "Invariant"
            exit_code = VIOLATION_ACTION if action else VIOLATION_INVARIANT
            expected = rf"^Error: {kind} {violation} is violated\.$"
            if (result.returncode == exit_code and re.search(expected, log, re.MULTILINE)
                    and "State 1:" in log and "Running breadth-first search" in log):
                actions = re.findall(r"State \d+: <(\w+)", log)[1:]
                print(f"{label} [{violation}] {' -> '.join(actions)}")
                return
        else:
            expected = f"{generated} states generated, {states} distinct states found, 0 states left on queue."
            if module in ADDITIONS and "Finished checking temporal properties" not in log:
                raise RuntimeError(f"Missing temporal checks: {label}\n{log}")
            if (result.returncode == 0 and expected in log.splitlines()
                    and "Model checking completed. No error has been found." in log
                    and "Running breadth-first search" in log and "Error:" not in log):
                print(f"{label} PASS ({states} states, {generated} generated, queue empty)")
                return
        raise RuntimeError(f"Unexpected TLC result for {label}, exit {result.returncode}\n{log}")


def check(root, endpoint, baseline):
    jar = Path(os.environ.get("TLA2TOOLS_JAR") or shutil.which("tla2tools.jar") or "tla2tools.jar").resolve()
    if not jar.is_file() or hashlib.sha256(jar.read_bytes()).hexdigest() != (
        "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
    ):
        raise SystemExit("Missing or unexpected tla2tools.jar v1.7.4")
    compile_model(root, endpoint, FACTORY)
    compile_model(root, endpoint, CERTIFICATION)
    expanded = replace_once(MAIN, '{"a", "b"}', '{"a", "b", "c"}')
    expanded = replace_once(expanded, '"hiddenTest"}', '"hiddenTest", "lint"}')
    expanded = replace_once(expanded, "Limit = 3", "Limit = 4")
    run(root, jar, "protocol", FACTORY, MAIN, states=5561, generated=13906)
    run(root, jar, "examples", FACTORY, SPOTS, states=3216, generated=7755)
    run(root, jar, "expanded", FACTORY, expanded, states=24440, generated=77093)
    run(root, jar, "certification", CERTIFICATION, CERT, states=27652, generated=108943)
    for module, model in ADDITIONS.items():
        compile_model(root, endpoint, module)
        run(root, jar, module, module, CONFIGS[module], states=model.states, generated=model.generated)
    if baseline:
        return
    if target := os.environ.get("SWDF_MODEL_DIR"):
        Path(target).mkdir()
        for module in (FACTORY, CERTIFICATION, *ADDITIONS, "Apalache", "Variants"):
            shutil.copy(root / f"{module}.tla", target)

    for module, config, spots, witnesses, mutations in (
        (FACTORY, MAIN, SPOTS, WITNESSES, MUTATIONS),
        (CERTIFICATION, CERT, CERT, CERT_WITNESSES, CERT_MUTATIONS),
        *((name, CONFIGS[name], CONFIGS[name], m.witnesses, m.mutations) for name, m in ADDITIONS.items()),
    ):
        for label, predicate in witnesses.items():
            run(root, jar, label, module, spots, witness=predicate)
        for label, before, after, prop in mutations:
            category = "PROPERTY" if prop in ACTION_CHECKS or prop in LIVENESS else "INVARIANT"
            diagnostic = config.split("INVARIANTS")[0] + f"{category} {prop}\n"
            compile_model(root, endpoint, module, (before, after))
            run(root, jar, label, module, diagnostic, violation=prop)
        print(f"{module}: {len(witnesses)} witnesses reached, {len(mutations)} model mutations detected")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--quick", action="store_true", help="typecheck and simulate without TLC")
    mode.add_argument("--baseline", action="store_true", help="check unmodified models only")
    args = parser.parse_args()
    validate_configurations()
    if args.quick:
        quick()
    else:
        if not args.baseline:
            check_issue_coverage()
        with tempfile.TemporaryDirectory(prefix="swdf-quint-") as folder, compiler(Path(folder)) as endpoint:
            check(Path(folder), endpoint, args.baseline)
