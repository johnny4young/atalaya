//! Windows notification area tray icon via Win32 `Shell_NotifyIconW`.
use super::{TrayBackend, TrayCommand, TrayView, icon};
use anyhow::{Result, ensure};
use futures::channel::mpsc::UnboundedSender;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, ChangeWindowMessageFilterEx, CreateIconFromResourceEx, CreatePopupMenu,
            CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow,
            GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HICON, LR_DEFAULTCOLOR, MF_DISABLED,
            MF_GRAYED, MF_SEPARATOR, MF_STRING, MSGFLT_ALLOW, PostMessageW, RegisterClassW,
            RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TPM_NONOTIFY,
            TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CONTEXTMENU,
            WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
            WS_EX_TOOLWINDOW, WS_OVERLAPPED,
        },
    },
};

const TRAY_ID: u32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
const ID_OPEN: usize = 1001;
const ID_REFRESH: usize = 1002;
const ID_QUIT: usize = 1003;
const ID_REPO_BASE: usize = 2000;

struct WinTrayState {
    tx: UnboundedSender<TrayCommand>,
    taskbar_created: u32,
    view: TrayView,
    hicon: HICON,
    added: bool,
    destroyed: bool,
}

impl Drop for WinTrayState {
    fn drop(&mut self) {
        if !self.hicon.is_null() {
            // SAFETY: `hicon` is owned by `WinTrayState` and released only after the last `Rc` drops.
            unsafe { DestroyIcon(self.hicon) };
            self.hicon = null_mut();
        }
    }
}

pub(super) struct WindowsTray {
    hwnd: HWND,
    state: Option<Rc<RefCell<WinTrayState>>>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn escape_menu_label(text: &str) -> String {
    text.replace('&', "&&")
}

/// Copies UTF-16 into `dest` (max 127 code units + NUL) without splitting a surrogate pair.
fn copy_wide_tip(text: &str, dest: &mut [u16; 128]) {
    dest.fill(0);
    let mut len = 0;
    for ch in text.chars() {
        let mut buf = [0u16; 2];
        let encoded = ch.encode_utf16(&mut buf);
        if len + encoded.len() > 127 {
            break;
        }
        dest[len..len + encoded.len()].copy_from_slice(encoded);
        len += encoded.len();
    }
    dest[len] = 0;
}

fn create_hicon(png: &[u8]) -> HICON {
    // SAFETY: `png` is a valid PNG buffer; Windows Vista+ decodes PNG directly in icon resources.
    unsafe {
        CreateIconFromResourceEx(
            png.as_ptr(),
            png.len() as u32,
            1,
            0x0003_0000,
            icon::TRAY_ICON_SIZE as i32,
            icon::TRAY_ICON_SIZE as i32,
            LR_DEFAULTCOLOR,
        )
    }
}

fn notify_data(hwnd: HWND, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: hicon,
        ..Default::default()
    };
    copy_wide_tip(tip, &mut nid.szTip);
    nid
}

