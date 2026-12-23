use crate::status::plural;
use crate::{Batch, Clock, Column, Item, Kind, Repo, Severity, Space, View};
use std::collections::{BTreeMap, HashSet};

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
    out: Vec<Line>,
}

pub fn lines(
    space: &Space,
    repo: Option<&str>,
    view: View,
    from: i64,
    clock: &Clock,
    flipped: &HashSet<String>,
) -> Vec<Line> {
    let repos: Vec<usize> = (0..space.repos.len())
        .filter(|&r| repo.is_none_or(|name| space.repos[r].name == name))
        .collect();
    let mut b = Builder { space, clock, flipped, all: repo.is_none(), out: vec![] };
    match view {
        View::Status => b.status(&repos),
        View::History => b.history(&repos),
        View::Column(c) => b.column(&repos, c, from),
    }
    if b.out.is_empty() {
        let text = if view == View::Status { "Al día" } else { "Nada por aquí" };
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
            let note = self.clock.age(self.item(at).when());
            self.out.push(Line::Item { repo: at.0, item: at.1, rank: None, note });
        }
    }

    fn group(&mut self, title: impl Into<String>, count: Option<usize>) {
        self.out.push(Line::Group { title: title.into(), count });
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
        let space = self.space;
        let failing =
            self.pick(repos, |_, i| i.is_open(Kind::Pr) && i.ci == Some(crate::Ci::Failure));
        if self.section("failing", "PRs fallando", failing.len()) {
            self.push_items(failing);
        }

        let orders: Vec<_> = repos.iter().map(|&r| (r, space.repos[r].merge_order())).collect();
        if self.section("clashes", "PRs que se cruzan", orders.iter().map(|o| o.1.len()).sum()) {
            for (repo, order) in orders.into_iter().filter(|o| !o.1.is_empty()) {
                let title = "rden sugerido de merge";
                let name = &space.repos[repo].name;
                self.group(
                    if self.all { format!("{name}, o{title}") } else { format!("O{title}") },
                    None,
                );
                for (n, (pr, with)) in order.into_iter().enumerate() {
                    let items = &space.repos[repo].items;
                    let item = items.iter().position(|i| std::ptr::eq(i, pr)).expect("own item");
                    let with: Vec<_> = with.iter().map(|id| format!("#{id}")).collect();
                    let note = format!("con {}", with.join(" "));
                    self.out.push(Line::Item { repo, item, rank: Some(n + 1), note });
                }
            }
        }

        self.security(repos);

        let ready = self.pick(repos, |r, i| {
            i.is_open(Kind::Pr) && i.ci == Some(crate::Ci::Success) && r.ready.contains(&i.id)
        });
        if self.section("ready", "Listo para merge", ready.len()) {
            self.push_items(ready);
        }

        let mut unchecked = self.pick(repos, |_, i| i.merged && i.unchecked > 0);
        unchecked.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
        if self.section("unchecked", "Mergeado con casillas sin marcar", unchecked.len()) {
            self.push_items(unchecked);
        }

        let mut old = self
            .pick(repos, |_, i| i.is_open(Kind::Issue) && self.clock.now - i.opened > 30 * 86_400);
        old.sort_by_key(|&at| self.item(at).opened);
        if self.section("old", "Issues con más de 30 días", old.len()) {
            self.push_items(old);
        }
    }

    fn security(&mut self, repos: &[usize]) {
        let space = self.space;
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
        let open = self.section("security", "Seguridad", total);
        if open {
            for ((severity, repo, package), alerts) in packages {
                let word = match severity {
                    Severity::Critical => "crítica",
                    Severity::High => "alta",
                    Severity::Moderate => "media",
                    Severity::Low => "baja",
                };
                let fix = match alerts.iter().filter_map(|a| a.fixed_in.as_deref()).next_back() {
                    Some(version) => format!("se arregla en {version}"),
                    None => "sin versión corregida".into(),
                };
                let what = if alerts.len() == 1 {
                    alerts[0].title.clone()
                } else {
                    plural(alerts.len(), "alerta", "alertas")
                };
                self.out.push(Line::Alert {
                    title: if self.all { repo.to_string() } else { String::new() },
                    package: package.into(),
                    urgent: severity <= Severity::High,
                    detail: format!("{word}, {what}, {fix}"),
                });
            }
        }
        let off: Vec<_> = repos.iter().map(|&r| &space.repos[r]).filter(|r| !r.alerts_on).collect();
        if !off.is_empty() && (open || total == 0) {
            let names: Vec<_> = off.iter().map(|r| r.name.as_str()).collect();
            self.out.push(Line::Note(if self.all {
                format!("Alertas apagadas: {}", names.join(", "))
            } else {
                "Alertas apagadas".into()
            }));
        }
    }

    fn history(&mut self, repos: &[usize]) {
        let mut items = self.pick(repos, |_, _| true);
        items.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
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

    fn column(&mut self, repos: &[usize], column: Column, from: i64) {
        let mut items = self.pick(repos, |r, i| r.holds(i, column, from));
        items.sort_by_key(|&at| std::cmp::Reverse(self.item(at).when()));
        match column {
            Column::Prs => {
                items.sort_by_key(|&at| self.item(at).ci);
                self.push_items(items);
            }
            Column::Issues | Column::Bugs => self.batches(items),
            Column::Done | Column::Unreleased => {
                let new = items.iter().filter(|&&at| self.item(at).when() >= from).count();
                if new == 0 || new == items.len() {
                    return self.push_items(items);
                }
                let old = items.split_off(new);
                self.group("Nuevos", Some(new));
                self.push_items(items);
                self.group("Anteriores", Some(old.len()));
                self.push_items(old);
            }
        }
    }

    /// Issues opened together fold into one line; open, they split by type.
    fn batches(&mut self, items: Vec<(usize, usize)>) {
        type Batched<'a> = (Option<(usize, &'a Batch)>, Vec<(usize, usize)>);
        let space = self.space;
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
                    self.group("Sueltos", Some(items.len()));
                }
                self.push_items(items);
                continue;
            };
            let name = &space.repos[repo].name;
            let key = format!("batch/{name}/{}", batch.at);
            let open = self.flipped.contains(&key);
            let mut kinds: Vec<(&str, Vec<(usize, usize)>)> = KINDS.map(|k| (k.1, vec![])).into();
            for at in items.iter().copied() {
                let labels = &self.item(at).labels;
                let kind = KINDS.iter().position(|k| labels.iter().any(|l| l == k.0));
                kinds[kind.unwrap_or(KINDS.len() - 1)].1.push(at);
            }
            kinds.retain(|k| !k.1.is_empty());
            let when = match self.clock.day(batch.at) {
                day if day.starts_with("Hoy") => self.clock.hour(batch.at),
                day => format!("{day}, {}", self.clock.hour(batch.at)),
            };
            let sizes: Vec<_> =
                kinds.iter().map(|k| format!("{} {}", k.1.len(), k.0.to_lowercase())).collect();
            let title = format!("anda de {}", items.len());
            self.out.push(Line::Section {
                key,
                title: if self.all { format!("{name}, t{title}") } else { format!("T{title}") },
                count: None,
                detail: format!("{when}  ·  {}", sizes.join(", ")),
                open,
            });
            if open {
                for (kind, items) in kinds {
                    self.group(kind, Some(items.len()));
                    self.push_items(items);
                }
            }
        }
    }
}

const KINDS: [(&str, &str); 5] = [
    ("bug", "Bugs"),
    ("enhancement", "Mejoras"),
    ("documentation", "Documentación"),
    ("dependencies", "Dependencias"),
    ("", "Otros"),
];
