use crate::{Clock, Item, Kind, Lang, Repo, Space};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What is only needed to read an item, kept apart so the board stays light.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Detail {
    pub author: String,
    /// Markdown as it was written.
    pub body: String,
    pub added: usize,
    pub removed: usize,
    pub comments: Vec<Comment>,
    pub files: Vec<File>,
    /// Changed files on GitHub, which may be more than the ones loaded.
    pub total_files: Option<usize>,
    pub failures: Vec<Failure>,
    /// Stored copies of the pictures in the text, by address.
    pub images: HashMap<String, String>,
    /// When the item had last changed as it was read; 0 when nobody wrote it down.
    pub as_of: i64,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Comment {
    pub author: String,
    pub at: i64,
    pub body: String,
    /// File a review comment is about.
    #[serde(default)]
    pub path: Option<String>,
    /// Whether its review thread is resolved; `None` outside one, or if stored without it.
    #[serde(default)]
    pub resolved: Option<bool>,
    /// Whether a review thread is outdated.
    #[serde(default)]
    pub outdated: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct File {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub patch: String,
}

/// A CI check that failed, with what it reported.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Failure {
    pub name: String,
    pub notes: Vec<String>,
}

impl Kind {
    pub fn code(self) -> &'static str {
        match self {
            Kind::Pr => "pr",
            Kind::Issue => "issue",
            Kind::Commit => "commit",
            Kind::Release => "release",
        }
    }
}

impl Item {
    /// Its key inside the stored details of its repo.
    pub fn key(&self) -> String {
        format!("{}/{}", self.kind.code(), self.id)
    }

    /// Its key as a file name. Tags may hold characters a file cannot.
    pub fn file(&self) -> String {
        let safe = |c: char| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '~' };
        format!("{}-{}", self.kind.code(), self.id.chars().map(safe).collect::<String>())
    }

    pub fn url(&self, owner: &str, repo: &str) -> String {
        let place = match self.kind {
            Kind::Pr => "pull",
            Kind::Issue => "issues",
            Kind::Commit => "commit",
            Kind::Release => "releases/tag",
        };
        format!("https://github.com/{owner}/{repo}/{place}/{}", self.id)
    }

    pub fn reference(&self) -> String {
        match self.kind {
            Kind::Pr | Kind::Issue => format!("#{}", self.id),
            _ => self.id.clone(),
        }
    }
}

/// The issue or PR a GitHub address points to: owner, repo and number.
pub fn issue_in(url: &str) -> Option<(&str, &str, &str)> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if !matches!(parts.next()?, "issues" | "pull") {
        return None;
    }
    let id = parts.next()?.split(['#', '?']).next()?;
    let number = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    (number && parts.next().is_none()).then_some((owner, repo, id))
}

impl Space {
    pub fn find(&self, owner: &str, repo: &str, ids: &str) -> Option<(usize, usize)> {
        let at = |&r: &usize| self.repos[r].plain_name() == repo && self.owner_of(r) == owner;
        let r = (0..self.repos.len()).find(at)?;
        let numbered = |i: &Item| matches!(i.kind, Kind::Pr | Kind::Issue) && i.id == ids;
        Some((r, self.repos[r].items.iter().position(numbered)?))
    }

    /// The latest merged PR that dealt with a vulnerable package, other than `not`.
    pub fn solved(&self, package: &str, not: Option<(usize, usize)>) -> Option<(usize, usize)> {
        const VERBS: [&str; 10] = [
            "fix", "bump", "patch", "force", "raise", "security", "deps", "override", "upgrade",
            "update",
        ];
        let fixes = |i: &Item| {
            let title = i.title.to_lowercase();
            i.kind == Kind::Pr
                && i.merged
                && VERBS.iter().any(|v| title.contains(v))
                && names(&title, &package.to_lowercase())
        };
        let all = self.own().iter().enumerate();
        let all = all.flat_map(|(r, repo)| (0..repo.items.len()).map(move |i| (r, i)));
        all.filter(|&at| Some(at) != not && fixes(&self.repos[at.0].items[at.1]))
            .max_by_key(|&(r, i)| self.repos[r].items[i].when())
    }
}

/// `text` has `package` as a whole name, not as part of a longer one.
fn names(text: &str, package: &str) -> bool {
    if package.is_empty() {
        return false;
    }
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/');
    text.match_indices(package)
        .any(|(at, _)| !text[..at].ends_with(part) && !text[at + package.len()..].starts_with(part))
}

/// Boxes left unchecked in a Markdown text.
pub fn unchecked_in(body: &str) -> Vec<&str> {
    let boxes = body.lines().filter_map(|l| {
        let l = l.trim_start();
        l.strip_prefix("- [ ] ").or_else(|| l.strip_prefix("* [ ] "))
    });
    boxes.map(str::trim).filter(|b| !b.is_empty()).collect()
}

