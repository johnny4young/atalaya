use crate::{
    dashboard::{Dashboard, Selected, ease},
    frame::{Row, slot},
    icons::Icon,
};
use atalaya_core::{Column, Item, Kind, Line, View};
use gpui_kit::{base::TestSupportExt as _, prelude::*, *};
use std::ops::Range;

const LINE_H: f32 = 34.;

impl Dashboard {
    fn tab_count(&self, row: &Row, view: View) -> Option<SharedString> {
        match view {
            View::Column(column) => Some(row.cells[slot(column)].text.value.clone()),
            View::Shared => Some(self.shared.to_string().into()),
            _ => None,
        }
    }

    pub(crate) fn panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card =
            div().flex_1().min_h_0().bg(self.palette.card).rounded(px(16.)).overflow_hidden();
        card.child(self.reader(cx).unwrap_or_else(|| self.list(cx).into_any_element()))
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let lang = self.clock.lang;
        let home = self.selected == Selected::home();
        let title = self.selected.repo.clone().unwrap_or_else(|| lang.all().into());
        let mut tabs = vec![(View::Status, lang.status())];
        tabs.extend(Column::ALL.map(|c| (View::Column(c), lang.column(c))));
        tabs.push((View::Shared, lang.shared()));
        tabs.push((View::History, lang.history()));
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
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().flex().gap(px(2.)).children(tabs.into_iter().enumerate().map(
                        |(i, (view, name))| {
                            let on = view == self.selected.view;
                            div()
                                .id(("tab", i))
                                .role(Role::Tab)
                                .aria_label(name)
                                .aria_selected(on)
                                .flex()
                                .items_center()
                                .h(px(32.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .map(|d| match on {
                                    true => d.bg(p.soft).font_weight(FontWeight::SEMIBOLD),
                                    false => d.text_color(p.mid).hover(|d| d.bg(p.soft)),
                                })
                                .gap(px(5.))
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
                        },
                    )))
                    .child(div().flex_1())
                    .child(
                        self.button("copy-list", lang.copy_list(), Icon::Copy)
                            .on_click(cx.listener(|this, _, _, cx| this.copy_list(cx)))
                            .test_support(),
                    )
                    .child(self.expand_button(cx))
                    .when(!home, |d| {
                        d.child(
                            self.button("close", lang.close(), Icon::Cross)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.select(Selected::home(), window, cx)
                                }))
                                .test_support(),
                        )
                    }),
            )
            .child(div().relative().flex_1().min_h_0().child(list).with_animation(
                SharedString::from(shown),
                ease(180),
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
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|d| d.bg(p.soft))
                    .child(if *open { Icon::Open } else { Icon::Closed }.draw(16., p.mid))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                    .children(count(n))
                    .child(div().flex_1())
                    .child(div().text_size(px(13.)).text_color(p.mid).child(detail.clone()))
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
                .text_size(px(14.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .children(count(n))
                .into_any_element(),
            Line::Item { repo, item, rank, note } => {
                let at = (*repo, *item);
                let repo = &self.snapshot.spaces[self.space].repos[at.0];
                let item = &repo.items[at.1];
                let row = self.item(base, &repo.name, item, *rank, note);
                self.opens(row, index, format!("{} {}", item.reference(), item.title), at, cx)
            }
            Line::Link { repo, item, text } => {
                let row = base.pl(px(38.)).child(Icon::Ok.draw(17., p.ok)).child(text.clone());
                self.opens(row, index, text.clone(), (*repo, *item), cx)
            }
            Line::Fact { title, text } => base
                .when(!title.is_empty(), |d| d.child(self.repo_name(title)))
                .child(text.clone())
                .into_any_element(),
            Line::Alert { title, package, urgent, detail } => base
                .child(Icon::Attention.draw(18., if *urgent { p.bad } else { p.attention }))
                .when(!title.is_empty(), |d| d.child(self.repo_name(title)))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(package.clone()))
                .child(div().flex_1().min_w_0().truncate().text_color(p.mid).child(detail.clone()))
                .into_any_element(),
            Line::Note(text) => base.text_color(p.mid).child(text.clone()).into_any_element(),
        }
    }

    fn opens(
        &self,
        row: Div,
        index: usize,
        label: String,
        at: (usize, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        row.id(("line", index))
            .role(Role::Button)
            .aria_label(label)
            .rounded(px(9.))
            .cursor_pointer()
            .hover(|d| d.bg(p.soft))
            .on_click(cx.listener(move |this, _, window, cx| this.open_item(at, window, cx)))
            .test_support()
            .into_any_element()
    }

    fn repo_name(&self, name: &str) -> Div {
        let name = SharedString::from(name.to_string());
        div()
            .flex_none()
            .w(px(100.))
            .truncate()
            .text_size(px(13.))
            .text_color(self.palette.mid)
            .child(name)
    }

    fn item(&self, base: Div, repo: &str, item: &Item, rank: Option<usize>, note: &str) -> Div {
        let p = self.palette;
        let (icon, tone) = Icon::of(item);
        // Suggested merge orders already say the repo in their heading.
        let whose = self.selected.repo.is_none() && rank.is_none();
        let title = match (item.kind, rank) {
            (Kind::Release, _) if item.title != item.id => format!("{}  {}", item.id, item.title),
            (_, Some(_)) => format!("#{} {}", item.id, item.title),
            _ => item.title.clone(),
        };
        let tally = |icon: Icon, n: usize| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .text_size(px(13.))
                .text_color(p.mid)
                .child(icon.draw(15., p.mid))
                .child(n.to_string())
        };
        let bug = item.is_bug() && self.selected.view != View::Column(Column::Bugs);
        base.children(rank.map(|n| {
            div().flex_none().w(px(16.)).text_size(px(13.)).text_color(p.mid).child(n.to_string())
        }))
        .child(icon.draw(18., p.tone(tone)))
        .when(whose, |d| d.child(self.repo_name(repo)))
        .child(div().flex_1().min_w_0().truncate().text_size(px(14.5)).child(title))
        .when(item.images > 0, |d| d.child(tally(Icon::Image, item.images)))
        .when(item.unchecked > 0, |d| d.child(tally(Icon::Unchecked, item.unchecked)))
        .when(bug, |d| {
            d.child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .rounded(px(9.))
                    .bg(p.soft)
                    .text_size(px(12.))
                    .text_color(p.mid)
                    .child("bug"),
            )
        })
        .child(
            div()
                .flex_none()
                .min_w(px(52.))
                .flex()
                .justify_end()
                .text_size(px(13.))
                .text_color(p.mid)
                .child(note.to_string()),
        )
    }
}
