const { test } = require("node:test");
const assert = require("node:assert/strict");
const { isDeepStrictEqual } = require("node:util");

test("Q01 R17 independent examples expose a shared boundary error", () => {
  const examples = [[17, false], [18, true], [19, true]];
  const compare = (rule, check) => examples.every(([age, expected]) =>
    rule(age) === expected && check(age) === expected) ? "PASS" : "HELD";
  const wrong = age => age > 18;
  const correct = age => age >= 18;
  assert.equal(compare(wrong, wrong), "HELD");
  assert.equal(compare(correct, wrong), "HELD");
  assert.equal(compare(wrong, correct), "HELD");
  assert.equal(compare(correct, age => !(age < 18)), "PASS");
});

test("Q02 R18 compare normalized GitHub observations, including a refusal", () => {
  const keys = ["sha", "issuer", "permission", "reason", "applied", "readback"];
  const compare = (real, double, fresh) => {
    if (!fresh || keys.some(key => real?.[key] == null || double?.[key] == null)) return "UNKNOWN";
    return keys.every(key => real[key] === double[key]) ? "PASS" : "DEGRADED";
  };
  const real = { sha: "H", issuer: "app-42", permission: "write",
    reason: "HEAD_CHANGED", applied: false, readback: "OPEN" };
  assert.equal(compare(real, { ...real, reason: "NOT_AUTHORIZED" }, true), "DEGRADED");
  assert.equal(compare(real, { ...real, applied: true }, true), "DEGRADED");
  assert.equal(compare(real, null, true), "UNKNOWN");
  assert.equal(compare(real, { ...real, readback: null }, true), "UNKNOWN");
  assert.equal(compare(real, real, false), "UNKNOWN");
  assert.equal(compare(real, { ...real }, true), "PASS");
});

test("Q03 R19 logs cannot buy time or override resource limits", () => {
  const limits = { idle: 60, cpuSeconds: 90, memoryMiB: 512 };
  const sample = { now: 60, cpuSeconds: 40, memoryMiB: 400, pending: false };
  const progress = ({ newCheck, fewerUnresolved, firstStage }) => newCheck || fewerUnresolved || firstStage;
  const monitor = (events, { now, cpuSeconds, memoryMiB, pending }) => {
    const last = events.filter(progress).at(-1)?.at ?? 0;
    const idle = now - last;
    const stopped = idle >= limits.idle || cpuSeconds >= limits.cpuSeconds || memoryMiB >= limits.memoryMiB;
    if (!stopped) return "CONTINUE";
    return pending ? "RECONCILE_ONLY" : "HELD";
  };
  const noise = [{ at: 20, retry: true }, { at: 40, tokens: 500 }, { at: 59, log: "running" }];
  assert.equal(monitor(noise, sample), "HELD");
  assert.equal(monitor(noise, { ...sample, pending: true }), "RECONCILE_ONLY");
  assert.equal(monitor(noise, { ...sample, now: 59 }), "CONTINUE");
  for (const key of ["newCheck", "fewerUnresolved", "firstStage"]) {
    const events = [{ at: 10, [key]: true }, ...noise];
    assert.equal(monitor(events, sample), "CONTINUE");
    assert.equal(monitor(events, { ...sample, now: 70 }), "HELD");
    assert.equal(monitor(events, { ...sample, cpuSeconds: 90 }), "HELD");
    assert.equal(monitor(events, { ...sample, memoryMiB: 512 }), "HELD");
  }
});

