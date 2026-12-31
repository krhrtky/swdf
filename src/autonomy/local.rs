use super::*;
use crate::{
    candidate::Candidate,
    candidate_git::init_fixture,
    demo::{LocalReview, Simulation},
    github_local::Local,
    integrity::{generate_key, public_key, seal},
    verifier::Verifier,
};
use ring::signature::Ed25519KeyPair;
use std::cell::RefCell;

struct Lab {
    sites: BTreeMap<String, Rc<Simulation>>,
    source: Ed25519KeyPair,
    observer: Ed25519KeyPair,
    authorizer: Ed25519KeyPair,
    readings: RefCell<Value>,
    reports: RefCell<BTreeMap<String, Value>>,
}

fn policy(s: &Simulation, site: &str, live: &Value) -> Value {
    let order = &s.order;
    json!({"config":digest(&s.config),"qualification":live["q"],"files":order["files"],"criteria":order["criteria"],
        "problem":order["problem"],"goal":order["goal"],"nonGoals":order["nonGoals"],"goalId":"navigation",
        "cause":site,"signal":site,"hypothesis":order["goal"],"refutation":"最終ページの誤案内が残る",
        "observation":{"kind":"api","method":"対象コミットで境界と正常対照を再実行","within":1800,"minimum":2}})
}

impl Lab {
    fn new() -> Result<Rc<Self>> {
        let listing = Simulation::load(false)?;
        let mut search = Simulation::load(false)?;
        let example = super::search::search()?;
        search.order = example["order"].clone();
        search.answers = array(&example["answers"]).to_vec();
        search.config = example["config"].clone();
        let mut sources = serde_json::from_str::<Value>(include_str!(
            "../../examples/pager/single.json"
        ))?["base"]
            .clone();
        sources["src/search.ts"] = example["base"]["src/search.ts"].clone();
        init_fixture(&listing.dir.path().join("autonomy"), &sources)?;
        let (source, observer, authorizer) = (generate_key()?, generate_key()?, generate_key()?);
        let mut keys = listing.keys.clone();
        keys["source"] = public_key(&source).into();
        keys["observer"] = public_key(&observer).into();
        keys["authorizer"] = public_key(&authorizer).into();
        let now = listing.now.get();
        let vault = listing.config["runtime"]["vault"].clone();
        let mut sites = BTreeMap::new();
        let mut rows = vec![];
        for (name, mut site, count) in [("listing", listing, 12), ("search", search, 5)] {
            site.keys = keys.clone();
            site.config["runtime"]["vault"] = vault.clone();
            site.config["delegationProfile"] = name.into();
            site.now.set(now);
            for i in 0..count {
                let id = format!("{name}-{i}");
                rows.push(json!({"signal":name,"id":id,"revision":1,"at":now,"ref":format!("metrics/{id}")}));
            }
            sites.insert(name.to_owned(), Rc::new(site));
        }
        let ids = rows.iter().map(|r| &r["id"]).collect::<Vec<_>>();
        Ok(Rc::new(Self {
            sites,
            source,
            observer,
            authorizer,
            readings: RefCell::new(
                json!({"ids":ids,"records":rows,"complete":true,"terminal":true,"claimed":[]}),
            ),
            reports: RefCell::new(BTreeMap::new()),
        }))
    }

    fn repo(&self) -> std::path::PathBuf {
        self.sites["listing"].dir.path().join("autonomy")
    }

    fn open(self: &Rc<Self>) -> Result<Worker> {
        let mut factories = BTreeMap::new();
        for (name, s) in &self.sites {
            let dir = self.repo();
            let review = Verifier::new(
                &dir,
                &s.dir.path().join("verify.sqlite"),
                &s.config,
                &s.keys,
                Box::new(LocalReview(self.sites["listing"].clone())),
            )?;
            let f = Factory::connect(
                s.config.clone(),
                s.keys.clone(),
                Candidate::fixture(&dir, &s.config, s.answers.clone())?,
                Box::new(Local::new(&dir, &s.config, s.vault())?),
                Box::new(review),
                s.clone(),
            )?;
            factories.insert(name.clone(), f);
        }
        Worker::connect(factories, self.clone(), true)
    }