impl Detail {
    /// Packages an audit named in a failed check.
    pub fn audited(&self) -> Vec<&str> {
        let mut out = vec![];
        for line in self.failures.iter().flat_map(|f| &f.notes).flat_map(|n| n.lines()) {
            let mut cells = line.split('│').map(str::trim).filter(|c| !c.is_empty());
            if let (Some("Package"), Some(name)) = (cells.next(), cells.next())
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
        out
    }

    /// Stored before review threads said whether they were resolved.
    pub fn lacks_thread_state(&self) -> bool {
        self.comments.iter().any(|c| c.path.is_some() && c.resolved.is_none())
    }

    /// Boxes left unchecked in the description.
    pub fn unchecked(&self) -> Vec<&str> {
        unchecked_in(&self.body)
    }

    /// The whole item as Markdown, ready to paste somewhere else.
    pub fn markdown(&self, owner: &str, repo: &Repo, item: &Item, clock: &Clock) -> String {
        let lang = clock.lang;
        let mut out = format!("# {}\n\n- Repo: {owner}/{}\n", item.title, repo.plain_name());
        out += &format!("- {}: {}\n", lang.status(), lang.state(item));
        if !self.author.is_empty() {
            out += &format!("- {}: {}\n", lang.author(), self.author);
        }
        let opened = clock.stamp(item.opened);
        out += &match item.closed {
            Some(t) => format!("- {}: {opened} → {}\n", lang.date_word(), clock.stamp(t)),
            None => format!("- {}: {opened}\n", lang.date_word()),
        };
        out += &format!("- URL: {}\n", item.url(owner, repo.plain_name()));
        if !self.failures.is_empty() {
            out += &format!("\n## {}\n", lang.failing_checks());
            for failure in &self.failures {
                out += &format!("\n### {}\n", code(&failure.name));
                for note in failure.shown() {
                    let note = note.trim_end();
                    if note.trim().is_empty() {
                        continue;
                    }
                    let mark = backticks(note, 3);
                    out += &format!("\n{mark}\n{note}\n{mark}\n");
                }
            }
        }
        // Bodies go after the logs: one left open must not swallow or unfence them.
        if !self.body.trim().is_empty() {
            if !self.failures.is_empty() {
                out += &format!("\n## {}\n", lang.description());
            }
            out += &format!("\n{}\n", self.body.trim());
        }
        if !self.comments.is_empty() {
            out += &format!("\n## {}\n", lang.comments());
            for comment in &self.comments {
                out += &format!("\n{}", comment.markdown(clock));
            }
        }
        // After the bodies: code spans stay inert anywhere, and a long list would bury them.
        if !self.files.is_empty() {
            out += &format!("\n## {}", lang.changed_files_heading());
            let shown = self.files.len();
            if let Some(total) = self.total_files.filter(|&total| shown < total) {
                out += &format!(" ({})", lang.changed_files_of(shown, total));
            }
            out += "\n\n";
            for file in &self.files {
                let path = code(&file.path);
                out += &format!("- {path} (+{} −{})\n", file.added, file.removed);
            }
        }
        out
    }
}

/// Backticks that no run inside `text` can close, `least` or more.
fn backticks(text: &str, least: usize) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat((longest + 1).max(least))
}

/// `text` from GitHub on one line, as code nothing inside can break out of.
fn code(text: &str) -> String {
    let text = text.replace(char::is_control, " ");
    let mark = backticks(&text, 1);
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{mark}{pad}{text}{pad}{mark}")
}

impl Failure {
    /// The notes that are shown; the reader and the copy keep to the same ones.
    pub fn shown(&self) -> impl Iterator<Item = &String> {
        self.notes.iter().take(3)
    }
}

impl Comment {
    pub fn markdown(&self, clock: &Clock) -> String {
        let lang = clock.lang;
        let mut meta = format!("**{}**, {}", self.author, clock.stamp(self.at));
        if let Some(p) = &self.path {
            meta += &format!(", {}", code(p));
        }
        if self.resolved == Some(true) {
            meta += &format!(", {}", lang.resolved());
        }
        if self.outdated == Some(true) {
            meta += &format!(", {}", lang.outdated());
        }
        format!("{meta}\n\n{}\n", self.body.trim())
    }
}

/// How long an item was, or has been, open.
pub fn lifespan(item: &Item, clock: &Clock) -> Option<String> {
    let closed = item.closed.filter(|_| matches!(item.kind, Kind::Pr | Kind::Issue))?;
    Some(clock.lang.was_open(&clock.span(closed - item.opened)))
}

/// When it closed or was opened, said as a sentence.
pub fn happened(item: &Item, clock: &Clock) -> String {
    let lang: Lang = clock.lang;
    let verb = match item.kind {
        Kind::Commit => "",
        Kind::Release => lang.published(),
        _ if item.merged => lang.merged(),
        _ if item.closed.is_some() => lang.closed(),
        _ => lang.opened(),
    };
    let when = lang.ago(&clock.age(item.closed.unwrap_or(item.opened)));
    if verb.is_empty() { when } else { format!("{verb} {when}") }
}
