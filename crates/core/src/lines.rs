use crate::{Batch, Clock, Column, Item, Kind, Period, Repo, Severity, Since, Space, View};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// One line of the panel below the board. Items point back into the space.
#[derive(Clone, PartialEq, Debug)]
pub enum Line {
    /// Folds and unfolds; `key` is what the caller stores to flip it.
    Section {
        key: String,
        title: String,
        count: Option<usize>,
        detail: String,
        open: bool,
    },
    Group {
        title: String,
        count: Option<usize>,
    },
    Item {
        repo: usize,
        item: usize,
        rank: Option<usize>,
        note: String,
        files: Vec<String>,
    },
    /// An item told from another line, such as the PR that already fixed an alert.
    Link {
        repo: usize,
        item: usize,
        text: String,
    },
    Fact {
        title: String,
        text: String,
    },
    Alert {
        title: String,
        package: String,
        urgent: bool,
        detail: String,
    },
    Note(String),
}

/// Sections longer than this start folded, so the view opens short.
const LONG: usize = 12;

struct Builder<'a> {
    space: &'a Space,
    clock: &'a Clock,
    flipped: &'a HashSet<String>,
    /// All repos are shown, so lines have to say which one they belong to.
    all: bool,
    /// Lines say who did it; off under a heading that already does.
    names: bool,
    out: Vec<Line>,
}

pub fn lines(
    space: &Space,
    repo: Option<&str>,
    view: View,
    since: Since,
    clock: &Clock,
    flipped: &HashSet<String>,
) -> Vec<Line> {
    let period = clock.period(since);
    let repos: Vec<usize> = (0..space.own().len())
        .filter(|&r| repo.is_none_or(|name| space.repos[r].name == name))
        .collect();
    let mut b = Builder { space, clock, flipped, all: repo.is_none(), names: true, out: vec![] };
    match view {
        View::Status => {
            b.status(&repos);
            if let Some(before) = clock.week_before(since) {
                let title = clock.lang.since(since);
                b.week(&repos, title, period, before);
            }
        }
        View::History => b.history(&repos),
        View::Column(c) => b.column(&repos, c, period),
        View::Shared => b.shared(&repos, period),
    }
    // A note about the alerts must not stand in for what needs a look.
    if view == View::Status && b.out.iter().all(|l| matches!(l, Line::Note(_))) {
        let notes = std::mem::take(&mut b.out);
        b.signals(&repos);
        b.out.extend(notes);
    }
    if b.out.is_empty() {
        let text =
            if view == View::Status { clock.lang.no_warnings() } else { clock.lang.nothing_here() };
        b.out.push(Line::Note(text.into()));
    }
    b.out
}

