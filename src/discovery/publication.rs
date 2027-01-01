use super::source::{graphql, repository_parts};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const UNAVAILABLE: &str = "GITHUB_PUBLICATION_UNAVAILABLE";
const WRONG_TARGET: &str = "GITHUB_PUBLICATION_TARGET_MISMATCH";
const CONFLICT: &str = "GITHUB_PUBLICATION_CONFLICT";

#[derive(Clone, Debug)]
pub(crate) struct DevelopmentRepo {
    pub node_id: String,
    pub database_id: u64,
    pub head: String,
}

#[derive(Clone, Copy)]
pub(crate) struct Target<'a> {
    pub name: &'a str,
    pub node_id: &'a str,
}

pub(crate) enum Post<'a> {
    Create {
        target: Target<'a>,
        title: &'a str,
        body: &'a str,
    },
    Comment {
        target: Target<'a>,
        number: u64,
        node_id: &'a str,
        body: &'a str,
    },
}

impl Post<'_> {
    fn target(&self) -> Target<'_> {
        match *self {
            Self::Create { target, .. } | Self::Comment { target, .. } => target,
        }
    }
}

const RESOLVE: &str = r#"query($owner:String!, $name:String!) {
  repository(owner:$owner, name:$name) {
    id databaseId nameWithOwner
    ref(qualifiedName:"refs/heads/main") { target { oid } }
  }
}"#;
const REPOSITORY: &str = "query($repo:ID!) {
  node(id:$repo) { ... on Repository { id nameWithOwner } }
}";
const ISSUES: &str = "query($repo:ID!) {
  node(id:$repo) { ... on Repository {
    id nameWithOwner
    issues(first:100, states:[OPEN,CLOSED]) {
      totalCount pageInfo { hasNextPage } nodes { number viewerDidAuthor body }
    }
  } }
}";
const COMMENTS: &str = "query($repo:ID!, $number:Int!) {
  node(id:$repo) { ... on Repository {
    id nameWithOwner
    issue(number:$number) {
      id number
      comments(first:100) {
        totalCount pageInfo { hasNextPage }
        nodes { databaseId:fullDatabaseId viewerDidAuthor body }
      }
    }
  } }
}";
const ISSUE: &str = "query($repo:ID!, $number:Int!) {
  node(id:$repo) { ... on Repository { id nameWithOwner issue(number:$number) { id number } } }
}";
const CREATE: &str = "mutation($repo:ID!, $title:String!, $body:String!) {
  createIssue(input:{repositoryId:$repo,title:$title,body:$body}) {
    issue { id number title body viewerDidAuthor repository { id nameWithOwner } }
  }
}";
const COMMENT: &str = "mutation($subject:ID!, $body:String!) {
  addComment(input:{subjectId:$subject,body:$body}) {
    commentEdge { node {
      databaseId:fullDatabaseId body viewerDidAuthor
      issue { id number repository { id nameWithOwner } }
    } }
  }
}";

pub(crate) fn resolve(name: &str, deadline: u64) -> Result<DevelopmentRepo> {
    let (owner, repository) = repository_parts(name)?;
    let token = std::env::var("SWDF_GITHUB_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
        .context("GITHUB_TOKEN_REQUIRED")?;
    let data = exchange(
        &token,
        RESOLVE,
        json!({"owner":owner,"name":repository}),
        deadline,
    )
    .context("GITHUB_REPOSITORY_UNAVAILABLE")?;
    development_repo(name, &data["repository"])
}

fn development_repo(name: &str, repo: &Value) -> Result<DevelopmentRepo> {
    let node_id = repository_id(name, repo).context("GITHUB_REPOSITORY_CHANGED")?;
    let database_id = repo["databaseId"]
        .as_u64()
        .filter(|id| *id > 0)
        .context("GITHUB_REPOSITORY_CHANGED")?;
    let head = repo["ref"]["target"]["oid"]
        .as_str()
        .filter(|id| super::oid(id))
        .context("GITHUB_BASE_CHANGED")?;
    Ok(DevelopmentRepo {
        node_id: node_id.to_owned(),
        database_id,
        head: head.to_owned(),
    })
}

fn request(query: &str, variables: Value, deadline: u64) -> Result<Value> {
    let token = std::env::var("SWDF_GITHUB_WRITE_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
        .context("GITHUB_WRITE_TOKEN_REQUIRED")?;
    exchange(&token, query, variables, deadline)
}

fn exchange(token: &str, query: &str, variables: Value, deadline: u64) -> Result<Value> {
    let input = json!({"query":query,"variables":variables});
    let response = graphql(token, &input, deadline).ok().context(UNAVAILABLE)?;
    response_data(response)
}

fn response_data(mut response: Value) -> Result<Value> {
    ensure!(
        response.get("errors").is_none() && response["data"].is_object(),
        UNAVAILABLE
    );
    Ok(response["data"].take())
}

fn repository_id<'a>(name: &str, repo: &'a Value) -> Result<&'a str> {
    ensure!(
        repo["nameWithOwner"]
            .as_str()
            .is_some_and(|actual| actual.eq_ignore_ascii_case(name)),
        WRONG_TARGET
    );
    repo["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_graphic()))
        .context(WRONG_TARGET)
}

fn check_repository(target: Target<'_>, repo: &Value) -> Result<()> {
    ensure!(
        repository_id(target.name, repo)? == target.node_id,
        WRONG_TARGET
    );
    Ok(())
}

fn check_issue(issue: &Value, number: u64, node_id: &str) -> Result<()> {
    ensure!(
        (1..=i32::MAX as u64).contains(&number)
            && !node_id.trim().is_empty()
            && issue["number"] == number
            && issue["id"] == node_id,
        WRONG_TARGET
    );
    Ok(())
}

fn post_id(post: &Post<'_>, node: &Value) -> Result<u64> {
    match post {
        Post::Create { .. } => node["number"]
            .as_u64()
            .filter(|n| (1..=i32::MAX as u64).contains(n)),
        Post::Comment { .. } => node["databaseId"]
            .as_str()
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| *n > 0),
    }
    .context(UNAVAILABLE)
}

