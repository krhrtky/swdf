const { test } = require("node:test");
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const Ajv = require("ajv/dist/2020");
const fixture = require("./example.json");
const schema = require("./contract.schema.json");
const ajv = new Ajv({ strict: true, ownProperties: true }).addSchema(schema, "urn:swdf:v1");
const valid = ajv.getSchema("urn:swdf:v1");
const validOrder = ajv.getSchema("urn:swdf:v1#/$defs/order");

const canonical = (v) => JSON.stringify(v, (_, x) =>
  x && typeof x === "object" && !Array.isArray(x)
    ? Object.fromEntries(Object.keys(x).sort().map(k => [k, x[k]]))
    : x);
const digest = v => createHash("sha256").update(canonical(v)).digest("hex");
const subset = (xs, ys) => xs.every(x => ys.includes(x));
const same = (xs, ys) => xs.length === ys.length && new Set(xs).size === xs.length
  && new Set(ys).size === ys.length && subset(xs, ys);
const byId = (a, b) => a.id < b.id ? -1 : a.id > b.id ? 1 : 0;

function receiptDigest(proof) {
  const reports = proof.reports.map(r => ({ ...r, ran: [...r.ran].sort() })).sort(byId);
  return digest([proof.binding, reports, proof.positiveControl, [...proof.mutations].sort(byId)]);
}

function covered(criteria, plan) {
  const witnesses = Object.values(plan.mutations);
  return same(plan.tests.control, ["red-before", "good-reference", ...Object.keys(plan.mutations)])
    && witnesses.every(w => plan.tests[w.suite]?.includes(w.caseId))
    && criteria.every(c => witnesses.some(w => w.suite.endsWith("-" + c.id)));
}

function detects(plan, proof) {
  return proof.positiveControl === "PASS"
    && same(proof.mutations.map(m => m.id), Object.keys(plan.mutations))
    && proof.mutations.every(m => m.outcome === "KILLED"
      && canonical(m.detectedBy) === canonical(plan.mutations[m.id]));
}

function planned(q) {
  return q.issuedAt < q.expiresAt
    && new Set(q.schedule.map(s => s.id)).size === q.schedule.length
    && q.schedule.every(s => q.issuedAt <= s.start && s.start < s.deadline && s.deadline <= q.expiresAt);
}

function qualified(order, q, health) {
  const { now, monitorAt, runs } = health;
  if (health.state !== "HEALTHY" || !health.trustedClock || !health.evidenceAuthenticated) return false;
  if (now < q.issuedAt || now >= q.expiresAt || health.generation !== q.generation) return false;
  if (health.repo !== order.repo || health.target !== order.target ||
      health.configDigest !== q.configDigest || health.changeClass !== q.changeClass) return false;
  if (monitorAt < q.issuedAt || monitorAt > now || now - monitorAt >= q.maxGap) return false;
  const observed = new Map(runs.map(r => [r.id, r]));
  if (observed.size !== runs.length || !subset([...observed.keys()], q.schedule.map(s => s.id))) return false;
  return q.schedule.every(slot => {
    const r = observed.get(slot.id);
    if (!r) return now < slot.deadline;
    return r.authenticated && r.trigger === "SCHEDULED" && r.verdict === "PASS"
      && r.generation === q.generation && r.configDigest === q.configDigest
      && slot.start <= r.completedAt && r.completedAt < slot.deadline && r.completedAt <= now;
  });
}

function lookup(order, ledger) {
  if (!validOrder(order)) return "INVALID_ORDER";
  const row = ledger.find(r => r.repo === order.repo && r.workId === order.workId);
  if (!row) return "NEW";
  if (row.orderDigest !== digest(order)) return "KEY_CONFLICT";
  return row.result;
}

