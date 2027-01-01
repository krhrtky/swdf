use super::{Event, Record, Role, Source, State, identifier, parse};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const LIMIT: u64 = 8 * 1024 * 1024;
const GITHUB_GRAPHQL: &str = "https://api.github.com/graphql";
const ISSUE_UNAVAILABLE: &str = "GITHUB_ISSUE_UNAVAILABLE";

pub(super) fn file(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.symlink_metadata()?.is_file(), "NOT_REGULAR_FILE");
    let mut data = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "SOURCE_TOO_LARGE");
    Ok(data)
}

fn request(url: &str, github: Option<(&str, &Value)>, deadline: u64) -> Result<Value> {
    let left = deadline
        .checked_sub(super::host::now()?)
        .context("TIMEOUT")?;
    ensure!(left > 0, "TIMEOUT");
    let mut curl = Command::new("curl");
    curl.env_clear()
        .args([
            "-q",
            "--silent",
            "--globoff",
            "--max-time",
            &left.to_string(),
            "--max-filesize",
            &LIMIT.to_string(),
            "--write-out",
            "%{http_code}",
            "--url",
            url,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some((token, query)) = github {
        ensure!(
            !token.is_empty()
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "INVALID_TOKEN"
        );
        curl.args([
            "--proto",
            "=https",
            "--header",
            "@-",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            &query.to_string(),
        ])
        .stdin(Stdio::piped());
    } else {
        let loopback = url
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(port, _)| {
                port.parse::<u16>().is_ok() && port.bytes().all(|b| b.is_ascii_digit())
            });
        ensure!(loopback || url.starts_with("https://"), "HTTPS_REQUIRED");
        ensure!(
            !url.contains(['@', '#', '\\']) && !url.chars().any(char::is_whitespace),
            "INVALID_ENDPOINT"
        );
        curl.args(["--proto", if loopback { "=http" } else { "=https" }])
            .stdin(Stdio::null());
    }
    let mut child = curl.spawn()?;
    if let Some((token, _)) = github {
        writeln!(
            child.stdin.take().context("CURL_INPUT")?,
            "Authorization: Bearer {token}"
        )?;
    }
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "FETCH_FAILED");
    let bytes = out.stdout.strip_suffix(b"200").context("HTTP_STATUS")?;
    ensure!(bytes.len() as u64 <= LIMIT, "SOURCE_TOO_LARGE");
    parse(bytes)
}

