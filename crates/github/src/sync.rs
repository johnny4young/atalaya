use crate::{Fault, Pick, Source, incomplete, login, nodes, number, part, text, when};
use atalaya_core::{
    Alert, Ci, Detail, Item, Kind, Repo, Severity, Snapshot, Space, github, iso, oldest_shown,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Mutex,
};

const DAY: i64 = 86_400;
/// Requests at the same time. GitHub asks for few.
const AT_ONCE: usize = 5;
/// How often to look for what the user sent to repos of others.
const MINE_EVERY: i64 = 10 * 60;
/// Commits read at once, unless the board shows more.
const MOST_COMMITS: usize = 1000;
/// The usual time between releases needs more of them than the board shows.
const EARLIER_RELEASES: i64 = 60 * DAY;
/// Open PRs whose checks come with the question about a repo: the ones it had, up to a page.
const CHECKED: std::ops::RangeInclusive<usize> = 30..=100;
/// Repos in one question. With too many, GitHub gives up on all of them.
const TOGETHER: usize = 10;
/// Questions GitHub may give up on in one refresh before no more are split.
const MOST_GIVEN_UP: usize = 20;
/// Given up one after another, the rest of a chunk is left. One bad repo takes five at most.
const MOST_IN_A_ROW: usize = 6;
/// Chunks in a row without an answer before no more are asked about.
const MOST_SILENT: usize = 2;

/// How far a repo is known, in GitHub's own words. Empty means not at all.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Mark {
    pub head: String,
    pub prs: String,
    pub issues: String,
    pub release: String,
    /// The first reading, which also brings what is open since long ago, was completed.
    pub whole: bool,
}

/// The board with what it takes to continue it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Saved {
    #[serde(flatten)]
    pub board: Snapshot,
    #[serde(default)]
    pub me: String,
    #[serde(default)]
    pub marks: BTreeMap<String, Mark>,
    #[serde(default)]
    pub mine_at: i64,
}

#[derive(Default, Debug)]
pub struct Report {
    /// Something on the board is different.
    pub changed: bool,
    /// Requests left this hour, and when they come back.
    pub left: usize,
    pub resets: i64,
    /// The user's latest repos, with when they were created.
    pub created: Vec<(String, i64)>,
    /// Repos that could not be read, with the reason.
    pub failed: Vec<(String, Fault)>,
}

impl Saved {
    pub fn new(now: i64) -> Self {
        let board = Snapshot { now, last_visit: now, spaces: vec![] };
        Self { board, me: String::new(), marks: BTreeMap::new(), mine_at: 0 }
    }

    /// A board made elsewhere is up to date until its own `now`.
    pub(crate) fn adopted(board: Snapshot) -> Self {
        let mut saved = Self::new(board.now);
        let until = iso(board.now);
        for space in &board.spaces {
            for repo in space.own() {
                let mark = Mark { prs: until.clone(), issues: until.clone(), ..Mark::default() };
                saved.marks.insert(format!("{}/{}", space.owner, repo.name), mark);
            }
        }
        // The first space is always the user's own.
        saved.me = board.spaces.first().map(|s| s.owner.clone()).unwrap_or_default();
        saved.board = board;
        saved
    }

    /// Gives the board the repos the user chose. One that leaves and comes back is read whole.
    pub fn arrange(&mut self, picks: &[Pick]) -> bool {
        let chosen = |key: &String| {
            let (owner, name) = key.split_once('/').unwrap_or_default();
            picks.iter().any(|p| p.owner == owner && p.repos.iter().any(|r| r == name))
        };
        self.marks.retain(|key, _| chosen(key));
        let changed = arrange(&mut self.board, &self.me, picks);
        if changed {
            // What the user did in a repo that left is now a collaboration.
            self.mine_at = 0;
        }
        changed
    }
}