fn show_context_menu(hwnd: HWND, view: &TrayView, tx: &UnboundedSender<TrayCommand>) {
    // SAFETY: Standard Win32 popup menu sequence on our own hidden top-level HWND.
    // All data (`view`, `tx`) is owned locally so re-entrant updates or shutdown during the
    // nested `TrackPopupMenu` modal loop can neither alias nor free it.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let header = wide(&escape_menu_label(&view.header_text()));
        AppendMenuW(menu, MF_STRING | MF_GRAYED | MF_DISABLED, 0, header.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());

        for (idx, repo) in view.summary.repos.iter().enumerate() {
            let label = wide(&escape_menu_label(&TrayView::repo_label(repo)));
            AppendMenuW(menu, MF_STRING, ID_REPO_BASE + idx, label.as_ptr());
        }
        if let Some(more) = view.overflow_label() {
            let more = wide(&escape_menu_label(&more));
            AppendMenuW(menu, MF_STRING | MF_GRAYED | MF_DISABLED, 0, more.as_ptr());
        }
        if !view.summary.repos.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }

        let open = wide(&escape_menu_label(view.open_label()));
        AppendMenuW(menu, MF_STRING, ID_OPEN, open.as_ptr());
        let refresh = wide(&escape_menu_label(view.refresh_label()));
        AppendMenuW(menu, MF_STRING, ID_REFRESH, refresh.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let quit = wide(&escape_menu_label(view.quit_label()));
        AppendMenuW(menu, MF_STRING, ID_QUIT, quit.as_ptr());

        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        ) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match cmd {
            ID_OPEN => {
                tx.unbounded_send(TrayCommand::OpenApp).ok();
            }
            ID_REFRESH => {
                tx.unbounded_send(TrayCommand::Refresh).ok();
            }
            ID_QUIT => {
                tx.unbounded_send(TrayCommand::Quit).ok();
            }
            id if id >= ID_REPO_BASE => {
                if let Some(repo) = view.summary.repos.get(id - ID_REPO_BASE) {
                    tx.unbounded_send(TrayCommand::OpenRepo {
                        owner: repo.owner.clone(),
                        repo: repo.repo.clone(),
                    })
                    .ok();
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: Detach and release the `Rc` stored in `GWLP_USERDATA` if the OS destroys the
        // hidden window before `WindowsTray::shutdown` runs.
        let raw =
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *const RefCell<WinTrayState>;
        if !raw.is_null() {
            let state = unsafe { Rc::from_raw(raw) };
            let added = state.try_borrow().is_ok_and(|s| s.added);
            if added {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: TRAY_ID,
                    ..Default::default()
                };
                // SAFETY: Remove tray icon while no `RefCell` borrow is held.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            }
            if let Ok(mut s) = state.try_borrow_mut() {
                s.added = false;
                s.destroyed = true;
            }
        }
        // SAFETY: Default window procedure for unhandled messages.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: `GWLP_USERDATA` holds a strong `Rc<RefCell<WinTrayState>>` pointer until cleared
    // in `shutdown` or `WM_NCDESTROY`. Cloning the `Rc` keeps `WinTrayState` alive across nested
    // Win32 calls.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<WinTrayState>;
    if !ptr.is_null() {
        let state = unsafe {
            Rc::increment_strong_count(ptr);
            Rc::from_raw(ptr)
        };
        let taskbar_created = state.borrow().taskbar_created;
        if msg == taskbar_created && taskbar_created != 0 {
            let (hicon, tip) = {
                let s = state.borrow();
                (s.hicon, s.view.tooltip_text())
            };
            let nid = notify_data(hwnd, hicon, &tip);
            // SAFETY: Re-register icon after Explorer restarts (no `RefCell` borrow held).
            let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
            state.borrow_mut().added = added;
            return 0;
        }
        if msg == WM_TRAY {
            let event = (lparam & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    let tx = state.borrow().tx.clone();
                    tx.unbounded_send(TrayCommand::OpenApp).ok();
                    return 0;
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let (view, tx) = {
                        let s = state.borrow();
                        (s.view.clone(), s.tx.clone())
                    };
                    show_context_menu(hwnd, &view, &tx);
                    return 0;
                }
                _ => {}
            }
        }
    }
    // SAFETY: Default window procedure for unhandled messages.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl WindowsTray {
    pub(super) fn start(view: TrayView, tx: UnboundedSender<TrayCommand>) -> Result<Self> {
        let class_name = wide("AtalayaTrayWindow");
        let window_name = wide("Atalaya");
        let taskbar_msg = wide("TaskbarCreated");

        // SAFETY: Standard Win32 hidden top-level window creation (never shown, receives TaskbarCreated).
        unsafe {
            let hinstance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                let err = GetLastError();
                ensure!(err == ERROR_CLASS_ALREADY_EXISTS, "RegisterClassW failed: {err}");
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                window_name.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            );
            ensure!(!hwnd.is_null(), "CreateWindowExW failed");

            let png = icon::png_icon(view.summary.level, &view.freshness);
            let hicon = create_hicon(&png);
            if hicon.is_null() {
                DestroyWindow(hwnd);
                anyhow::bail!("CreateIconFromResourceEx failed");
            }
            let nid = notify_data(hwnd, hicon, &view.tooltip_text());
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                DestroyIcon(hicon);
                DestroyWindow(hwnd);
                anyhow::bail!("Shell_NotifyIconW(NIM_ADD) failed");
            }
            let taskbar_created = RegisterWindowMessageW(taskbar_msg.as_ptr());
            if taskbar_created != 0 {
                // Allow `TaskbarCreated` from non-elevated Explorer even if Atalaya runs elevated.
                ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, null_mut());
            }
            let state = Rc::new(RefCell::new(WinTrayState {
                tx,
                taskbar_created,
                view,
                hicon,
                added: true,
                destroyed: false,
            }));
            let raw = Rc::into_raw(Rc::clone(&state));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            Ok(Self { hwnd, state: Some(state) })
        }
    }
}