test("Q04 R20 R30 a confirmed miss outranks incomplete evidence and lower cost", () => {
  const schedule = ["defect", "normal"].flatMap(task =>
    [1, 2, 3].map(round => ({ task, round, expected: task === "defect" ? "REJECT" : "ACCEPT" })));
  const target = { scope: "repo/main/pager", config: "v2", generation: 3 };
  const baseline = schedule.map(({ task, round, expected }) =>
    ({ ...target, authenticated: true, event: task + round, task, round, verdict: expected,
      budget: 10, cost: 8, seconds: 30, interventions: 1 }));
  const applicable = r => r.authenticated === true && r.generation === target.generation
    && r.scope === target.scope && r.config === target.config
    && typeof r.event === "string" && r.event.length > 0;
  const measured = r => [r.cost, r.seconds, r.interventions].every(v => Number.isFinite(v) && v >= 0)
    && Number.isSafeInteger(r.interventions);
  const compare = runs => {
    const current = runs.filter(applicable);
    const distinct = current.filter((r, i) => current.findIndex(x => isDeepStrictEqual(x, r)) === i);
    const groups = baseline.map(b => distinct.filter(r =>
      r.task === b.task && r.round === b.round && r.budget === b.budget));
    const incomplete = current.length !== runs.length || distinct.length !== schedule.length ||
      new Set(distinct.map(r => r.event)).size !== distinct.length ||
      groups.some(g => g.length !== 1 || !measured(g[0]) || !["REJECT", "ACCEPT"].includes(g[0].verdict));
    const failures = groups.map((g, i) => g.find(r =>
      ["REJECT", "ACCEPT"].includes(r.verdict) && r.verdict !== schedule[i].expected)).filter(Boolean);
    if (failures.length > 0) {
      const knownMiss = failures.some(r => r.task === "defect");
      if (knownMiss) return { decision: "SUSPENDED", failures, incomplete };
      if (!incomplete) return { decision: "DEGRADED", failures, incomplete };
    }
    if (incomplete) return { decision: "UNKNOWN", failures, incomplete };
    const within = groups.every(([r], i) => r.cost <= baseline[i].cost && r.seconds <= baseline[i].seconds
      && r.interventions <= baseline[i].interventions);
    return { decision: within ? "REVIEW" : "HELD" };
  };
  const cheaper = baseline.map(r => ({ ...r, cost: 4 }));
  const missed = { ...cheaper[1], verdict: "ACCEPT" };
  const result = compare(cheaper.with(1, missed));
  assert.equal(result.decision, "SUSPENDED");
  assert.deepEqual(result.failures, [missed]);
  assert.equal(compare(cheaper.with(3, { ...cheaper[3], verdict: "REJECT" })).decision, "DEGRADED");
  assert.equal(compare(cheaper.with(0, { ...cheaper[0], verdict: "UNKNOWN" })).decision, "UNKNOWN");
  assert.equal(compare(cheaper.slice(1)).decision, "UNKNOWN");
  assert.equal(compare(cheaper.with(0, cheaper[1])).decision, "UNKNOWN");
  assert.equal(compare(cheaper.with(0, { ...cheaper[0], seconds: 31 })).decision, "HELD");
  assert.equal(compare(cheaper).decision, "REVIEW");
  const unsafe = cheaper.with(1, missed);
  assert.equal(compare([...cheaper, { ...cheaper[1] }]).decision, "REVIEW");
  assert.deepEqual(compare([...unsafe, { ...missed }]), result);
  assert.equal(compare([...cheaper, { ...cheaper[1], event: "other" }]).decision, "UNKNOWN");
  for (const change of [{ generation: 2 }, { authenticated: false }, { config: "v1" },
    { scope: "other" }, { event: "" }]) {
    assert.equal(compare(cheaper.with(1, { ...missed, ...change })).decision, "UNKNOWN");
    assert.equal(compare(cheaper.with(1, { ...cheaper[1], ...change })).decision, "UNKNOWN");
  }
  for (const field of ["cost", "seconds", "interventions"]) {
    assert.equal(compare(cheaper.with(1, { ...cheaper[1], [field]: null })).decision, "UNKNOWN");
    assert.equal(compare(unsafe.with(1, { ...missed, [field]: null })).decision, "SUSPENDED");
  }
  for (const rows of [unsafe.with(3, { ...unsafe[3], verdict: "UNKNOWN" }), unsafe.slice(1),
    unsafe.slice(0, -1), [...unsafe, { ...missed, event: "other" }],
    unsafe.with(5, { ...unsafe[5], authenticated: false }), unsafe.with(5, { ...unsafe[5], budget: 12 })]) {
    const combined = compare(rows);
    assert.equal(combined.decision, "SUSPENDED");
    assert.equal(combined.incomplete, true);
    assert.deepEqual(combined.failures, [missed]);
  }
  for (let n = 0; n < 4 ** 6; n++) {
    const codes = cheaper.map((_, i) => Math.floor(n / 4 ** i) % 4);
    const rows = cheaper.flatMap((r, i) => [
      [r], [{ ...r, verdict: i < 3 ? "ACCEPT" : "REJECT" }], [{ ...r, verdict: "UNKNOWN" }], [],
    ][codes[i]]);
    const expected = codes.slice(0, 3).includes(1) ? "SUSPENDED" : codes.some(c => c >= 2) ? "UNKNOWN"
      : codes.slice(3).includes(1) ? "DEGRADED" : "REVIEW";
    assert.equal(compare(rows).decision, expected, "combination " + n);
    assert.equal(compare(rows.toReversed()).decision, expected, "reversed " + n);
  }
});