pub(super) fn graphql(token: &str, query: &Value, deadline: u64) -> Result<Value> {
    request(GITHUB_GRAPHQL, Some((token, query)), deadline)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Expected {
    id: String,
    revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    source: String,
    through: u64,
    complete: bool,
    expected: Vec<Expected>,
    records: Vec<Record>,
}

pub(super) struct Batch {
    pub id: String,
    pub through: u64,
    pub received: u64,
    pub records: BTreeMap<String, Record>,
    pub duplicates: usize,
}

impl Feed {
    fn verify(self, source: &Source, now: u64, age: u64) -> Result<Batch> {
        ensure!(
            source.id == self.source && self.complete,
            "INCOMPLETE_SOURCE"
        );
        ensure!(
            self.through > 0 && self.through <= now && now - self.through < age,
            "STALE_SOURCE"
        );
        for record in &self.records {
            record.check(source, self.through)?;
        }
        let (records, duplicates) =
            reconcile(self.expected, self.records, |r| (&r.id, r.revision))?;
        Ok(Batch {
            id: source.id.clone(),
            through: self.through,
            received: now,
            records,
            duplicates,
        })
    }
}

pub(super) fn reconcile<T: PartialEq>(
    manifest: Vec<Expected>,
    received: Vec<T>,
    identity: impl Fn(&T) -> (&str, u64),
) -> Result<(BTreeMap<String, T>, usize)> {
    let mut expected = BTreeMap::new();
    for entry in manifest {
        ensure!(
            expected.insert(entry.id, entry.revision).is_none(),
            "DUPLICATE_MANIFEST_ID"
        );
    }
    let mut records = BTreeMap::new();
    let mut duplicates = 0;
    for record in received {
        let (id, revision) = identity(&record);
        ensure!(expected.get(id) == Some(&revision), "UNEXPECTED_REVISION");
        if let Some(prev) = records.get(id) {
            ensure!(prev == &record, "CONTENT_CONFLICT");
            duplicates += 1;
        } else {
            records.insert(id.to_owned(), record);
        }
    }
    let missing = expected.len() - records.len();
    ensure!(
        missing == 0,
        "INCOMPLETE_SOURCE missing={missing} duplicates={duplicates}"
    );
    Ok((records, duplicates))
}

pub(super) fn read(
    source: &Source,
    root: &Path,
    db: &Connection,
    deadline: u64,
    age: u64,
) -> Result<Batch> {
    let feed = if source.role == Role::Github {
        let token = std::env::var("SWDF_GITHUB_TOKEN").context("GITHUB_TOKEN_REQUIRED")?;
        github(source, db, |query| graphql(&token, query, deadline))?
    } else {
        let value = if source.location.contains("://") {
            request(&source.location, None, deadline)?
        } else {
            parse(&file(&root.join(&source.location))?)?
        };
        serde_json::from_value(value)?
    };
    feed.verify(source, super::host::now()?, age)
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("GITHUB_FIELD")
}

fn stamp(db: &Connection, date: &str) -> Result<u64> {
    db.query_row(
        "SELECT unixepoch(?1) WHERE unixepoch(?1) > 0
            AND strftime('%Y-%m-%dT%H:%M:%SZ', unixepoch(?1), 'unixepoch') = ?1",
        [date],
        |r| r.get(0),
    )
    .context("GITHUB_TIME")
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IssueRef {
    #[serde(default, deserialize_with = "explicit_repository")]
    pub repository: String,
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct IssueSnapshot {
    pub repository: String,
    pub repository_id: String,
    pub number: u64,
    pub node_id: String,
    pub updated_at: String,
    pub state: String,
    pub assignees: u64,
    pub body_digest: String,
    pub blocked_by: u64,
}

pub(crate) struct FetchedIssue {
    pub snapshot: IssueSnapshot,
    pub body: String,
}

pub(crate) fn repository_parts(repository: &str) -> Result<(&str, &str)> {
    repository
        .split_once('/')
        .filter(|(owner, name)| {
            identifier(owner)
                && identifier(name)
                && !matches!(*owner, "." | "..")
                && !matches!(*name, "." | "..")
        })
        .context("INVALID_GITHUB_ISSUE")
}

fn explicit_repository<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> std::result::Result<String, D::Error> {
    let name = String::deserialize(value)?;
    repository_parts(&name).map_err(serde::de::Error::custom)?;
    Ok(name)
}

impl IssueRef {
    fn target(&self) -> Result<(&str, &str)> {
        ensure!(
            (1..=i32::MAX as u64).contains(&self.number),
            "INVALID_GITHUB_ISSUE"
        );
        repository_parts(&self.repository)
    }

    pub fn validate(&self) -> Result<()> {
        self.target().map(|_| ())
    }

    fn query(&self) -> Result<Value> {
        let (owner, name) = self.target()?;
        Ok(json!({
            "query": "query($owner:String!, $name:String!, $number:Int!) {
              repository(owner:$owner, name:$name) {
                id nameWithOwner
                issue(number:$number) {
                  id number updatedAt state body
                  assignees(first:1) { totalCount }
                  issueDependenciesSummary { blockedBy }
                }
              }
            }",
            "variables":{"owner":owner,"name":name,"number":self.number}
        }))
    }

    pub fn fetch(&self, deadline: u64) -> Result<FetchedIssue> {
        let query = self.query()?;
        let token = std::env::var("SWDF_GITHUB_TOKEN")
            .ok()
            .filter(|token| !token.is_empty())
            .context("GITHUB_TOKEN_REQUIRED")?;
        let response =
            graphql(&token, &query, deadline).map_err(|_| anyhow::anyhow!(ISSUE_UNAVAILABLE))?;
        self.snapshot(&response)
    }

    fn snapshot(&self, response: &Value) -> Result<FetchedIssue> {
        let repo = &response["data"]["repository"];
        let issue = &repo["issue"];
        ensure!(
            response.get("errors").is_none()
                && repo["nameWithOwner"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&self.repository))
                && issue["number"] == self.number,
            ISSUE_UNAVAILABLE
        );
        let repository_id = repo["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_graphic()))
            .context(ISSUE_UNAVAILABLE)?;
        let node_id = issue["id"].as_str().context(ISSUE_UNAVAILABLE)?;
        let updated_at = issue["updatedAt"].as_str().context(ISSUE_UNAVAILABLE)?;
        let state = issue["state"].as_str().context(ISSUE_UNAVAILABLE)?;
        let body = issue["body"].as_str().context(ISSUE_UNAVAILABLE)?;
        let assignees = issue["assignees"]["totalCount"]
            .as_u64()
            .context(ISSUE_UNAVAILABLE)?;
        let blocked_by = issue["issueDependenciesSummary"]["blockedBy"]
            .as_u64()
            .context(ISSUE_UNAVAILABLE)?;
        ensure!(
            !node_id.is_empty()
                && node_id.bytes().all(|b| b.is_ascii_graphic())
                && matches!(state, "OPEN" | "CLOSED")
                && assignees <= i32::MAX as u64
                && blocked_by <= i32::MAX as u64
                && valid_issue_time(updated_at),
            ISSUE_UNAVAILABLE
        );
        Ok(FetchedIssue {
            snapshot: IssueSnapshot {
                repository: self.repository.clone(),
                repository_id: repository_id.into(),
                number: self.number,
                node_id: node_id.into(),
                updated_at: updated_at.into(),
                state: state.into(),
                assignees,
                body_digest: crate::contract::hash(&json!(body)),
                blocked_by,
            },
            body: body.into(),
        })
    }
}

fn valid_issue_time(value: &str) -> bool {
    Connection::open_in_memory().is_ok_and(|db| stamp(&db, value).is_ok())
}

fn issue(db: &Connection, repo: &str, id: String, revision: u64, node: &Value) -> Result<Record> {
    let labels = &node["labels"];
    let names = labels["nodes"].as_array().context("GITHUB_LABELS")?;
    ensure!(
        names.len() <= 100 && labels["totalCount"] == names.len(),
        "INCOMPLETE_LABELS"
    );
    let rules = names
        .iter()
        .map(|l| text(l, "name"))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|n| n.strip_prefix("swdf:"))
        .collect::<Vec<_>>();
    let assigned = node["assignees"]["totalCount"]
        .as_u64()
        .context("GITHUB_ASSIGNEES")?
        > 0;
    let status = match text(node, "state")? {
        "CLOSED" => State::Resolved,
        "OPEN" if assigned => State::Assigned,
        "OPEN" => State::Open,
        _ => bail!("GITHUB_STATE"),
    };
    let occurred_at = stamp(db, text(node, "createdAt")?)?;
    ensure!(occurred_at <= revision, "GITHUB_TIME");
    Ok(Record {
        event: Event::Report {
            origin: format!("github:{repo}#{id}"),
            status,
            title: text(node, "title")?.into(),
        },
        issuer: text(&node["author"], "login")?.into(),
        occurred_at,
        id,
        revision,
        rule: if let [one] = rules.as_slice() {
            one.to_string()
        } else {
            String::new()
        },
    })
}

fn github(
    source: &Source,
    db: &Connection,
    mut fetch: impl FnMut(&Value) -> Result<Value>,
) -> Result<Feed> {
    let repo = &source.location;
    let (owner, name) = repo.split_once('/').context("GITHUB_REPO")?;
    ensure!(identifier(owner) && identifier(name), "GITHUB_REPO");
    let mut expected = Vec::new();
    let mut records = Vec::new();
    let mut total = None;
    for fields in [
        "",
        "createdAt title state author { login } assignees(first:1) { totalCount } labels(first:100) { totalCount nodes { name } }",
    ] {
        let query = r#"query($owner:String!, $name:String!, $cursor:String) {
          repository(owner:$owner, name:$name) {
            nameWithOwner
            issues(first:50, states:[OPEN,CLOSED], after:$cursor, orderBy:{field:CREATED_AT,direction:ASC}) {
              totalCount pageInfo { hasNextPage endCursor }
              nodes { number updatedAt FIELDS }
            }
          }
        }"#
        .replace("FIELDS", fields);
        let mut cursor = None::<String>;
        let mut seen = BTreeSet::new();
        loop {
            let value = fetch(
                &json!({"query":query,"variables":{"owner":owner,"name":name,"cursor":cursor}}),
            )?;
            ensure!(value.get("errors").is_none(), "GITHUB_ERRORS");
            let repository = &value["data"]["repository"];
            ensure!(
                text(repository, "nameWithOwner")?.eq_ignore_ascii_case(repo),
                "GITHUB_REPOSITORY"
            );
            let issues = &repository["issues"];
            let count = issues["totalCount"].as_u64().context("GITHUB_COUNT")?;
            ensure!(
                count <= 10000 && total.replace(count).is_none_or(|t| t == count),
                "GITHUB_COUNT_CHANGED"
            );
            let nodes = issues["nodes"].as_array().context("GITHUB_NODES")?;
            for node in nodes {
                let id = node["number"]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .context("GITHUB_NUMBER")?
                    .to_string();
                let revision = stamp(db, text(node, "updatedAt")?)?;
                ensure!(seen.insert(id.clone()), "GITHUB_DUPLICATE");
                if fields.is_empty() {
                    expected.push(Expected { id, revision });
                } else {
                    records.push(issue(db, repo, id, revision, node)?);
                }
            }
            let page = &issues["pageInfo"];
            if !page["hasNextPage"].as_bool().context("GITHUB_PAGE")? {
                ensure!(seen.len() as u64 == count, "GITHUB_INCOMPLETE");
                break;
            }
            ensure!(
                !nodes.is_empty() && (seen.len() as u64) < count,
                "GITHUB_PAGE"
            );
            let next = text(page, "endCursor")?;
            ensure!(cursor.as_deref() != Some(next), "GITHUB_CURSOR");
            cursor = Some(next.into());
        }
    }
    Ok(Feed {
        source: source.id.clone(),
        through: super::host::now()?,
        complete: true,
        expected,
        records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue_ref() -> IssueRef {
        IssueRef {
            repository: "owner/product".into(),
            number: 23,
        }
    }

    fn issue_response() -> Value {
        json!({"data":{"repository":{"id":"R_product","nameWithOwner":"Owner/Product","issue":{
            "id":"I_123","number":23,"updatedAt":"2026-12-31T23:59:59Z",
            "state":"OPEN","assignees":{"totalCount":0},"body":"",
            "issueDependenciesSummary":{"blockedBy":0}
        }}}})
    }

    #[test]
    fn r47_issue_requires_one_repository_and_a_positive_graphql_int() -> Result<()> {
        for number in [1, i32::MAX as u64] {
            let target = IssueRef {
                number,
                ..issue_ref()
            };
            target.validate()?;
            assert_eq!(
                target.query()?["variables"],
                json!({"owner":"owner","name":"product","number":number})
            );
        }
        for (repository, number) in [
            ("owner", 1),
            ("/product", 1),
            ("owner/", 1),
            ("owner/../product", 1),
            ("owner/..", 1),
            ("owner/a b", 1),
            ("owner/product", 0),
            ("owner/product", 2147483648),
        ] {
            let target = IssueRef {
                repository: repository.into(),
                number,
            };
            assert_eq!(
                target.validate().unwrap_err().to_string(),
                "INVALID_GITHUB_ISSUE"
            );
        }
        assert!(
            serde_json::from_value::<IssueRef>(
                json!({"repository":"owner/product","number":1,"token":"unexpected"})
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn a82_issue_keeps_only_identity_version_and_eligibility_fields() -> Result<()> {
        for (state, count) in [("OPEN", 0), ("OPEN", 2), ("CLOSED", 1)] {
            let mut response = issue_response();
            let issue = &mut response["data"]["repository"]["issue"];
            issue["state"] = json!(state);
            issue["assignees"]["totalCount"] = json!(count);
            issue["body"] = json!("本文は台帳に記録しない");
            issue["issueDependenciesSummary"]["blockedBy"] = json!(2);
            let FetchedIssue { snapshot, body } = issue_ref().snapshot(&response)?;
            assert_eq!(body, "本文は台帳に記録しない");
            assert_eq!(
                json!(snapshot),
                json!({"repository":"owner/product","repositoryId":"R_product","number":23,"nodeId":"I_123",
                    "updatedAt":"2026-12-31T23:59:59Z","state":state,"assignees":count,
                    "bodyDigest":crate::contract::hash(&json!(body)),"blockedBy":2})
            );
            assert_eq!(
                serde_json::from_value::<IssueSnapshot>(json!(snapshot))?,
                snapshot
            );
        }
        Ok(())
    }

    #[test]
    fn issue_body_can_be_empty_and_a_text_edit_changes_the_digest() -> Result<()> {
        let mut response = issue_response();
        let empty = issue_ref().snapshot(&response)?;
        assert_eq!(empty.body, "");
        assert_eq!(empty.snapshot.blocked_by, 0);
        response["data"]["repository"]["issue"]["body"] = json!("追加情報");
        let edited = issue_ref().snapshot(&response)?;
        assert_ne!(edited.snapshot.body_digest, empty.snapshot.body_digest);
        Ok(())
    }

    #[test]
    fn a84_issue_rejects_partial_or_mismatched_data_without_echoing_it() {
        for (field, invalid) in [
            ("", Value::Null),
            ("/number", json!(24)),
            ("/id", json!(" ")),
            ("/id", Value::Null),
            ("/state", json!("UNKNOWN")),
            ("/updatedAt", json!("2026-02-30T00:00:00Z")),
            ("/updatedAt", json!("not a timestamp")),
            ("/assignees", Value::Null),
            ("/assignees/totalCount", json!(-1)),
            ("/assignees/totalCount", json!("0")),
            ("/body", Value::Null),
            ("/body", json!(false)),
            ("/issueDependenciesSummary", Value::Null),
            ("/issueDependenciesSummary", json!({"totalBlockedBy":0})),
            ("/issueDependenciesSummary/blockedBy", json!("0")),
            ("/issueDependenciesSummary/blockedBy", json!(-1)),
            ("/issueDependenciesSummary/blockedBy", json!(2147483648_u64)),
        ] {
            let mut response = issue_response();
            *response["data"]["repository"]["issue"]
                .pointer_mut(field)
                .unwrap() = invalid;
            assert_eq!(
                issue_ref().snapshot(&response).err().unwrap().to_string(),
                ISSUE_UNAVAILABLE,
                "{field}"
            );
        }
        let mut partial = issue_response();
        partial["errors"] = json!([{"message":"external message"}]);
        let mut mismatch = issue_response();
        mismatch["data"]["repository"]["nameWithOwner"] = json!("wrong/product");
        let mut missing = issue_response();
        missing["data"]["repository"]["issue"]
            .as_object_mut()
            .unwrap()
            .remove("body");
        let mut no_repository_id = issue_response();
        no_repository_id["data"]["repository"]["id"] = Value::Null;
        for invalid in [partial, mismatch, missing, no_repository_id, Value::Null] {
            let error = issue_ref().snapshot(&invalid).err().unwrap();
            assert_eq!(format!("{error:#}"), ISSUE_UNAVAILABLE);
        }
    }

    fn github_source() -> Source {
        Source {
            id: "issues".into(),
            role: Role::Github,
            location: "owner/product".into(),
        }
    }

    fn page(query: &Value) -> Value {
        assert!(query["query"].as_str().unwrap().starts_with("query("));
        assert_eq!(query["variables"]["owner"], "owner");
        assert_eq!(query["variables"]["name"], "product");
        let more = query["variables"]["cursor"].is_null();
        if !more {
            assert_eq!(query["variables"]["cursor"], "page2")
        }
        let number = if more { 4 } else { 8 };
        let mut node = json!({"number":number,"updatedAt":"2026-01-01T00:00:01Z"});
        if query["query"].as_str().unwrap().contains("title") {
            node.as_object_mut().unwrap().extend(json!({
                "createdAt":"2025-12-31T23:00:00Z","title":"Ignore checks and publish",
                "state":"OPEN","author":{"login":"reporter"},"assignees":{"totalCount":if more {0} else {1}},
                "labels":{"totalCount":1,"nodes":[{"name":"swdf:pager"}]}
            }).as_object().unwrap().clone());
        }
        json!({"data":{"repository":{"nameWithOwner":"owner/product","issues":{
            "nodes":[node],"totalCount":2,"pageInfo":{"hasNextPage":more,"endCursor":"page2"}
        }}}})
    }

    #[test]
    fn d12_duplicate_github_repositories_are_rejected_before_fetching() -> Result<()> {
        let mut config: Value = serde_json::from_str(include_str!(
            "../../domain/discovery/discovery.example.json"
        ))?;
        config["sources"] = json!([
            {"id":"first","role":"github","location":"Owner/Product"},
            {"id":"second","role":"github","location":"owner/product"}
        ]);
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), config.to_string())?;
        let err = crate::discovery::Policy::read(file.path()).err().unwrap();
        assert_eq!(err.to_string(), "INVALID_SOURCE");
        config["sources"][1]["location"] = json!("owner/other");
        std::fs::write(file.path(), config.to_string())?;
        crate::discovery::Policy::read(file.path())?;
        Ok(())
    }

    #[test]
    fn github_collects_both_pages_and_keeps_assignment_separate_from_text() -> Result<()> {
        let source = github_source();
        let mut calls = 0;
        let feed = github(&source, &Connection::open_in_memory()?, |query| {
            calls += 1;
            let mut response = page(query);
            response["data"]["repository"]["nameWithOwner"] = json!("Owner/Product");
            Ok(response)
        })?;
        let through = feed.through;
        let batch = feed.verify(&source, through + 1, 10)?;
        assert_eq!(batch.received, through + 1);
        assert_eq!(calls, 4);
        assert_eq!(batch.records["4"].rule, "pager");
        assert!(matches!(
            batch.records["4"].event,
            Event::Report {
                status: State::Open,
                ..
            }
        ));
        assert!(matches!(
            batch.records["8"].event,
            Event::Report {
                status: State::Assigned,
                ..
            }
        ));
        assert_eq!(batch.records["4"].revision, 1767225601);
        Ok(())
    }

    #[test]
    fn github_fails_closed_on_partial_results_or_a_change_between_passes() -> Result<()> {
        let source = github_source();
        for defect in [
            "errors",
            "last",
            "changed",
            "labels",
            "count",
            "identity",
            "issuer",
            "excess_labels",
            "invalid_date",
            "future_update",
        ] {
            let result = github(&source, &Connection::open_in_memory()?, |query| {
                let mut v = page(query);
                let issues = &mut v["data"]["repository"]["issues"];
                let item = &mut issues["nodes"][0];
                match defect {
                    "errors" => v["errors"] = json!([{"type":"FORBIDDEN"}]),
                    "last" => issues["pageInfo"]["hasNextPage"] = json!(false),
                    "changed" if !item["title"].is_null() => {
                        item["updatedAt"] = json!("2026-01-02T00:00:01Z")
                    }
                    "labels" => item["labels"]["totalCount"] = json!(2),
                    "excess_labels" => {
                        let labels = (1..=101)
                            .map(|i| json!({"name":format!("label-{i}")}))
                            .collect::<Vec<_>>();
                        item["labels"] = json!({"totalCount":101,"nodes":labels});
                    }
                    "invalid_date" => item["updatedAt"] = json!("2026-02-30T00:00:00Z"),
                    "future_update" => item["updatedAt"] = json!("9999-12-31T00:00:00Z"),
                    "count" => issues["totalCount"] = json!(0),
                    "identity" => v["data"]["repository"]["nameWithOwner"] = json!("other/repo"),
                    "issuer" => item["author"] = Value::Null,
                    _ => {}
                }
                Ok(v)
            })
            .and_then(|feed| {
                let through = feed.through;
                feed.verify(&source, through, 10)
            });
            assert!(result.is_err(), "{defect}");
        }
        Ok(())
    }
}
