const { run } = require("node:test");
const { readFileSync, writeFileSync, mkdtempSync, rmSync, copyFileSync } = require("node:fs");
const { join } = require("node:path");
const { tmpdir } = require("node:os");
const assert = require("node:assert/strict");

const contract = [
  ["M01 ignore remote head", "l.head !== c.head || ", "", ["G29"], "REF"],
  ["M02 ignore policy", "l.policyDigest !== p.policyDigest || ", "", ["G24"], "GUARD"],
  ["M03 ignore receipt", "receiptDigest(e) !== l.receiptDigest", "false", ["G33", "G44"], "RECEIPT"],
  ["M04 count parents only", "!same(c.parents, [o.base])", "c.parents.length !== 1", ["G36"], "PARENT"],
  ["M05 ignore positive control", 'proof.positiveControl === "PASS"', "true", ["G37"], "CAPABILITY"],
  ["M06 accept survivor", 'm.outcome === "KILLED"', "true", ["G38"], "CAPABILITY"],
  ["M07 accept wrong witness", "canonical(m.detectedBy) === canonical(plan.mutations[m.id])",
    "true", ["G39"], "CAPABILITY"],
  ["M08 accept missing mutant", "same(proof.mutations.map(m => m.id), Object.keys(plan.mutations))",
    "true", ["G40"], "CAPABILITY"],
  ["M09 ignore current inputs", "canonical(l.inputs) !== canonical(p.inputs)", "false", ["G42"], "STALE"],
  ["M10 revive revoked evidence", "l.epoch !== p.epoch", "false", ["G43"], "STALE"],
  ["M11 accept self-attestation", "!e.verified || ", "", ["G15"], "BINDING"],
  ["M12 reuse merge right", " || !l.unspent", "", ["G30"], "GUARD"],
  ["M13 include expiry", "now >= q.expiresAt", "now > q.expiresAt", ["G46"], "QUALIFICATION"],
  ["M14 trust unknown time", "!health.trustedClock", "false", ["G47"], "QUALIFICATION"],
  ["M15 reuse qualification", "health.generation !== q.generation", "false", ["G48"], "QUALIFICATION"],
  ["M16 include monitor limit", "now - monitorAt >= q.maxGap", "now - monitorAt > q.maxGap", ["G49"], "QUALIFICATION"],
  ["M17 delay missing run", "now < slot.deadline", "now <= slot.deadline", ["G50"], "QUALIFICATION"],
  ["M18 accept manual run", 'r.trigger === "SCHEDULED"', "true", ["G51"], "QUALIFICATION"],
  ["M19 ignore suspension", 'health.state !== "HEALTHY"', "false", ["G52"], "QUALIFICATION"],
  ["M20 ignore class", "health.changeClass !== q.changeClass", "false", ["G53"], "QUALIFICATION"],
  ["M21 accept late receipt", "r.completedAt < slot.deadline", "r.completedAt <= slot.deadline", ["G54"], "QUALIFICATION"],
  ["M22 reuse old run", "r.generation === q.generation", "true", ["G51"], "QUALIFICATION"],
];