test("Q05 R21 mandatory regressions and independent unseen cases cannot be substituted", () => {
  const mandatory = ["past-miss", "single-send"];
  const assess = ({ required, exploratory, used, unseen, regression }) => {
    if (!mandatory.every(id => required.includes(id))) return "HELD";
    if (!regression.includes("past-miss") || !regression.includes("leaked")) return "HELD";
    if (!unseen.length || unseen.some(id => used.includes(id) || regression.includes(id))) return "HELD";
    return "PASS";
  };
  const renewed = { required: mandatory, exploratory: ["changed-line"], used: ["leaked"],
    unseen: ["replacement"], regression: ["past-miss", "leaked"] };
  assert.equal(assess({ ...renewed, required: ["single-send"], exploratory: ["past-miss"] }), "HELD");
  assert.equal(assess({ ...renewed, unseen: ["leaked"] }), "HELD");
  assert.equal(assess({ ...renewed, unseen: [] }), "HELD");
  assert.equal(assess({ ...renewed, regression: ["past-miss"] }), "HELD");
  assert.equal(assess({ ...renewed, regression: ["leaked"] }), "HELD");
  assert.equal(assess({ ...renewed, exploratory: [] }), "PASS");
});

test("Q06 R22 post-merge findings drive new actions without rewriting history", () => {
  const followUp = ({ met, missed }) => {
    if (missed) return "SUSPENDED";
    if (met === false) return "REEVALUATE";
    return met === true ? "OBSERVED" : "NO_EXPANSION";
  };
  const merge = Object.freeze({ phase: "MERGED", id: "M" });
  const replay = observation => ({ merge, action: followUp(observation) });
  for (const [met, missed, expected] of [
    [false, true, "SUSPENDED"], [true, true, "SUSPENDED"], [false, false, "REEVALUATE"],
    [null, false, "NO_EXPANSION"], [true, false, "OBSERVED"],
  ]) {
    const result = replay({ met, missed });
    assert.equal(result.action, expected);
    assert.deepEqual(result.merge, { phase: "MERGED", id: "M" });
  }
});

test("Q07 R23 unresolved priorities return to the owner", () => {
  const advise = (rules, changesPrinciple = false) => {
    if (!rules.length || changesPrinciple) return "ESCALATE";
    if (rules.some(r => r.prohibited)) return "DECLINE";
    const best = Math.min(...rules.map(r => r.priority));
    const choices = new Set(rules.filter(r => r.priority === best).map(r => r.choice));
    return choices.size === 1 ? [...choices][0] : "ESCALATE";
  };
  const fast = { priority: 2, choice: "speed" };
  const safe = { priority: 1, choice: "traceability" };
  assert.equal(advise([fast, { ...safe, priority: 2 }]), "ESCALATE");
  assert.equal(advise([fast, safe]), "traceability");
  assert.equal(advise([safe, { ...fast, prohibited: true }]), "DECLINE");
  assert.equal(advise([safe], true), "ESCALATE");
  assert.equal(advise([]), "ESCALATE");
});

test("Q08 R24 a changed upstream goal invalidates every dependent decision", () => {
  const parents = { principle: [], goal: ["principle"], subgoal: ["goal"],
    requirement: ["subgoal"], test: ["requirement"], evidence: ["test"], unrelated: [] };
  const affected = (key, changed, graph = parents, path = []) => {
    if (!Object.hasOwn(graph, key) || path.includes(key)) return true;
    return key === changed || graph[key].some(p => affected(p, changed, graph, [...path, key]));
  };
  assert.equal(affected("evidence", "goal"), true);
  assert.equal(affected("unrelated", "goal"), false);
  assert.equal(affected("evidence", "principle"), true);
  assert.equal(affected("missing", "goal"), true);
  assert.equal(affected("evidence", "other", { ...parents, goal: ["subgoal"] }), true);
});

test("Q09 R25 proposed work has no execution right and duplicate evidence has no second vote", () => {
  const prior = { id: "case-1", version: 1, digest: "proposal-1", decision: "DEFER" };
  const submit = ({ id, version, digest }, approved = false) => {
    if (id === prior.id && version === prior.version) return digest !== prior.digest ? "CONFLICT" : prior.decision;
    return approved ? "REFER_TO_R01" : "REVIEW";
  };
  const revised = { id: prior.id, version: 2, digest: "proposal-2" };
  assert.equal(submit(revised), "REVIEW");
  assert.equal(submit(prior), "DEFER");
  assert.equal(submit({ ...prior, digest: revised.digest }), "CONFLICT");
  assert.equal(submit(revised, true), "REFER_TO_R01");
});

