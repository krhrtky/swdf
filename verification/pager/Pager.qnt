module Pager {
  pure val NaN = -1
  pure val Constants = 1.to(21).map(i => 4 * i)
  pure val Between = 1.to(20).map(i => Set(4 * i + 1, 4 * i + 2)).flatten()
  pure val Values = Constants.union(Between).union(Set(0, 2, 88, 92, NaN))
  pure val Inputs = tuples(Values, Values)
  pure val Domain = 1.to(21).map(n => 1.to(n).map(p => (4 * p, 4 * n))).flatten()
  pure val Edges = Domain.filter(x => Domain.contains((x._1 + 4, x._2)))
  pure val Last = Domain.exclude(Edges)
  pure val Outside = Inputs.exclude(Domain)
  pure val Base = Inputs.filter(x => x._1 >= 4 and x._1 <= x._2)
  pure val Expected = Edges.union(Base.intersect(Outside))

  pure val Compatible = Base.filter(x => x._1 != x._2 or not(Constants.contains(x._2)))
  pure val Alternate = Base.exclude(Constants.map(n => (n, n)))
  pure val Strict = Base.filter(x => x._1 < x._2)
  pure val NotEqual = Strict.union(Inputs.filter(x =>
    x._1 == NaN or (x._2 == NaN and x._1 >= 4)))
  pure val BoundsOnly = Base.filter(x => x._1 != x._2 or x._2 > 84)
  pure val PublicOnly = Base.exclude(Set((8, 8)))
  pure val AlwaysOff = Set()

  pure def agrees(on, positives) = positives.intersect(on) == Expected.intersect(on)
  pure def accept(executed, positives) = executed == Inputs and positives == Expected

  run domainTest = assert(and {
    Values.size() == 66, Inputs.size() == 4356,
    Domain.size() == 231, Last.size() == 21, Edges.size() == 210,
    Outside.size() == 4125,
    Last.contains((84, 84)), Edges.contains((80, 84)),
    Expected.contains((88, 88)), Expected.contains((6, 6)),
    not(Expected.contains((NaN, 84))), not(Expected.contains((84, NaN))),
  })

  run equivalentsTest = assert(and {
    accept(Inputs, Compatible), accept(Inputs, Alternate),
    Base.exclude(Compatible) == Last, Compatible.exclude(Base) == Set(),
  })

  run boundaryMutationTest = assert(and {
    not(accept(Inputs, Base)), Base.exclude(Expected) == Last,
    Base.contains((84, 84)), not(Expected.contains((84, 84))),
    not(accept(Inputs, AlwaysOff)), Expected.contains((76, 80)),
    Expected.intersect(Domain).size() == 210,
  })

  run insufficientCoverageTest = assert(and {
    agrees(Set((8, 8), (4, 8)), PublicOnly),
    not(accept(Inputs, PublicOnly)), PublicOnly.exclude(Expected).size() == 20,
    agrees(Domain, Strict), not(accept(Inputs, Strict)),
    Expected.exclude(Strict).size() == 42,
    agrees(Domain, NotEqual), not(accept(Inputs, NotEqual)),
    Expected.exclude(NotEqual).size() + NotEqual.exclude(Expected).size() == 171,
    NotEqual.contains((NaN, NaN)), not(NotEqual.contains((0, NaN))),
    agrees(Domain, BoundsOnly), not(accept(Inputs, BoundsOnly)),
    Expected.exclude(BoundsOnly).size() == 40,
  })

  run missingEvidenceTest = assert(and {
    not(accept(Inputs.exclude(Set((84, 84))), Expected)),
    not(accept(Domain, Edges)), not(accept(Set(), Set())),
  })
}
