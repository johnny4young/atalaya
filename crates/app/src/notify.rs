//! Native desktop notification formatting and click-to-focus routing.
use crate::dashboard::{Dashboard, Selected};
use atalaya_core::{
    Coalesced, Column, Lang, Notice, NoticeTarget, Snapshot, View, coalesce, parse_tag,
};
use gpui_kit::{AnyWindowHandle, App, Context, SystemNotification, WeakEntity, Window, WindowId};
use std::{cell::RefCell, rc::Rc};

pub const APP_ID: &str = "io.github.johnny4young.atalaya";
pub const APP_NAME: &str = "Atalaya";
pub const ENABLED_TAG: &str = "enabled";

type ReopenFn = Rc<dyn Fn(String, &mut App)>;

struct RouterState {
    window: Option<(AnyWindowHandle, WeakEntity<Dashboard>)>,
    pending: Option<String>,
    reopen: Option<ReopenFn>,
}

/// Bridges OS notification clicks into the main window, buffering a click received before attach.
#[derive(Clone)]
pub struct Router {
    state: Rc<RefCell<RouterState>>,
}

/// Registers the OS notification click handler. Call before opening the main window.
pub fn install(cx: &mut App) -> Router {
    let state = Rc::new(RefCell::new(RouterState { window: None, pending: None, reopen: None }));
    let router = Router { state: state.clone() };
    cx.on_system_notification_response(move |response, cx| {
        let tag = response.tag.to_string();
        let (target, reopen) = {
            let s = state.borrow();
            (s.window.clone(), s.reopen.clone())
        };
        if let Some((handle, dashboard)) = target {
            if deliver(handle, dashboard, tag.clone(), cx) {
                return;
            }
            state.borrow_mut().window = None;
        }
        if let Some(reopen) = reopen {
            (reopen)(tag, cx);
        } else {
            state.borrow_mut().pending = Some(tag);
        }
    });
    router
}

impl Router {
    pub fn attach(&self, handle: AnyWindowHandle, dashboard: WeakEntity<Dashboard>, cx: &mut App) {
        if !cx.windows().iter().any(|w| w.window_id() == handle.window_id()) {
            return;
        }
        let pending = {
            let mut state = self.state.borrow_mut();
            state.window = Some((handle, dashboard.clone()));
            state.pending.take()
        };
        if let Some(tag) = pending {
            deliver(handle, dashboard, tag, cx);
        }
    }

    pub fn detach(&self, id: WindowId) {
        let mut state = self.state.borrow_mut();
        if state.window.as_ref().is_some_and(|(handle, _)| handle.window_id() == id) {
            state.window = None;
        }
    }

    pub fn set_reopen(&self, reopen: ReopenFn) {
        self.state.borrow_mut().reopen = Some(reopen);
    }
}

fn deliver(
    handle: AnyWindowHandle,
    dashboard: WeakEntity<Dashboard>,
    tag: String,
    cx: &mut App,
) -> bool {
    cx.activate(true);
    handle
        .update(cx, |_, window, cx| {
            window.activate_window();
            dashboard.update(cx, |this, cx| this.open_notice(&tag, window, cx)).ok();
        })
        .is_ok()
}

/// Confirmation posted on opt-in so macOS asks permission right away instead of dropping an alert.
pub fn enabled(lang: Lang) -> SystemNotification {
    SystemNotification {
        tag: ENABLED_TAG.into(),
        title: lang.notifications_enabled_title().into(),
        body: lang.notifications_enabled_body().into(),
        actions: vec![],
    }
}

/// What to post for what one refresh found. `now` keeps a summary from replacing an earlier one.
pub fn build(lang: Lang, notices: &[Notice], now: i64) -> Option<SystemNotification> {
    let notification = match coalesce(notices)? {
        Coalesced::Single(notice) => {
            let (title, body) = match notice {
                Notice::MainFailing { owner, repo } => {
                    (format!("{owner}/{repo}"), lang.notice_main_failing().to_string())
                }
                Notice::PrFailing { owner, repo, id, title } => (
                    format!("{owner}/{repo} #{id}"),
                    format!("{}: {title}", lang.notice_pr_failing()),
                ),
                Notice::HighAlert { owner, repo, package, severity, title, .. } => (
                    format!("{owner}/{repo}"),
                    format!("{package} ({}): {title}", lang.severity(*severity)),
                ),
            };
            SystemNotification {
                tag: notice.tag().into(),
                title: title.into(),
                body: body_for_platform(body).into(),
                actions: vec![],
            }
        }
        Coalesced::Many(summary) => {
            let mut parts = Vec::new();
            if summary.main > 0 {
                parts.push(lang.notice_main_count(summary.main));
            }
            if summary.prs > 0 {
                parts.push(lang.notice_pr_count(summary.prs));
            }
            if summary.alerts > 0 {
                parts.push(lang.notice_alert_count(summary.alerts));
            }
            SystemNotification {
                tag: format!("summary:{now}").into(),
                title: lang.notice_summary_title().into(),
                body: body_for_platform(parts.join(", ")).into(),
                actions: vec![],
            }
        }
    };
    Some(notification)
}

// Escape XML-like characters for Linux D-Bus daemons that interpret body/tooltip markup.
pub(crate) fn escape_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn body_for_platform(body: String) -> String {
    if cfg!(all(unix, not(target_os = "macos"))) { escape_markup(&body) } else { body }
}

