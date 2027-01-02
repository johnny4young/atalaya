//! The list to put repos on the board and take them off.
use crate::{
    dashboard::{Dashboard, Menu},
    icons::Icon,
    keys,
    online::{Access, now, said},
    palette::Tone,
    theme::{control, icon, radius, text},
    ui::{self, On, Pressable},
};
use atalaya_github::{Fault, Listed, Pick, list};
use gpui_kit::{
    base::TestSupportExt as _,
    component::input::{Input, InputEvent, InputState},
    prelude::*,
    *,
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    time::Duration,
};

const ROW_H: f32 = control::ROW;
const MOST_ROWS: usize = 13;
/// Repos an owner shows at first, so the next owner is in sight.
const AT_FIRST: usize = 10;

pub(crate) struct Picker {
    search: Entity<InputState>,
    /// `None` until GitHub answers.
    all: Option<Vec<Listed>>,
    rows: Vec<PickRow>,
    /// The line the arrows reached, which Enter presses.
    at: Option<usize>,
    /// Owners the user folded or unfolded.
    folds: HashMap<String, bool>,
    /// Owners shown to their last repo.
    whole: HashSet<String>,
    /// Owners with something on the board when the list opened. Choosing moves no row.
    used: Vec<String>,
    list: UniformListScrollHandle,
    /// Repos created after this are marked as new.
    seen: i64,
    trouble: Option<Fault>,
    _load: Task<()>,
    _typed: Subscription,
}

enum PickRow {
    Owner { name: String, chosen: usize, all: usize, open: bool },
    Repo(usize),
    More { owner: String, left: usize },
}

/// A repo that was deleted or renamed is no longer in GitHub's list, but can be taken off.
fn with_chosen(mut all: Vec<Listed>, picks: &[Pick]) -> Vec<Listed> {
    for Pick { owner, repos } in picks {
        for name in repos {
            if !all.iter().any(|r| r.owner == *owner && r.name == *name) {
                let (owner, name) = (owner.clone(), name.clone());
                all.push(Listed { owner, name, ..Listed::default() });
            }
        }
    }
    all
}

impl Picker {
    /// What a line is, which its number stops saying when the list changes.
    fn line(&self, n: usize) -> Option<(String, String)> {
        Some(match self.rows.get(n)? {
            PickRow::Owner { name, .. } => (name.clone(), String::new()),
            PickRow::More { owner, .. } => (owner.clone(), "…".into()),
            &PickRow::Repo(at) => {
                let repo = self.all.as_ref()?.get(at)?;
                (repo.owner.clone(), repo.name.clone())
            }
        })
    }

    fn reached(&self) -> Option<(String, String)> {
        self.at.and_then(|n| self.line(n))
    }
}

impl Dashboard {
    fn toggle_picker(&mut self, click: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.just_closed(Menu::Repos, click) {
            return;
        }
        if self.picker.is_some() {
            self.close_picker(window, cx);
        } else {
            self.open_picker(None, window, cx);
        }
    }

