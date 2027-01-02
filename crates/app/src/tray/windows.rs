//! Windows notification area tray icon via Win32 `Shell_NotifyIconW`.
use super::{TrayBackend, TrayCommand, TrayView, icon};
use anyhow::{Result, ensure};
use futures::channel::mpsc::UnboundedSender;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW,
            DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, GWLP_USERDATA, GetCursorPos,
            GetWindowLongPtrW, HICON, LR_DEFAULTCOLOR, MF_DISABLED, MF_GRAYED, MF_SEPARATOR,
            MF_STRING, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
            SetWindowLongPtrW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
            WM_APP, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
            WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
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
}

pub(super) struct WindowsTray {
    hwnd: HWND,
    state: *mut WinTrayState,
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

fn show_context_menu(hwnd: HWND, state: &WinTrayState) {
    // SAFETY: Standard Win32 popup menu sequence on our own hidden top-level HWND.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let header = wide(&escape_menu_label(&state.view.header_text()));
        AppendMenuW(menu, MF_STRING | MF_GRAYED | MF_DISABLED, 0, header.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());

        for (idx, repo) in state.view.summary.repos.iter().enumerate() {
            let label = wide(&escape_menu_label(&TrayView::repo_label(repo)));
            AppendMenuW(menu, MF_STRING, ID_REPO_BASE + idx, label.as_ptr());
        }
        if let Some(more) = state.view.overflow_label() {
            let more = wide(&escape_menu_label(&more));
            AppendMenuW(menu, MF_STRING | MF_GRAYED | MF_DISABLED, 0, more.as_ptr());
        }
        if !state.view.summary.repos.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }

        let open = wide(&escape_menu_label(state.view.open_label()));
        AppendMenuW(menu, MF_STRING, ID_OPEN, open.as_ptr());
        let refresh = wide(&escape_menu_label(state.view.refresh_label()));
        AppendMenuW(menu, MF_STRING, ID_REFRESH, refresh.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let quit = wide(&escape_menu_label(state.view.quit_label()));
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
                state.tx.unbounded_send(TrayCommand::OpenApp).ok();
            }
            ID_REFRESH => {
                state.tx.unbounded_send(TrayCommand::Refresh).ok();
            }
            ID_QUIT => {
                state.tx.unbounded_send(TrayCommand::Quit).ok();
            }
            id if id >= ID_REPO_BASE => {
                if let Some(repo) = state.view.summary.repos.get(id - ID_REPO_BASE) {
                    state
                        .tx
                        .unbounded_send(TrayCommand::OpenRepo {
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
    // SAFETY: `GWLP_USERDATA` points to a live `WinTrayState` until cleared in `shutdown`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WinTrayState;
    if !ptr.is_null() {
        let state = unsafe { &mut *ptr };
        if msg == state.taskbar_created && state.taskbar_created != 0 {
            let nid = notify_data(hwnd, state.hicon, &state.view.tooltip_text());
            // SAFETY: Re-register icon after Explorer restarts.
            unsafe {
                state.added = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
            }
            return 0;
        }
        if msg == WM_TRAY {
            let event = (lparam & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    state.tx.unbounded_send(TrayCommand::OpenApp).ok();
                    return 0;
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_context_menu(hwnd, state);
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
            let state = Box::into_raw(Box::new(WinTrayState {
                tx,
                taskbar_created,
                view,
                hicon,
                added: true,
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            Ok(Self { hwnd, state })
        }
    }
}

impl TrayBackend for WindowsTray {
    fn update(&mut self, view: &TrayView) {
        if self.hwnd.is_null() || self.state.is_null() {
            return;
        }
        // SAFETY: `self.state` is owned by `self` until `shutdown`.
        unsafe {
            let state = &mut *self.state;
            let png = icon::png_icon(view.summary.level, &view.freshness);
            let next_icon = create_hicon(&png);
            let old_icon = if !next_icon.is_null() {
                std::mem::replace(&mut state.hicon, next_icon)
            } else {
                null_mut()
            };
            state.view = view.clone();
            let nid = notify_data(self.hwnd, state.hicon, &state.view.tooltip_text());
            let op = if state.added { NIM_MODIFY } else { NIM_ADD };
            state.added = Shell_NotifyIconW(op, &nid) != 0;
            if !old_icon.is_null() {
                DestroyIcon(old_icon);
            }
        }
    }

    fn shutdown(&mut self) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: Clear user data before destroying window, then remove tray icon and free state.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ID,
                ..Default::default()
            };
            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(self.hwnd);
            self.hwnd = null_mut();
            if !self.state.is_null() {
                let state = Box::from_raw(self.state);
                self.state = null_mut();
                if !state.hicon.is_null() {
                    DestroyIcon(state.hicon);
                }
            }
        }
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
