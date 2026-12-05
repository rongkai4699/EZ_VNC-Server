use crate::{
    app::wide, connection_notifications::Notice, language::Language, native_ui,
    rfb::ConnectionEvent,
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};
pub const CALLBACK: u32 = WM_APP + 41;
pub const SHOW: u32 = WM_APP + 42;
// shellapi.h: NIN_KEYSELECT = NIN_SELECT | NINF_KEY.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
pub fn opens_manager(event: LPARAM) -> bool {
    matches!(
        (event as u32) & 0xffff,
        NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_CONTEXTMENU
    )
}
pub struct Tray {
    window: HWND,
    added: bool,
    notify: fn(NOTIFY_ICON_MESSAGE, &NOTIFYICONDATAW) -> bool,
}
fn shell(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> bool {
    unsafe { Shell_NotifyIconW(message, data) != 0 }
}
impl Tray {
    pub fn new(window: HWND) -> Self {
        Self {
            window,
            added: false,
            notify: shell,
        }
    }
    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: CALLBACK,
            hIcon: unsafe { native_ui::application_icon(true) },
            ..unsafe { std::mem::zeroed() }
        };
        let title = wide("VNC Server");
        data.szTip[..title.len()].copy_from_slice(&title);
        data
    }
    pub fn sync(&mut self, active: bool) {
        if !active {
            self.remove();
        } else if !self.added {
            let mut data = self.data();
            self.added = (self.notify)(NIM_ADD, &data);
            if self.added {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                (self.notify)(NIM_SETVERSION, &data);
            }
        }
    }
    pub fn shell_restarted(&mut self) {
        self.added = false;
    }
    pub fn present(&self) -> bool {
        self.added
    }
    pub fn connection_notice(&self, notice: Notice) -> bool {
        if !self.added {
            return false;
        }
        let text = match (notice.event, notice.language) {
            (ConnectionEvent::Connected, Language::TraditionalChinese) => "遠端使用者已登入 VNC。",
            (ConnectionEvent::Disconnected, Language::TraditionalChinese) => {
                "遠端使用者已斷開 VNC 連線。"
            }
            (ConnectionEvent::Connected, Language::English) => "A remote user signed in to VNC.",
            (ConnectionEvent::Disconnected, Language::English) => {
                "A remote user disconnected from VNC."
            }
        };
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        let title = wide("EZ_VNC-Server");
        let text = wide(text);
        data.szInfoTitle[..title.len()].copy_from_slice(&title);
        data.szInfo[..text.len()].copy_from_slice(&text);
        (self.notify)(NIM_MODIFY, &data)
    }
    pub fn remove(&mut self) {
        if self.added {
            (self.notify)(NIM_DELETE, &self.data());
            self.added = false;
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, ptr::null_mut};
    thread_local! { static CALLS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) }; }
    fn fake(message: u32, _: &NOTIFYICONDATAW) -> bool {
        CALLS.with(|v| v.borrow_mut().push(message));
        true
    }
    #[test]
    fn tray_is_retained_readded_after_shell_restart_and_removed_on_stop() {
        CALLS.with(|v| v.borrow_mut().clear());
        let mut tray = Tray::new(null_mut());
        tray.notify = fake;
        tray.sync(false);
        tray.sync(true);
        tray.sync(true);
        assert!(tray.present());
        tray.shell_restarted();
        tray.sync(true);
        tray.sync(false);
        drop(tray);
        CALLS.with(|v| {
            assert_eq!(
                *v.borrow(),
                [NIM_ADD, NIM_SETVERSION, NIM_ADD, NIM_SETVERSION, NIM_DELETE]
            )
        });
        assert!(opens_manager(NIN_SELECT as isize | (1 << 16)));
        assert!(opens_manager(NIN_KEYSELECT as isize));
        assert!(!opens_manager(WM_MOUSEMOVE as isize));
    }
    #[test]
    fn failed_shell_registration_is_retried_without_a_duplicate_or_false_state() {
        let mut tray = Tray::new(null_mut());
        tray.notify = |_, _| false;
        tray.sync(true);
        assert!(!tray.present());
        tray.notify = fake;
        tray.sync(true);
        assert!(tray.present());
        tray.remove();
        assert!(!tray.present());
    }

    #[test]
    fn connection_notices_submit_localized_win32_balloon_text() {
        thread_local! { static TEXTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
        let mut tray = Tray::new(null_mut());
        tray.notify = |message, data| {
            if message == NIM_MODIFY {
                assert_eq!(data.uFlags, NIF_INFO);
                assert_eq!(data.dwInfoFlags, NIIF_INFO | NIIF_NOSOUND);
                let len = data.szInfo.iter().position(|&c| c == 0).unwrap();
                TEXTS.with(|texts| {
                    texts
                        .borrow_mut()
                        .push(String::from_utf16_lossy(&data.szInfo[..len]))
                });
            }
            true
        };
        let login = Notice {
            event: ConnectionEvent::Connected,
            language: Language::TraditionalChinese,
        };
        assert!(!tray.connection_notice(login));
        tray.sync(true);
        assert!(tray.connection_notice(login));
        assert!(tray.connection_notice(Notice {
            event: ConnectionEvent::Disconnected,
            language: Language::English
        }));
        TEXTS.with(|texts| {
            assert_eq!(
                *texts.borrow(),
                [
                    "遠端使用者已登入 VNC。",
                    "A remote user disconnected from VNC."
                ]
            )
        });
    }
}