function gate(snapshot) {
  if (!valid(snapshot)) return "FORMAT";
  const { order: o, plan: p, candidate: c, proof: e, live: l } = snapshot;
  if (p.orderDigest !== digest(o)) return "ORDER";
  const expected = ["static", "regression", "runtime", "control",
    ...o.criteria.flatMap(({id}) => ["public-" + id, "private-" + id])];
  if (!same(Object.keys(p.tests), expected) || !covered(o.criteria, p) || !planned(p.qualification)) return "PLAN";
  if (!subset(o.files, p.allow) || !subset(c.modified, o.files)) return "SCOPE";
  if (p.policyDigest !== digest([p.orderDigest, p.profileDigest, p.allow, p.app, p.tests,
    p.mutations, p.inputs, p.epoch, p.qualification])) return "POLICY";
  if (!same(c.parents, [o.base]) || c.head === o.base) return "PARENT";
  if (!e.verified || e.binding !== digest([p.orderDigest, p.policyDigest, c.attempt, c.head, c.tree]))
    return "BINDING";
  if (!same(e.reports.map(r => r.id), expected)) return "REPORTS";
  if (e.reports.some(r => r.result !== "PASS" || !same(r.ran, p.tests[r.id]))) return "RESULT";
  if (!detects(p, e)) return "CAPABILITY";
  if (receiptDigest(e) !== l.receiptDigest) return "RECEIPT";
  if (l.epoch !== p.epoch || canonical(l.inputs) !== canonical(p.inputs)) return "STALE";
  if (l.repo !== o.repo || l.target !== o.target || l.base !== o.base ||
      l.pr !== c.pr || l.head !== c.head || l.tree !== c.tree) return "REF";
  if (!qualified(o, p.qualification, l.health)) return "QUALIFICATION";
  if (l.policyDigest !== p.policyDigest || l.app !== p.app || l.status !== "success" ||
      !l.strict || !l.protected || !l.eligible || !l.authorized || !l.withinBudget || !l.unspent)
    return "GUARD";
  return "ALLOW_INTENT";
}

test("G01 complete and repeatable", () => {
  assert.ok(valid(fixture), JSON.stringify(valid.errors));
  const copy = structuredClone(fixture);
  assert.equal(gate(copy), "ALLOW_INTENT");
  assert.equal(gate(copy), "ALLOW_INTENT");
  assert.deepEqual(copy, fixture);
});

test("G02 transport order is irrelevant", () => {
  const x = structuredClone(fixture);
  x.proof.reports.reverse();
  x.proof.mutations.reverse();
  x.proof.reports.forEach(r => r.ran.reverse());
  x.order = Object.fromEntries(Object.entries(x.order).reverse());
  assert.equal(gate(x), "ALLOW_INTENT");
});

const cases = [
  ["G03 unknown field", "FORMAT", x => x.order.autoMerge = true],
  ["G04 whitespace", "FORMAT", x => x.order.goal = " "],
  ["G05 traversal", "FORMAT", x => x.order.files = ["src/../x.ts"]],
  ["G06 empty requirements", "FORMAT", x => x.order.criteria = []],
  ["G07 invalid attempt", "FORMAT", x => x.candidate.attempt = 4],
  ["G08 changed intent", "ORDER", x => x.order.goal = "Always enable"],
  ["G09 duplicate criterion", "PLAN", x => {
    x.order.criteria[1].id = x.order.criteria[0].id;
    x.plan.orderDigest = digest(x.order);
  }],
  ["G10 deleted holdout on both sides", "PLAN", x => {
    delete x.plan.tests["private-AC-2"];
    x.proof.reports.pop();
  }],
  ["G11 changed outside order", "SCOPE", x => x.candidate.modified.push("src/other.ts")],
  ["G12 order outside policy", "SCOPE", x => x.plan.allow = ["src/other.ts"]],
  ["G13 extra parent", "PARENT", x => x.candidate.parents.push("f".repeat(40))],
  ["G14 old attempt", "BINDING", x => x.candidate.attempt--],
  ["G15 self-attested or missing artifact", "BINDING", x => x.proof.verified = false],
  ["G16 changed candidate and remote", "BINDING", x => x.live.head = x.candidate.head = "f".repeat(40)],
  ["G17 missing report", "REPORTS", x => x.proof.reports.pop()],
  ["G18 duplicate replacing missing", "REPORTS", x => x.proof.reports[1] = x.proof.reports[0]],
  ["G19 zero tests", "RESULT", x => x.proof.reports[0].ran = []],
  ["G20 equal count wrong case", "RESULT", x => x.proof.reports[0].ran[0] = "bogus"],
  ["G21 empty planned suite", "FORMAT", x => x.plan.tests.runtime = []],
  ["G22 missing verdict", "FORMAT", x => delete x.proof.reports[0].result],
  ["G23 missing artifact", "FORMAT", x => delete x.proof.reports[0].artifact],
  ["G24 new policy", "GUARD", x => x.live.policyDigest = "e".repeat(64)],
  ["G25 wrong app", "GUARD", x => x.live.app++],
  ["G26 unknown guard", "FORMAT", x => delete x.live.strict],
  ["G27 duplicate observation", "FORMAT", x => x.proof.reports[0].ran.push("type")],
];
for (const [name, expected, change] of cases) {
  test(name, () => {
    const x = structuredClone(fixture);
    change(x);
    assert.equal(gate(x), expected);
  });
}

