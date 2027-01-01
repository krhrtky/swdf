module Replay {
  import Dispatch.* from "./Dispatch"
  const Trace: List[(str, int, int)]
  var i: int

  action init = all {
    Trace.length() > 0, DispatchInit, i' = 1, Visible == Trace.nth(0),
  }
  action step = any {
    all { i < Trace.length(), DispatchNext, i' = i + 1 },
    all { Read, i' = i },
  }

  // Quint permits next-state predicates only in temporal definitions.
  temporal ReplayNext = all { step, next(Visible) == Trace.nth(next(i) - 1) }
  val Unfinished = i < Trace.length()
}