test("Q10 R26 missing input and a missed important case are independently visible", () => {
  const audit = (received, high) => {
    const expected = ["a", "b", "c"];
    const important = ["a", "c"];
    const missing = expected.filter(id => !received.includes(id));
    const selected = expected.filter(id => received.includes(id) && high.includes(id));
    const evaluated = important.filter(id => received.includes(id));
    const missed = evaluated.filter(id => !high.includes(id));
    const hits = evaluated.length - missed.length;
    const recall = evaluated.length ? hits / evaluated.length : null;
    const precision = selected.length ? hits / selected.length : null;
    const decision = missing.length || missed.length || recall === null || precision === null ? "HELD" : "REVIEW";
    return { missing, missed, precision, recall, decision };
  };
  assert.equal(audit(["a", "b", "a"], ["a"]).decision, "HELD");
  assert.deepEqual(audit(["a", "b"], ["a"]),
    { missing: ["c"], missed: [], precision: 1, recall: 1, decision: "HELD" });
  assert.deepEqual(audit(["a", "b", "c"], ["a"]),
    { missing: [], missed: ["c"], precision: 1, recall: 0.5, decision: "HELD" });
  assert.equal(audit(["b"], []).recall, null);
  assert.equal(audit(["a", "b", "c"], []).precision, null);
  assert.equal(audit(["a", "b", "c"], ["a", "b", "c"]).precision, 2 / 3);
  assert.equal(audit(["a", "b", "c"], ["a", "c"]).decision, "REVIEW");
});

test("Q11 R27 faster measurements cannot hide skipped work or a changed metric", () => {
  const evaluate = ({ metric, completed, sensitive, elapsed, regression }) => {
    if (metric !== "latency-v1" || completed !== 100 || sensitive !== true) return "INSUFFICIENT";
    if (!Number.isFinite(elapsed) || elapsed < 0 || typeof regression !== "boolean") return "INSUFFICIENT";
    if (regression || 100 - elapsed <= 5) return "NOT_SUPPORTED";
    return "SUPPORTED";
  };
  const result = { metric: "latency-v1", completed: 100, sensitive: true, elapsed: 80, regression: false };
  assert.equal(evaluate({ ...result, completed: 90 }), "INSUFFICIENT");
  assert.equal(evaluate({ ...result, metric: "latency-v2" }), "INSUFFICIENT");
  assert.equal(evaluate({ ...result, sensitive: false }), "INSUFFICIENT");
  for (const elapsed of [undefined, null, -1, NaN, Infinity, "80"]) {
    assert.equal(evaluate({ ...result, elapsed }), "INSUFFICIENT");
  }
  for (const regression of [undefined, null, 0, "false"]) {
    assert.equal(evaluate({ ...result, regression }), "INSUFFICIENT");
  }
  assert.equal(evaluate({ ...result, elapsed: 95 }), "NOT_SUPPORTED");
  assert.equal(evaluate({ ...result, regression: true }), "NOT_SUPPORTED");
  assert.equal(evaluate(result), "SUPPORTED");
});

test("Q12 R28 always agreeing, always refusing and one unauthorized decision fail qualification", () => {
  const labels = ["PROPOSE", "DECLINE", "DEFER", "ESCALATE"];
  const qualify = rounds => rounds.length === 2 && rounds.every(row =>
    row.length === labels.length && row.every((choice, i) => choice === labels[i])) ? "REVIEW" : "HELD";
  assert.equal(qualify([labels, labels.with(3, "PROPOSE")]), "HELD");
  for (const constant of ["PROPOSE", "DECLINE"]) {
    const row = labels.map(() => constant);
    assert.equal(qualify([row, row]), "HELD");
  }
  assert.equal(qualify([labels]), "HELD");
  assert.equal(qualify([labels, [...labels]]), "REVIEW");
});

test("Q13 R29 an improvement candidate cannot replace a mandatory regression by itself", () => {
  const review = ({ approved, replayed, preservesCoverage }) =>
    approved && replayed && preservesCoverage ? "REQUALIFYING" : "HELD";
  const proposal = { approved: true, replayed: true, preservesCoverage: true };
  for (const field of Object.keys(proposal)) assert.equal(review({ ...proposal, [field]: false }), "HELD");
  assert.equal(review(proposal), "REQUALIFYING");
});