impl<'a> Builder<'a> {
    fn item(&self, (repo, item): (usize, usize)) -> &'a Item {
        &self.space.repos[repo].items[item]
    }

    fn pick(&self, repos: &[usize], keep: impl Fn(&Repo, &Item) -> bool) -> Vec<(usize, usize)> {
        let of = |&r: &usize| {
            let repo = &self.space.repos[r];
            let ids = repo.items.iter().enumerate().filter(|(_, i)| keep(repo, i));
            ids.map(|(i, _)| (r, i)).collect::<Vec<_>>()
        };
        repos.iter().flat_map(of).collect()
    }

    fn push_items(&mut self, items: impl IntoIterator<Item = (usize, usize)>) {
        for at in items {
            let item = self.item(at);
            let age = self.clock.age(item.when());
            let note = match &item.by {
                Some(by) if self.names => format!("{}  ·  {age}", by.trim_end_matches("[bot]")),
                _ => age,
            };
            self.out.push(Line::Item { repo: at.0, item: at.1, rank: None, note, files: vec![] });
        }
    }

    fn group(&mut self, title: impl Into<String>, count: Option<usize>) {
        self.out.push(Line::Group { title: title.into(), count });
    }

    /// Says which repo it is about when all are shown.
    fn headline(&self, repo: usize, text: &str) -> String {
        if self.all {
            return format!("{}, {text}", self.space.repos[repo].name);
        }
        let mut chars = text.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
    }

    /// Adds the header and says whether its content should follow.
    fn section(&mut self, key: &str, title: &str, count: usize) -> bool {
        if count == 0 {
            return false;
        }
        let open = (count <= LONG) != self.flipped.contains(key);
        self.out.push(Line::Section {
            key: key.into(),
            title: title.into(),
            count: Some(count),
            detail: String::new(),
            open,
        });
        open
    }

    fn status(&mut self, repos: &[usize]) {
        let (space, lang) = (self.space, self.clock.lang);
        let failing =
            self.pick(repos, |_, i| i.is_open(Kind::Pr) && i.ci == Some(crate::Ci::Failure));
        if self.section("failing", lang.failing_prs(), failing.len()) {
            self.push_items(failing);
        }

        let orders: Vec<_> = repos.iter().map(|&r| (r, space.repos[r].merge_order())).collect();
        if self.section("clashes", lang.overlapping_prs(), orders.iter().map(|o| o.1.len()).sum()) {
            for (repo, order) in orders.into_iter().filter(|o| !o.1.is_empty()) {
                self.group(self.headline(repo, lang.merge_order()), None);
                for (n, overlap) in order.into_iter().enumerate() {
                    let items = &space.repos[repo].items;
                    let item =
                        items.iter().position(|i| std::ptr::eq(i, overlap.pr)).expect("own item");
                    let with: Vec<_> = overlap.with.iter().map(|id| format!("#{id}")).collect();
                    let note = lang.with(&with.join(" "));
                    let files = overlap.files.into_iter().map(str::to_string).collect();
                    self.out.push(Line::Item { repo, item, rank: Some(n + 1), note, files });
                }
            }
        }

        self.security(repos);

        let ready = self.pick(repos, |r, i| {
            i.is_open(Kind::Pr) && i.ci == Some(crate::Ci::Success) && r.ready.contains(&i.id)
        });
        if self.section("ready", lang.ready_to_merge(), ready.len()) {
            self.push_items(ready);
        }

        let mut unchecked = self.pick(repos, |_, i| i.merged && i.unchecked > 0);
        unchecked.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
        if self.section("unchecked", lang.merged_unchecked(), unchecked.len()) {
            self.push_items(unchecked);
        }

        let mut old = self
            .pick(repos, |_, i| i.is_open(Kind::Issue) && self.clock.now - i.opened > 30 * 86_400);
        old.sort_by_key(|&at| self.item(at).opened);
        if self.section("old", lang.old_issues(), old.len()) {
            self.push_items(old);
        }
    }

    /// What needs a look and has no section of its own, like a failing main.
    fn signals(&mut self, repos: &[usize]) {
        for &repo in repos {
            for signal in self.space.repos[repo].signals(self.clock) {
                self.out.push(Line::Note(self.headline(repo, &signal.text)));
            }
        }
    }

    fn security(&mut self, repos: &[usize]) {
        let (space, lang) = (self.space, self.clock.lang);
        // One line per vulnerable package, not one per advisory.
        let mut packages: BTreeMap<(Severity, &str, &str), Vec<&crate::Alert>> = BTreeMap::new();
        for repo in repos.iter().map(|&r| &space.repos[r]) {
            for alert in &repo.alerts {
                let worst = repo.alerts.iter().filter(|a| a.package == alert.package);
                let worst = worst.map(|a| a.severity).min().expect("at least this one");
                packages.entry((worst, &repo.name, &alert.package)).or_default().push(alert);
            }
        }
        let total = packages.values().map(Vec::len).sum();
        let open = self.section("security", lang.security(), total);
        if open {
            for ((severity, repo, package), alerts) in packages {
                // One alert without a fix leaves no version that covers the package.
                let fixes = alerts.iter().map(|a| a.fixed_in.as_deref());
                let fix = match fixes.collect::<Option<BTreeSet<_>>>() {
                    Some(versions) => match highest(&versions) {
                        Some(version) => lang.fixed_in(version),
                        None => lang.several_fixes().into(),
                    },
                    None => lang.no_fix().into(),
                };
                let what = if alerts.len() == 1 {
                    alerts[0].title.clone()
                } else {
                    lang.alerts(alerts.len())
                };
                self.out.push(Line::Alert {
                    title: if self.all { repo.to_string() } else { String::new() },
                    package: package.into(),
                    urgent: severity <= Severity::High,
                    detail: format!("{}, {what}, {fix}", lang.severity(severity)),
                });
                if let Some((r, i)) = space.solved(package, None)
                    && space.repos[r].name != repo
                {
                    let place =
                        format!("{} {}", space.repos[r].name, space.repos[r].items[i].reference());
                    let text = lang.already_fixed_in(&place);
                    self.out.push(Line::Link { repo: r, item: i, text });
                }
            }
        }
        let named = |unread: fn(&Repo) -> bool| -> Vec<&str> {
            let of = repos.iter().map(|&r| &space.repos[r]).filter(|r| unread(r));
            of.map(|r| r.name.as_str()).collect()
        };
        let unread = named(|r| r.unread);
        let off = named(|r| !r.alerts_on && !r.alerts_hidden);
        let hidden = named(Repo::hides_alerts);
        for (names, what) in
            [(unread, lang.not_read()), (off, lang.alerts_off()), (hidden, lang.alerts_hidden())]
        {
            if !names.is_empty() && (open || total == 0) {
                self.out.push(Line::Note(if self.all {
                    format!("{what}: {}", names.join(", "))
                } else {
                    what.into()
                }));
            }
        }
        for repo in repos.iter().map(|&r| &space.repos[r]) {
            if let Some(total) = repo.alerts_total {
                let note = lang.alerts_showing(repo.alerts.len(), total);
                self.out.push(Line::Note(if self.all {
                    format!("{}: {note}", repo.name)
                } else {
                    note
                }));
            }
        }
    }

    /// What each repo finished in a week against the one before.
    fn week(&mut self, repos: &[usize], title: &str, now: Period, before: Period) {
        let (space, lang) = (self.space, self.clock.lang);
        let done = |repo: &Repo, period: Period| {
            let within = |i: &&Item| i.closed.is_some_and(|t| period.holds(t));
            let merged = repo.items.iter().filter(within).filter(|i| i.merged).count();
            let issues = repo.items.iter().filter(within).filter(|i| i.kind == Kind::Issue).count();
            (merged, issues)
        };
        let facts: Vec<_> = repos
            .iter()
            .map(|&r| &space.repos[r])
            .map(|r| (&r.name, done(r, now), done(r, before)))
            .filter(|f| f.1 != (0, 0) || f.2 != (0, 0))
            .collect();
        if self.section("week", title, facts.len()) {
            for (name, now, before) in facts {
                let title = if self.all { name.clone() } else { String::new() };
                self.out.push(Line::Fact { title, text: lang.week(now, before) });
            }
        }
    }

    fn history(&mut self, repos: &[usize]) {
        let mut items = self.pick(repos, |_, _| true);
        items.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
        self.by_day(items);
    }

    fn by_day(&mut self, items: Vec<(usize, usize)>) {
        let mut day = String::new();
        for at in items {
            let this = self.clock.day(self.item(at).when());
            if this != day {
                self.group(this.clone(), None);
                day = this;
            }
            self.push_items([at]);
        }
    }

    fn column(&mut self, repos: &[usize], column: Column, period: Period) {
        let mut items = self.pick(repos, |r, i| r.holds(i, column, period));
        items.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
        match column {
            Column::Prs => {
                items.sort_by_key(|&at| self.item(at).ci);
                self.push_items(items);
                let title = self.clock.lang.closed_unmerged();
                self.closed(repos, title, period, |i| i.kind == Kind::Pr && !i.merged);
            }
            Column::Issues | Column::Bugs => {
                self.batches(items);
                let bugs = column == Column::Bugs;
                let title = self.clock.lang.closed_in_period();
                self.closed(repos, title, period, |i| {
                    i.kind == Kind::Issue && (!bugs || i.is_bug())
                });
            }
            Column::Commits | Column::Merged => self.by_day(items),
            Column::Unreleased => {
                let new = items.iter().filter(|&&at| period.holds(self.item(at).when())).count();
                if !period.is_open() || new == 0 || new == items.len() {
                    return self.push_items(items);
                }
                let old = items.split_off(new);
                self.group(self.clock.lang.fresh(), Some(new));
                self.push_items(items);
                self.group(self.clock.lang.earlier(), Some(old.len()));
                self.push_items(old);
            }
        }
    }

    /// What left the column during the period, under what is still in it.
    fn closed(
        &mut self,
        repos: &[usize],
        title: &str,
        period: Period,
        keep: impl Fn(&Item) -> bool,
    ) {
        let mut items =
            self.pick(repos, |_, i| keep(i) && i.closed.is_some_and(|t| period.holds(t)));
        items.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
        if self.section("closed", title, items.len()) {
            self.push_items(items);
        }
    }

    /// People first, the ones who did more on top; then my own work elsewhere, and bots.
    fn shared(&mut self, repos: &[usize], period: Period) {
        let lang = self.clock.lang;
        let talk = |i: &Item| matches!(i.kind, Kind::Pr | Kind::Issue) && i.moved(period);
        let newest = |b: &Self, items: &mut Vec<(usize, usize)>| {
            items.sort_by_key(|&at| std::cmp::Reverse(b.item(at).when()));
        };
        let mut people: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
        for at in self.pick(repos, |_, i| talk(i) && i.by_person().is_some()) {
            people.entry(self.item(at).by_person().expect("just picked")).or_default().push(at);
        }
        let mut people: Vec<_> = people.into_iter().collect();
        people.sort_by_key(|(_, items)| std::cmp::Reverse(items.len()));
        self.names = false;
        for (name, mut items) in people {
            newest(self, &mut items);
            if self.section(&format!("person/{name}"), name, items.len()) {
                self.push_items(items);
            }
        }
        self.names = true;
        if self.all {
            let outside: Vec<_> = (self.space.own().len()..self.space.repos.len()).collect();
            let mut mine = self.pick(&outside, |_, i| talk(i));
            newest(self, &mut mine);
            if self.section("outside", lang.mine_elsewhere(), mine.len()) {
                self.push_items(mine);
            }
        }
        let mut bots =
            self.pick(repos, |_, i| talk(i) && i.by.is_some() && i.by_person().is_none());
        newest(self, &mut bots);
        if self.section("bots", "Bots", bots.len()) {
            self.push_items(bots);
        }
    }

    /// Issues opened together fold into one line; open, they split by type.
    fn batches(&mut self, items: Vec<(usize, usize)>) {
        type Batched<'a> = (Option<(usize, &'a Batch)>, Vec<(usize, usize)>);
        let (space, lang) = (self.space, self.clock.lang);
        let mut groups: Vec<Batched> = vec![];
        for at in items {
            let id = &self.item(at).id;
            let batch = space.repos[at.0].batches.iter().find(|b| b.ids.contains(id));
            let key = batch.map(|b| (at.0, b.at));
            match groups.iter_mut().find(|g| g.0.map(|(r, b)| (r, b.at)) == key) {
                Some(group) => group.1.push(at),
                None => groups.push((batch.map(|b| (at.0, b)), vec![at])),
            }
        }
        let several = groups.len() > 1;
        for (batch, items) in groups {
            let Some((repo, batch)) = batch else {
                if several {
                    self.group(lang.on_their_own(), Some(items.len()));
                }
                self.push_items(items);
                continue;
            };
            let name = &space.repos[repo].name;
            let key = format!("batch/{name}/{}", batch.at);
            let open = self.flipped.contains(&key);
            let mut kinds: BTreeMap<(usize, &str), Vec<(usize, usize)>> = BTreeMap::new();
            for at in items.iter().copied() {
                kinds.entry(lang.label_group(&self.item(at).labels)).or_default().push(at);
            }
            let hour = self.clock.hour(batch.at);
            let when = match self.clock.is_today(batch.at) {
                true => hour,
                false => format!("{}, {hour}", self.clock.day(batch.at)),
            };
            let sizes: Vec<_> =
                kinds.iter().map(|(k, a)| format!("{} {}", a.len(), k.1.to_lowercase())).collect();
            self.out.push(Line::Section {
                key,
                title: self.headline(repo, &lang.batch(items.len())),
                count: None,
                detail: format!("{when}  ·  {}", sizes.join(", ")),
                open,
            });
            if open {
                for ((_, kind), items) in kinds {
                    self.group(kind, Some(items.len()));
                    self.push_items(items);
                }
            }
        }
    }
}