    fn setup(self: &Rc<Self>) -> Result<(Worker, Value)> {
        let w = self.open()?;
        let s = &self.sites["listing"];
        let now = s.now.get();
        let mut profiles = json!({});
        for (name, site) in &self.sites {
            let f = w.factory(name)?;
            let auth = f.auth();
            let generation = auth.begin()?;
            let mut cert=auth.certificate(&json!({"generation":generation,"changeClass":"navigation","issuedAt":now,
                "expiresAt":now+3600,"maxGap":120,"schedule":[{"id":"scheduled","start":now+300,"deadline":now+600}]}))?;
            cert["report"] = json!({"evidence":digest(&json!(["local",name])),"shadow":{"criteria":site.order["criteria"]}});
            let beat = json!({"type":"monitor","scope":auth.scope(),"generation":generation,"at":now,
                "configDigest":cert["qualification"]["configDigest"],"evidence":digest(&json!(["monitor",name]))});
            auth.grant(&seal(&s.maintainer, &cert), &seal(&s.monitor, &beat))?;
            profiles[name] = policy(site, name, &auth.health()?);
        }
        let p = json!({"type":"delegation","mode":"local","scope":w.primary().auth().scope(),"id":"navigation",
            "version":1,"authorizer":s.keys["authorizer"],"observer":s.keys["observer"],"sourceKey":s.keys["source"],
            "issuedAt":now,"expiresAt":now+3600,"source":"navigation-errors","interval":1,"maxDelay":90,"freshness":120,
            "maxOrders":3,"causeLimit":2,"budget":90,"reserve":30,"researchBudget":0,"unit":"credits",
            "principle":{"kind":"principle","id":"usability","version":1,"parents":[],"audience":"利用者","owner":"operator",
                "priority":1,"scope":"ページ送り","prohibitions":"他の機能の変更","prohibited":false,
                "choice":"正しいページだけ案内する","reconsider":"要件の変更"},
            "goals":{"navigation":{"priority":1,"version":1,"audience":"利用者","metric":"誤案内","unit":"件",
                "denominator":"正常対照と境界操作","baseline":"誤案内あり","target":"誤案内0件","guard":"手前では遷移可能","period":"適用後の全検査"}},
            "profiles":profiles});
        Ok((w, p))
    }

    fn sign(&self, p: &Value) -> Value {
        seal(&self.sites["listing"].maintainer, p)
    }

    fn remote(&self) -> Result<Local> {
        let s = &self.sites["listing"];
        Local::new(&self.repo(), &s.config, s.vault())
    }
}

impl Environment for Lab {
    fn snapshot(&self, p: &Value) -> Result<Value> {
        let mut s = self.readings.borrow().clone();
        let site = &self.sites["listing"];
        s["type"] = "snapshot".into();
        s["base"] = json!(self.remote()?.ref_sha("main")?);
        s["scope"] = p["scope"].clone();
        s["source"] = p["source"].clone();
        s["delegation"] = digest(p).into();
        s["from"] = p["issuedAt"].clone();
        if s["until"].is_null() {
            s["until"] = site.now.get().into();
        }
        Ok(seal(&self.source, &s))
    }

