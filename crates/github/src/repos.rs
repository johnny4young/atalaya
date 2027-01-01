use crate::sync::AT_ONCE;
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
    let ask = |after: &str| {
        source.graphql(&format!(
            "{{viewer{{login organizations(first:100{after}){{pageInfo{{hasNextPage endCursor}} nodes{{login}}}}}}}}"
        ))
    };
    let mut viewer = ask("")?;
    let me = text(&viewer, "/viewer/login").to_string();
    if me.is_empty() {
        return Err(incomplete());
    }
    let mut owners = vec![me.clone()];
    let mut read = || -> Result<(), Fault> {
        loop {
            let orgs = part(part(&viewer, "viewer")?, "organizations")?;
            owners.extend(nodes(orgs, "/nodes").map(|o| text(o, "/login").into()));
            if orgs.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(true)) {
                return Ok(());
            }
            let cursor = quote(text(orgs, "/pageInfo/endCursor"));
            viewer = ask(&format!(",after:{cursor}"))?;
        }
    };
    // Organizations that do not come leave the ones found so far.
    if let Err(fault) = read() {
        eprintln!("atalaya: organizations: {fault}");
    }
    // One question per owner: together GitHub takes too long and gives up.
    let mut lists = vec![];
    for group in owners.chunks(AT_ONCE) {
        std::thread::scope(|threads| {
            let asked: Vec<_> =
                group.iter().map(|o| threads.spawn(move || repos_of(source, o))).collect();
            lists.extend(asked.into_iter().map(|t| t.join().unwrap()));
        });
    }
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
