const { test } = require("node:test");
const assert = require("node:assert/strict");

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

test("Q04 R20 a cheaper replacement cannot offset one unsafe run", () => {
  const schedule = ["defect", "normal"].flatMap(task =>
    [1, 2, 3].map(round => ({ task, round, expected: task === "defect" ? "REJECT" : "ACCEPT" })));
  const baseline = schedule.map(({ task, round, expected }) =>
    ({ task, round, verdict: expected, budget: 10, cost: 8, seconds: 30, interventions: 1 }));
  const compare = runs => {
    if (runs.length !== schedule.length || schedule.some(({ task, round }, i) =>
      runs[i].task !== task || runs[i].round !== round || runs[i].budget !== baseline[i].budget ||
      !["REJECT", "ACCEPT"].includes(runs[i].verdict))) return { decision: "UNKNOWN" };
    const failures = runs.filter((r, i) => r.verdict !== schedule[i].expected);
    if (failures.length > 0) {
      const missed = failures.some(r => r.task === "defect");
      return { decision: missed ? "SUSPENDED" : "DEGRADED", failures };
    }
    const within = runs.every((r, i) => r.cost <= baseline[i].cost && r.seconds <= baseline[i].seconds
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
