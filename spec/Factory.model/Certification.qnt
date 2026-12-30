module Certification {
  const environment: str
  pure val unrestricted = environment == "all"
  // One request is pinned to generation 1. Replacement can only issue generation 2.
  var recorded: str
  var generation: int
  var now: int
  var heartbeat: int
  var job: str
  var faults: Set[str]
  var prepared: bool
  var sent: int
  var applied: int
  var observed: int

  val vars = (recorded, generation, now, heartbeat, job, faults, prepared, sent, applied, observed)
  pure val Writes = ["createRef", "createPR", "publishStatus", "merge"]
  pure val Failures = Set("clock", "scope", "evidence")

  action init = all {
    recorded' = "UNQUALIFIED", generation' = 0,
    now' = 0, heartbeat' = 0, job' = "pending", faults' = Set(),
    prepared' = false, sent' = 0, applied' = 0, observed' = 0,
  }

  // The sender cannot rely on a silent monitor to mark a lapsed certificate.
  val Health =
    if (Set("SUSPENDED", "UNQUALIFIED", "REQUALIFYING").contains(recorded)) recorded
    else if (or {
      now >= 4,
      now >= heartbeat + 2,
      now >= 3 and job != "current",
      faults.contains("clock"),
      faults.contains("evidence"),
    }) "UNKNOWN"
    else recorded

  val Valid = and {
    Health == "HEALTHY" and heartbeat >= 1,
    generation == 1 and not(faults.contains("scope")),
  }

  action keepOperations = all {
    prepared' = prepared, sent' = sent, applied' = applied, observed' = observed,
  }

  action keepClock = all {
    recorded' = recorded, generation' = generation, now' = now,
    heartbeat' = heartbeat, job' = job, faults' = faults,
  }

  action BeginQualification = all {
    Set("UNQUALIFIED", "UNKNOWN", "DEGRADED", "SUSPENDED").contains(Health),
    generation < 2,
    recorded' = "REQUALIFYING", generation' = generation + 1,
    now' = now, heartbeat' = heartbeat, job' = job, faults' = faults,
    keepOperations,
  }

  action Grant = all {
    recorded == "REQUALIFYING",
    recorded' = "HEALTHY", now' = 0, heartbeat' = 0,
    job' = "pending", faults' = Set(), generation' = generation,
    keepOperations,
  }

  action Tick = all {
    Set("HEALTHY", "DEGRADED").contains(recorded), now < 4,
    now' = now + 1, recorded' = recorded, generation' = generation,
    heartbeat' = heartbeat, job' = job, faults' = faults,
    keepOperations,
  }

  action Report = all {
    Health == "HEALTHY", heartbeat < now,
    heartbeat' = now, recorded' = recorded, generation' = generation,
    now' = now, job' = job, faults' = faults,
    keepOperations,
  }

  // A manual or wrong-version run counts as "previous", never as the required run.
  action Finish = {
    nondet result = Set("current", "previous").exclude(Set(job)).oneOf()
    all {
      Health == "HEALTHY", 1.to(2).contains(now), job != "current",
      job' = result, recorded' = recorded, generation' = generation,
      now' = now, heartbeat' = heartbeat, faults' = faults,
      keepOperations,
    }
  }

  action Fail = {
    nondet f = Failures.oneOf()
    all {
      Set("HEALTHY", "DEGRADED").contains(recorded), not(faults.contains(f)),
      faults' = faults.union(Set(f)), recorded' = recorded, generation' = generation,
      now' = now, heartbeat' = heartbeat, job' = job,
      keepOperations,
    }
  }

  action Stop = {
    nondet status = Set("SUSPENDED", "DEGRADED").oneOf()
    all {
      Set("HEALTHY", "DEGRADED", "UNKNOWN").contains(recorded),
      (recorded != "HEALTHY") implies (status == "SUSPENDED"),
      recorded' = status, generation' = generation,
      now' = now, heartbeat' = heartbeat, job' = job, faults' = faults,
      keepOperations,
    }
  }

  // Restoring the observations and rolling the clock back cannot undo a lapse.
  action RestoreInputs = all {
    Health == "UNKNOWN", recorded != "UNKNOWN",
    recorded' = "UNKNOWN", now' = 1, heartbeat' = 1, job' = "current",
    faults' = Set(), generation' = generation, keepOperations,
  }

  action Read = all {
    sent == observed, sent < Writes.length(), Valid, not(prepared),
    prepared' = true, sent' = sent, applied' = applied, observed' = observed,
    keepClock,
  }

  action Issue = all {
    prepared and Valid, prepared' = false, sent' = sent + 1,
    applied' = applied, observed' = observed, keepClock,
  }

  action Apply = all {
    applied < sent, applied' = sent,
    prepared' = prepared, sent' = sent, observed' = observed, keepClock,
  }

  action Observe = all {
    observed < applied, observed' = applied,
    prepared' = prepared, sent' = sent, applied' = applied, keepClock,
  }

  // Inject failures only once a read or an unobserved write can be affected.
  val disturbance = if (unrestricted) true else
    (environment == "fault" and (prepared or sent > observed))

  action step = any {
    BeginQualification, Grant,
    all { if (now == 0) true else disturbance, Tick },
    Report, Finish,
    all { disturbance, any { Fail, Stop } },
    RestoreInputs,
    Read, Issue, Apply, Observe,
    all {
      generation == 2, Set("SUSPENDED", "UNKNOWN", "DEGRADED").contains(Health),
      observed == sent, keepClock, keepOperations,
    },
  }
}