pub(crate) fn find(post: &Post<'_>, marker: &str, deadline: u64) -> Result<Option<u64>> {
    ensure!(!marker.trim().is_empty(), CONFLICT);
    let repo = post.target().node_id;
    let data = match *post {
        Post::Create { .. } => request(ISSUES, json!({"repo":repo}), deadline)?,
        Post::Comment { number, .. } => {
            request(COMMENTS, json!({"repo":repo,"number":number}), deadline)?
        }
    };
    find_marker(post, marker, &data["node"])
}

fn find_marker(post: &Post<'_>, marker: &str, repo: &Value) -> Result<Option<u64>> {
    check_repository(post.target(), repo)?;
    let page = match *post {
        Post::Create { .. } => &repo["issues"],
        Post::Comment {
            number, node_id, ..
        } => {
            check_issue(&repo["issue"], number, node_id)?;
            &repo["issue"]["comments"]
        }
    };
    let nodes = page["nodes"].as_array().context(UNAVAILABLE)?;
    ensure!(
        nodes.len() <= 100
            && page["totalCount"] == nodes.len()
            && page["pageInfo"]["hasNextPage"] == false,
        UNAVAILABLE
    );
    let mut seen = BTreeSet::new();
    let mut found = None;
    for node in nodes {
        let id = post_id(post, node)?;
        ensure!(seen.insert(id), UNAVAILABLE);
        let own = node["viewerDidAuthor"].as_bool().context(UNAVAILABLE)?;
        let body = node["body"].as_str().context(UNAVAILABLE)?;
        if body.contains(marker) {
            ensure!(own && found.is_none(), CONFLICT);
            found = Some(id);
        }
    }
    Ok(found)
}

pub(crate) fn send(post: &Post<'_>, deadline: u64) -> Result<u64> {
    let repo = post.target().node_id;
    let current = match *post {
        Post::Create { .. } => request(REPOSITORY, json!({"repo":repo}), deadline)?,
        Post::Comment { number, .. } => {
            request(ISSUE, json!({"repo":repo,"number":number}), deadline)?
        }
    };
    check_repository(post.target(), &current["node"])?;
    let data = match *post {
        Post::Create { title, body, .. } => request(
            CREATE,
            json!({"repo":repo,"title":title,"body":body}),
            deadline,
        )?,
        Post::Comment {
            number,
            node_id,
            body,
            ..
        } => {
            check_issue(&current["node"]["issue"], number, node_id)?;
            request(COMMENT, json!({"subject":node_id,"body":body}), deadline)?
        }
    };
    sent_id(post, &data)
}