/// Puts the chosen repos on a board, in their order, with what it knew of them. Returns whether
/// it had others.
pub fn arrange(board: &mut Snapshot, me: &str, picks: &[Pick]) -> bool {
    let shape = |s: &Space| -> (String, Vec<String>) {
        (s.owner.clone(), s.own().iter().map(|r| r.name.clone()).collect())
    };
    let before: Vec<_> = board.spaces.iter().map(shape).collect();
    let mut known: HashMap<(String, String), Repo> = HashMap::new();
    let mut elsewhere = vec![];
    for space in board.spaces.drain(..) {
        for repo in space.repos {
            match repo.owner {
                Some(_) => elsewhere.push(repo),
                None => {
                    known.insert((space.owner.clone(), repo.name.clone()), repo);
                }
            }
        }
    }
    for pick in picks {
        let take = |name: &String| {
            let old = known.remove(&(pick.owner.clone(), name.clone()));
            old.unwrap_or_else(|| Repo::empty(name))
        };
        let mut repos: Vec<Repo> = pick.repos.iter().map(take).collect();
        let personal = pick.owner == me;
        if personal {
            repos.append(&mut elsewhere);
        }
        let name = if personal { "Personal" } else { &pick.owner }.to_string();
        board.spaces.push(Space { name, owner: pick.owner.clone(), repos });
    }
    before != board.spaces.iter().map(shape).collect::<Vec<_>>()
}

/// What is asked about each repo: what moved, the CI of what is open and the alerts.
const PULSE: &str = "fragment R on Repository{viewerPermission defaultBranchRef{name target{oid ... on Commit{committedDate statusCheckRollup{state}}}} latestRelease{tagName publishedAt} lastIssue:issues(first:1,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{updatedAt}} issues(states:OPEN){totalCount} lastPull:pullRequests(first:1,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{updatedAt}} hasVulnerabilityAlertsEnabled vulnerabilityAlerts(first:30,states:OPEN){nodes{securityAdvisory{summary} securityVulnerability{severity package{name} firstPatchedVersion{identifier}}}}}";

const CHECKS: &str = "number isDraft mergeable statusCheckRollup{state contexts(first:1){checkRunCountsByState{state count} statusContextCountsByState{state count}}}";

const ACTOR: &str = "author{__typename login}";

fn listing(kind: Kind) -> String {
    let own = match kind {
        Kind::Pr => {
            "mergedAt additions deletions isDraft files(first:100){nodes{path}} labels(first:10){nodes{name}}"
        }
        _ => "labels(first:10){nodes{name}}",
    };
    format!(
        "pageInfo{{hasNextPage endCursor}} nodes{{number title body createdAt updatedAt closedAt {ACTOR} {own}}}"
    )
}