const qualification = [
  ["M23 accept shared error", "rule(age) === expected && check(age) === expected",
    "rule(age) === check(age)", ["Q01"], "HELD", "PASS"],
  ["M24 ignore refusal reason", "real[key] === double[key]",
    "key === 'reason' || real[key] === double[key]", ["Q02"], "DEGRADED", "PASS"],
  ["M25 ignore stalled worker", "idle >= limits.idle", "false", ["Q03"], "HELD", "CONTINUE"],
  ["M26 allow one miss", "failures.length > 0", "failures.length > 1", ["Q04"], "SUSPENDED", "REVIEW"],
  ["M27 substitute exploratory coverage", "required.includes(id)",
    "required.includes(id) || exploratory.includes(id)", ["Q05"], "HELD", "PASS"],
  ["M28 ignore escaped defect", "if (missed)", "if (false)", ["Q06"], "SUSPENDED", "REEVALUATE"],
  ["M29 mask a miss", "if (knownMiss)", "if (knownMiss && !incomplete)", ["Q04"], "SUSPENDED", "UNKNOWN"],
  ["M30 break priority ties silently", "choices.size === 1", "choices.size >= 1", ["Q07"], "ESCALATE", "speed"],
  ["M31 inspect direct changes only", "graph[key].some(p => affected(p, changed, graph, [...path, key]))",
    "graph[key].includes(changed)", ["Q08"], true, false],
  ["M32 bypass proposal approval", "approved ? \"REFER_TO_R01\"", "true ? \"REFER_TO_R01\"",
    ["Q09"], "REVIEW", "REFER_TO_R01"],
  ["M33 ignore intake gaps", "missing.length || missed.length", "missed.length", ["Q10"], "HELD", "REVIEW"],
  ["M34 count skipped work", "completed !== 100", "false", ["Q11"], "INSUFFICIENT", "SUPPORTED"],
  ["M35 accept one good round", "rounds.every(row =>", "rounds.some(row =>", ["Q12"], "HELD", "REVIEW"],
  ["M36 promote without approval", "approved && replayed", "replayed", ["Q13"], "HELD", "REQUALIFYING"],
  ["M37 allow missing time", "!Number.isFinite(elapsed)", "false", ["Q11"], "INSUFFICIENT", "SUPPORTED"],
  ["M38 assume no regression", 'typeof regression !== "boolean"', "false", ["Q11"], "INSUFFICIENT", "SUPPORTED"],
  ["M39 trust unverified observation", "r.authenticated === true", "true", ["Q04"], "UNKNOWN", "SUSPENDED"],
  ["M40 mix generations", "r.generation === target.generation", "true", ["Q04"], "UNKNOWN", "SUSPENDED"],
  ["M41 double count replay", "current.findIndex(x => isDeepStrictEqual(x, r)) === i", "true",
    ["Q04"], "REVIEW", "UNKNOWN"],
  ["M42 compare missing cost", "!measured(g[0])", "false", ["Q04"], "UNKNOWN", "REVIEW"],
];

async function execute(path, source, required) {
  writeFileSync(path, source);
  const outcomes = new Map();
  const stream = run({ files: [path], isolation: "process", timeout: 30_000 });
  for await (const { type, data } of stream) {
    if (type !== "test:pass" && type !== "test:fail") continue;
    const id = data.name.split(" ")[0];
    if (data.skip || data.todo || outcomes.has(id) || !required.includes(id)) {
      throw new Error("Unexpected, skipped or repeated test: " + data.name, { cause: data.details.error });
    }
    if (type === "test:fail") {
      const error = data.details.error;
      if (error.failureType !== "testCodeFailure" || error.cause?.code !== "ERR_ASSERTION") {
        throw new Error("Execution error at " + id, { cause: error });
      }
      outcomes.set(id, error.cause);
    } else {
      outcomes.set(id, null);
    }
  }
  assert.deepEqual([...outcomes.keys()].sort(), required, "incomplete test inventory");
  return [...outcomes].filter(([, failure]) => failure);
}

const inventory = (prefix, count) => Array.from({ length: count }, (_, i) => prefix + String(i + 1).padStart(2, "0"));

async function verifySuite(dir, file, required, mutants) {
  const source = readFileSync(join(__dirname, file), "utf8");
  const path = join(dir, file);
  const baseline = await execute(path, source, required);
  assert.deepEqual(baseline, [], "unmodified " + file + " failed");
  console.log(file + " baseline PASS (" + required.length + " tests)");
  for (const [name, before, after, tests, verdict, actual = "ALLOW_INTENT"] of mutants) {
    const parts = source.split(before);
    assert.equal(parts.length, 2, name + " requires exactly one mutation site");
    const failures = await execute(path, parts.join(after), required);
    if (!failures.length) throw new Error("SURVIVED " + name);
    assert.deepEqual(failures.map(([id]) => id).sort(), tests, name + " failed at unexpected tests");
    for (const [id, error] of failures) {
      assert.equal(error.operator, "strictEqual", name + " " + id);
      assert.equal(error.expected, verdict, name + " " + id);
      assert.equal(error.actual, actual, name + " " + id);
    }
    console.log("KILLED " + name + " by " + tests.join(", "));
  }
}

async function verify(dir) {
  for (const file of ["example.json", "contract.schema.json"]) {
    copyFileSync(join(__dirname, file), join(dir, file));
  }
  const mutants = [...contract, ...qualification];
  assert.deepEqual(mutants.map(([name]) => name.slice(0, 3)), inventory("M", 42));
  await verifySuite(dir, "check_contract.cjs", inventory("G", 55), contract);
  await verifySuite(dir, "check_qualification.cjs", inventory("Q", 13), qualification);
  console.log("Decision mutants: " + mutants.length + "/" + mutants.length + " killed");
}

const dir = mkdtempSync(join(tmpdir(), "swdf-mutants-"));
verify(dir).finally(() => rmSync(dir, { recursive: true, force: true })).catch(error => {
  console.error(error);
  process.exitCode = 1;
});