    fn authorize(&self, p: &Value, s: &Value, request: &Value) -> Result<Value> {
        let signed = self.snapshot(p)?;
        let raw = &signed["data"];
        let selected = super::intake::winner(array(&s["candidates"])).context("DENIED")?;
        let name = string(&selected["profile"])?;
        let site = &self.sites[name];
        let order = &request["order"];
        let profile = &p["profiles"][name];
        let original = authenticate(&site.keys, "source", "snapshot", &s["snapshot"])?;
        ensure!(
            [
                "scope",
                "source",
                "base",
                "ids",
                "records",
                "claimed",
                "delegation"
            ]
            .iter()
            .all(|k| original[k] == raw[k])
                && raw["base"] == order["base"]
                && request["delegation"] == digest(p)
                && request["selectionRef"] == digest(s)
                && selected["id"] == s["selected"]
                && selected["order"] == *order
                && order["criteria"] == profile["criteria"]
                && order["files"] == profile["files"]
                && profile["config"] == digest(&site.config)
                && !array(&raw["claimed"]).contains(&profile["signal"]),
            "DENIED"
        );
        let ledger = crate::ledger::Ledger::read_only(site.vault())?;
        let key = key_of(order);
        let assignment = ledger.get("assignment", &key)?;
        let usage = ledger.last("usage", &digest(p))?;
        ensure!(
            assignment["selection"] == *s
                && usage["key"] == key
                && usage["reserved"] == p["reserve"]
                && number(&usage["spent"]) + number(&usage["reserved"]) <= number(&p["budget"])
                && number(&usage["count"]) <= number(&p["maxOrders"]),
            "DENIED"
        );
        let mut ranks = Vec::new();
        for (id, rule) in p["profiles"].as_object().context("PROFILES")? {
            let events: BTreeMap<_, _> = array(&raw["records"])
                .iter()
                .filter(|r| r["signal"] == rule["signal"])
                .map(|r| (string(&r["id"]), r))
                .map(|(id, r)| Ok((id?, r)))
                .collect::<Result<_>>()?;
            let cause = digest(&json!([p["scope"], rule["cause"]]));
            let parent = ledger.last("unmet", &cause)?;
            let feedback = !parent.is_null() && parent["profile"] != *id;
            if events.is_empty() && !feedback {
                continue;
            }
            let id_digest = digest(&json!([p["scope"], rule["cause"], id]));
            let item = array(&s["candidates"])
                .iter()
                .find(|c| c["id"] == id_digest)
                .context("DENIED")?;
            let impact = events.len() + usize::from(feedback);
            let first = events
                .values()
                .map(|r| number(&r["at"]))
                .chain(feedback.then(|| number(&parent["at"])))
                .min()
                .context("DENIED")?;
            let priority = number(&p["goals"][string(&rule["goalId"])?]["priority"]);
            ensure!(
                item["profile"] == *id
                    && item["impact"] == impact
                    && item["priority"] == priority
                    && item["firstSeen"] == first,
                "DENIED"
            );
            let history = ledger.last("candidate", &id_digest)?;
            let repeated = feedback
                && ledger.get("assignment", string(&parent["key"])?)?["decision"]["reason"]
                    == rule["hypothesis"];
            if repeated
                || !history.is_null() && history["retry"] != true
                || array(&raw["claimed"]).contains(&rule["signal"])
                || number(&ledger.last("cause", &cause)?)
                    .saturating_sub(u64::from(assignment["cause"] == cause))
                    >= number(&p["causeLimit"])
            {
                continue;
            }
            let probe = Candidate::fixture(&self.repo(), &self.sites[id].config, Vec::new())?;
            if probe.reproduce(&item["order"]).is_ok() {
                ranks.push((priority, std::cmp::Reverse(impact), first, id_digest));
            }
        }
        ensure!(
            ranks.into_iter().min().context("DENIED")?.3 == s["selected"],
            "DENIED"
        );
        let check = Candidate::fixture(&self.repo(), &site.config, Vec::new())?;
        ensure!(check.reproduce(order)? == selected["proof"], "DENIED");
        match request["type"].as_str() {
            Some("adoption") => ensure!(
                request["decision"] == "ACCEPT" && request["id"] == selected["id"],
                "DENIED"
            ),
            Some("delegatedApproval") => ensure!(
                request["plan"]["orderDigest"] == digest(order)
                    && request["plan"]["qualification"] == profile["qualification"]
                    && request["plan"]["profileDigest"] == profile["config"],
                "DENIED"
            ),
            _ => bail!("DENIED"),
        }
        Ok(seal(&self.authorizer, request))
    }