/// Brings the board up to date. A repo that fails keeps what it had and is tried again next time.
/// `step` gets the board each time a repo is read for the first time, and how many are left.
pub fn refresh(
    source: &dyn Source,
    saved: &mut Saved,
    now: i64,
    step: &mut dyn FnMut(&Snapshot, usize),
) -> Result<Report, Fault> {
    let since = oldest_shown(now);
    let spaces = saved.board.spaces.iter().enumerate();
    let places: Vec<(usize, usize)> =
        spaces.flat_map(|(s, space)| (0..space.own().len()).map(move |r| (s, r))).collect();
    let name = |saved: &Saved, (s, r): (usize, usize)| {
        let space = &saved.board.spaces[s];
        (space.owner.clone(), space.repos[r].name.clone())
    };
    let asks: Vec<String> = places
        .iter()
        .enumerate()
        .map(|(n, &at)| {
            let (owner, repo) = name(saved, at);
            let open = saved.board.spaces[at.0].repos[at.1].open_prs().count();
            let most = open.clamp(*CHECKED.start(), *CHECKED.end());
            format!(
                " r{n}:repository(owner:\"{owner}\",name:\"{repo}\"){{...R pullRequests(states:OPEN,first:{most},orderBy:{{field:UPDATED_AT,direction:DESC}}){{totalCount nodes{{...P}}}}}}"
            )
        })
        .collect();
    let Pulse { me, mut report, parts } = take_pulse(source, &saved.me, &asks)?;

    let jobs: Vec<_> = places
        .iter()
        .zip(parts)
        .map(|(&at, from)| {
            let (owner, repo) = name(saved, at);
            let mark = saved.marks.get(&format!("{owner}/{repo}")).cloned().unwrap_or_default();
            (at, owner, saved.board.spaces[at.0].repos[at.1].clone(), mark, from)
        })
        .collect();
    let mut new = jobs.iter().filter(|job| !job.3.whole).count();
    let jobs = Mutex::new(jobs.into_iter());
    let (send, done) = std::sync::mpsc::channel();
    std::thread::scope(|threads| {
        for _ in 0..AT_ONCE {
            let (send, jobs, me) = (send.clone(), &jobs, &me);
            threads.spawn(move || {
                loop {
                    let Some((at, owner, mut repo, mut mark, pulse)) = jobs.lock().unwrap().next()
                    else {
                        break;
                    };
                    let first = !mark.whole;
                    let reader = Reader { source, owner: &owner, me, since, now };
                    let result = pulse.and_then(|p| reader.read(&mut repo, &mut mark, &p));
                    send.send((at, owner, repo, mark, first, result)).ok();
                }
            });
        }
        drop(send);
        for (at, owner, repo, mark, first, result) in done {
            let key = format!("{owner}/{}", repo.name);
            if let Err(fault) = result {
                report.failed.push((key.clone(), fault));
            }
            // What was read before a failure is kept: its mark says how far it got.
            let place = &mut saved.board.spaces[at.0].repos[at.1];
            report.changed |= *place != repo;
            *place = repo;
            saved.marks.insert(key, mark);
            if first {
                new -= 1;
                step(&saved.board, new);
            }
        }
    });

    // What is wrong with one repo must not stop the rest.
    let answers = report
        .failed
        .iter()
        .all(|(_, fault)| matches!(fault, Fault::Gone | Fault::GaveUp(_) | Fault::Other(_)));
    if now - saved.mine_at >= MINE_EVERY && answers {
        match elsewhere(source, &saved.board.spaces, &me, since) {
            Ok(repos) => {
                if let Some(space) = saved.board.spaces.iter_mut().find(|s| s.owner == me) {
                    let own = space.own().len();
                    report.changed |= space.repos[own..] != repos;
                    space.repos.truncate(own);
                    space.repos.extend(repos);
                }
                saved.mine_at = now;
            }
            Err(fault) => report.failed.push((String::new(), fault)),
        }
    }
    saved.me = me;
    saved.board.now = now;
    Ok(report)
}

/// What every repo answered, or why it did not.
struct Pulse {
    me: String,
    report: Report,
    parts: Vec<Result<Value, Fault>>,
}

/// Asks a few repos at a time. A question GitHub gives up on is split until the repo that
/// breaks it is alone. How much is asked in vain is limited, and any other fault stops everything.
fn take_pulse(source: &dyn Source, known: &str, asks: &[String]) -> Result<Pulse, Fault> {
    let mut pulse = Pulse {
        me: String::new(),
        report: Report::default(),
        parts: vec![Err(Fault::Gone); asks.len()],
    };
    // Chunks in a row without a single answer, and the last reason given.
    let (mut given_up, mut silent, mut last) = (0, 0, String::new());
    for start in (0..asks.len().max(1)).step_by(TOGETHER) {
        let chunk = start..asks.len().min(start + TOGETHER);
        if silent == MOST_SILENT {
            pulse.parts[chunk].fill(Err(Fault::GaveUp(last.clone())));
            continue;
        }
        let (mut in_a_row, mut probed, mut answered) = (0, false, false);
        // Each with whether it may be asked again: not what is split, down to a single repo.
        let again = chunk.len() <= 1;
        let mut left = vec![(chunk, again)];
        while let Some((range, again)) = left.pop() {
            match ask_pulse(source, known, &asks[range.clone()], again, &mut pulse) {
                Ok(answer) => {
                    (in_a_row, answered) = (0, true);
                    for n in range {
                        pulse.parts[n] = part(&answer, &format!("r{n}")).cloned();
                    }
                }
                Err(Fault::GaveUp(why)) if !range.is_empty() => {
                    // If not even this is answered, the trouble is not in a repo.
                    if !probed && given_up < MOST_GIVEN_UP {
                        ask_pulse(source, known, &[], true, &mut pulse)?;
                        probed = true;
                    }
                    given_up += 1;
                    in_a_row += 1;
                    last = why;
                    if in_a_row == MOST_IN_A_ROW {
                        // Nothing comes through: the rest of the chunk is left.
                        for (rest, _) in left.drain(..) {
                            pulse.parts[rest].fill(Err(Fault::GaveUp(last.clone())));
                        }
                    } else if range.len() > 1 && given_up < MOST_GIVEN_UP {
                        let half = range.start + range.len() / 2;
                        left.push((half..range.end, false));
                        left.push((range.start..half, false));
                        continue;
                    }
                    pulse.parts[range].fill(Err(Fault::GaveUp(last.clone())));
                }
                Err(fault) => return Err(fault),
            }
        }
        silent = if answered { 0 } else { silent + 1 };
    }
    Ok(pulse)
}

