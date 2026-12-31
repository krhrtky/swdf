use super::*;
use crate::ledger::Ledger;

pub(super) fn available(db: &Ledger, p: &Value) -> Result<bool> {
    let usage = db.last("usage", &digest(p))?;
    Ok(number(&usage["count"]) < number(&p["maxOrders"])
        && positive(&p["reserve"])
        && number(&usage["spent"])
            .checked_add(number(&p["reserve"]))
            .is_some_and(|amount| amount <= number(&p["budget"])))
}

fn selected<'a>(p: &Value, s: &'a Value) -> Result<&'a Value> {
    let best = product::ranked(s["candidates"].as_array().context("CANDIDATES")?)?
        .into_iter()
        .next()
        .context("SELECTION")?;
    let order = &best["order"];
    ensure!(
        s["delegation"] == digest(p)
            && best["id"] == s["selected"]
            && order["base"] == s["base"]
            && string(&p["scope"])? == format!("{}/{}", order["repo"], string(&order["target"])?)
            && !p["profiles"][string(&best["profile"])?].is_null(),
        "SELECTION"
    );
    Ok(best)
}

pub(super) fn claim(
    db: &Ledger,
    p: &Value,
    s: &Value,
    c: &Value,
    expires: u64,
    clock: impl Fn() -> Result<u64>,
    validate: impl FnOnce(&Value, u64) -> Result<()>,
) -> Result<Option<String>> {
    let scope = string(&p["scope"])?;
    ensure!(selected(p, s)? == c, "SELECTION");
    let order = &c["order"];
    let key = key_of(order);
    let name = string(&c["profile"])?;
    let profile = &p["profiles"][name];
    let permit = digest(p);
    let now = clock()?;
    let until = expires.min(number(&p["expiresAt"]));
    ensure!(
        now < until
            && now >= number(&s["until"])
            && now - number(&s["until"]) < number(&p["freshness"]),
        "EXPIRED"
    );
    let decision = json!({"type":"adoption","id":c["id"],"version":c["version"],"order":order,
        "at":now,"decision":"ACCEPT","owner":p["authorizer"],"reason":profile["hypothesis"],
        "expiresAt":until,"delegation":permit,"delegationVersion":p["version"],
        "selectionRef":digest(s),"orderDigest":digest(order)});
    let assignment = json!({"decision":decision,"selection":s,"profile":name,"goal":c["goal"],
        "observation":profile["observation"],"cause":c["cause"],"reserved":p["reserve"]});
    db.atomic(|| {
        let at = clock()?;
        ensure!(now <= at && at < until, "EXPIRED");
        ensure!(db.last("intake", scope)? == *s, "STALE_SELECTION");
        if db.individual_waiting(scope)? || !db.active(scope)?.is_null() {
            return Ok(None);
        }
        ensure!(
            db.last("slot", scope)?["key"].is_null()
                && db.get("approval", &key)?.is_null()
                && db.load(&key)?.is_null()
                && available(db, p)?,
            "OVERLAP"
        );
        let cause = string(&c["cause"])?;
        let count = number(&db.last("cause", cause)?);
        ensure!(count < number(&p["causeLimit"]), "CAUSE_LIMIT");
        validate(&decision, at)?;
        let usage = db.last("usage", &permit)?;
        db.append(
            "usage",
            &permit,
            &json!({"count":number(&usage["count"])+1,"spent":number(&usage["spent"]),
            "reserved":p["reserve"],"key":key}),
        )?;
        db.append("cause", cause, &json!(count + 1))?;
        db.put("assignment", &key, &assignment)?;
        db.append("slot", scope, &json!({"key":key,"profile":name,"at":now}))?;
        Ok(Some(key))
    })
}

pub(super) fn authorize(db: &Ledger, p: &Value, key: &str) -> Result<Value> {
    let assignment = db.get("assignment", key)?;
    let s = &assignment["selection"];
    let c = selected(p, s)?;
    let d = &assignment["decision"];
    let usage = db.last("usage", string(&d["delegation"])?)?;
    ensure!(
        d["decision"] == "ACCEPT"
            && d["delegation"] == digest(p)
            && d["id"] == c["id"]
            && d["order"] == c["order"]
            && key_of(&d["order"]) == key
            && d["selectionRef"] == digest(s)
            && d["orderDigest"] == digest(&d["order"])
            && db.last("slot", string(&p["scope"])?)?["key"] == key
            && usage["key"] == key
            && usage["reserved"] == assignment["reserved"]
            && assignment["reserved"] == p["reserve"],
        "APPROVAL"
    );
    Ok(assignment)
}

pub(super) fn start(
    db: &Ledger,
    p: &Value,
    key: &str,
    admit: impl FnOnce(&Value) -> Result<Value>,
    drive: impl FnOnce(&Value) -> Result<()>,
) -> Result<()> {
    let assignment = authorize(db, p, key)?;
    let decision = &assignment["decision"];
    ensure!(
        db.get("ready", key)? == decision["selectionRef"],
        "APPROVAL"
    );
    let job = admit(&decision["order"])?;
    if !job.is_null() {
        ensure!(
            job["id"] == key && job["order"] == decision["order"],
            "ORDER"
        );
        drive(&job)?;
    }
    Ok(())
}

pub(super) fn finish(
    db: &Ledger,
    scope: &str,
    key: &str,
    reason: &str,
    at: u64,
    revoke: impl FnOnce(&Value) -> Result<()>,
) -> Result<()> {
    db.atomic(|| {
        ensure!(db.last("slot", scope)?["key"] == key, "SLOT");
        let a = db.get("assignment", key)?;
        let d = &a["decision"];
        let job = db.load(key)?;
        let completed = matches!(reason, "OBSERVED" | "REEVALUATE" | "UNVERIFIED" | "OVERDUE");
        ensure!(job["pending"].is_null(), "NOT_TERMINAL");
        if completed {
            ensure!(job["phase"] == "MERGED", "NOT_TERMINAL");
        } else {
            ensure!(job.is_null() || (job["phase"]=="HELD" && (job["pr"].is_null() || !db.get("closed",key)?.is_null())), "NOT_TERMINAL");
            revoke(&d["order"])?;
            if job.is_null() && !db.get("approval",key)?.is_null() {
                let refused=json!({"id":key,"order":d["order"],"orderDigest":d["orderDigest"],
                    "approvalSource":"delegation","owner":1,"attempt":0,"cost":0,"phase":"HELD","reason":reason});
                db.save(&Value::Null,refused,"REFUSED",at,json!({"rule":"R34"}))?;
            }
        }
        let permit = string(&d["delegation"])?;
        let usage = db.last("usage", permit)?;
        let cost=number(&job["cost"]);
        ensure!(usage["key"]==key && cost<=number(&usage["reserved"]),"RESERVATION");
        let spent=number(&usage["spent"]).checked_add(cost).context("BUDGET")?;
        db.append("usage",permit,&json!({"spent":spent,"count":usage["count"],"reserved":0}))?;
        let result=json!({"version":d["version"],"key":key,"reason":reason,"retry":reason=="STALE_SELECTION"});
        db.append("candidate",string(&d["id"])?,&result)?;
        db.append("slot",scope,&json!({"released":key,"reason":reason,"at":at}))
    })
}
