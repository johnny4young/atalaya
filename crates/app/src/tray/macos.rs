//! macOS menu bar status item via AppKit `NSStatusBar` / `NSStatusItem` / `NSMenu`.
use super::{TrayBackend, TrayCommand, TrayFreshness, TrayView, icon};
use anyhow::{Context as _, Result};
use atalaya_core::Level;
use futures::channel::mpsc::UnboundedSender;
use objc2::{
    AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage, NSMenu,
    NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSData, NSDictionary, NSMutableAttributedString,
    NSObject, NSObjectProtocol, NSSize, NSString,
};
use std::cell::RefCell;

struct TargetState {
    tx: UnboundedSender<TrayCommand>,
    repos: Vec<(String, String)>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<TargetState>]
    struct TrayMenuTarget;

    unsafe impl NSObjectProtocol for TrayMenuTarget {}

    impl TrayMenuTarget {
        #[unsafe(method(openApp:))]
        fn open_app(&self, _sender: Option<&AnyObject>) {
            self.ivars().borrow().tx.unbounded_send(TrayCommand::OpenApp).ok();
        }

        #[unsafe(method(openRepo:))]
        fn open_repo(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else { return };
            let tag = item.tag();
            if tag < 0 {
                return;
            }
            let state = self.ivars().borrow();
            if let Some((owner, repo)) = state.repos.get(tag as usize) {
                state
                    .tx
                    .unbounded_send(TrayCommand::OpenRepo {
                        owner: owner.clone(),
                        repo: repo.clone(),
                    })
                    .ok();
            }
        }

        #[unsafe(method(refreshNow:))]
        fn refresh_now(&self, _sender: Option<&AnyObject>) {
            self.ivars().borrow().tx.unbounded_send(TrayCommand::Refresh).ok();
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: Option<&AnyObject>) {
            self.ivars().borrow().tx.unbounded_send(TrayCommand::Quit).ok();
        }
    }
);

impl TrayMenuTarget {
    fn new(mtm: MainThreadMarker, tx: UnboundedSender<TrayCommand>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(TargetState { tx, repos: Vec::new() }));
        // SAFETY: `NSObject`'s designated initializer `init`.
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) struct MacosTray {
    mtm: MainThreadMarker,
    item: Option<Retained<NSStatusItem>>,
    // Retained explicitly because `NSMenuItem::setTarget` holds an unretained reference.
    target: Retained<TrayMenuTarget>,
}

