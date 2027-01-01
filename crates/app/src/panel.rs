use crate::{
    dashboard::{Dashboard, Selected},
    frame::{Row, slot},
    icons::Icon,
    keys,
    theme::{control, ease, icon, motion, text},
    ui::{self, On, Pressable},
};
use atalaya_core::{Column, Item, Kind, Lang, Line, View};
use gpui_kit::{base::TestSupportExt as _, component::ActiveTheme as _, prelude::*, *};
use std::ops::Range;

const LINE_H: f32 = control::ROW;

/// Panel tabs in the order shown below the board and in the command palette.
pub(crate) fn tabs(lang: Lang) -> Vec<(View, &'static str)> {
    let mut all = Vec::with_capacity(Column::COUNT + 3);
    all.push((View::Status, lang.status()));
    all.extend(Column::ALL.map(|c| (View::Column(c), lang.column(c))));
    all.push((View::Shared, lang.shared()));
    all.push((View::History, lang.history()));
    all
}

impl Dashboard {
    fn tab_count(&self, row: &Row, view: View) -> Option<SharedString> {
        match view {
            View::Column(column) => Some(row.cells[slot(column)].text.value.clone()),
            View::Shared => Some(self.shared.to_string().into()),
            _ => None,
        }
    }

    pub(crate) fn panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = ui::surface(self.palette).flex_1().min_h_0().overflow_hidden();
        card.child(self.reader(cx).unwrap_or_else(|| self.list(cx).into_any_element()))
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let lang = self.clock.lang;
        let home = self.selected == Selected::home();
        let title = self.selected.repo.clone().unwrap_or_else(|| lang.all().into());
        let tabs = tabs(lang);
        let chosen = tabs.iter().position(|(view, _)| *view == self.selected.view);
        let list = uniform_list(
            "lines",
            self.lines.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|i| this.line(i, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list)
        .size_full()
        .px(px(10.))
        .py(px(6.));
        let row = self.frame.row_of(self.selected.repo.as_deref()).unwrap_or(0);
        let row = &self.frame.rows[row];
        // The id changes with what is shown, so each new list comes in once.
        let shown = format!("{}/{title}/{:?}", self.space, self.selected.view);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(52.))
                    .pl(px(20.))
                    .pr(px(12.))
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .mr(px(10.))
                            .text_size(px(text::LG))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(self.tabs.row(p, On::Card, chosen, self.frames).gap(px(2.)).children(
                        tabs.into_iter().enumerate().map(|(i, (view, name))| {
                            let on = view == self.selected.view;
                            ui::segment(p, ("tab", i), name, on, On::Card, self.tabs.holds(i))
                                .role(Role::Tab)
                                .child(name)
                                .when_some(self.tab_count(row, view), |d, n| {
                                    d.child(
                                        div()
                                            .text_color(p.mid)
                                            .font_weight(FontWeight::NORMAL)
                                            .child(n),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let repo = this.selected.repo.clone();
                                    this.select(Selected { repo, view }, window, cx)
                                }))
                                .test_support()
                        }),
                    ))
                    .child(div().flex_1())
                    .child(
                        ui::icon_button(
                            p,
                            "copy-list",
                            lang.copy_list(),
                            Icon::Copy,
                            On::Card,
                            true,
                            Some(keys::COPY_LIST),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.copy_list(cx)))
                        .test_support(),
                    )
                    .child(self.expand_button(cx))
                    .when(!home, |d| {
                        d.child(
                            ui::icon_button(
                                p,
                                "close",
                                lang.close(),
                                Icon::Cross,
                                On::Card,
                                true,
                                Some("escape"),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select(Selected::home(), window, cx)
                            }))
                            .test_support(),
                        )
                    }),
            )
            .child(div().relative().flex_1().min_h_0().child(list).with_animation(
                SharedString::from(shown),
                ease(motion::BASE),
                |d, t| d.top(px(8. * (1. - t))).opacity(t),
            ))
    }

    fn line(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let base = div().w_full().h(px(LINE_H)).flex().items_center().gap(px(10.)).px(px(10.));
        let count = |n: &Option<usize>| n.map(|n| div().text_color(p.mid).child(n.to_string()));
        match &self.lines[index] {
            Line::Section { key, title, count: n, detail, open } => {
                let key = key.clone();
                base.id(SharedString::from(key.clone()))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .aria_expanded(*open)
                    .pressable(p, On::Card)
                    .child(if *open { Icon::Open } else { Icon::Closed }.draw(icon::MD, p.mid))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                    .children(count(n))
                    .child(div().flex_1())
                    .child(div().text_size(px(text::SM)).text_color(p.mid).child(detail.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.flipped.remove(&key) {
                            this.flipped.insert(key.clone());
                        }
                        this.relist();
                        cx.notify()
                    }))
                    .test_support()
                    .into_any_element()
            }
            Line::Group { title, count: n } => base
                .items_end()
                .pb(px(4.))
                .text_size(px(text::MD))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .children(count(n))
                .into_any_element(),
            Line::Item { repo, item, rank, note, files } => {
                let at = (*repo, *item);
                let repo = &self.snapshot.spaces[self.space].repos[at.0];
                let item = &repo.items[at.1];
                let mono = (!files.is_empty()).then(|| cx.theme().mono_font_family.clone());
                let row = self.item(base, &repo.name, item, *rank, note, files, mono);
                let mut label = format!("{} {}", item.reference(), item.title);
                if let Some(stack) = item.stack {
                    label = format!("{label}, {}", self.clock.lang.stack_position(stack));
                }
                if !files.is_empty() {
                    label = format!("{label}, {}, {note}", files.join(", "));
                }
                let tip = (!files.is_empty()).then(|| ui::tip_files(p, self.clock.lang, files));
                let el = self.opens(row, index, label, at, cx);
                el.when_some(tip, |d, tip| d.tooltip(tip)).test_support().into_any_element()
            }
            Line::Link { repo, item, text } => {
                let row = base.pl(px(38.)).child(Icon::Ok.draw(icon::LG, p.ok)).child(text.clone());
                self.opens(row, index, text.clone(), (*repo, *item), cx)
                    .test_support()
                    .into_any_element()
            }
            Line::Fact { title, text } => base
                .when(!title.is_empty(), |d| d.child(self.repo_name(title)))
                .child(text.clone())
                .into_any_element(),
            Line::Alert { title, package, urgent, detail } => base
                .child(Icon::Attention.draw(icon::LG, if *urgent { p.bad } else { p.attention }))
                .when(!title.is_empty(), |d| d.child(self.repo_name(title)))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(package.clone()))
                .child(div().flex_1().min_w_0().truncate().text_color(p.mid).child(detail.clone()))
                .into_any_element(),
            Line::Note(text) => base
                .id(("note", index))
                .aria_label(text.clone())
                .text_color(p.mid)
                .child(text.clone())
                .test_support()
                .into_any_element(),
        }
    }

    fn opens(
        &self,
        row: Div,
        index: usize,
        label: String,
        at: (usize, usize),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        row.id(("line", index))
            .role(Role::Button)
            .aria_label(label)
            .pressable(p, On::Card)
            .on_click(cx.listener(move |this, _, window, cx| this.open_item(at, window, cx)))
    }

    fn repo_name(&self, name: &str) -> Div {
        let of = |text: &str| SharedString::from(text.to_string());
        let base =
            div().flex_none().w(px(100.)).text_size(px(text::SM)).text_color(self.palette.mid);
        // Of two with the same name, the owner gives way: cut at the end, both would read alike.
        match name.split_once('/') {
            None => base.truncate().child(of(name)),
            Some((owner, repo)) => base
                .flex()
                .child(div().min_w(px(28.)).truncate().child(of(owner)))
                .child(div().flex_none().max_w(px(72.)).truncate().child(of(&format!("/{repo}")))),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        base: Div,
        repo: &str,
        item: &Item,
        rank: Option<usize>,
        note: &str,
        files: &[String],
        mono: Option<SharedString>,
    ) -> Div {
        let p = self.palette;
        let (mark, tone) = Icon::of(item);
        // Suggested merge orders already say the repo in their heading.
        let whose = self.selected.repo.is_none() && rank.is_none();
        let title = match (item.kind, rank) {
            (Kind::Release, _) if item.title != item.id => format!("{}  {}", item.id, item.title),
            (_, Some(_)) => format!("#{} {}", item.id, item.title),
            _ => item.title.clone(),
        };
        let tally = |sign: Icon, n: usize| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .text_size(px(text::SM))
                .text_color(p.mid)
                .child(sign.draw(icon::SM, p.mid))
                .child(n.to_string())
        };
        let bug = item.is_bug() && self.selected.view != View::Column(Column::Bugs);
        base.children(rank.map(|n| {
            div()
                .flex_none()
                .w(px(16.))
                .text_size(px(text::SM))
                .text_color(p.mid)
                .child(n.to_string())
        }))
        .child(mark.draw(icon::LG, p.tone(tone)))
        .when(whose, |d| d.child(self.repo_name(repo)))
        .child(div().flex_1().min_w_0().truncate().text_size(px(text::MD)).child(title))
        .when(item.images > 0, |d| d.child(tally(Icon::Image, item.images)))
        .when(item.unchecked > 0, |d| d.child(tally(Icon::Unchecked, item.unchecked)))
        .when_some(item.stack, |d, stack| {
            let says = self.clock.lang.stack_position(stack);
            d.child(
                ui::badge(p, format!("{}/{}", stack.position, stack.size), None)
                    .id(format!("stack {repo} {}", item.id))
                    .role(Role::Image)
                    .aria_label(says.clone())
                    .tooltip(ui::tip(p, says))
                    .test_support(),
            )
        })
        .when(bug, |d| d.child(ui::badge(p, "bug", None)))
        .when_some(mono.filter(|_| !files.is_empty()), |d, mono| {
            d.child(ui::file_chip(p, mono, files[0].clone(), files.len().saturating_sub(1)))
        })
        .child(
            div()
                .flex_none()
                .min_w(px(52.))
                .max_w(px(180.))
                .flex()
                .justify_end()
                .text_size(px(text::SM))
                .text_color(p.mid)
                .child(div().truncate().child(note.to_string())),
        )
    }
}
