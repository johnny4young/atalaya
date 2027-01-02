use crate::{
    Fault, Pick, Source, gh::is_heavy, incomplete, login, nodes, number, part, quote, text, when,
};
use atalaya_core::{
    Alert, Ci, Item, Kind, Repo, Review, Severity, Snapshot, Space, StackRef, github, iso,
    oldest_shown, unchecked_in,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Mutex, OnceLock},
};

const DAY: i64 = 86_400;
/// Requests at the same time. GitHub asks for few.
pub(crate) const AT_ONCE: usize = 5;
/// How often to look for what the user sent to repos of others.
const MINE_EVERY: i64 = 10 * 60;
/// How often to read all the alerts of a repo when its first ones and their count say nothing new.
const ALERTS_EVERY: i64 = 10 * 60;
/// Commits read at once, unless the board shows more.
const MOST_COMMITS: usize = 1000;
/// The usual time between releases needs more of them than the board shows.
const EARLIER_RELEASES: i64 = 60 * DAY;
/// Open PRs whose checks come with the question about a repo: the ones it had, up to a page.
const CHECKED: std::ops::RangeInclusive<usize> = 30..=100;
/// Open Dependabot alerts loaded per repo before reporting truncation.
const MOST_ALERTS: usize = 200;
/// Files of a PR that come in one page, the most GitHub gives.
pub(crate) const FILES: usize = 100;
/// Files read of one PR, both for the overlaps and for its text.
pub(crate) const MOST_FILES: usize = 500;
/// Repos in one question. With too many, GitHub takes too long and gives up on all of them.
const TOGETHER: usize = 10;
/// Open PRs in one question. With the checks and reviews of many more, GitHub also gives up.
const MOST_OPEN: usize = 150;
/// Repos that may fail alone in one refresh. After them, the next question GitHub gives up on is
/// the last one.
const MOST_ALONE: usize = 5;
/// How long to wait before trying a larger question again when the last try was too heavy. Each
/// time it is, twice as long.
const LARGER_AFTER: std::ops::RangeInclusive<i64> = 2 * 60..=30 * 60;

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
    /// That reading left something out, so what is read next is not new.
    pub halfway: bool,
    /// When the pages of alerts were last read well. Zero reads them next time.
    pub alerts_at: i64,
    /// The first alerts there were then. One that closes lets another in.
    pub alerts: BTreeSet<usize>,
    /// PRs whose first page of files came full, until all are read. None in what was stored
    /// before the other pages were read.
    pub files: Option<BTreeSet<String>>,
    /// When reading it stopped a refresh. Until it reads well, it goes after the rest.
    pub halted: i64,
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
    /// Repos that failed even alone, and when. They are asked about last, each by itself.
    #[serde(skip)]
    pub stuck: BTreeMap<String, i64>,
    /// Repos that GitHub gave up on together with others, though not alone.
    #[serde(skip)]
    pub narrow: BTreeMap<String, Fit>,
}

/// How many repos go in one question with this one.
#[derive(Clone, PartialEq, Debug)]
pub struct Fit {
    most: usize,
    last: Last,
    /// When `most` last went down, and how long it stays there.
    since: i64,
    wait: i64,
}

/// How the last question went.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Last {
    Well,
    TooHeavy,
    /// Well, so the next one is larger.
    Grown,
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
        Self {
            board,
            me: String::new(),
            marks: BTreeMap::new(),
            mine_at: 0,
            stuck: BTreeMap::new(),
            narrow: BTreeMap::new(),
        }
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
        self.stuck.retain(|key, _| chosen(key));
        self.narrow.retain(|key, _| chosen(key));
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
    let before: Vec<_> = board.spaces.iter().filter(|s| !s.is_virtual()).map(shape).collect();
    let mut known: HashMap<(String, String), Repo> = HashMap::new();
    let mut elsewhere = vec![];
    for space in board.spaces.drain(..).filter(|s| !s.is_virtual()) {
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
        board.spaces.push(Space { name, owner: pick.owner.clone(), repos, group: false });
    }
    before != board.spaces.iter().map(shape).collect::<Vec<_>>()
}

