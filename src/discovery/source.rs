use super::{Event, Record, Role, Source, State, identifier, parse};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const LIMIT: u64 = 8 * 1024 * 1024;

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
        github(source, db, |query| {
            request(
                "https://api.github.com/graphql",
                Some((&token, query)),
                deadline,
            )
        })?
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
    Ok(db.query_row("SELECT unixepoch(?)", [date], |r| r.get(0))?)
}

fn issue(db: &Connection, repo: &str, id: String, revision: u64, node: &Value) -> Result<Record> {
    let labels = &node["labels"];
    let names = labels["nodes"].as_array().context("GITHUB_LABELS")?;
    ensure!(labels["totalCount"] == names.len(), "INCOMPLETE_LABELS");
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
                ensure!(revision > 0 && seen.insert(id.clone()), "GITHUB_DUPLICATE");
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
    fn github_collects_both_pages_and_keeps_assignment_separate_from_text() -> Result<()> {
        let source = github_source();
        let mut calls = 0;
        let feed = github(&source, &Connection::open_in_memory()?, |query| {
            calls += 1;
            Ok(page(query))
        })?;
        let through = feed.through;
        let batch = feed.verify(&source, through, 10)?;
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
            "errors", "last", "changed", "labels", "count", "identity", "issuer",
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