/// The list as Markdown, with an address for every item.
pub fn list_markdown(lines: &[Line], space: &Space) -> String {
    let mut out = String::new();
    let item = |repo_at: usize, item: usize| {
        let repo = &space.repos[repo_at];
        let i = &repo.items[item];
        let url = i.url(space.owner_of(repo_at), repo.plain_name());
        format!("[{} {}]({url}): {}", repo.name, i.reference(), i.title)
    };
    for line in lines {
        out += &match line {
            Line::Section { title, .. } => format!("\n## {title}\n\n"),
            Line::Group { title, .. } => format!("\n### {title}\n\n"),
            Line::Item { repo, item: i, files, .. } if !files.is_empty() => {
                let shared = files.iter().map(|f| inline_code(f)).collect::<Vec<_>>().join(", ");
                format!("- {} ({shared})\n", item(*repo, *i))
            }
            Line::Item { repo, item: i, .. } => format!("- {}\n", item(*repo, *i)),
            Line::Link { repo, item: i, text } => format!("  - {text}: {}\n", item(*repo, *i)),
            Line::Fact { title, text } if title.is_empty() => format!("- {text}\n"),
            Line::Fact { title, text } => format!("- {title}: {text}\n"),
            Line::Alert { title, package, detail, .. } => {
                format!("- {}: {detail}\n", format!("{title} `{package}`").trim())
            }
            Line::Note(text) => format!("\n{text}\n"),
        };
    }
    out.trim_start().to_string()
}