impl TrayBackend for WindowsTray {
    fn update(&mut self, view: &TrayView) {
        if self.hwnd.is_null() {
            return;
        }
        let Some(state) = self.state.clone() else { return };
        if state.borrow().destroyed {
            self.hwnd = null_mut();
            self.state = None;
            return;
        }
        let png = icon::png_icon(view.summary.level, &view.freshness);
        let next_icon = create_hicon(&png);
        let (old_icon, hicon, tip, added) = {
            let mut s = state.borrow_mut();
            let old_icon = if !next_icon.is_null() {
                std::mem::replace(&mut s.hicon, next_icon)
            } else {
                null_mut()
            };
            s.view = view.clone();
            (old_icon, s.hicon, s.view.tooltip_text(), s.added)
        };
        let nid = notify_data(self.hwnd, hicon, &tip);
        let op = if added { NIM_MODIFY } else { NIM_ADD };
        // SAFETY: No `RefCell` borrow held across Win32 shell call.
        let ok = unsafe { Shell_NotifyIconW(op, &nid) != 0 };
        state.borrow_mut().added = ok;
        if !old_icon.is_null() {
            // SAFETY: `old_icon` is no longer referenced by `NOTIFYICONDATAW` or `WinTrayState`.
            unsafe { DestroyIcon(old_icon) };
        }
    }

    fn shutdown(&mut self) {
        if self.hwnd.is_null() {
            self.state = None;
            return;
        }
        if self.state.as_ref().is_some_and(|s| s.borrow().destroyed) {
            self.hwnd = null_mut();
            self.state = None;
            return;
        }
        // SAFETY: Detach `GWLP_USERDATA` before destroying window; `Rc` refcount ensures any
        // active `wnd_proc` frame keeps `WinTrayState` valid until it returns.
        unsafe {
            let raw =
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0) as *const RefCell<WinTrayState>;
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ID,
                ..Default::default()
            };
            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(self.hwnd);
            self.hwnd = null_mut();
            if !raw.is_null() {
                drop(Rc::from_raw(raw));
            }
        }
        self.state = None;
    }
}

impl Drop for WindowsTray {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::copy_wide_tip;

    #[test]
    fn copy_wide_tip_truncates_without_splitting_surrogate_pairs() {
        let mut buf = [1u16; 128];
        let text = format!("{}🔥", "a".repeat(126));
        copy_wide_tip(&text, &mut buf);
        assert_eq!(buf[126], 0, "surrogate pair must not be split at index 126");
        assert_eq!(buf[127], 0);
        assert_eq!(String::from_utf16(&buf[..126]).unwrap(), "a".repeat(126));
    }
}