    fn observe(&self, w: &Value, job: &Value) -> Result<Vec<Value>> {
        let key = string(&w["key"])?;
        if let Some(old) = self.reports.borrow().get(key) {
            return Ok(array(old).to_vec());
        }
        let site = &self.sites[string(&w["profile"])?];
        let merge = string(&job["merge"])?;
        let commit = self.remote()?.commit(merge)?;
        ensure!(
            commit["tree"] == w["tree"]
                && commit["parents"] == json!([job["order"]["base"], job["candidate"]["head"]]),
            "MERGE"
        );
        let cases = Candidate::fixture(&self.repo(), &site.config, vec![])?
            .observe_merged(&job["order"], merge)?;
        let failures = cases.iter().filter(|r| r["result"] != "PASS").count();
        let goal = &w["goal"];
        let report = json!({"type":"outcome","id":digest(w),"key":key,"merge":merge,"tree":commit["tree"],"plan":digest(w),
            "metric":goal["metric"],"unit":goal["unit"],"denominator":goal["denominator"],"period":goal["period"],
            "at":site.now.get(),"guardViolation":false,"unauthorized":false,"missed":failures>0,"samples":cases.len(),
            "failures":failures,"evidence":digest(&json!(cases)),"cases":cases});
        let out = vec![seal(&self.observer, &report)];
        self.reports.borrow_mut().insert(key.into(), json!(out));
        Ok(out)
    }

    fn stopped(&self, _: &Value) -> Result<bool> {
        Ok(true)
    }
}

pub fn run_local() -> Result<Value> {
    let lab = Lab::new()?;
    let (worker, p) = lab.setup()?;
    worker.activate(&lab.sign(&p), &Value::Null)?;
    let mut steps = Vec::new();
    worker.run(|event| {
        steps.push(event.clone());
        for s in lab.sites.values() {
            s.now.set(number(&event["next"]));
        }
        steps.len() < 3 && event["result"] == "MERGED"
    })?;
    let f = worker.primary();
    let scope = f.auth().scope();
    let mut outcomes = Vec::new();
    for w in array(&f.ledger.history("watch", &scope)?) {
        let key = string(&w["key"])?;
        let job = f.ledger.load(key)?;
        let ops = lab.remote()?.requests(string(&job["order"]["workId"])?)?;
        let observation = f.ledger.last("follow", key)?;
        let receipt = f.ledger.get("outcome", string(&observation["evidence"])?)?;
        let selection = f.ledger.get("assignment", key)?["selection"].take();
        let ranking: Vec<_> = array(&selection["candidates"])
            .iter()
            .map(|c| json!({"profile":c["profile"],"impact":c["impact"],"reason":c["reason"]}))
            .collect();
        ensure!(
            ops == ["createRef", "createPR", "publishStatus", "merge"]
                && observation["action"] == "OBSERVED",
            "A39 {ops:?} {observation} {steps:?}"
        );
        outcomes.push(
            json!({"key":key,"outcome":observation["action"],"operations":ops,"candidates":ranking,
            "samples":receipt["data"]["samples"],"failures":receipt["data"]["failures"],
            "tree":w["tree"],"proof":job["proofRef"],"audit":job["auditRef"]}),
        );
    }
    ensure!(
        steps.len() == 3
            && steps[0]["profile"] == "listing"
            && steps[1]["profile"] == "search"
            && steps[0]["key"] != steps[1]["key"]
            && steps[0]["merge"] == steps[1]["base"]
            && steps[2]["result"] == "IDLE"
            && outcomes.len() == 2,
        "A39 {steps:?}"
    );
    Ok(
        json!({"mode":"local","cycles":steps,"observations":outcomes,"usage":f.ledger.last("usage",&digest(&p))?}),
    )
}

#[cfg(test)]
mod intake_tests;
#[cfg(test)]
mod outcome_tests;
#[cfg(test)]
mod permission_tests;

#[cfg(test)]
mod execution_tests;
