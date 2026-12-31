module MCAdmission {
  import Admission.* from "./Admission"
  export Admission.*

  val AdmissionType = and {
    Set("proposal", "adopted", "requested", "signed", "finished", "held").contains(ticket.phase),
    Set("none", "auto", "manual").contains(ticket.signature),
    Set("free", "reserved", "adopted", "ready", "active", "pending", "watch", "done", "cancelled").contains(delegation),
    Set("none", "waiting", "later").contains(restartAt),
    readers.subseteq(Workers), 0.to(2).contains(now), 0.to(1).contains(due),
    0.to(2).contains(ticket.epoch), admitted >= 0,
  }
  val QueueAtomic = (ticket.signature == "auto") == ticket.queued
  val AdmitOnce = admitted <= 1
  val Exclusive = (admitted > 0 and ticket.phase != "finished") implies
    Set("free", "done", "cancelled").contains(delegation)
  val PendingReadable = (delegation == "pending") implies enabled(Reconcile)

  temporal BoundSignature = always(orKeep(and {
    (next(ticket.phase) == "requested" and ticket.phase != "requested") implies
      (ticket.phase == "adopted" and not(changed) and now < 2),
    (next(ticket.signature) != ticket.signature) implies and {
      ticket.phase == "requested", ticket.signature == "none",
      Set("auto", "manual").contains(next(ticket.signature)),
      ticket.epoch == epoch, not(changed), now < 2,
    },
  }, vars))
  temporal ValidAdmission = always(orKeep(
    (next(admitted) > admitted) implies and {
      ticket.signature == "auto", ticket.queued, readers != Set(),
      ticket.phase == "signed", not(changed), now < 2,
    }, vars))
  temporal DelegatedOrder = always(orKeep(and {
    (next(delegation) != delegation and
      Set("reserved", "adopted", "ready", "active", "pending").contains(next(delegation)))
      implies (not(changed) and now < 2),
    (next(delegation) == "reserved" and delegation != "reserved") implies
      not(ticket.queued and ticket.phase == "signed" and admitted == 0),
    (next(delegation) == "ready" and delegation != "ready") implies (delegation == "adopted"),
    (next(delegation) == "active" and delegation != "active") implies (delegation == "ready"),
    (delegation == "pending") implies Set("pending", "watch").contains(next(delegation)),
  }, vars))
  temporal ScanDeadline = always(orKeep(next(due) <= due, vars))
  temporal JustifiedHold = always(orKeep(
    (next(ticket.phase) == "held" and ticket.phase != "held") implies
      (ticket.phase == "signed" and ticket.signature == "auto" and admitted == 0 and (changed or now == 2)),
    vars))

  // No fairness is assumed of signatures, hints or delivery of external results.
  val outstanding = ticket.signature == "auto" and admitted == 0 and ticket.phase == "signed"
  val resolved = admitted == 1 or ticket.phase == "held"
  temporal ScanProgress = weakFair(Work, vars) implies
    leadsTo(outstanding and now >= due and not(occupied), resolved)
  temporal QueueProgress = (weakFair(Tick, vars) and weakFair(Work, vars)) implies
    leadsTo(outstanding, resolved)

  val Witness01 = restartAt == "waiting" and now == 1 and due == 1 and admitted == 1
  val Witness02 = readers == Workers and admitted == 0 and enabled(Admit("a"))
  val Witness03 = readers != Set() and changed and ticket.phase == "held"
  val Witness04 = readers != Set() and now == 2 and not(changed) and ticket.phase == "held"
  val Witness05 = delegation == "pending" and outstanding and changed and enabled(Reconcile)
  val Witness06 = delegation == "done" and ticket.epoch == 1 and admitted == 1 and ticket.phase == "signed"
  val Witness07 = ticket.phase == "requested" and ticket.epoch != epoch and enabled(RejectStale)
  val Witness08 = ticket.signature == "manual" and delegation == "active"
}
