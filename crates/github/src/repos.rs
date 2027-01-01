use crate::{Fault, Pick, Source, incomplete, nodes, part, quote, text, when};
use serde_json::Value;

/// A repo that can be put on the board.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Listed {
    pub owner: String,
    pub name: String,
    pub private: bool,
    pub archived: bool,
    pub fork: bool,
    pub pushed: Option<i64>,
    pub created: i64,
}

const FIELDS: &str =
    "pageInfo{hasNextPage endCursor} nodes{name isPrivate isArchived isFork pushedAt createdAt}";

/// Who the user is, and every repo of theirs and of their organizations, the latest worked on first.
pub fn list(source: &dyn Source) -> Result<(String, Vec<Listed>), Fault> {
    let mut me = String::new();
    let mut owners = vec![];
    let mut after = String::new();
    loop {
        let viewer = source.graphql(&format!(
            "{{viewer{{login organizations(first:100{after}){{pageInfo{{hasNextPage endCursor}} nodes{{login}}}}}}}}"
        ))?;
        if me.is_empty() {
            me = text(&viewer, "/viewer/login").to_string();
            if me.is_empty() {
                return Err(incomplete());
            }
            owners.push(me.clone());
        }
        let orgs = part(part(&viewer, "viewer")?, "organizations")?;
        owners.extend(
            nodes(orgs, "/nodes")
                .map(|o| text(o, "/login"))
                .filter(|l| !l.is_empty())
                .map(Into::into),
        );
        if orgs.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(true)) {
            break;
        }
        let cursor =
            serde_json::to_string(text(orgs, "/pageInfo/endCursor")).expect("string serializes");
        after = format!(",after:{cursor}");
    }
    // One question per owner, all at once: together GitHub takes too long and gives up.
    let lists: Vec<_> = std::thread::scope(|threads| {
        let asked: Vec<_> =
            owners.into_iter().map(|o| threads.spawn(move || repos_of(source, &o))).collect();
        asked.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut all = vec![];
    for (n, list) in lists.into_iter().enumerate() {
        match list {
            Ok(list) => all.extend(list),
            // An organization that does not answer does not hide the rest.
            Err(fault) if n == 0 => return Err(fault),
            Err(_) => {}
        }
    }
    Ok((me, all))
}

fn repos_of(source: &dyn Source, owner: &str) -> Result<Vec<Listed>, Fault> {
    let mut all = vec![];
    let mut after = String::new();
    let owner_q = quote(owner);
    loop {
        let answer = source.graphql(&format!(
            "{{repositoryOwner(login:{owner_q}){{repositories(first:100,ownerAffiliations:[OWNER],orderBy:{{field:PUSHED_AT,direction:DESC}}{after}){{{FIELDS}}}}}}}"
        ))?;
        let found = part(part(&answer, "repositoryOwner")?, "repositories")?;
        let flag = |r: &Value, name: &str| r[name].as_bool().unwrap_or(false);
        all.extend(nodes(found, "/nodes").map(|r| Listed {
            owner: owner.into(),
            name: text(r, "/name").into(),
            private: flag(r, "isPrivate"),
            archived: flag(r, "isArchived"),
            fork: flag(r, "isFork"),
            pushed: when(r, "/pushedAt"),
            created: when(r, "/createdAt").unwrap_or_default(),
        }));
        if found.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(true)) {
            return Ok(all);
        }
        after = format!(",after:{}", quote(text(found, "/pageInfo/endCursor")));
    }
}

/// What to start with: the user's own repos with work in the last month.
pub fn active(all: &[Listed], me: &str, now: i64) -> Vec<Pick> {
    const MOST: usize = 12;
    let lively = |r: &&Listed| {
        let recent = r.pushed.is_some_and(|t| now - t < 30 * 86_400);
        r.owner == me && !r.archived && !r.fork && recent
    };
    let repos = all.iter().filter(lively).take(MOST).map(|r| r.name.clone()).collect();
    vec![Pick { owner: me.into(), repos }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct FakeOrgs;

    impl Source for FakeOrgs {
        fn graphql(&self, query: &str) -> Result<Value, Fault> {
            let repo = |name: &str| {
                json!({
                    "name": name,
                    "isPrivate": false,
                    "isArchived": false,
                    "isFork": false,
                    "pushedAt": "2026-12-20T00:00:00Z",
                    "createdAt": "2026-12-01T00:00:00Z",
                })
            };
            if query.contains("organizations(first:100,after:\"org-p2\")") {
                return Ok(json!({
                    "viewer": {
                        "login": "me",
                        "organizations": {
                            "pageInfo": {"hasNextPage": false},
                            "nodes": [{"login": "org-two"}],
                        }
                    }
                }));
            }
            if query.contains("organizations(first:100)") {
                return Ok(json!({
                    "viewer": {
                        "login": "me",
                        "organizations": {
                            "pageInfo": {"hasNextPage": true, "endCursor": "org-p2"},
                            "nodes": [{"login": "org-one"}],
                        }
                    }
                }));
            }
            let (owner, name) = if query.contains("login:\"org-one\"") {
                ("org-one", "one")
            } else if query.contains("login:\"org-two\"") {
                ("org-two", "two")
            } else {
                ("me", "home")
            };
            Ok(json!({
                "repositoryOwner": {
                    "login": owner,
                    "repositories": {
                        "pageInfo": {"hasNextPage": false},
                        "nodes": [repo(name)],
                    }
                }
            }))
        }

        fn rest(&self, _: &str) -> Result<String, Fault> {
            unreachable!()
        }

        fn picture(&self, _: &str) -> Result<Vec<u8>, Fault> {
            unreachable!()
        }
    }

    #[test]
    fn list_paginates_organizations_past_first_page() {
        let (me, all) = list(&FakeOrgs).unwrap();
        assert_eq!(me, "me");
        let names: Vec<_> = all.iter().map(|r| (r.owner.as_str(), r.name.as_str())).collect();
        assert_eq!(names, [("me", "home"), ("org-one", "one"), ("org-two", "two")]);
    }
}