/// Wraps text as CommonMark inline code even when it holds backticks or outer spaces.
fn inline_code(text: &str) -> String {
    let (mut run, mut max) = (0usize, 0usize);
    for b in text.bytes() {
        if b == b'`' {
            run += 1;
            max = max.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(max + 1);
    let pad = if text.starts_with('`')
        || text.ends_with('`')
        || (text.starts_with(' ') && text.ends_with(' ') && text.bytes().any(|b| b != b' '))
    {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// The highest of the fixed versions, if their form tells which one it is.
fn highest<'a>(versions: &BTreeSet<&'a str>) -> Option<&'a str> {
    if versions.len() == 1 {
        return versions.first().copied();
    }
    let read = versions.iter().map(|&v| Some((parts(v)?, v))).collect::<Option<Vec<_>>>()?;
    let top = read.iter().map(|((numbers, _), _)| numbers).max()?;
    let tied: Vec<_> = read.iter().filter(|((numbers, _), _)| numbers == top).collect();
    if let [(_, only)] = tied[..] {
        return Some(only);
    }
    let staged = tied.iter().map(|((_, suffix), v)| Some((stage(suffix)?, *v)));
    staged.collect::<Option<Vec<_>>>()?.into_iter().max().map(|(_, v)| v)
}

/// `v2.0.0-rc.1` is `[2]` and `rc.1`: zeros at the end and build metadata do not rank.
fn parts(version: &str) -> Option<(Vec<u64>, &str)> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let version = version.split_once('+').map_or(version, |(v, _)| v);
    let end = version.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(version.len());
    let core = version[..end].trim_end_matches('.');
    let numbers = core.split('.').map(|n| n.parse().ok());
    let mut numbers = numbers.collect::<Option<Vec<u64>>>()?;
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some((numbers, version[core.len()..].trim_start_matches(['.', '-', '_'])))
}

/// Order among versions with the same numbers; `None` for suffixes like `post1` or `android`.
fn stage(suffix: &str) -> Option<(u8, Vec<u64>)> {
    let word: String = suffix.chars().take_while(char::is_ascii_alphabetic).collect();
    let rank = match word.to_ascii_lowercase().as_str() {
        "" if suffix.is_empty() => u8::MAX,
        // Numbers alone, as in Go pseudo-versions.
        "" => 0,
        "dev" | "snapshot" => 1,
        "a" | "alpha" => 2,
        "b" | "beta" => 3,
        "m" | "milestone" => 4,
        "pre" | "preview" => 5,
        "c" | "cr" | "rc" => 6,
        _ => return None,
    };
    let numbers = suffix[word.len()..].split(['.', '-', '_']).filter(|n| !n.is_empty());
    Some((rank, numbers.map_while(|n| n.parse().ok()).collect()))
}