impl MacosTray {
    pub(super) fn start(view: TrayView, tx: UnboundedSender<TrayCommand>) -> Result<Self> {
        let mtm = MainThreadMarker::new().context("macOS status bar requires the main thread")?;
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSVariableStatusItemLength);
        let target = TrayMenuTarget::new(mtm, tx);
        if let Some(button) = item.button(mtm) {
            let data = NSData::with_bytes(icon::macos_template_png());
            if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                image.setTemplate(true);
                image.setSize(NSSize::new(18.0, 18.0));
                button.setImage(Some(&image));
            }
        }
        let mut tray = Self { mtm, item: Some(item), target };
        tray.update(&view);
        Ok(tray)
    }

    fn attributed_title(&self, view: &TrayView) -> Retained<NSAttributedString> {
        let out = NSMutableAttributedString::new();
        let dot_color = match view.freshness {
            TrayFreshness::Unknown => Some(NSColor::secondaryLabelColor()),
            TrayFreshness::Stale { .. } => Some(match view.summary.level {
                Level::Bad => NSColor::systemRedColor(),
                Level::Attention => NSColor::systemOrangeColor(),
                Level::Good => NSColor::secondaryLabelColor(),
            }),
            TrayFreshness::Fresh => match view.summary.level {
                Level::Bad => Some(NSColor::systemRedColor()),
                Level::Attention => Some(NSColor::systemOrangeColor()),
                Level::Good => None,
            },
        };
        let font = NSFont::monospacedDigitSystemFontOfSize_weight(12.0, 0.0);
        let Some(color) = dot_color else {
            return out.into_super();
        };
        append_styled(&out, " ●", &color, &font);
        if let Some(badge) = view.badge_text() {
            append_styled(&out, &format!(" {badge}"), &NSColor::labelColor(), &font);
        }
        if matches!(view.freshness, TrayFreshness::Stale { .. })
            && view.summary.level != Level::Good
        {
            append_styled(&out, " !", &NSColor::secondaryLabelColor(), &font);
        }
        out.into_super()
    }

    fn build_menu(&self, view: &TrayView) -> Retained<NSMenu> {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str("Atalaya"));
        menu.setAutoenablesItems(false);

        let header = make_item(self.mtm, &view.header_text(), None, None);
        header.setEnabled(false);
        menu.addItem(&header);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));

        let mut repos = Vec::with_capacity(view.summary.repos.len());
        for (idx, repo) in view.summary.repos.iter().enumerate() {
            let label = TrayView::repo_label(repo);
            let item = make_item(self.mtm, &label, Some(sel!(openRepo:)), Some(&self.target));
            item.setTag(idx as isize);
            item.setEnabled(true);
            menu.addItem(&item);
            repos.push((repo.owner.clone(), repo.repo.clone()));
        }
        self.target.ivars().borrow_mut().repos = repos;

        if let Some(more) = view.overflow_label() {
            let item = make_item(self.mtm, &more, None, None);
            item.setEnabled(false);
            menu.addItem(&item);
        }
        if !view.summary.repos.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        }

        let open = make_item(self.mtm, view.open_label(), Some(sel!(openApp:)), Some(&self.target));
        open.setEnabled(true);
        menu.addItem(&open);

        let refresh =
            make_item(self.mtm, view.refresh_label(), Some(sel!(refreshNow:)), Some(&self.target));
        refresh.setEnabled(true);
        menu.addItem(&refresh);

        menu.addItem(&NSMenuItem::separatorItem(self.mtm));

        let quit = make_item(self.mtm, view.quit_label(), Some(sel!(quitApp:)), Some(&self.target));
        quit.setEnabled(true);
        menu.addItem(&quit);

        menu
    }
}

fn append_styled(target: &NSMutableAttributedString, text: &str, color: &NSColor, font: &NSFont) {
    let text = NSString::from_str(text);
    // SAFETY: `NSForegroundColorAttributeName` and `NSFontAttributeName` are valid AppKit keys
    // paired with `NSColor` and `NSFont`.
    let attrs = unsafe {
        let keys = [NSForegroundColorAttributeName, NSFontAttributeName];
        let vals: [&AnyObject; 2] = [color.as_ref(), font.as_ref()];
        NSDictionary::from_slices(&keys, &vals)
    };
    // SAFETY: `attrs` matches Cocoa's `NSAttributedString` attribute dictionary contract.
    let piece = unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &text,
            Some(&attrs),
        )
    };
    target.appendAttributedString(&piece);
}

fn make_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<objc2::runtime::Sel>,
    target: Option<&TrayMenuTarget>,
) -> Retained<NSMenuItem> {
    let title = NSString::from_str(title);
    let empty = NSString::from_str("");
    // SAFETY: `title` and `empty` are valid `NSString`s; `action` matches `TrayMenuTarget`.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &title,
            action,
            &empty,
        )
    };
    if let Some(target) = target {
        // SAFETY: `target` is retained by `MacosTray` for the lifetime of the status item.
        unsafe { item.setTarget(Some(target.as_ref())) };
    }
    item
}

impl TrayBackend for MacosTray {
    fn update(&mut self, view: &TrayView) {
        let Some(item) = &self.item else { return };
        if let Some(button) = item.button(self.mtm) {
            let title = self.attributed_title(view);
            button.setAttributedTitle(&title);
            let tip = NSString::from_str(&view.tooltip_text());
            button.setToolTip(Some(&tip));
        }
        let menu = self.build_menu(view);
        item.setMenu(Some(&menu));
    }

    fn shutdown(&mut self) {
        if let Some(item) = self.item.take() {
            item.setMenu(None);
            NSStatusBar::systemStatusBar().removeStatusItem(&item);
        }
    }
}

impl Drop for MacosTray {
    fn drop(&mut self) {
        self.shutdown();
    }
}