    pub(crate) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.listed = self.picker.take().and_then(|picker| picker.all);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Asks for the list each time, so a repo created a minute ago is there.
    pub(crate) fn open_picker(
        &mut self,
        all: Option<Vec<Listed>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hint = self.clock.lang.search_repos();
        let Some(session) = &self.online else { return };
        let (source, used, seen) = {
            let online = session.read(cx);
            let Access::Open(source) = &online.access else { return self.show_connect(cx) };
            (
                source.clone(),
                online.own.picks.iter().map(|p| p.owner.clone()).collect::<Vec<_>>(),
                online.own.repos_seen,
            )
        };
        let search = cx.new(|cx| {
            let mut search = InputState::new(window, cx);
            search.set_placeholder(hint, window, cx);
            search
        });
        search.update(cx, |search, cx| search.focus(window, cx));
        let typed =
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(picker) = &mut this.picker {
                            (picker.list, picker.at) = (UniformListScrollHandle::new(), None);
                        }
                        this.fill_picker(cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Some(at) = this.picker.as_ref().and_then(|picker| picker.at) {
                            this.press_pick(at, window, cx);
                        }
                    }
                    _ => {}
                },
            );
        let load = if all.is_none() {
            let all = cx.background_spawn(async move { list(&*source) });
            cx.spawn_in(window, async move |this, cx| {
                let all = all.await;
                this.update_in(cx, |this, _window, cx| {
                    match &all {
                        Err(fault) => this.note(fault, cx),
                        // The session is of another account since the board was read.
                        Ok((me, _)) if !this.is_me(me, cx) => {
                            if this.enter(me, cx) {
                                this.sync(cx);
                            }
                            return;
                        }
                        Ok(_) => {}
                    }
                    let Some(session) = this.online.clone() else { return };
                    let picks = session.read(cx).own.picks.clone();
                    let Some(picker) = &mut this.picker else { return };
                    let reached = picker.reached();
                    match all {
                        Ok((_, all)) => picker.all = Some(with_chosen(all, &picks)),
                        Err(fault) => picker.trouble = Some(fault),
                    }
                    this.refill_picker(reached, cx);
                })
                .ok();
            })
        } else {
            Task::ready(())
        };
        self.picker = Some(Picker {
            search,
            all: all.or_else(|| self.listed.take()),
            rows: vec![],
            at: None,
            folds: HashMap::new(),
            whole: HashSet::new(),
            used,
            list: UniformListScrollHandle::new(),
            seen,
            trouble: None,
            _load: load,
            _typed: typed,
        });
        self.cancel_column_drag(cx);
        self.keep_own(|own| own.repos_seen = now(), cx);
        self.commands = None;
        self.close_menu();
        self.fill_picker(cx);
    }

    fn is_me(&self, account: &str, cx: &App) -> bool {
        self.online.as_ref().is_some_and(|s| s.read(cx).me.eq_ignore_ascii_case(account))
    }

    fn is_picked(&self, owner: &str, name: &str, cx: &App) -> bool {
        let Some(session) = &self.online else { return false };
        session
            .read(cx)
            .own
            .picks
            .iter()
            .filter(|p| p.owner == owner)
            .any(|p| p.repos.iter().any(|r| r == name))
    }

    fn fill_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else { return };
        let all = picker.all.as_deref().unwrap_or_default();
        let sought = picker.search.read(cx).value().trim().to_lowercase();
        let mut owners: Vec<&str> = vec![];
        for repo in all {
            if !owners.contains(&repo.owner.as_str()) {
                owners.push(&repo.owner);
            }
        }
        let me = self.online.as_ref().map(|s| s.read(cx).me.clone()).unwrap_or_default();
        let mut groups: Vec<_> = owners
            .into_iter()
            .map(|owner| {
                let of = all.iter().enumerate().filter(|(_, r)| r.owner == owner);
                let of: Vec<_> = of.collect();
                let chosen = of.iter().filter(|(_, r)| self.is_picked(owner, &r.name, cx)).count();
                (owner, chosen, of)
            })
            .collect();
        // The ones in use first, so the rest never gets in the way.
        let used = |owner: &str| owner == me || picker.used.iter().any(|o| o == owner);
        groups.sort_by_key(|(owner, ..)| (*owner != me, !used(owner)));
        let mut rows = vec![];
        for (owner, chosen, of) in groups {
            let matches = |r: &Listed| {
                let full = format!("{}/{}", r.owner, r.name).to_lowercase();
                match sought.is_empty() {
                    true => !r.archived || self.is_picked(owner, &r.name, cx),
                    false => sought.split_whitespace().all(|word| full.contains(word)),
                }
            };
            let all = of.len();
            let found: Vec<_> = of.into_iter().filter(|(_, r)| matches(r)).collect();
            if found.is_empty() {
                continue;
            }
            let fold = picker.folds.get(owner).copied();
            let open = !sought.is_empty() || fold.unwrap_or_else(|| used(owner));
            rows.push(PickRow::Owner { name: owner.into(), chosen, all, open });
            if open {
                let whole = !sought.is_empty() || picker.whole.contains(owner);
                let mut left = 0;
                for (n, (at, repo)) in found.into_iter().enumerate() {
                    if whole || n < AT_FIRST || self.is_picked(owner, &repo.name, cx) {
                        rows.push(PickRow::Repo(at));
                    } else {
                        left += 1;
                    }
                }
                if left > 0 {
                    rows.push(PickRow::More { owner: owner.into(), left });
                }
            }
        }
        if let Some(picker) = &mut self.picker {
            picker.rows = rows;
        }
        cx.notify();
    }

    /// The arrows stay on the line they reached, wherever it moved, and on none if it left.
    fn refill_picker(&mut self, reached: Option<(String, String)>, cx: &mut Context<Self>) {
        self.fill_picker(cx);
        if let Some(picker) = &mut self.picker {
            picker.at = reached.and_then(|line| {
                (0..picker.rows.len()).find(|n| picker.line(*n).as_ref() == Some(&line))
            });
        }
    }

    /// The arrows, from the search of the list.
    pub(crate) fn step_pick(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut().filter(|picker| !picker.rows.is_empty()) else {
            return;
        };
        let of = picker.rows.len() as isize;
        let from = picker.at.map_or(if by > 0 { -1 } else { 0 }, |at| at as isize);
        let at = (from + by).rem_euclid(of) as usize;
        picker.at = Some(at);
        picker.list.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// What a click on a line does: it folds an owner, shows the rest or takes a repo.
    fn press_pick(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else { return };
        let reached = picker.reached();
        match picker.rows.get(n) {
            Some(PickRow::Owner { name, open, .. }) => {
                picker.folds.insert(name.clone(), !open);
            }
            Some(PickRow::More { owner, .. }) => {
                picker.whole.insert(owner.clone());
                // The first of the rest takes the place of this line.
                if picker.at == Some(n) {
                    return self.fill_picker(cx);
                }
            }
            Some(&PickRow::Repo(at)) => return self.pick(at, window, cx),
            None => return,
        }
        self.refill_picker(reached, cx);
    }

    fn pick(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.picker.as_ref().and_then(|p| p.all.as_ref()?.get(n)) else { return };
        let (owner, name) = (repo.owner.clone(), repo.name.clone());
        let me = self.online.as_ref().map(|s| s.read(cx).me.clone()).unwrap_or_default();
        let on = self.is_picked(&owner, &name, cx);
        self.keep_own(
            |own| {
                let picks = &mut own.picks;
                let at = picks.iter().position(|p| p.owner == owner).unwrap_or_else(|| {
                    picks.push(Pick { owner: owner.clone(), repos: vec![] });
                    picks.len() - 1
                });
                if on {
                    picks[at].repos.retain(|r| *r != name);
                } else {
                    picks[at].repos.push(name);
                }
                picks.retain(|p| p.owner == me || !p.repos.is_empty());
                // The board always has a space to show.
                if picks.is_empty() {
                    picks.push(Pick { owner: me, repos: vec![] });
                }
            },
            cx,
        );
        let reached = self.picker.as_ref().and_then(Picker::reached);
        self.arrange(window, cx);
        self.refill_picker(reached, cx);
        // Several in a row ask GitHub once.
        if let Some(session) = self.online.clone() {
            session.update(cx, |s, cx| {
                s.due = true;
                s.chosen = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(900)).await;
                    this.update(cx, |this, cx| this.sync(cx)).ok();
                });
            });
        }
    }

    /// The number of repos, which opens the list.
    pub(crate) fn repos_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let (p, lang) = (self.palette, self.clock.lang);
        let count = lang.repos(self.snapshot.spaces[self.space].own().len());
        if self.online.is_none() {
            return div().text_color(p.mid).child(count).into_any_element();
        }
        let new = self.new_repos(cx);
        div()
            .relative()
            .child(
                div()
                    .id("repos")
                    .role(Role::Button)
                    .aria_label(lang.choose_repos())
                    .aria_expanded(self.picker.is_some())
                    .flex()
                    .items_center()
                    .gap(px(control::GAP))
                    .h(px(control::MD))
                    .px(px(control::PAD))
                    .text_color(p.mid)
                    .pressable(p, On::Ground)
                    .child(count)
                    .when(new > 0, |d| d.child(self.pill(lang.new_repos(new))))
                    .child(Icon::Open.draw(icon::SM, p.mid))
                    .tooltip(ui::tip_keys(p, lang.choose_repos(), keys::REPOS))
                    .on_click(
                        cx.listener(|this, click, window, cx| {
                            this.toggle_picker(click, window, cx)
                        }),
                    )
                    .test_support(),
            )
            .children(self.picker_list(cx))
            .into_any_element()
    }

    fn pill(&self, text: impl Into<SharedString>) -> Div {
        ui::badge(self.palette, text, Some(Tone::Running))
    }

    fn picker_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let picker = self.picker.as_ref()?;
        let rows = uniform_list(
            "repos-list",
            picker.rows.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.filter_map(|n| this.pick_row(n, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&picker.list)
        .h(px(picker.rows.len().min(MOST_ROWS) as f32 * ROW_H));
        let note = match (&picker.all, &picker.trouble) {
            (None, Some(fault)) => Some(said(fault, lang)),
            (Some(_), _) if picker.rows.is_empty() => Some(lang.no_repos()),
            _ => None,
        };
        // Lines the size of the ones to come, so the list does not jump when they do.
        let awaited = picker.all.is_none() && picker.trouble.is_none();
        let ghosts = [0.42, 0.3, 0.5, 0.36, 0.46, 0.28].into_iter().enumerate().map(|(n, wide)| {
            div()
                .h(px(ROW_H))
                .flex()
                .items_center()
                .gap(px(9.))
                .pl(px(34.))
                .child(
                    ui::skeleton(p, ("ghost-box", n), px(icon::LG))
                        .map_element(|d| d.h(px(icon::LG))),
                )
                .child(ui::skeleton(p, ("ghost", n), relative(wide)))
        });
        let ghosts = div()
            .id("repos-awaited")
            .role(Role::Status)
            .aria_label(lang.loading())
            .children(ghosts)
            .test_support();
        let list = ui::overlay(p)
            .w(px(420.))
            .key_context(keys::CHOOSING)
            .on_mouse_down_out(cx.listener(|this, press: &MouseDownEvent, window, cx| {
                this.dismissed = Some((Menu::Repos, press.position));
                this.close_picker(window, cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(6.))
                    .pl(px(12.))
                    .rounded(px(radius::SM))
                    .bg(p.soft)
                    .child(Icon::Search.draw(icon::MD, p.mid))
                    .child(
                        div().flex_1().child(
                            Input::new(&picker.search)
                                .appearance(false)
                                .aria_label(lang.search_repos()),
                        ),
                    ),
            )
            .child(match note {
                Some(note) => div().p(px(12.)).text_color(p.mid).child(note).into_any_element(),
                None if awaited => ghosts.into_any_element(),
                None => rows.into_any_element(),
            });
        let list = ui::arrive(list, "repos-in", (0., -4.));
        let place = div().absolute().top(px(38.)).left_0().child(deferred(list).with_priority(2));
        Some(place.into_any_element())
    }

    fn pick_row(&self, n: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let picker = self.picker.as_ref()?;
        let base = div()
            .w_full()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(control::PAD))
            .when(picker.at == Some(n), |d| d.bg(p.soft));
        let press =
            cx.listener(move |this, _: &ClickEvent, window, cx| this.press_pick(n, window, cx));
        Some(match picker.rows.get(n)? {
            PickRow::Owner { name, chosen, all, open } => {
                let open = *open;
                base.id(("owner", n))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .aria_expanded(open)
                    .pressable(p, On::Card)
                    .child(if open { Icon::Open } else { Icon::Closed }.draw(icon::MD, p.mid))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(text::SM))
                            .text_color(p.mid)
                            .child(format!("{chosen}/{all}")),
                    )
                    .on_click(press)
                    .test_support()
                    .into_any_element()
            }
            PickRow::More { owner, left } => {
                let owner = owner.clone();
                let text = lang.more_repos(*left);
                base.id(("more", n))
                    .role(Role::Button)
                    .aria_label(format!("{owner}: {text}"))
                    .pl(px(61.))
                    .text_color(p.mid)
                    .pressable(p, On::Card)
                    .child(text)
                    .on_click(press)
                    .test_support()
                    .into_any_element()
            }
            PickRow::Repo(at) => {
                let at = *at;
                let repo = picker.all.as_ref()?.get(at)?;
                let on = self.is_picked(&repo.owner, &repo.name, cx);
                let check = if on { Icon::Checked } else { Icon::Unchecked };
                let lock = div()
                    .id(("lock", n))
                    .role(Role::Image)
                    .aria_label(lang.private())
                    .child(Icon::Lock.draw(icon::SM, p.mid));
                base.id(("repo", n))
                    .role(Role::CheckBox)
                    .aria_label(format!("{}/{}", repo.owner, repo.name))
                    .aria_selected(on)
                    .pl(px(34.))
                    .pressable(p, On::Card)
                    .child(check.draw(icon::LG, if on { p.ink } else { p.mid }))
                    .child(div().min_w_0().truncate().child(repo.name.clone()))
                    .when(repo.private, |d| d.child(lock))
                    .when(repo.created > picker.seen, |d| d.child(self.pill(lang.new_one())))
                    .child(div().flex_1())
                    .children(repo.pushed.map(|t| {
                        let age = self.clock.age(t);
                        div().flex_none().text_size(px(text::SM)).text_color(p.mid).child(age)
                    }))
                    .on_click(press)
                    .test_support()
                    .into_any_element()
            }
        })
    }
}