test("G28 each required report and its cases are mandatory", () => {
  for (const [i, report] of fixture.proof.reports.entries()) {
    for (const result of ["FAIL", "SKIP", "ERROR", "TIMEOUT", "FLAKY", "UNKNOWN"]) {
      const x = structuredClone(fixture);
      x.proof.reports[i].result = result;
      assert.equal(gate(x), "RESULT", report.id + "/" + result);
    }
    for (const key of report.ran) {
      const x = structuredClone(fixture);
      x.proof.reports[i].ran = report.ran.filter(k => k !== key);
      assert.equal(gate(x), "RESULT", report.id + "/" + key);
    }
  }
});

test("G29 every remote reference is binding", () => {
  for (const [key, value] of Object.entries({
    repo: 102, target: "release", pr: 19, base: "e".repeat(40), head: "f".repeat(40), tree: "9".repeat(40)
  })) {
    const x = structuredClone(fixture);
    x.live[key] = value;
    assert.equal(gate(x), "REF", key);
  }
});

test("G30 GitHub green alone never suffices", () => {
  for (const key of ["protected", "strict", "eligible", "withinBudget", "authorized", "unspent"]) {
    const x = structuredClone(fixture);
    x.live[key] = false;
    assert.equal(gate(x), "GUARD", key);
  }
  for (const status of ["skipped", "neutral", "pending", "error", "failure", "unknown"]) {
    const x = structuredClone(fixture);
    x.live.status = status;
    assert.equal(gate(x), "GUARD", status);
  }
});

test("G31 paging oracle rejects known defects and accepts a valid alternative", () => {
  const pages = Array.from({ length: 20 }, (_, i) => i + 1);
  const domain = pages.flatMap(n => pages.slice(0, n).map(p => [p, n]));
  const errors = fn => domain.filter(([p, n]) => fn(p, n) !== pages.slice(0, n).includes(p + 1)).length;
  const reference = (p, n) => p < n;
  const badBoundary = (p, n) => p <= n;
  const alwaysOff = () => false;
  assert.equal(domain.length, 210);
  assert.equal(errors(reference), 0);
  assert.equal(errors((p, n) => p !== n), 0);
  assert.equal(errors(badBoundary), 20);
  assert.equal(errors(alwaysOff), 190);
  assert.equal(errors((p, n) => !(p === 2 && n === 2)), 19);
  for (const [id, suite, caseId, page, expected, mutant] of [
    ["bad-boundary", "private-AC-1", "last-twenty", 20, false, badBoundary],
    ["always-off", "private-AC-2", "penultimate", 19, true, alwaysOff],
  ]) {
    assert.deepEqual(fixture.plan.mutations[id], { suite, caseId });
    assert.equal(reference(page, 20), expected);
    assert.equal(mutant(page, 20), !expected);
  }
});

test("G32 removing a case from both plan and report invalidates approval", () => {
  const x = structuredClone(fixture);
  x.plan.tests.runtime.pop();
  x.proof.reports.find(r => r.id === "runtime").ran.pop();
  assert.equal(gate(x), "POLICY");
});

test("G33 substituted artifact breaks the trusted receipt", () => {
  const x = structuredClone(fixture);
  x.proof.reports[0].artifact = "a".repeat(64);
  assert.equal(gate(x), "RECEIPT");
});

test("G34 repeated submissions observe the stored result, including unknown outcomes", () => {
  const { order, plan } = fixture;
  assert.equal(lookup(order, []), "NEW");
  for (const phase of ["BUILD", "PUBLISHED", "ISSUED", "UNKNOWN", "HELD", "MERGED", "INCIDENT"]) {
    const result = { phase, auditRef: "audit-17" };
    const ledger = [{ repo: order.repo, workId: order.workId, orderDigest: plan.orderDigest, result }];
    const original = structuredClone(ledger);
    assert.deepEqual(lookup(order, ledger), result);
    assert.deepEqual(lookup(structuredClone(order), ledger), result);
    assert.equal(lookup({ ...order, goal: "new goal" }, ledger), "KEY_CONFLICT");
    assert.deepEqual(ledger, original);
  }
});