/// What is asked about each repo: what moved, the CI of what is open and the alerts.
const PULSE: &str = "fragment R on Repository{viewerPermission defaultBranchRef{name target{oid ... on Commit{committedDate statusCheckRollup{state contexts(first:1){checkRunCountsByState{state count} statusContextCountsByState{state count}}}}}} latestRelease{tagName publishedAt} lastIssue:issues(first:1,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{updatedAt}} issues(states:OPEN){totalCount} lastPull:pullRequests(first:1,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{updatedAt}} hasVulnerabilityAlertsEnabled vulnerabilityAlerts(first:30,states:OPEN){totalCount nodes{...A}}}";

const ALERT: &str = "number securityAdvisory{summary} securityVulnerability{severity package{name} firstPatchedVersion{identifier}}";

const CHECKS: &str = "number isDraft mergeable baseRefName headRefName isCrossRepository stackEntry{position stack{number size baseRefName}} reviewDecision reviewRequests(first:10){nodes{requestedReviewer{... on User{login}}}} statusCheckRollup{state contexts(first:1){checkRunCountsByState{state count} statusContextCountsByState{state count}}}";

const ACTOR: &str = "author{__typename login}";

fn listing(kind: Kind) -> String {
    let own = match kind {
        Kind::Pr => &format!(
            "mergedAt additions deletions isDraft headRefName isCrossRepository files(first:{FILES}){{nodes{{path}}}} labels(first:10){{nodes{{name}}}}"
        ),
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
    let asks: Vec<Ask> = places
        .iter()
        .enumerate()
        .map(|(n, &at)| {
            let (owner, repo) = name(saved, at);
            let open = saved.board.spaces[at.0].repos[at.1].open_prs().count();
            let most = open.clamp(*CHECKED.start(), *CHECKED.end());
            let query = format!(
                " r{n}:repository(owner:{},name:{}){{...R pullRequests(states:OPEN,first:{most},orderBy:{{field:UPDATED_AT,direction:DESC}}){{totalCount nodes{{...P}}}}}}",
                quote(&owner),
                quote(&repo),
            );
            (format!("{owner}/{repo}"), query, open.min(*CHECKED.end()))
        })
        .collect();
    let (me, mut report, parts) =
        pulse(source, &saved.me, &asks, &mut saved.stuck, &mut saved.narrow, now)?;

    let mut jobs: Vec<_> = places
        .iter()
        .zip(parts)
        .map(|(&at, from)| {
            let (owner, repo) = name(saved, at);
            let mark = saved.marks.get(&format!("{owner}/{repo}")).cloned().unwrap_or_default();
            (at, owner, saved.board.spaces[at.0].repos[at.1].clone(), mark, from)
        })
        .collect();
    // Or the same one could keep the others from ever being read.
    jobs.sort_by_key(|job| job.3.halted);
    let mut new = jobs.iter().filter(|job| !job.3.whole).count();
    let jobs = Mutex::new(jobs.into_iter());
    let halt = OnceLock::new();
    let (send, done) = std::sync::mpsc::channel();
    std::thread::scope(|threads| {
        for _ in 0..AT_ONCE {
            let (send, jobs, halt, me) = (send.clone(), &jobs, &halt, &me);
            threads.spawn(move || {
                loop {
                    let Some((at, owner, mut repo, mut mark, pulse)) = jobs.lock().unwrap().next()
                    else {
                        break;
                    };
                    let first = !mark.whole;
                    // After a halt each repo still takes what the pulse brought, and asks nothing.
                    let halted = halt.get().map(Halted);
                    let source = halted.as_ref().map_or(source, |halted| halted as &dyn Source);
                    let reader = Reader { source, owner: &owner, me, since, now };
                    let result = pulse.and_then(|p| reader.read(&mut repo, &mut mark, &p));
                    mark.halfway = result.is_err() && (first || mark.halfway);
                    match &result {
                        Ok(()) => mark.halted = 0,
                        Err(fault) if fault.reach() > 0 && halt.set(fault.clone()).is_ok() => {
                            mark.halted = now;
                        }
                        Err(_) => {}
                    }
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
    let answers = report.failed.iter().all(|(_, fault)| fault.reach() == 0);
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

/// Answers every question with the fault that halted the refresh.
struct Halted<'a>(&'a Fault);

impl Source for Halted<'_> {
    fn graphql(&self, _: &str) -> Result<Value, Fault> {
        Err(self.0.clone())
    }
    fn rest(&self, _: &str) -> Result<String, Fault> {
        Err(self.0.clone())
    }
    fn picture(&self, _: &str) -> Result<Vec<u8>, Fault> {
        Err(self.0.clone())
    }
}

/// Of two reads that both ran, tells the fault that reaches further, or else the first.
fn both(a: Result<(), Fault>, b: Result<(), Fault>) -> Result<(), Fault> {
    match (a, b) {
        (Err(a), Err(b)) if b.reach() > a.reach() => Err(b),
        (a, b) => a.and(b),
    }
}

/// A repo, what is asked about it and how many of its open PRs come with the answer.
type Ask = (String, String, usize);
type Parts = Vec<Result<Value, Fault>>;

/// Who asks, and what came about each repo. A repo GitHub gives up on together with others is
/// asked about alone, so it does not hide them. When all of them do well alone, they were too many
/// for one question. Any other fault stops everything.
fn pulse(
    source: &dyn Source,
    me: &str,
    asks: &[Ask],
    stuck: &mut BTreeMap<String, i64>,
    narrow: &mut BTreeMap<String, Fit>,
    now: i64,
) -> Result<(String, Report, Parts), Fault> {
    let (mut me, mut report) = (me.to_string(), Report::default());
    let mut ask = |group: &[usize]| -> Result<Parts, Fault> {
        let answer = pulse_of(source, group.iter().map(|&n| asks[n].1.as_str()).collect())?;
        let login = text(&answer, "/viewer/login");
        if login.is_empty() {
            return Err(incomplete());
        }
        if !me.is_empty() && !me.eq_ignore_ascii_case(login) {
            return Err(Fault::Switched(login.into()));
        }
        me = login.into();
        if answer.pointer("/rateLimit/remaining").is_some_and(Value::is_u64) {
            report.left = number(&answer, "/rateLimit/remaining");
            report.resets = when(&answer, "/rateLimit/resetAt").unwrap_or_default();
        }
        report.created = nodes(&answer, "/viewer/repositories/nodes")
            .filter_map(|r| Some((text(r, "/nameWithOwner").into(), when(r, "/createdAt")?)))
            .collect();
        Ok(group.iter().map(|n| part(&answer, &format!("r{n}")).cloned()).collect())
    };
    if asks.is_empty() {
        ask(&[])?;
    }
    let mut order: Vec<usize> = (0..asks.len()).collect();
    // The one that waits the longest first, so all have their turn.
    order.sort_by_key(|&n| (stuck.get(&asks[n].0), Reverse(room(narrow, &asks[n]))));
    let (well, ill) = order.split_at(order.partition_point(|&n| !stuck.contains_key(&asks[n].0)));
    let mut parts: Vec<Option<Result<Value, Fault>>> = vec![None; asks.len()];
    let (mut alone, mut answered, mut last) = (0, asks.is_empty(), incomplete());
    let groups: Vec<_> = together(well, asks, narrow).chain(ill.chunks(1)).collect();
    for group in groups {
        if alone >= MOST_ALONE && stuck.contains_key(&asks[group[0]].0) {
            break;
        }
        let known = narrow.clone();
        let found = match ask(group) {
            Err(fault @ (Fault::Other(_) | Fault::Sso)) => {
                last = fault.clone();
                if alone >= MOST_ALONE {
                    break;
                }
                // Noted before asking more, because any of it may stop the refresh.
                if group.len() > 1 && is_heavy(&fault) {
                    shrink(narrow, asks, group, group, now);
                }
                // If not even who asks is answered, the trouble is not in a repo.
                let first = !answered && alone == 0 && !stuck.contains_key(&asks[group[0]].0);
                if (group.len() > 1 || first)
                    && let Err(fault) = ask(&[])
                {
                    if fault.reach() == 0 {
                        *narrow = known;
                    }
                    return Err(fault);
                }
                vec![Err(fault); group.len()]
            }
            found => {
                answered = true;
                let found = found?;
                let left = |&(_, found): &(&usize, &Result<Value, Fault>)| {
                    found.as_ref().is_err_and(is_heavy)
                };
                let left: Vec<_> = group.iter().zip(&found).filter(left).map(|(&n, _)| n).collect();
                if left.is_empty() {
                    grow(narrow, asks, group, now);
                } else if group.len() > 1 && alone < MOST_ALONE {
                    shrink(narrow, asks, group, &left, now);
                }
                found
            }
        };
        for (&n, mut found) in group.iter().zip(found) {
            let again = group.len() > 1 && alone < MOST_ALONE;
            if again && matches!(found, Err(Fault::Other(_) | Fault::Sso)) {
                found = match ask(&[n]) {
                    Err(fault @ (Fault::Other(_) | Fault::Sso)) => Err(fault),
                    one => {
                        answered = true;
                        one?.remove(0)
                    }
                };
            }
            let key = &asks[n].0;
            match &found {
                Err(fault @ (Fault::Other(_) | Fault::Sso)) if again || group.len() == 1 => {
                    alone += 1;
                    // It explains the fault by itself, and is out of the next groups.
                    narrow.clone_from(&known);
                    last = fault.clone();
                    stuck.insert(key.clone(), now);
                }
                Err(Fault::Other(_) | Fault::Sso) => {}
                _ => {
                    stuck.remove(key);
                }
            }
            parts[n] = Some(found);
        }
    }
    if !answered {
        return Err(last);
    }
    let parts = parts.into_iter().map(|p| p.unwrap_or_else(|| Err(last.clone()))).collect();
    Ok((me, report, parts))
}

fn room(narrow: &BTreeMap<String, Fit>, ask: &Ask) -> usize {
    narrow.get(&ask.0).map_or(TOGETHER, |fit| fit.most.min(TOGETHER))
}

/// After a question that was too heavy twice, or once just after growing: GitHub may only have
/// stumbled. The repos it left out go apart from the ones it answered about, or else in halves.
fn shrink(
    narrow: &mut BTreeMap<String, Fit>,
    asks: &[Ask],
    group: &[usize],
    left: &[usize],
    now: i64,
) {
    for n in group {
        let new = Fit { most: TOGETHER, last: Last::Well, since: now, wait: 0 };
        let fit = narrow.entry(asks[*n].0.clone()).or_insert(new);
        if fit.last == Last::Well {
            fit.last = Last::TooHeavy;
            continue;
        }
        let most = match group.len() - left.len() {
            0 => group.len() / 2,
            _ if left.contains(n) => left.len(),
            well => well,
        };
        let longer = (fit.wait * 2).clamp(*LARGER_AFTER.start(), *LARGER_AFTER.end());
        let wait = if fit.last == Last::Grown { longer } else { 0 };
        *fit = Fit { most, last: Last::Well, since: now, wait };
    }
}

/// After a question that was answered whole.
fn grow(narrow: &mut BTreeMap<String, Fit>, asks: &[Ask], group: &[usize], now: i64) {
    for &n in group {
        let Some(fit) = narrow.get_mut(&asks[n].0) else { continue };
        fit.last = Last::Well;
        if fit.most >= TOGETHER {
            narrow.remove(&asks[n].0);
        } else if !(0..fit.wait).contains(&(now - fit.since)) {
            (fit.most, fit.last) = (fit.most * 2, Last::Grown);
        }
    }
}

/// The repos of each question: as many as fit without too many of them or of their open PRs.
fn together<'a>(
    mut rest: &'a [usize],
    asks: &'a [Ask],
    narrow: &BTreeMap<String, Fit>,
) -> impl Iterator<Item = &'a [usize]> {
    std::iter::from_fn(move || {
        let (mut open, mut most) = (0, TOGETHER);
        let fits = rest.iter().enumerate().take_while(|&(before, &n)| {
            open += asks[n].2;
            most = most.min(room(narrow, &asks[n]));
            open <= MOST_OPEN && before < most
        });
        let (group, left) = rest.split_at(fits.count());
        rest = left;
        (!group.is_empty()).then_some(group)
    })
}

/// Each question says who asks, so what another account sees is never mixed in.
fn pulse_of(source: &dyn Source, asks: String) -> Result<Value, Fault> {
    let mut query = format!(
        "query{{rateLimit{{remaining resetAt}} viewer{{login repositories(first:5,ownerAffiliations:[OWNER],orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{nameWithOwner createdAt}}}}}}{asks}}}"
    );
    if !asks.is_empty() {
        query += PULSE;
        query += &format!(" fragment P on PullRequest{{{CHECKS}}}");
        query += &format!(" fragment A on RepositoryVulnerabilityAlert{{{ALERT}}}");
    }
    source.graphql(&query)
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
        let full = repo.items.iter().filter(|i| i.files.len() == FILES).map(|i| i.id.clone());
        let cut = mark.files.get_or_insert_with(|| full.collect());
        let first = |path: &str| nodes(pulse, path).next().map(|n| text(n, "/updatedAt"));
        for (kind, last, open) in [
            (Kind::Pr, first("/lastPull/nodes"), number(pulse, "/pullRequests/totalCount")),
            (Kind::Issue, first("/lastIssue/nodes"), number(pulse, "/issues/totalCount")),
        ] {
            let known = if kind == Kind::Pr { &mark.prs } else { &mark.issues };
            let last = last.unwrap_or_default().to_string();
            if last != *known {
                self.moved(repo, kind, known, cut)?;
            }
            let count = |repo: &Repo| repo.items.iter().filter(|i| i.is_open(kind)).count();
            // Transferred and deleted ones leave without a trace, so the total gives them away.
            if !mark.whole || count(repo) != open {
                self.open(repo, kind, cut)?;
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

        let checked = self.pulse(repo, mark, pulse);
        let files = mark.files.as_mut().map_or(Ok(()), |cut| self.more_files(repo, cut));
        self.forget(repo);
        repo.derive(self.now);
        // A quiet repo has its last commit before everything that was read.
        let head = when(pulse, "/defaultBranchRef/target/committedDate");
        repo.last_commit = repo.last_commit.max(head);
        both(both(counted, checked), files)
    }

    fn pages(
        &self,
        repo: &str,
        field: &str,
        fields: &str,
        mut each: impl FnMut(&Value) -> bool,
    ) -> Result<(), Fault> {
        self.each_page(repo, field, fields, |page| nodes(page, "/nodes").all(&mut each))
    }

    /// Like `pages`, with what each page says of the list.
    fn each_page(
        &self,
        repo: &str,
        field: &str,
        fields: &str,
        mut read: impl FnMut(&Value) -> bool,
    ) -> Result<(), Fault> {
        let mut after = String::new();
        let (owner_q, repo_q) = (quote(self.owner), quote(repo));
        loop {
            let list = field.replace("AFTER", &after);
            let query = format!(
                "{{repository(owner:{owner_q},name:{repo_q}){{{list}{{{fields}}}{}}}}}",
                "}".repeat(list.matches('{').count() - list.matches('}').count()),
            );
            let answer = self.source.graphql(&query)?;
            let mut page = part(&answer, "repository")?;
            while !page["nodes"].is_array() {
                let inner = page.as_object().and_then(|o| o.values().next());
                page = inner.ok_or_else(incomplete)?;
            }
            let more = read(page);
            if !more || page.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(true)) {
                return Ok(());
            }
            after = format!(",after:{}", quote(text(page, "/pageInfo/endCursor")));
        }
    }

    /// PRs or issues that changed after `known`, or since the oldest day shown.
    fn moved(
        &self,
        repo: &mut Repo,
        kind: Kind,
        known: &str,
        cut: &mut BTreeSet<String>,
    ) -> Result<(), Fault> {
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
                put_listed(repo, item(node, kind, self.me), cut);
            }
            new
        })
    }

    fn open(&self, repo: &mut Repo, kind: Kind, cut: &mut BTreeSet<String>) -> Result<(), Fault> {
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
                put_listed(repo, item, cut);
                true
            },
        )?;
        repo.items.retain(|i| !i.is_open(kind) || open.contains(&i.id));
        Ok(())
    }

    /// Reads all the files of the PRs in `cut`, and leaves there the ones that fail.
    fn more_files(&self, repo: &mut Repo, cut: &mut BTreeSet<String>) -> Result<(), Fault> {
        let mut result = Ok(());
        cut.retain(|id| {
            // Only what is wrong with one PR lets the others be read.
            if result.as_ref().is_err_and(|fault: &Fault| fault.reach() > 0) {
                return true;
            }
            let Some(pr) = repo.items.iter_mut().find(|i| i.is_open(Kind::Pr) && i.id == *id)
            else {
                return false;
            };
            let field = format!("pullRequest(number:{id}){{files(first:{FILES}AFTER)");
            let mut files = vec![];
            let read = self.pages(
                &repo.name,
                &field,
                "pageInfo{hasNextPage endCursor} nodes{path}",
                |f| {
                    files.push(text(f, "/path").into());
                    files.len() < MOST_FILES
                },
            );
            match read {
                Ok(()) => pr.files = files,
                Err(fault) => {
                    result = Err(fault);
                    return true;
                }
            }
            false
        });
        result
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
                    Err(Fault::Gone | Fault::Sso | Fault::Other(_)) => break,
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
        let query = format!(
            "{{repository(owner:{},name:{}){{ref(qualifiedName:{}){{compare(headRef:{}){{aheadBy}}}}}}}}",
            quote(self.owner),
            quote(&repo.name),
            quote(&format!("refs/tags/{tag}")),
            quote(branch),
        );
        let answer = self.source.graphql(&query)?;
        Ok(number(part(&answer, "repository")?, "/ref/compare/aheadBy"))
    }

    /// What changes without leaving a date: CI, conflicts and alerts.
    fn pulse(&self, repo: &mut Repo, mark: &mut Mark, pulse: &Value) -> Result<(), Fault> {
        let main = &pulse["defaultBranchRef"]["target"]["statusCheckRollup"];
        repo.main_failing = matches!(text(main, "/state"), "FAILURE" | "ERROR");
        repo.main_cancelled = ci(main) == Some(Ci::Cancelled);
        let enabled = pulse["hasVulnerabilityAlertsEnabled"].as_bool();
        repo.alerts_on = enabled.unwrap_or(true);
        let alerts_read = self.alerts(repo, mark, pulse);
        // To a reader GitHub says "none" instead of refusing, so only who may see them is believed.
        let may = matches!(text(pulse, "/viewerPermission"), "ADMIN" | "MAINTAIN" | "WRITE");
        let read = may && enabled.is_some() && pulse["vulnerabilityAlerts"].is_object();
        repo.alerts_hidden = !read && repo.alerts.is_empty();
        repo.default_branch = name(pulse, "/defaultBranchRef/name");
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
        let mut green = vec![];
        for pr in &open {
            let id = number(pr, "/number").to_string();
            let Some(item) = repo.items.iter_mut().find(|i| i.is_open(Kind::Pr) && i.id == id)
            else {
                continue;
            };
            item.ci = ci(&pr["statusCheckRollup"]);
            if let Some(draft) = pr["isDraft"].as_bool() {
                item.draft = draft;
            }
            item.review = review(text(pr, "/reviewDecision"));
            item.review_requested = nodes(pr, "/reviewRequests/nodes")
                .any(|n| text(n, "/requestedReviewer/login").eq_ignore_ascii_case(self.me));
            // Right after a push GitHub still does not know.
            match text(pr, "/mergeable") {
                "CONFLICTING" => item.conflict = true,
                "MERGEABLE" => item.conflict = false,
                _ => {}
            }
            item.base_ref = name(pr, "/baseRefName");
            item.head_ref = head(pr);
            item.stack = stack(pr);
            if item.ci == Some(Ci::Success)
                && text(pr, "/mergeable") == "MERGEABLE"
                && pr["isDraft"] == Value::Bool(false)
            {
                green.push(id);
            }
        }
        // Only now is it known what every PR is built on.
        let ready = repo.open_prs().filter(|pr| green.contains(&pr.id) && repo.is_stack_ready(pr));
        repo.ready = ready.map(|pr| pr.id.clone()).collect();
        both(alerts_read, whole)
    }

    /// The first alerts come with every question; the rest, when something says they changed.
    fn alerts(&self, repo: &mut Repo, mark: &mut Mark, pulse: &Value) -> Result<(), Fault> {
        let known = repo.alerts_total.unwrap_or(repo.alerts.len());
        let mut before = std::mem::take(&mut repo.alerts);
        let mut all: Vec<_> = nodes(pulse, "/vulnerabilityAlerts/nodes").map(alert).collect();
        let mut total = number(pulse, "/vulnerabilityAlerts/totalCount");
        let mut result = Ok(());
        if total > all.len() {
            let numbers: BTreeSet<_> = all.iter().filter_map(|a| a.number).collect();
            let same = total == known && numbers == mark.alerts;
            if !same || self.now - mark.alerts_at >= ALERTS_EVERY {
                mark.alerts = numbers;
                let first = std::mem::take(&mut all);
                // A list that changes between two pages may leave one out.
                let mut steady = true;
                let fields =
                    format!("totalCount pageInfo{{hasNextPage endCursor}} nodes{{{ALERT}}}");
                let field = "vulnerabilityAlerts(states:OPEN,first:100AFTER)";
                result = self.each_page(&repo.name, field, &fields, |page| {
                    let count = number(page, "/totalCount");
                    steady &= all.is_empty() || count == total;
                    total = count;
                    all.extend(nodes(page, "/nodes").map(alert));
                    all.len() < MOST_ALERTS
                });
                mark.alerts_at = if result.is_ok() && steady { self.now } else { 0 };
                if result.is_ok() {
                    before.clear();
                } else {
                    all.extend(first);
                }
            }
            let mut seen = HashSet::new();
            all.retain(|a| seen.insert(a.number));
            if result.is_err() {
                total = total.max(all.len() + 1);
            }
            let old = before.into_iter().filter(|a| a.number.is_some());
            all.extend(old.filter(|a| seen.insert(a.number)));
            if result.is_err() {
                // What was known fills the places left, worst first, and never makes the list
                // whole: some may be fixed.
                all.truncate(MOST_ALERTS.min(total - 1));
            }
        }
        all.sort_by_key(|a| a.severity);
        all.truncate(MOST_ALERTS);
        repo.alerts_total = (total > all.len()).then_some(total);
        repo.alerts = all;
        result
    }

    fn forget(&self, repo: &mut Repo) {
        // Once the merge is forgotten, nothing else tells these branches from a chain.
        let bases = repo.open_prs().filter_map(|pr| pr.base_ref.clone());
        let lasting: Vec<_> = bases.filter(|base| repo.outlived(base)).collect();
        repo.lasting.extend(lasting);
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
            "{name}:search(type:ISSUE,first:100,query:{}){{nodes{{__typename ... on Issue{{{common}}} ... on PullRequest{{{common} mergedAt additions deletions isDraft reviewDecision}}}}}}",
            quote(&format!("{asked} {only}")),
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

/// Like `put`, but keeps the files known past the first page until all are read again.
fn put_listed(repo: &mut Repo, mut new: Item, cut: &mut BTreeSet<String>) {
    if new.files.len() == FILES {
        cut.insert(new.id.clone());
        let old = repo.items.iter_mut().find(|i| i.kind == new.kind && i.id == new.id);
        if let Some(old) = old.filter(|old| old.files.len() > FILES) {
            new.files = std::mem::take(&mut old.files);
        }
    }
    put(repo, new);
}

/// Adds an item, or changes the one that was there without losing what only the pulse knows.
fn put(repo: &mut Repo, mut new: Item) {
    // A refresh cut short would leave it ready to merge.
    if new.draft {
        repo.ready.retain(|id| *id != new.id);
    }
    match repo.items.iter_mut().find(|i| i.kind == new.kind && i.id == new.id) {
        Some(old) => {
            if new.kind == Kind::Commit {
                return;
            }
            if new.closed.is_none() {
                (new.ci, new.conflict, new.review, new.review_requested) =
                    (old.ci, old.conflict, old.review, old.review_requested);
                (new.base_ref, new.head_ref) = (old.base_ref.take(), old.head_ref.take());
                new.stack = old.stack;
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
        draft: false,
        ci: None,
        review: None,
        review_requested: false,
        conflict: false,
        labels: vec![],
        size: 0,
        files: vec![],
        images: 0,
        unchecked: 0,
        base_ref: None,
        head_ref: None,
        stack: None,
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
        item.draft = node["isDraft"] == Value::Bool(true);
        // Like on the board, nothing closed keeps a review.
        if closed.is_none() {
            item.review = review(text(node, "/reviewDecision"));
        }
        item.head_ref = head(node);
        item.unchecked = unchecked_in(body).len();
    }
    item
}

fn name(node: &Value, path: &str) -> Option<String> {
    Some(text(node, path).to_string()).filter(|name| !name.is_empty())
}

/// The branch of a PR. The one of a fork may be called like one of this repo.
fn head(pr: &Value) -> Option<String> {
    name(pr, "/headRefName").filter(|_| pr["isCrossRepository"] != Value::Bool(true))
}

fn stack(pr: &Value) -> Option<StackRef> {
    let stack = StackRef {
        number: number(pr, "/stackEntry/stack/number"),
        position: number(pr, "/stackEntry/position"),
        size: number(pr, "/stackEntry/stack/size"),
        on_base: text(pr, "/stackEntry/stack/baseRefName") == text(pr, "/baseRefName"),
    };
    (stack.size > 0).then_some(stack)
}

fn alert(node: &Value) -> Alert {
    let fixed = text(node, "/securityVulnerability/firstPatchedVersion/identifier");
    Alert {
        number: Some(number(node, "/number")).filter(|&n| n > 0),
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

fn review(decision: &str) -> Option<Review> {
    match decision {
        "APPROVED" => Some(Review::Approved),
        "CHANGES_REQUESTED" => Some(Review::ChangesRequested),
        "REVIEW_REQUIRED" => Some(Review::ReviewRequired),
        _ => None,
    }
}
