module MCCertification {
  import Certification.* from "./Certification"
  export Certification.*

  val CertType = and {
    0.to(2).contains(generation), 0.to(4).contains(now), 0.to(now).contains(heartbeat),
    Set("pending", "previous", "current").contains(job),
    faults.subseteq(Set("clock", "scope", "evidence")),
    Set("UNQUALIFIED", "REQUALIFYING", "HEALTHY", "UNKNOWN", "DEGRADED", "SUSPENDED").contains(recorded),
    0.to(applied).contains(observed), 0.to(sent).contains(applied), 0.to(4).contains(sent),
    prepared implies (sent == observed and sent < 4),
  }

  val UnknownOnLapse = (Set("HEALTHY", "DEGRADED").contains(recorded) and or {
    now == 4, heartbeat + 2 <= now, now >= 3 and job != "current",
    faults.contains("clock"), faults.contains("evidence"),
  }) implies (Health == "UNKNOWN")

  val CanReconcile = (observed < applied) implies enabled(Observe)

  val Simulation = CertType and UnknownOnLapse

  temporal Certified = always(orKeep(
    (next(sent) > sent) implies and {
      recorded == "HEALTHY", generation == 1, faults == Set(),
      1.to(3).contains(now), prepared, sent == observed, next(sent) == sent + 1,
    }, vars))

  temporal Monitored = always(orKeep(
    (next(sent) > sent) implies and {
      1.to(now).contains(heartbeat), heartbeat.to(heartbeat + 1).contains(now),
      3.to(4).contains(now) implies (job == "current"),
    }, vars))

  val invalid = or {
    recorded != "HEALTHY", now == 4, heartbeat + 2 <= now,
    3.to(4).contains(now) and job != "current", faults != Set(),
  }

  temporal NoRevival = always(orKeep(and {
    generation == next(generation),
    Set("HEALTHY", "DEGRADED", "UNKNOWN", "SUSPENDED").contains(recorded),
    invalid,
  } implies next(invalid), vars))

  val isolated = and {
    recorded == "HEALTHY", generation == 1, faults == Set(), Health == "UNKNOWN",
  }
  val Witness01 = now == 1 and enabled(Issue)
  val Witness02 = and { now == 3, job == "current", heartbeat == 3, enabled(Issue) }
  val Witness03 = and { isolated, now == 4, job == "current", heartbeat == 3 }
  val Witness04 = and { isolated, now == 3, heartbeat == 1, job == "current" }
  val Witness05 = and { isolated, now == 3, heartbeat == 2, job == "pending" }
  val Witness06 = and { isolated, now == 3, heartbeat == 1, job == "previous" }
  val Witness07 = and { now == 1, faults == Set("clock"), Health == "UNKNOWN" }
  val Witness08 = and { now == 1, prepared, faults == Set("scope"), Health == "HEALTHY", not(enabled(Issue)) }
  val Witness09 = and { now == 1, prepared, recorded == "UNKNOWN", faults == Set(), not(enabled(Issue)) }
  val Witness10 = and {
    generation == 2, heartbeat == 1, prepared, faults == Set(), Health == "HEALTHY", sent == 0, not(enabled(Issue)),
  }
  val Witness11 = and {
    isolated, now == 4, heartbeat == 3, job == "current", prepared, observed == 3, sent == 3, not(enabled(Issue)),
  }
  val Witness12 = and { isolated, now == 4, sent == 4, applied == 3, enabled(Apply) }
  val Witness13 = and { isolated, now == 4, applied == 4, observed == 3, enabled(Observe) }
}

module NormalCertification {
  import MCCertification(environment = "normal").*
  observation Prepared = prepared and Valid and sent == 0
  observation Issued = sent == 1 and applied == 0 and Valid
  observation Completed = sent == 4 and applied == 4 and observed == 4 and Valid
}

module FaultCertification {
  import MCCertification(environment = "fault").*
  observation LapsedBeforeIssue = prepared and sent == 0 and Health == "UNKNOWN"
  observation LapsedInFlight = sent > applied and Health == "UNKNOWN"
  observation Reconciled = observed > 0 and observed == sent and not(prepared) and Health == "UNKNOWN"
}
