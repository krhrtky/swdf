module MCIssueWait {
  import IssueWait.* from "./IssueWait"
  export IssueWait.*

  pure val Exclusions = Set("edit", "dependency", "source")
  pure val Waiting = Set("WAITING_FOR_UPDATE", "WAITING_FOR_DEPENDENCIES", "WAITING_FOR_SOURCE")
  pure def ValidRows(rows: int -> Evidence): bool = and {
    rows.keys() == Ids,
    Ids.forall(i => and {
      Exclusions.union(Set("unread", "ready")).contains(rows.get(i).kind),
      0.to(Cap).contains(rows.get(i).delay), 0.to(Cap).contains(rows.get(i).left),
    }),
  }
  val TypeOK = and {
    ValidRows(facts), ValidRows(pending), changes.subseteq(Ids),
    Set(stopped, merged, rejected).subseteq(Set(false, true)),
    0.to(15 * Ids.size()).contains(reserved), active.subseteq(Ids), completed.subseteq(Ids),
    Ids.forall(i => Waiting.union(Set("UNREAD", "SUSPENDED", "IN_PROGRESS", "COMPLETED", "READY"))
      .contains(State(i))),
  }

  val Reservation = and {
    active.size() <= 1, active.intersect(completed) == Set(),
    reserved == 15 * active.union(completed).size(),
    active.union(completed).forall(i => facts.get(i).kind == "ready"),
    merged implies (active != Set()),
  }

  val Consistent = and {
    rejected implies stopped,
    stopped implies not(enabled(Commit(0))),
    Ids.forall(i => and {
      (State(i) == "COMPLETED") == completed.contains(i),
      (State(i) == "SUSPENDED") == (stopped and not(completed.contains(i))),
      (State(i) == "IN_PROGRESS") == (not(stopped) and active.contains(i)),
      facts.get(i).left <= facts.get(i).delay,
      (facts.get(i).delay > 0) == Exclusions.contains(facts.get(i).kind),
      (not(stopped) and not(completed.union(active).contains(i))) implies
        (State(i) == (
          if (facts.get(i).kind == "edit") "WAITING_FOR_UPDATE"
          else if (facts.get(i).kind == "dependency") "WAITING_FOR_DEPENDENCIES"
          else if (facts.get(i).kind == "source") "WAITING_FOR_SOURCE"
          else if (facts.get(i).kind == "unread") "UNREAD"
          else "READY"
        )),
    }),
  }

  val Available = (not(stopped) and active == Set()) implies and {
    Ids.exclude(completed).forall(i =>
      (facts.get(i).left == 0 and pending.get(i).kind == "unread") implies enabled(Fetch(i, "ready", true))),
    Ids.exclude(completed).forall(i => facts.get(i).left > 0 or pending.get(i).kind != "unread") implies
      Ids.forall(i => (pending.get(i).kind == "ready") implies enabled(Commit(i))),
  }

  temporal Safety = always(orKeep(and {
    completed.subseteq(next(completed)),
    stopped implies and {
      next(stopped), next(facts) == facts, next(active).subseteq(active), next(merged) implies merged,
    },
    (Ids.exists(i => pending.get(i).kind != "unread") and
        (next(facts) != facts or next(active) != active)) implies
      Ids.forall(i => and {
        next(pending.get(i).kind) == "unread",
        if (not(completed.contains(i)) and facts.get(i).left == 0)
          (pending.get(i).kind != "unread" and next(facts.get(i)) == pending.get(i))
        else next(facts.get(i)) == facts.get(i),
      }),
    Ids.forall(i => and {
      (next(active.contains(i)) and not(active.contains(i))) implies and {
        not(stopped), pending.get(i).kind == "ready", facts.get(i).left == 0,
      },
      (next(completed.contains(i)) and not(completed.contains(i))) implies (active.contains(i) and merged),
      (facts.get(i).left > 0) implies and {
        next(pending.get(i).kind) == "unread", next(facts.get(i).kind) == facts.get(i).kind,
        next(facts.get(i).delay) == facts.get(i).delay, next(facts.get(i).left) <= facts.get(i).left,
      },
      (pending.get(i).kind == "unread" and next(pending.get(i).kind) != "unread") implies and {
        not(completed.contains(i)), active == Set(), not(stopped), facts.get(i).left == 0,
      },
      Exclusions.contains(next(pending.get(i).kind)) implies
        (next(pending.get(i).delay) == (
          if (next(changes.contains(i))) 1
          else if (2 * facts.get(i).delay < Cap) 2 * facts.get(i).delay
          else Cap
        )),
      next(pending.get(i).left) == next(pending.get(i).delay),
      (next(facts.get(i).kind) != facts.get(i).kind and next(facts.get(i).delay) > 0) implies
        (next(facts.get(i).delay) == 1),
    }),
  }, vars))
}