/// One question. Each says who is asking, so another account is never mixed in.
fn ask_pulse(
    source: &dyn Source,
    known: &str,
    asks: &[String],
    again: bool,
    pulse: &mut Pulse,
) -> Result<Value, Fault> {
    let created = if pulse.me.is_empty() {
        " repositories(first:5,ownerAffiliations:[OWNER],orderBy:{field:CREATED_AT,direction:DESC}){nodes{nameWithOwner createdAt}}"
    } else {
        ""
    };
    let mut query = format!(
        "query{{rateLimit{{remaining resetAt}} viewer{{login{created}}}{}}}",
        asks.concat()
    );
    if !asks.is_empty() {
        query += PULSE;
        query += &format!(" fragment P on PullRequest{{{CHECKS}}}");
    }
    // Splitting is a better second try than the same question.
    let answer = if again { source.graphql(&query) } else { source.graphql_once(&query) }?;
    let me = text(&answer, "/viewer/login");
    if me.is_empty() {
        return Err(incomplete());
    }
    let expected = if pulse.me.is_empty() { known } else { &pulse.me };
    if !expected.is_empty() && !expected.eq_ignore_ascii_case(me) {
        return Err(Fault::Switched(me.into()));
    }
    if pulse.me.is_empty() {
        pulse.me = me.into();
        pulse.report.created = nodes(&answer, "/viewer/repositories/nodes")
            .filter_map(|r| Some((text(r, "/nameWithOwner").into(), when(r, "/createdAt")?)))
            .collect();
    }
    // An answer without the quota says nothing about it.
    if answer.pointer("/rateLimit/remaining").is_some_and(Value::is_u64) {
        pulse.report.left = number(&answer, "/rateLimit/remaining");
        pulse.report.resets = when(&answer, "/rateLimit/resetAt").unwrap_or(pulse.report.resets);
    }
    Ok(answer)
}

struct Reader<'a> {
    source: &'a dyn Source,
    owner: &'a str,
    me: &'a str,
    /// Nothing that ended before this is kept.
    since: i64,
    now: i64,
}