test("G35 approval and evidence cannot come from the submitter", () => {
  assert.equal(lookup(fixture, []), "INVALID_ORDER");
  for (const field of ["plan", "candidate", "proof", "live"]) {
    assert.equal(lookup({ ...fixture.order, [field]: fixture[field] }, []), "INVALID_ORDER");
  }
});

test("G36 a single parent must equal the approved base", () => {
  const x = structuredClone(fixture);
  x.candidate.parents = ["f".repeat(40)];
  assert.notEqual(x.candidate.parents[0], x.order.base);
  assert.equal(gate(x), "PARENT");
});

function withReceipt(change) {
  const x = structuredClone(fixture);
  change(x.proof);
  x.live.receiptDigest = receiptDigest(x.proof);
  return x;
}

test("G37 a broken positive control cannot certify a verifier", () => {
  for (const result of ["FAIL", "ERROR", "SKIP", "TIMEOUT", "UNKNOWN"]) {
    assert.equal(gate(withReceipt(e => e.positiveControl = result)), "CAPABILITY", result);
  }
});

test("G38 survival and inconclusive runs are never kills", () => {
  for (const outcome of ["SURVIVED", "ERROR", "SKIP", "TIMEOUT", "UNKNOWN"]) {
    const x = withReceipt(e => e.mutations[0].outcome = outcome);
    assert.equal(gate(x), "CAPABILITY", outcome);
  }
});

test("G39 only the planned assertion counts as a kill", () => {
  for (const witness of [null, { suite: "private-AC-1", caseId: "single" },
    { suite: "public-AC-1", caseId: "last-twenty" }]) {
    const x = withReceipt(e => e.mutations[0].detectedBy = witness);
    assert.equal(gate(x), "CAPABILITY");
  }
});

test("G40 all planned mutants must be accounted for exactly once", () => {
  for (const change of [
    e => e.mutations.pop(),
    e => e.mutations.length = 0,
    e => e.mutations[1] = e.mutations[0],
    e => e.mutations.push({ ...e.mutations[0], id: "extra" }),
  ]) assert.equal(gate(withReceipt(change)), "CAPABILITY");
});

test("G41 every criterion needs a reachable, planned mutation witness", () => {
  for (const change of [
    p => p.mutations["bad-boundary"].caseId = "missing",
    p => p.mutations["always-off"] = p.mutations["bad-boundary"],
    p => p.tests.control.pop(),
  ]) {
    const x = structuredClone(fixture);
    change(x.plan);
    assert.equal(gate(x), "PLAN");
  }
});

test("G42 re-read every input after a successful decision", () => {
  for (const key of ["spec", "tests", "verifier", "dependencies", "environment"]) {
    const x = structuredClone(fixture);
    assert.equal(gate(x), "ALLOW_INTENT");
    x.live.inputs[key] = "f".repeat(64);
    assert.equal(gate(x), "STALE", key);
    delete x.live.inputs[key];
    assert.equal(gate(x), "FORMAT", key);
  }
});

test("G43 restoring bytes cannot revive a revoked approval", () => {
  const x = structuredClone(fixture);
  assert.equal(gate(x), "ALLOW_INTENT");
  x.live.epoch++;
  assert.equal(gate(x), "STALE");
});

test("G44 an altered mutation artifact invalidates the stored receipt", () => {
  const x = structuredClone(fixture);
  x.proof.mutations[0].artifact = "d".repeat(64);
  assert.equal(gate(x), "RECEIPT");
});

test("G45 changing the approved input list or witness requires new approval", () => {
  for (const change of [
    p => p.mutations["bad-boundary"].caseId = "single",
    p => p.inputs.verifier = "f".repeat(64),
    p => p.epoch++,
  ]) {
    const x = structuredClone(fixture);
    change(x.plan);
    assert.equal(gate(x), "POLICY");
  }
});

function healthGate(changes) {
  const x = structuredClone(fixture);
  return gate({ ...x, live: { ...x.live, health: { ...x.live.health, ...changes } } });
}

const qualification = fixture.plan.qualification;
const firstRun = fixture.live.health.runs[0];
const secondRun = { ...firstRun, id: "slot-2", completedAt: 1800002099 };