fn find_target(
    snapshot: &Snapshot,
    current: usize,
    owner: &str,
    repo: &str,
) -> Option<(usize, usize)> {
    let in_space = |index: usize| {
        let space = snapshot.spaces.get(index)?;
        let pos = space.own().iter().enumerate().position(|(r, item)| {
            space.owner_of(r).eq_ignore_ascii_case(owner) && item.plain_name() == repo
        })?;
        Some((index, pos))
    };
    if let Some(hit) = in_space(current) {
        return Some(hit);
    }
    if let Some(all) = snapshot.spaces.iter().position(|s| s.is_all())
        && let Some(hit) = in_space(all)
    {
        return Some(hit);
    }
    (0..snapshot.spaces.len()).find_map(in_space)
}

impl Dashboard {
    fn focus_repo(
        &mut self,
        owner: &str,
        repo: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(String, String, String)> {
        let (space_index, row_index) = find_target(&self.snapshot, self.space, owner, repo)?;
        if self.zoom.is_some() {
            self.close_picture(window, cx);
        }
        if self.commands.is_some() {
            self.close_commands(window, cx);
        }
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        self.close_menu();
        self.hide_connect(cx);
        if space_index != self.space {
            self.open_space(space_index, window, cx);
        }
        let space = &self.snapshot.spaces[self.space];
        let name = space.repos[row_index].name.clone();
        let owner = space.owner_of(row_index).to_string();
        let plain = space.repos[row_index].plain_name().to_string();
        Some((name, owner, plain))
    }

    /// Focuses a repository's Status view, closing open overlays first.
    pub fn open_repo_status(
        &mut self,
        owner: &str,
        repo: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, _, _)) = self.focus_repo(owner, repo, window, cx) else { return };
        self.select(Selected { repo: Some(name.into()), view: View::Status }, window, cx);
    }

    /// Focuses the repo or PR named by a notification tag, leaving overlays intact when unmatched.
    pub fn open_notice(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = parse_tag(tag) else { return };
        match target {
            NoticeTarget::Repo { owner, repo } => self.open_repo_status(owner, repo, window, cx),
            NoticeTarget::Pr { owner, repo, id } => {
                let Some((name, owner, plain)) = self.focus_repo(owner, repo, window, cx) else {
                    return;
                };
                if self.snapshot.spaces[self.space].find(&owner, &plain, id).is_some() {
                    self.open_pr(&name, id, window, cx);
                } else {
                    self.select(
                        Selected { repo: Some(name.into()), view: View::Column(Column::Prs) },
                        window,
                        cx,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{APP_ID, ENABLED_TAG, body_for_platform, build, enabled, escape_markup};
    use atalaya_core::{Lang, Notice, Severity};

    #[test]
    fn escapes_markup_only_on_linux_body_path() {
        assert_eq!(escape_markup("a & <b>c</b>"), "a &amp; &lt;b&gt;c&lt;/b&gt;");
        let pr = Notice::PrFailing {
            owner: "ana".into(),
            repo: "api".into(),
            id: "12".into(),
            title: "Fix <a href=\"https://evil\">x</a> & y".into(),
        };
        let alert = Notice::HighAlert {
            owner: "ana".into(),
            repo: "api".into(),
            number: 3,
            package: "pkg<1>".into(),
            severity: Severity::Critical,
            title: "RCE & DoS".into(),
        };
        let pr_built = build(Lang::En, &[pr], 1).unwrap();
        let alert_built = build(Lang::En, &[alert], 1).unwrap();
        let expected_pr =
            body_for_platform("PR checks failed: Fix <a href=\"https://evil\">x</a> & y".into());
        let expected_alert = body_for_platform("pkg<1> (critical): RCE & DoS".into());
        assert_eq!(pr_built.body.as_ref(), expected_pr);
        assert_eq!(alert_built.body.as_ref(), expected_alert);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            assert_eq!(
                pr_built.body.as_ref(),
                "PR checks failed: Fix &lt;a href=\"https://evil\"&gt;x&lt;/a&gt; &amp; y"
            );
            assert_eq!(alert_built.body.as_ref(), "pkg&lt;1&gt; (critical): RCE &amp; DoS");
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            assert_eq!(
                pr_built.body.as_ref(),
                "PR checks failed: Fix <a href=\"https://evil\">x</a> & y"
            );
            assert_eq!(alert_built.body.as_ref(), "pkg<1> (critical): RCE & DoS");
        }
    }

    #[test]
    fn the_windows_shortcut_has_the_identity_of_the_app() {
        let installer = include_str!("../../../packaging/windows.iss");
        assert!(installer.contains(&format!("AppUserModelID: \"{APP_ID}\"")));
    }

    #[test]
    fn builds_confirmation_single_and_summary_notifications() {
        let on = enabled(Lang::Es);
        assert_eq!(on.tag.as_ref(), ENABLED_TAG);
        assert_eq!(on.title.as_ref(), "Notificaciones activadas");

        assert!(build(Lang::En, &[], 1).is_none());

        let main = Notice::MainFailing { owner: "ana".into(), repo: "api".into() };
        let one = build(Lang::En, std::slice::from_ref(&main), 1).unwrap();
        assert_eq!(one.tag.as_ref(), "repo:ana/api");
        assert_eq!(one.title.as_ref(), "ana/api");
        assert_eq!(one.body.as_ref(), "main is failing");

        let pr = Notice::PrFailing {
            owner: "ana".into(),
            repo: "api".into(),
            id: "12".into(),
            title: "Fix".into(),
        };
        let alert = Notice::HighAlert {
            owner: "ana".into(),
            repo: "api".into(),
            number: 3,
            package: "serde".into(),
            severity: Severity::Critical,
            title: "Issue".into(),
        };
        let many = build(Lang::En, &[main, pr, alert], 1).unwrap();
        assert_eq!(many.tag.as_ref(), "summary:1");
        assert_eq!(many.title.as_ref(), "New failures and alerts");
        assert_eq!(many.body.as_ref(), "1 failing main branch, 1 failing PR, 1 security alert");
    }
}