impl Reader<'_> {
    fn read(&self, repo: &mut Repo, mark: &mut Mark, pulse: &Value) -> Result<(), Fault> {
        let first = |path: &str| nodes(pulse, path).next().map(|n| text(n, "/updatedAt"));
        for (kind, last, open) in [
            (Kind::Pr, first("/lastPull/nodes"), number(pulse, "/pullRequests/totalCount")),
            (Kind::Issue, first("/lastIssue/nodes"), number(pulse, "/issues/totalCount")),
        ] {
            let known = if kind == Kind::Pr { &mark.prs } else { &mark.issues };
            let last = last.unwrap_or_default().to_string();
            if last != *known {
                self.moved(repo, kind, known)?;
            }
            let count = |repo: &Repo| repo.items.iter().filter(|i| i.is_open(kind)).count();
            // Transferred and deleted ones leave without a trace, so the total gives them away.
            if !mark.whole || count(repo) != open {
                self.open(repo, kind)?;
            }
            *(if kind == Kind::Pr { &mut mark.prs } else { &mut mark.issues }) = last;
        }

        let head = text(pulse, "/defaultBranchRef/target/oid").to_string();
        let release = text(pulse, "/latestRelease/tagName").to_string();
        let released = when(pulse, "/latestRelease/publishedAt");
        let (new_head, new_release) = (head != mark.head, release != mark.release);
        // What waits for a release is listed whole, however old that is.
        let oldest = |released: Option<i64>| released.map_or(self.since, |t| t.min(self.since));
        if head.is_empty() {
            repo.items.retain(|i| i.kind != Kind::Commit);
        } else if new_head && !self.new_commits(repo, &mark.head, &head)?
            || new_release && oldest(released) < oldest(repo.released_at)
        {
            self.history(repo, oldest(released))?;
        }
        if new_release {
            self.releases(repo)?;
        }
        repo.release = Some(release.clone()).filter(|r| !r.is_empty());
        repo.released_at = released;
        (mark.head, mark.release, mark.whole) = (head, release, true);
        repo.unread = false;
        let mut counted = Ok(());
        if new_head || new_release {
            match self.ahead(repo, text(pulse, "/defaultBranchRef/name")) {
                Ok(ahead) => repo.ahead = ahead,
                Err(fault) => {
                    // Asked again next time, without holding back the rest.
                    mark.release.clear();
                    counted = Err(fault);
                }
            }
        }

        let checked = self.pulse(repo, pulse);
        self.forget(repo);
        repo.derive(self.now);
        // A quiet repo has its last commit before everything that was read.
        let head = when(pulse, "/defaultBranchRef/target/committedDate");
        repo.last_commit = repo.last_commit.max(head);
        counted.and(checked)
    }

    fn pages(
        &self,
        repo: &str,
        field: &str,
        fields: &str,
        mut each: impl FnMut(&Value) -> bool,
    ) -> Result<(), Fault> {
        let mut after = String::new();
        loop {
            let list = field.replace("AFTER", &after);
            let query = format!(
                "{{repository(owner:\"{}\",name:\"{repo}\"){{{list}{{{fields}}}{}}}}}",
                self.owner,
                "}".repeat(list.matches('{').count() - list.matches('}').count()),
            );
            let answer = self.source.graphql(&query)?;
            let mut page = part(&answer, "repository")?;
            while !page["nodes"].is_array() {
                let inner = page.as_object().and_then(|o| o.values().next());
                page = inner.ok_or_else(incomplete)?;
            }
            let more = nodes(page, "/nodes").all(&mut each);
            if !more || page.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(true)) {
                return Ok(());
            }
            after = format!(",after:\"{}\"", text(page, "/pageInfo/endCursor"));
        }
    }

    /// PRs or issues that changed after `known`, or since the oldest day shown.
    fn moved(&self, repo: &mut Repo, kind: Kind, known: &str) -> Result<(), Fault> {
        let name = repo.name.clone();
        let oldest = iso(self.since);
        let known = if known.is_empty() { &oldest } else { known };
        let (field, size) = if kind == Kind::Pr { ("pullRequests", 40) } else { ("issues", 100) };
        let field =
            format!("{field}(first:{size}AFTER,orderBy:{{field:UPDATED_AT,direction:DESC}})");
        self.pages(&name, &field, &listing(kind), |node| {
            // The same second is read again: another change may share it.
            let new = text(node, "/updatedAt") >= known;
            if new {
                put(repo, item(node, kind, self.me));
            }
            new
        })
    }

    fn open(&self, repo: &mut Repo, kind: Kind) -> Result<(), Fault> {
        let name = repo.name.clone();
        let mut open = HashSet::new();
        let (field, size) = if kind == Kind::Pr { ("pullRequests", 40) } else { ("issues", 100) };
        self.pages(
            &name,
            &format!("{field}(states:OPEN,first:{size}AFTER)"),
            &listing(kind),
            |n| {
                let item = item(n, kind, self.me);
                open.insert(item.id.clone());
                put(repo, item);
                true
            },
        )?;
        repo.items.retain(|i| !i.is_open(kind) || open.contains(&i.id));
        Ok(())
    }

    /// Adds the commits between the known head and the new one. A merge brings old dates, so
    /// dates alone would miss some. Returns whether it could.
    fn new_commits(&self, repo: &mut Repo, known: &str, head: &str) -> Result<bool, Fault> {
        const PAGE: usize = 100;
        if !known.is_empty() {
            let mut new = vec![];
            for page in 1.. {
                let path = format!(
                    "repos/{}/{}/compare/{}...{head}?per_page={PAGE}&page={page}",
                    self.owner, repo.name, known
                );
                let answer: Value = match self.source.rest(&path) {
                    Ok(answer) => serde_json::from_str(&answer).unwrap_or_default(),
                    // The old head may be gone after a forced push, or be too far to compare.
                    Err(Fault::Gone | Fault::Other(_)) => break,
                    Err(fault) => return Err(fault),
                };
                let total = number(&answer, "/total_commits");
                if text(&answer, "/status") != "ahead" || total > MOST_COMMITS {
                    break;
                }
                new.extend(nodes(&answer, "/commits").map(|c| {
                    let by = match text(c, "/author/login") {
                        "" => text(c, "/commit/author/name"),
                        login => login,
                    };
                    let title = text(c, "/commit/message").lines().next().unwrap_or_default();
                    commit(
                        text(c, "/sha"),
                        title,
                        when(c, "/commit/committer/date").unwrap_or(self.now),
                        by,
                        self.me,
                    )
                }));
                if page * PAGE >= total {
                    new.into_iter().for_each(|c| put(repo, c));
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Reads every commit since `from`, in place of the ones it had.
    fn history(&self, repo: &mut Repo, from: i64) -> Result<(), Fault> {
        let field = format!(
            "defaultBranchRef{{target{{... on Commit{{history(first:100,since:\"{}\"AFTER)",
            iso(from)
        );
        let fields = "pageInfo{hasNextPage endCursor} nodes{oid messageHeadline committedDate author{name user{login}}}";
        let mut new = vec![];
        self.pages(&repo.name, &field, fields, |c| {
            let by = match text(c, "/author/user/login") {
                "" => text(c, "/author/name"),
                login => login,
            };
            let at = when(c, "/committedDate").unwrap_or(self.now);
            new.push(commit(text(c, "/oid"), text(c, "/messageHeadline"), at, by, self.me));
            new.len() < MOST_COMMITS || at >= self.since
        })?;
        repo.items.retain(|i| i.kind != Kind::Commit);
        new.into_iter().for_each(|c| put(repo, c));
        Ok(())
    }

    fn releases(&self, repo: &mut Repo) -> Result<(), Fault> {
        let name = repo.name.clone();
        let field = "releases(first:30AFTER,orderBy:{field:CREATED_AT,direction:DESC})";
        let fields = format!(
            "pageInfo{{hasNextPage endCursor}} nodes{{tagName name publishedAt isDraft {ACTOR}}}"
        );
        self.pages(&name, field, &fields, |r| {
            let Some(at) = when(r, "/publishedAt") else { return true };
            let tag = text(r, "/tagName");
            let title = Some(text(r, "/name")).filter(|n| !n.is_empty()).unwrap_or(tag);
            let mut release = blank(Kind::Release, tag, title, at);
            release.by = other(login(&r["author"]), self.me);
            if r["isDraft"] != Value::Bool(true) {
                put(repo, release);
            }
            at >= self.since - EARLIER_RELEASES
        })
    }

    fn ahead(&self, repo: &Repo, branch: &str) -> Result<usize, Fault> {
        let Some(tag) = &repo.release else { return Ok(0) };
        let quoted = |text: String| Value::String(text).to_string();
        let query = format!(
            "{{repository(owner:\"{}\",name:\"{}\"){{ref(qualifiedName:{}){{compare(headRef:{}){{aheadBy}}}}}}}}",
            self.owner,
            repo.name,
            quoted(format!("refs/tags/{tag}")),
            quoted(branch.into()),
        );
        let answer = self.source.graphql(&query)?;
        Ok(number(part(&answer, "repository")?, "/ref/compare/aheadBy"))
    }

    /// What changes without leaving a date: CI, conflicts and alerts.
    fn pulse(&self, repo: &mut Repo, pulse: &Value) -> Result<(), Fault> {
        let main = text(pulse, "/defaultBranchRef/target/statusCheckRollup/state");
        repo.main_failing = matches!(main, "FAILURE" | "ERROR");
        let enabled = pulse["hasVulnerabilityAlertsEnabled"].as_bool();
        repo.alerts_on = enabled.unwrap_or(true);
        repo.alerts = nodes(pulse, "/vulnerabilityAlerts/nodes").map(alert).collect();
        repo.alerts.sort_by_key(|a| a.severity);
        // To a reader GitHub says "none" instead of refusing, so only who may see them is believed.
        let may = matches!(text(pulse, "/viewerPermission"), "ADMIN" | "MAINTAIN" | "WRITE");
        let read = may && enabled.is_some() && pulse["vulnerabilityAlerts"].is_object();
        repo.alerts_hidden = !read && repo.alerts.is_empty();
        repo.ready.clear();
        let mut open: Vec<Value> = nodes(pulse, "/pullRequests/nodes").cloned().collect();
        let mut whole = Ok(());
        if number(pulse, "/pullRequests/totalCount") > open.len() {
            let mut all = vec![];
            let fields = format!("pageInfo{{hasNextPage endCursor}} nodes{{{CHECKS}}}");
            whole =
                self.pages(&repo.name, "pullRequests(states:OPEN,first:100AFTER)", &fields, |pr| {
                    all.push(pr.clone());
                    true
                });
            if whole.is_ok() {
                open = all;
            }
        }
        for pr in &open {
            let id = number(pr, "/number").to_string();
            let Some(item) = repo.items.iter_mut().find(|i| i.is_open(Kind::Pr) && i.id == id)
            else {
                continue;
            };
            item.ci = ci(&pr["statusCheckRollup"]);
            // Right after a push GitHub still does not know.
            match text(pr, "/mergeable") {
                "CONFLICTING" => item.conflict = true,
                "MERGEABLE" => item.conflict = false,
                _ => {}
            }
            let green = item.ci == Some(Ci::Success);
            if green && text(pr, "/mergeable") == "MERGEABLE" && pr["isDraft"] == Value::Bool(false)
            {
                repo.ready.push(id);
            }
        }
        whole
    }

    fn forget(&self, repo: &mut Repo) {
        let released = repo.released_at.unwrap_or(i64::MAX);
        repo.items.retain(|i| match i.kind {
            Kind::Commit => i.touched >= self.since || i.touched > released,
            Kind::Release => i.touched >= self.since - EARLIER_RELEASES,
            _ => i.closed.is_none_or(|t| t >= self.since),
        });
    }
}

/// PRs and issues the user sent to public repos that are not on the board.
fn elsewhere(
    source: &dyn Source,
    spaces: &[Space],
    me: &str,
    since: i64,
) -> Result<Vec<Repo>, Fault> {
    let mut asked = format!("author:{me} is:public -user:{me}");
    for space in spaces.iter().filter(|s| s.owner != me) {
        for repo in space.own() {
            asked += &format!(" -repo:{}/{}", space.owner, repo.name);
        }
    }
    let common = format!(
        "number title body createdAt updatedAt closedAt {ACTOR} labels(first:10){{nodes{{name}}}} repository{{name owner{{login}}}}"
    );
    let search = |name: &str, only: &str| {
        format!(
            "{name}:search(type:ISSUE,first:100,query:\"{asked} {only}\"){{nodes{{__typename ... on Issue{{{common}}} ... on PullRequest{{{common} mergedAt additions deletions}}}}}}"
        )
    };
    let recent = search("recent", &format!("is:closed closed:>={}", iso(since)));
    let answer = source.graphql(&format!("{{{recent} {}}}", search("open", "is:open")))?;
    if !answer["recent"]["nodes"].is_array() || !answer["open"]["nodes"].is_array() {
        return Err(incomplete());
    }
    let mut repos: Vec<Repo> = vec![];
    for node in nodes(&answer, "/recent/nodes").chain(nodes(&answer, "/open/nodes")) {
        let kind = if text(node, "/__typename") == "PullRequest" { Kind::Pr } else { Kind::Issue };
        let (owner, name) = (text(node, "/repository/owner/login"), text(node, "/repository/name"));
        let at = repos.iter().position(|r| r.owner.as_deref() == Some(owner) && r.name == name);
        let at = at.unwrap_or_else(|| {
            repos.push(Repo { owner: Some(owner.into()), ..Repo::empty(name) });
            repos.len() - 1
        });
        repos[at].items.push(item(node, kind, me));
    }
    // The search changes its order for no reason, and that is not a change.
    repos.sort_by(|a, b| (&a.owner, &a.name).cmp(&(&b.owner, &b.name)));
    repos.iter_mut().for_each(|r| r.items.sort_by_key(|i| -i.opened));
    Ok(repos)
}

/// Adds an item, or changes the one that was there without losing what only the pulse knows.
fn put(repo: &mut Repo, mut new: Item) {
    match repo.items.iter_mut().find(|i| i.kind == new.kind && i.id == new.id) {
        Some(old) => {
            if new.kind == Kind::Commit {
                return;
            }
            if new.closed.is_none() {
                (new.ci, new.conflict) = (old.ci, old.conflict);
            }
            *old = new;
        }
        None => repo.items.push(new),
    }
}

fn other(who: String, me: &str) -> Option<String> {
    Some(who).filter(|w| w != me)
}

fn blank(kind: Kind, id: &str, title: &str, at: i64) -> Item {
    Item {
        kind,
        id: id.into(),
        title: title.into(),
        by: None,
        opened: at,
        touched: at,
        updated: 0,
        closed: None,
        merged: false,
        ci: None,
        conflict: false,
        labels: vec![],
        size: 0,
        files: vec![],
        images: 0,
        unchecked: 0,
    }
}

fn commit(oid: &str, title: &str, at: i64, by: &str, me: &str) -> Item {
    let mut commit = blank(Kind::Commit, oid.get(..7).unwrap_or(oid), title, at);
    commit.by = other(by.into(), me);
    commit
}

fn item(node: &Value, kind: Kind, me: &str) -> Item {
    let opened = when(node, "/createdAt").unwrap_or_default();
    let closed = when(node, "/closedAt");
    let body = text(node, "/body");
    let id = number(node, "/number").to_string();
    let mut item = blank(kind, &id, text(node, "/title"), opened);
    item.by = other(login(&node["author"]), me);
    item.touched = closed.unwrap_or(opened);
    item.updated = when(node, "/updatedAt").unwrap_or_default();
    item.closed = closed;
    item.merged = when(node, "/mergedAt").is_some();
    item.labels = nodes(node, "/labels/nodes").map(|l| text(l, "/name").into()).collect();
    item.size = number(node, "/additions") + number(node, "/deletions");
    if closed.is_none() {
        item.files = nodes(node, "/files/nodes").map(|f| text(f, "/path").into()).collect();
    }
    item.images = github::images(&github::blocks(body, "", true)).len();
    if kind == Kind::Pr {
        let detail = Detail { body: body.into(), ..Detail::default() };
        item.unchecked = detail.unchecked().len();
    }
    item
}

fn alert(node: &Value) -> Alert {
    let fixed = text(node, "/securityVulnerability/firstPatchedVersion/identifier");
    Alert {
        package: text(node, "/securityVulnerability/package/name").into(),
        severity: match text(node, "/securityVulnerability/severity") {
            "CRITICAL" => Severity::Critical,
            "HIGH" => Severity::High,
            "MODERATE" => Severity::Moderate,
            _ => Severity::Low,
        },
        fixed_in: Some(fixed.to_string()).filter(|v| !v.is_empty()),
        title: text(node, "/securityAdvisory/summary").into(),
    }
}

/// GitHub calls a cancelled run a failure; here only what truly failed is one.
fn ci(rollup: &Value) -> Option<Ci> {
    let count = |states: &[&str]| -> usize {
        ["/contexts/checkRunCountsByState", "/contexts/statusContextCountsByState"]
            .iter()
            .flat_map(|path| nodes(rollup, path))
            .filter(|c| states.contains(&text(c, "/state")))
            .map(|c| number(c, "/count"))
            .sum()
    };
    match text(rollup, "/state") {
        "" => None,
        "SUCCESS" => Some(Ci::Success),
        "PENDING" | "EXPECTED" => Some(Ci::Pending),
        _ if count(&["FAILURE", "ERROR", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED"])
            > 0 =>
        {
            Some(Ci::Failure)
        }
        _ if count(&["CANCELLED"]) > 0 => Some(Ci::Cancelled),
        _ => Some(Ci::Failure),
    }
}
