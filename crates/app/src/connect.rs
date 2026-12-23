//! Guides whoever has no `gh`, an old one, or no session in it, until the board can be read.
use crate::{
    dashboard::Dashboard,
    icons::Icon,
    online::{Access, Online},
};
use atalaya_github::{Fault, NEEDED, install};
use futures::StreamExt;
use gpui_kit::{base::TestSupportExt as _, component::ActiveTheme as _, prelude::*, *};

const LOGIN_PAGE: &str = "https://github.com/login/device";

#[derive(Default)]
pub(crate) struct Connect {
    /// Asked for over a board that already has something.
    open: bool,
    login: Option<Task<()>>,
    code: Option<String>,
    trouble: Option<String>,
    /// The session GitHub turned down is of an old `gh`, which cannot renew it.
    pub old: Option<Fault>,
}

impl Connect {
    pub(crate) fn is_busy(&self) -> bool {
        self.login.is_some()
    }

    /// The code was used, or is of no use any more.
    pub(crate) fn asked(&mut self) {
        (self.login, self.code) = (None, None);
    }
}

impl Dashboard {
    pub(crate) fn show_connect(&mut self, cx: &mut Context<Self>) {
        if let Some(online) = &mut self.online {
            online.connect.open = true;
        }
        cx.notify();
    }

    pub(crate) fn hide_connect(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(online) = &mut self.online else { return false };
        cx.notify();
        std::mem::take(&mut online.connect.open)
    }

    fn log_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Online { door, connect, .. }) = &mut self.online else { return };
        let door = door.clone();
        let (send, mut codes) = futures::channel::mpsc::unbounded::<String>();
        let done = cx.background_spawn(async move {
            door.log_in(&|code| {
                send.unbounded_send(code).ok();
            })
        });
        (connect.code, connect.trouble) = (None, None);
        connect.login = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(code) = codes.next().await {
                this.update(cx, |this, cx| {
                    if let Some(online) = &mut this.online {
                        online.connect.code = Some(code);
                    }
                    cx.notify();
                })
                .ok();
            }
            let done = done.await;
            this.update_in(cx, |this, window, cx| {
                // Knocking now would find the session that was there, and hide why this failed.
                if let (Err(fault), Some(online)) = (&done, &mut this.online) {
                    online.connect.asked();
                    if let Fault::Outdated(_) = fault {
                        online.connect.old = Some(fault.clone());
                        online.access = Access::Closed(fault.clone());
                    } else {
                        online.connect.trouble = Some(fault.to_string());
                    }
                    this.note(fault);
                    this.schedule(window, cx);
                    return cx.notify();
                }
                this.knock(window, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn connect_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, lang) = (self.palette, self.clock.lang);
        let online = self.online.as_ref()?;
        let Access::Closed(fault) = &online.access else { return None };
        let connect = &online.connect;
        let blank = self.snapshot.spaces.iter().all(|s| s.repos.is_empty());
        if !connect.open && !blank {
            return None;
        }
        let title = |text: &'static str| {
            div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(text)
        };
        let mono = |text: String, size: f32| {
            div()
                .flex()
                .justify_center()
                .py(px(14.))
                .px(px(16.))
                .rounded(px(10.))
                .bg(p.soft)
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(size))
                .child(text)
        };
        let card = div().flex().flex_col().gap(px(16.)).w(px(420.)).p(px(26.));
        let card = match (fault, &connect.code) {
            (Fault::NoGh | Fault::Outdated(_), _) => {
                let old = match fault {
                    Fault::Outdated(at) => Some(lang.gh_too_old(&at.display().to_string(), NEEDED)),
                    _ => None,
                };
                let way = install();
                let said = match way.command {
                    Some(_) => lang.paste_in_terminal(),
                    None => lang.install_from_page(),
                };
                let act = match way.command {
                    Some(command) => self.act("copy-command", lang.copy_command()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let said = this.clock.lang.command_copied();
                            this.copy(command.into(), said, cx)
                        }),
                    ),
                    None => self
                        .act("open-page", lang.open_page())
                        .on_click(move |_, _, cx| cx.open_url(way.url)),
                };
                card.child(title(if old.is_some() { lang.update_gh() } else { lang.install_gh() }))
                    .children(old.map(|old| {
                        let said = div().id("old-gh").role(Role::Status).aria_label(old.clone());
                        said.child(old).test_support()
                    }))
                    .children(way.command.map(|command| mono(command.into(), 15.)))
                    .child(div().text_color(p.mid).child(said))
                    .child(act.test_support())
            }
            (_, Some(code)) if connect.login.is_some() => {
                let copied = code.clone();
                let act = self.act("copy-code", lang.copy_code()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let said = this.clock.lang.code_copied();
                        this.copy(copied.clone(), said, cx);
                        cx.open_url(LOGIN_PAGE);
                    },
                ));
                card.child(title(lang.type_code()))
                    .child(mono(code.clone(), 30.))
                    .child(act.test_support())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .text_color(p.mid)
                            .child(Icon::Running.draw(17., p.run))
                            .child(lang.waiting()),
                    )
            }
            _ => {
                let asking = connect.login.is_some();
                let text = if asking { lang.asking_code() } else { lang.log_in() };
                let act =
                    self.act("log-in", text).when(asking, |d| d.opacity(0.6)).when(!asking, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.log_in(window, cx)))
                    });
                let trouble = connect.trouble.clone().or_else(|| match fault {
                    Fault::Other(why) => Some(why.clone()),
                    _ => None,
                });
                card.child(title(lang.connect()))
                    .child(act.test_support())
                    .children(trouble.map(|why| div().text_color(p.bad).child(why)))
            }
        };
        let close = cx.listener(|this, _, _, cx| {
            this.hide_connect(cx);
        });
        Some(self.sheet(card).when(!blank, |d| d.on_click(close)).into_any_element())
    }

    /// The main action of a card.
    fn act(&self, id: &'static str, text: &'static str) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(text)
            .flex()
            .items_center()
            .justify_center()
            .h(px(42.))
            .rounded(px(10.))
            .cursor_pointer()
            .bg(p.ink)
            .text_color(p.card)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|d| d.opacity(0.88))
            .child(text)
    }

    /// A card in the middle of the window, over everything else.
    fn sheet(&self, card: Div) -> Stateful<Div> {
        let p = self.palette;
        let card = card
            .id("card")
            .rounded(px(16.))
            .bg(p.card)
            .border_1()
            .border_color(p.line)
            .shadow_lg()
            // A click inside is not a click on what closes it.
            .on_click(|_, _, cx| cx.stop_propagation());
        div()
            .id("sheet")
            .absolute()
            .top(px(crate::dashboard::HEADER))
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.bg.opacity(0.75))
            .child(card)
    }
}
