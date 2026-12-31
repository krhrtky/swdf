module Admission {
  // R37-R39 proposal. One scope, one individual K and a competing delegated K.
  // 0 is before the scheduled scan, 1 is due, 2 is the earliest expiry.
  // The delegated signature is the one other event advancing the scope epoch.
  pure val Workers = Set("a", "b")
  var ticket: { phase: str, epoch: int, signature: str, queued: bool }
  var delegation: str
  var readers: Set[str]
  var admitted: int
  var restartAt: str
  var now: int
  var due: int
  var changed: bool
  val vars = (ticket, delegation, readers, admitted, restartAt, now, due, changed)

  val valid = now < 2 and not(changed)
  val occupied = Set("reserved", "adopted", "ready", "active", "pending", "watch").contains(delegation)
  val epoch = if (Set("ready", "active", "pending", "watch", "done").contains(delegation)) 2 else 1
  val waiting = ticket.phase == "signed" and ticket.queued and admitted == 0
  val active = admitted > 0 and ticket.phase != "finished"

  action init = all {
    ticket' = { phase: "proposal", epoch: 0, signature: "none", queued: false },
    delegation' = "free", readers' = Set(), admitted' = 0, restartAt' = "none",
    now' = 0, due' = 1, changed' = false,
  }

  action keepTime = all { now' = now, due' = due, changed' = changed }
  action keepWork = all {
    readers' = readers, admitted' = admitted, restartAt' = restartAt,
  }
  action keepRecords = all { ticket' = ticket, delegation' = delegation }
  action Move(target: str): bool = all {
    ticket' = ticket.with("phase", target), delegation' = delegation, keepWork, keepTime,
  }

  action Adopt = all { ticket.phase == "proposal", valid, Move("adopted") }
  action Request = all {
    ticket.phase == "adopted", valid,
    ticket' = ticket.with("phase", "requested").with("epoch", epoch),
    delegation' = delegation, keepWork, keepTime,
  }
  action RejectStale = all {
    ticket.phase == "requested", ticket.epoch != epoch, Move("adopted"),
  }

  // Signature verification and order equality are abstract inputs at the commit boundary.
  action Register(s: str): bool = all {
    ticket.phase == "requested", ticket.epoch == epoch, valid,
    Set("auto", "manual").contains(s),
    ticket' = ticket.with("phase", "signed").with("signature", s).with("queued", s == "auto"),
    delegation' = delegation, keepWork, keepTime,
  }

  action Tick = all { now < 2, now' = now + 1, due' = due, changed' = changed, keepRecords, keepWork }
  action Invalidate = all {
    not(changed), changed' = true, now' = now, due' = due, keepRecords, keepWork,
  }
  // Delivery is optional. Repeated hints may advance the scan but cannot delay it.
  action Notify = all {
    now < 2, now' = now, due' = if (now < due) now else due, changed' = changed, keepRecords, keepWork,
  }
  action Restart = all {
    restartAt == "none", ticket.queued, readers' = Set(),
    restartAt' = if (waiting) "waiting" else "later",
    admitted' = admitted, keepRecords, keepTime,
  }

  action Read(w: str): bool = all {
    waiting, valid, due <= now, not(occupied), not(readers.contains(w)),
    readers' = readers.union(Set(w)), admitted' = admitted, restartAt' = restartAt,
    keepRecords, keepTime,
  }

  // Two workers can finish the external read before either starts the transaction.
  action Admit(w: str): bool = all {
    readers.contains(w), ticket.phase == "signed", admitted == 0,
    not(changed), now < 2, not(occupied),
    admitted' = admitted + 1, readers' = readers.exclude(Set(w)), restartAt' = restartAt,
    keepRecords, keepTime,
  }
  action Expire = all { waiting, not(valid), Move("held") }
  action Work = any {
    Expire,
    { nondet w = Workers.oneOf()
      any { Read(w), Admit(w) }
    },
  }
  action Finish = all { active, Move("finished") }

  action Delegate(target: str): bool = all {
    delegation' = target, ticket' = ticket, keepWork, keepTime,
  }
  action Claim = all {
    delegation == "free", valid, not(active), not(waiting),
    Delegate("reserved"),
  }
  action AdoptDelegated = all { delegation == "reserved", valid, Delegate("adopted") }
  action SignDelegated = all { delegation == "adopted", valid, Delegate("ready") }
  action AdmitDelegated = all { delegation == "ready", valid, not(active), Delegate("active") }
  action Send = all { delegation == "active", valid, Delegate("pending") }
  action Reconcile = all { delegation == "pending", Delegate("watch") }
  action Observe = all { delegation == "watch", Delegate("done") }
  action Release = all {
    not(valid), Set("reserved", "adopted", "ready", "active").contains(delegation),
    Delegate(if (epoch == 2) "done" else "cancelled"),
  }

  action step = any {
    Adopt, Request, RejectStale,
    { nondet s = Set("auto", "manual", "unsigned", "wrongOrder").oneOf()
      Register(s)
    },
    Tick, Invalidate, Notify, Restart, Work, Finish,
    Claim, AdoptDelegated, SignDelegated, AdmitDelegated, Send, Reconcile, Observe, Release,
    all { now == 2, not(waiting or active or occupied), keepRecords, keepWork, keepTime },
  }
}
