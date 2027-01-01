module Discovery {
  pure val manifest = Set("a", "b", "c")
  pure val old = Set("a")
  pure val deliveries = tuples(manifest, manifest, manifest)
  pure def received(d) = Set(d._1, d._2, d._3)
  pure def canCommit(ids, consistent, finished, deadline) = and {
    ids == manifest,
    consistent,
    finished < deadline
  }
  pure def persist(prior, ids, consistent, finished, deadline) =
    if (canCommit(ids, consistent, finished, deadline)) ids else prior
  pure def recommend(ids, impact, limit, reproduced, control) = and {
    ids == manifest, impact > limit, reproduced, control
  }
  pure def githubIssues(repositories, reports) =
    reports.map(r => (repositories.get(r._1), r._2))

  run issueIdentityTest = {
    val repositories = Map("Owner/Product" -> "owner/product", "owner/product" -> "owner/product",
                           "owner/other" -> "owner/other")
    val copies = Set(("Owner/Product", 4), ("owner/product", 4))
    assert(and {
      githubIssues(repositories, copies).size() == 1,
      githubIssues(repositories, copies.union(Set(("owner/product", 5)))).size() == 2,
      githubIssues(repositories, copies.union(Set(("owner/other", 4)))).size() == 2,
    })
  }

  run completeTest = assert(and {
    deliveries.size() == 27,
    deliveries.filter(d => canCommit(received(d), true, 9, 10)).size() == 6,
    deliveries.forall(d =>
      canCommit(received(d), true, 9, 10) ==
        (d._1 != d._2 and d._1 != d._3 and d._2 != d._3))
  })

  run recoveryTest = assert(and {
    persist(old, received(("a","b","a")), true, 9, 10) == old,
    persist(old, manifest, false, 9, 10) == old,
    persist(old, manifest, true, 10, 10) == old,
    persist(old, manifest, true, 9, 10) == manifest,
    persist(manifest, manifest, true, 9, 10) == manifest
  })

  run evidenceTest = assert(and {
    recommend(manifest, 12, 0, true, true),
    not(recommend(old, 12, 0, true, true)),
    not(recommend(manifest, 0, 0, true, true)),
    not(recommend(manifest, 12, 0, false, true)),
    not(recommend(manifest, 12, 0, true, false))
  })
}
