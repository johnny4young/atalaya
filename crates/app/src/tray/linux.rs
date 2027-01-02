//! Linux system tray via D-Bus StatusNotifierItem (`ksni`, zero C/GTK dependencies).
use super::{LatestMailbox, TrayBackend, TrayCommand, TrayView, icon};
use anyhow::{Result, bail};
use futures::channel::mpsc::UnboundedSender;
use ksni::{
    Category, Icon, MenuItem, OfflineReason, Status, ToolTip, Tray,
    blocking::{Handle, TrayMethods},
    menu::StandardItem,
};
use std::{
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    time::Duration,
};

/// Upper bound on D-Bus SNI startup so a hung watcher cannot freeze the UI thread.
const START_TIMEOUT: Duration = Duration::from_secs(3);

struct LinuxTrayItem {
    view: TrayView,
    tx: UnboundedSender<TrayCommand>,
}

/// Escapes `_` for dbusmenu mnemonics so underscores in repo names stay visible.
fn escape_label(text: &str) -> String {
    text.replace('_', "__")
}

fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

impl Tray for LinuxTrayItem {
    fn id(&self) -> String {
        crate::notify::APP_ID.into()
    }

    fn title(&self) -> String {
        crate::notify::APP_NAME.into()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn status(&self) -> Status {
        if self.view.summary.bad > 0 { Status::NeedsAttention } else { Status::Active }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![Icon {
            width: icon::TRAY_ICON_SIZE as i32,
            height: icon::TRAY_ICON_SIZE as i32,
            data: icon::argb32_icon(self.view.summary.level, &self.view.freshness),
        }]
    }

    fn attention_icon_pixmap(&self) -> Vec<Icon> {
        self.icon_pixmap()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: crate::notify::APP_NAME.into(),
            description: escape_markup(&self.view.tooltip_text()),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.tx.unbounded_send(TrayCommand::OpenApp).ok();
    }

    fn watcher_offline(&self, _reason: OfflineReason) -> bool {
        self.tx.unbounded_send(TrayCommand::Unavailable).ok();
        true
    }

    fn watcher_online(&self) {
        self.tx.unbounded_send(TrayCommand::Available).ok();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = Vec::new();
        items.push(MenuItem::Standard(StandardItem {
            label: escape_label(&self.view.header_text()),
            enabled: false,
            ..Default::default()
        }));
        items.push(MenuItem::Separator);

        for repo in &self.view.summary.repos {
            let owner = repo.owner.clone();
            let name = repo.repo.clone();
            items.push(MenuItem::Standard(StandardItem {
                label: escape_label(&TrayView::repo_label(repo)),
                activate: Box::new(move |tray: &mut Self| {
                    tray.tx
                        .unbounded_send(TrayCommand::OpenRepo {
                            owner: owner.clone(),
                            repo: name.clone(),
                        })
                        .ok();
                }),
                ..Default::default()
            }));
        }
        if let Some(more) = self.view.overflow_label() {
            items.push(MenuItem::Standard(StandardItem {
                label: escape_label(&more),
                enabled: false,
                ..Default::default()
            }));
        }
        if !self.view.summary.repos.is_empty() {
            items.push(MenuItem::Separator);
        }

        items.push(MenuItem::Standard(StandardItem {
            label: escape_label(self.view.open_label()),
            activate: Box::new(|tray: &mut Self| {
                tray.tx.unbounded_send(TrayCommand::OpenApp).ok();
            }),
            ..Default::default()
        }));
        items.push(MenuItem::Standard(StandardItem {
            label: escape_label(self.view.refresh_label()),
            activate: Box::new(|tray: &mut Self| {
                tray.tx.unbounded_send(TrayCommand::Refresh).ok();
            }),
            ..Default::default()
        }));
        items.push(MenuItem::Separator);
        items.push(MenuItem::Standard(StandardItem {
            label: escape_label(self.view.quit_label()),
            activate: Box::new(|tray: &mut Self| {
                tray.tx.unbounded_send(TrayCommand::Quit).ok();
            }),
            ..Default::default()
        }));
        items
    }
}

pub(super) struct LinuxTray {
    handle: Option<Handle<LinuxTrayItem>>,
    mailbox: Arc<LatestMailbox<TrayView>>,
}

impl LinuxTray {
    pub(super) fn start(view: TrayView, tx: UnboundedSender<TrayCommand>) -> Result<Self> {
        let mailbox = LatestMailbox::new();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<Handle<LinuxTrayItem>>>(1);
        let worker_box = mailbox.clone();
        std::thread::spawn(move || {
            let started = LinuxTrayItem { view, tx }.spawn().map_err(anyhow::Error::from);
            match started {
                Ok(handle) => {
                    if ready_tx.send(Ok(handle.clone())).is_err() || worker_box.is_closed() {
                        let _ = handle.shutdown();
                        return;
                    }
                    while let Some(next) = worker_box.recv() {
                        handle.update(move |item| item.view = next);
                    }
                    let _ = handle.shutdown();
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            }
        });
        match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(handle)) => Ok(Self { handle: Some(handle), mailbox }),
            Ok(Err(error)) => {
                mailbox.close();
                Err(error)
            }
            Err(RecvTimeoutError::Timeout) => {
                mailbox.close();
                bail!("system tray timed out waiting for StatusNotifierWatcher")
            }
            Err(RecvTimeoutError::Disconnected) => {
                mailbox.close();
                bail!("system tray worker stopped before starting")
            }
        }
    }
}

impl TrayBackend for LinuxTray {
    fn update(&mut self, view: &TrayView) {
        self.mailbox.send(view.clone());
    }

    fn shutdown(&mut self) {
        self.mailbox.close();
        if let Some(handle) = self.handle.take() {
            let _ = handle.shutdown();
        }
    }
}

impl Drop for LinuxTray {
    fn drop(&mut self) {
        self.shutdown();
    }
}