fn sent_id(post: &Post<'_>, data: &Value) -> Result<u64> {
    let (node, body) = match *post {
        Post::Create {
            target,
            title,
            body,
        } => {
            let issue = &data["createIssue"]["issue"];
            check_repository(target, &issue["repository"])?;
            ensure!(
                issue["id"].as_str().is_some_and(|id| !id.trim().is_empty())
                    && issue["title"] == title,
                UNAVAILABLE
            );
            (issue, body)
        }
        Post::Comment {
            target,
            number,
            node_id,
            body,
        } => {
            let comment = &data["addComment"]["commentEdge"]["node"];
            let issue = &comment["issue"];
            check_repository(target, &issue["repository"])?;
            check_issue(issue, number, node_id)?;
            (comment, body)
        }
    };
    ensure!(
        node["viewerDidAuthor"] == true && node["body"] == body,
        UNAVAILABLE
    );
    post_id(post, node)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER: &str = "<!-- swdf:23 -->";
    const BODY: &str = "確認が必要です。\n<!-- swdf:23 -->";
    const SHOP: Target<'static> = Target {
        name: "example/shop",
        node_id: "R_shop",
    };
    const INVENTORY: Target<'static> = Target {
        name: "warehouse/inventory",
        node_id: "R_inventory",
    };
    const NEW: Post<'static> = Post::Create {
        target: SHOP,
        title: "確認依頼",
        body: BODY,
    };
    const REPLY: Post<'static> = Post::Comment {
        target: SHOP,
        number: 23,
        node_id: "I_23",
        body: BODY,
    };

    fn repo() -> Value {
        json!({"id":SHOP.node_id,"nameWithOwner":SHOP.name})
    }

    fn issue() -> Value {
        json!({"id":"I_23","number":23,"title":"確認依頼","body":BODY,
            "viewerDidAuthor":true,"repository":repo()})
    }

    fn comment() -> Value {
        json!({"databaseId":"4294967297","viewerDidAuthor":true,"body":BODY,"issue":issue()})
    }

    fn page(nodes: &[Value]) -> Value {
        json!({"nodes":nodes,"totalCount":nodes.len(),"pageInfo":{"hasNextPage":false}})
    }

    #[test]
    fn resolution_requires_an_exact_repository_name_except_for_case_and_a_valid_id() -> Result<()> {
        assert_eq!(repository_id("EXAMPLE/Shop", &repo())?, SHOP.node_id);
        assert!(repository_id("another/shop", &repo()).is_err());
        for invalid in [Value::Null, json!(""), json!("R_ bad"), json!(123)] {
            let mut response = repo();
            response["id"] = invalid;
            assert!(repository_id(SHOP.name, &response).is_err());
        }
        Ok(())
    }

    #[test]
    fn development_repository_requires_both_ids_and_the_main_head() -> Result<()> {
        let head = "0123456789abcdef0123456789abcdef01234567";
        let mut response = repo();
        response["databaseId"] = json!(101);
        response["ref"] = json!({"target":{"oid":head}});
        let resolved = development_repo("EXAMPLE/Shop", &response)?;
        assert_eq!(resolved.node_id, SHOP.node_id);
        assert_eq!(resolved.database_id, 101);
        assert_eq!(resolved.head, head);
        assert!(development_repo(INVENTORY.name, &response).is_err());
        for (path, value) in [
            ("/id", Value::Null),
            ("/databaseId", Value::Null),
            ("/databaseId", json!(0)),
            ("/databaseId", json!(-1)),
            ("/databaseId", json!("101")),
            ("/ref", Value::Null),
            ("/ref/target", Value::Null),
            ("/ref/target/oid", Value::Null),
            ("/ref/target/oid", json!(head.to_ascii_uppercase())),
            ("/ref/target/oid", json!("g".repeat(40))),
            ("/ref/target/oid", json!("a".repeat(39))),
            ("/ref/target/oid", json!("a".repeat(41))),
        ] {
            let mut invalid = response.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(development_repo(SHOP.name, &invalid).is_err(), "{path}");
        }
        Ok(())
    }

    #[test]
    fn markers_and_receipts_cannot_cross_repository_boundaries() -> Result<()> {
        let create = Post::Create {
            target: INVENTORY,
            title: "確認依頼",
            body: BODY,
        };
        let reply = Post::Comment {
            target: INVENTORY,
            number: 23,
            node_id: "I_23",
            body: BODY,
        };
        let inventory = json!({"id":INVENTORY.node_id,"nameWithOwner":"Warehouse/Inventory"});
        let mut target = inventory.clone();
        target["issues"] = page(&[issue()]);
        target["issue"] = issue();
        target["issue"]["comments"] = page(&[comment()]);
        assert_eq!(find_marker(&create, MARKER, &target)?, Some(23));
        assert_eq!(find_marker(&reply, MARKER, &target)?, Some(4294967297));
        assert!(find_marker(&NEW, MARKER, &target).is_err());
        assert!(find_marker(&REPLY, MARKER, &target).is_err());

        let mut posted = json!({"createIssue":{"issue":issue()}});
        let mut commented = json!({"addComment":{"commentEdge":{"node":comment()}}});
        posted["createIssue"]["issue"]["repository"] = inventory.clone();
        commented["addComment"]["commentEdge"]["node"]["issue"]["repository"] = inventory;
        assert_eq!(sent_id(&create, &posted)?, 23);
        assert_eq!(sent_id(&reply, &commented)?, 4294967297);
        assert!(sent_id(&NEW, &posted).is_err());
        assert!(sent_id(&REPLY, &commented).is_err());
        target["id"] = json!(SHOP.node_id);
        assert!(check_repository(INVENTORY, &target).is_err());
        assert!(check_repository(SHOP, &target).is_err());
        Ok(())
    }

    #[test]
    fn only_one_marker_from_the_current_viewer_can_resolve_a_post() -> Result<()> {
        let mut target = repo();
        target["issues"] = page(&[]);
        assert_eq!(find_marker(&NEW, MARKER, &target)?, None);
        target["issues"] = page(&[issue()]);
        target["issues"]["nodes"][0]["body"] = json!(format!("編集済み {MARKER}"));
        assert_eq!(find_marker(&NEW, MARKER, &target)?, Some(23));
        target["issues"]["nodes"][0]["viewerDidAuthor"] = json!(false);
        assert_eq!(
            find_marker(&NEW, MARKER, &target).unwrap_err().to_string(),
            CONFLICT
        );
        let mut second = issue();
        second["number"] = json!(24);
        target["issues"] = page(&[issue(), second]);
        assert_eq!(
            find_marker(&NEW, MARKER, &target).unwrap_err().to_string(),
            CONFLICT
        );
        Ok(())
    }

    #[test]
    fn partial_or_inconsistent_results_do_not_prove_absence() {
        let mut target = repo();
        target["issues"] = page(&[issue()]);
        for (path, value) in [
            ("/id", json!("other")),
            ("/nameWithOwner", json!("other/repo")),
            ("/issues/totalCount", json!(2)),
            ("/issues/pageInfo/hasNextPage", json!(true)),
            ("/issues/nodes/0/body", Value::Null),
            ("/issues/nodes/0/viewerDidAuthor", Value::Null),
            ("/issues/nodes/0/number", json!(0)),
        ] {
            let mut broken = target.clone();
            *broken.pointer_mut(path).unwrap() = value;
            assert!(find_marker(&NEW, "absent", &broken).is_err(), "{path}");
        }
        target["issues"] = page(&[issue(), issue()]);
        assert!(find_marker(&NEW, "absent", &target).is_err());
        let partial = json!({"errors":[{"message":"external data"}],"data":{"node":target}});
        assert_eq!(
            format!("{:#}", response_data(partial).unwrap_err()),
            UNAVAILABLE
        );
    }

    #[test]
    fn comment_identity_is_bound_to_the_original_issue_before_and_after_posting() -> Result<()> {
        let mut target = repo();
        target["issue"] = issue();
        target["issue"]["comments"] = page(&[comment()]);
        let result = json!({"addComment":{"commentEdge":{"node":comment()}}});
        assert_eq!(find_marker(&REPLY, MARKER, &target)?, Some(4294967297));
        assert_eq!(sent_id(&REPLY, &result)?, 4294967297);
        for (field, value) in [("number", json!(24)), ("id", json!("I_24"))] {
            let mut wrong_target = target.clone();
            wrong_target["issue"][field] = value.clone();
            assert!(find_marker(&REPLY, MARKER, &wrong_target).is_err());
            let mut wrong_result = result.clone();
            wrong_result["addComment"]["commentEdge"]["node"]["issue"][field] = value;
            assert!(sent_id(&REPLY, &wrong_result).is_err());
        }
        for (field, value) in [
            ("databaseId", json!("0")),
            ("databaseId", json!("invalid")),
            ("body", json!("different")),
            ("viewerDidAuthor", json!(false)),
        ] {
            let mut wrong = result.clone();
            wrong["addComment"]["commentEdge"]["node"][field] = value;
            assert!(sent_id(&REPLY, &wrong).is_err());
        }
        Ok(())
    }

    #[test]
    fn issue_creation_requires_the_expected_repository_author_and_content() -> Result<()> {
        let result = json!({"createIssue":{"issue":issue()}});
        assert_eq!(sent_id(&NEW, &result)?, 23);
        for (field, value) in [
            ("id", Value::Null),
            ("number", json!(0)),
            (
                "repository",
                json!({"nameWithOwner":SHOP.name,"id":"other"}),
            ),
            ("viewerDidAuthor", json!(false)),
            ("title", json!("another title")),
            ("body", json!("another body")),
        ] {
            let mut wrong = result.clone();
            wrong["createIssue"]["issue"][field] = value;
            assert!(sent_id(&NEW, &wrong).is_err(), "{field}");
        }
        Ok(())
    }
}
