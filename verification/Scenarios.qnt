module Scenarios {
  import Factory(environment = "all") as F from "../domain/factory/Factory"
  import Certification(environment = "all") as C from "../domain/factory/Certification"
  import Admission as A from "../domain/admission/Admission"

  // Random exploration rarely selects an entirely valid proof before invalidation.
  run race = F::init
    .then(F::Report("publicTest", 1))
    .then(F::Report("hiddenTest", 1))
    .then(F::PublishFrom(Set(1), Set(true), Set(F::Mutants.mapBy(_ => "detected")), Set(["base"])))
    .then(F::Read("a"))
    .then(F::Read("b"))

  run noSecondIssueTest = race.then(F::Issue("a")).then(F::Issue("b").fail())
  run revokedTest = race.then(F::Invalidate("policy")).then(F::Issue("a").fail())
  run lostReplyTest = race.then(F::Issue("a")).then(F::Apply).then(F::Timeout)
    .expect(F::phase == "UNKNOWN").then(F::Observe).expect(F::phase == "MERGED" and F::sends == 1)

  run ready = C::init.then(C::BeginQualification).then(C::Grant)
    .then(C::Tick).then(C::Report).then(C::Read)

  run lapseBeforeIssueTest = ready.then(C::Tick).then(C::Tick)
    .expect(C::Health == "UNKNOWN").then(C::Issue.fail())
  run lapseAfterIssueTest = ready.then(C::Issue).then(C::Tick).then(C::Tick)
    .expect(C::Health == "UNKNOWN").then(C::Apply).then(C::Observe).expect(C::observed == 1)

  run request = A::init.then(A::Adopt).then(A::Request)
  run scheduled = request.then(A::Register("auto")).then(A::Tick).then(A::Read("a"))
  run legacyApprovalTest = request.then(A::Register("manual")).then(A::Notify).then(A::Read("a").fail())
  run admissionRaceTest = scheduled.then(A::Read("b")).then(A::Admit("a"))
    .expect(A::admitted == 1).then(A::Admit("b").fail())
  run expiryBeforeAdmissionTest = scheduled.then(A::Tick).then(A::Admit("a").fail())
  run lostNotificationTest = scheduled.then(A::Restart).expect(A::readers == Set())
    .then(A::Read("b")).then(A::Admit("b")).expect(A::admitted == 1)
  run staleRequestTest = request.then(A::Claim).then(A::AdoptDelegated).then(A::SignDelegated)
    .then(A::Register("auto").fail())
}