test("G46 qualification lifetime includes issuance and excludes expiry", () => {
  const { issuedAt, expiresAt } = qualification;
  const runs = [firstRun, secondRun];
  assert.equal(healthGate({ now: issuedAt, monitorAt: issuedAt, runs: [] }), "ALLOW_INTENT");
  assert.equal(healthGate({ now: issuedAt - 1, monitorAt: issuedAt - 1, runs: [] }), "QUALIFICATION");
  assert.equal(healthGate({ now: expiresAt - 1, monitorAt: expiresAt - 1, runs }), "ALLOW_INTENT");
  assert.equal(healthGate({ now: expiresAt, monitorAt: expiresAt - 1, runs }), "QUALIFICATION");
});

test("G47 an untrusted clock or unauthenticated monitor never authorizes a write", () => {
  assert.equal(healthGate({ trustedClock: false }), "QUALIFICATION");
  assert.equal(healthGate({ evidenceAuthenticated: false }), "QUALIFICATION");
  assert.equal(healthGate({ monitorAt: undefined }), "FORMAT");
});

test("G48 an older or reissued qualification cannot serve the pinned order", () => {
  for (const generation of [2, 4]) assert.equal(healthGate({ generation }), "QUALIFICATION");
});

test("G49 the sender expires a silent monitor without a stop notification", () => {
  const { now } = fixture.live.health;
  const issuedAt = qualification.issuedAt;
  assert.equal(healthGate({ now: issuedAt, monitorAt: issuedAt - 1, runs: [] }), "QUALIFICATION");
  assert.equal(healthGate({ monitorAt: now - qualification.maxGap + 1 }), "ALLOW_INTENT");
  assert.equal(healthGate({ monitorAt: now - qualification.maxGap }), "QUALIFICATION");
  assert.equal(healthGate({ monitorAt: now + 1 }), "QUALIFICATION");
});

test("G50 a missing scheduled run blocks at its deadline with a fresh monitor", () => {
  const now = qualification.schedule[1].deadline;
  assert.equal(healthGate({ now: now - 1 }), "ALLOW_INTENT");
  assert.equal(healthGate({ now }), "QUALIFICATION");
  assert.equal(healthGate({ now, monitorAt: now - qualification.maxGap }), "QUALIFICATION");
  assert.equal(healthGate({ now, runs: [secondRun, firstRun] }), "ALLOW_INTENT");
});

test("G51 a successful manual or unrelated run cannot fill a missed slot", () => {
  for (const change of [{ trigger: "MANUAL" }, { generation: 2 }, { configDigest: "a".repeat(64) },
    { authenticated: false }, { verdict: "FAIL" }, { verdict: "UNKNOWN" }]) {
    assert.equal(healthGate({ runs: [{ ...firstRun, ...change }] }), "QUALIFICATION");
  }
});

test("G52 all non-healthy states veto an otherwise authorized write", () => {
  for (const state of ["UNQUALIFIED", "REQUALIFYING", "DEGRADED", "UNKNOWN", "SUSPENDED"]) {
    assert.equal(healthGate({ state }), "QUALIFICATION", state);
  }
});

test("G53 the qualification is scoped to repo, branch, class and configuration", () => {
  for (const change of [{ repo: 102 }, { target: "release" }, { changeClass: "other" },
    { configDigest: "f".repeat(64) }]) assert.equal(healthGate(change), "QUALIFICATION");
});

test("G54 late, premature, future, extra or duplicate receipts cannot qualify", () => {
  assert.equal(healthGate({ runs: [{ ...firstRun, completedAt: 1800000300 }] }), "ALLOW_INTENT");
  for (const runs of [[{ ...firstRun, completedAt: 1800000600 }],
    [{ ...firstRun, completedAt: 1800000299 }], [firstRun, secondRun],
    [firstRun, { ...firstRun, id: "unknown" }], [firstRun, firstRun]]) {
    assert.equal(healthGate({ runs }), "QUALIFICATION");
  }
});

test("G55 the approved schedule cannot be emptied, duplicated or silently relaxed", () => {
  for (const [change, verdict] of [
    [q => q.schedule = [], "FORMAT"], [q => q.maxGap = 0, "FORMAT"],
    [q => q.schedule[1].id = "slot-1", "PLAN"],
    [q => q.schedule[0].start = q.schedule[0].deadline, "PLAN"],
    [q => q.expiresAt = q.issuedAt, "PLAN"],
    [q => q.maxGap++, "POLICY"], [q => q.schedule.pop(), "POLICY"],
  ]) {
    const x = structuredClone(fixture);
    change(x.plan.qualification);
    assert.equal(gate(x), verdict);
  }
});
