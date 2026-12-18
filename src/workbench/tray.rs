//! Optional notification-area shortcut for one Windows window. No preferences
//! or autostart entries. The UI thread owns the icon and the window subclass.
use super::Notice;
use std::{cell::RefCell, mem::size_of, ptr};
use tao::{
    dpi::{LogicalSize, PhysicalPosition},
    event_loop::EventLoopProxy,
    platform::windows::WindowExtWindows,
    window::{Icon, Window},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    UI::{Shell::*, WindowsAndMessaging::*},
};

const ID: u32 = 0x5446;
const CALLBACK: u32 = WM_APP + 0x46b;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const UNAVAILABLE: &str = "暂时无法添加托盘图标，仍可从任务栏恢复。";

pub fn icon() -> Option<Icon> {
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0i32..64 {
        for x in 0i32..64 {
            let dx = (x - x.clamp(14, 49)).abs();
            let dy = (y - y.clamp(14, 49)).abs();
            let mark = match y {
                11..=20 => x >= 12 && x + (y - 11) / 2 <= 54,
                27..=36 => x >= 18 && x + (y - 27) / 2 <= 45,
                43..=52 => x >= 18 && x + (y - 43) / 2 <= 33,
                _ => false,
            };
            rgba.extend(if mark {
                [107, 230, 194, 255]
            } else if dx * dx + dy * dy <= 196 {
                [19, 36, 38, 255]
            } else {
                [0, 0, 0, 0]
            });
        }
    }
    Icon::from_rgba(rgba, 64, 64).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Minimize,
    Compact,
    Full,
    Restart,
}

fn action(msg: u32, w: WPARAM, l: LPARAM, restart: u32) -> Option<Action> {
    if msg == CALLBACK && (l as u32) >> 16 == ID {
        match (l as u32) & 0xffff {
            NIN_SELECT | NIN_KEYSELECT => Some(Action::Compact),
            WM_CONTEXTMENU => Some(Action::Full),
            _ => None,
        }
    } else if msg == WM_SIZE && w == SIZE_MINIMIZED as usize {
        Some(Action::Minimize)
    } else if msg != 0 && msg == restart {
        Some(Action::Restart)
    } else {
        None
    }
}

// Only one window is created. Store the target on its UI thread instead of
// putting a Rust pointer in the window's refdata. Posted events are harmless
// after disabling the option. They can only change this window's presentation.
thread_local! {
    static TARGET:RefCell<Option<EventLoopProxy<Notice>>>=const { RefCell::new(None) };
}
unsafe extern "system" fn notify(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    restart: usize,
) -> LRESULT {
    if let Some(next) = action(msg, w, l, restart as u32) {
        let _ = TARGET.try_with(|slot| {
            if let Ok(target) = slot.try_borrow()
                && let Some(proxy) = target.as_ref()
            {
                let _ = proxy.send_event(Notice::Tray(next));
            }
        });
    }
    if msg == CALLBACK {
        return 0;
    }
    // SAFETY: forwarding the original arguments to the subclass chain.
    unsafe { DefSubclassProc(h, msg, w, l) }
}

fn record(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: ID,
        ..Default::default()
    }
}
fn add(h: HWND, testing: bool) -> bool {
    let mut data = record(h);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_SHOWTIP | NIF_TIP;
    if testing {
        // Exercise the real registration without showing a test icon.
        data.uFlags |= NIF_STATE;
        data.dwState = NIS_HIDDEN;
        data.dwStateMask = NIS_HIDDEN;
    }
    data.uCallbackMessage = CALLBACK;
    for (to, from) in data
        .szTip
        .iter_mut()
        .zip("TaskFoot · 单击查看概况，右键返回工作台".encode_utf16())
    {
        *to = from;
    }
    // SAFETY: h belongs to our UI thread. WM_GETICON and LoadIconW return
    // borrowed icons. All fields and the NUL-terminated tip live across calls.
    unsafe {
        data.hIcon = SendMessageW(h, WM_GETICON, ICON_SMALL as WPARAM, 0) as HICON;
        if data.hIcon.is_null() {
            data.hIcon = LoadIconW(ptr::null_mut(), IDI_APPLICATION)
        }
        if data.hIcon.is_null() || Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if Shell_NotifyIconW(NIM_SETVERSION, &data) == 0 {
            Shell_NotifyIconW(NIM_DELETE, &data);
            return false;
        }
    }
    true
}
struct IconRegistration(HWND);
impl Drop for IconRegistration {
    fn drop(&mut self) {
        // SAFETY: only this registered window/id pair is removed.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &record(self.0));
            RemoveWindowSubclass(self.0, Some(notify), ID as usize);
        }
        let _ = TARGET.try_with(|slot| slot.replace(None));
    }
}

pub struct Tray {
    proxy: EventLoopProxy<Notice>,
    icon: Option<IconRegistration>,
    normal: Option<WINDOWPLACEMENT>,
    pub parked: bool,
    testing: bool,
}
impl Tray {
    pub fn new(proxy: EventLoopProxy<Notice>, testing: bool) -> Self {
        Self {
            proxy,
            icon: None,
            normal: None,
            parked: false,
            testing,
        }
    }
    pub fn enabled(&self) -> bool {
        self.icon.is_some()
    }
    pub fn compact(&self) -> bool {
        self.normal.is_some()
    }
    pub fn detach(&mut self) {
        self.icon = None
    }
    pub fn set(&mut self, w: &Window, on: bool) -> Result<bool, String> {
        if self.enabled() == on {
            return Ok(on);
        }
        if !on {
            if self.parked || self.compact() {
                self.show(w, false)
            }
            self.detach();
            return Ok(false);
        }
        let h = w.hwnd() as HWND;
        let name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
        // SAFETY: subclass and registration live on the owning thread. No
        // reference into Rust memory is passed through the refdata argument.
        let installed = unsafe {
            let restart = RegisterWindowMessageW(name.as_ptr());
            restart != 0 && SetWindowSubclass(h, Some(notify), ID as usize, restart as usize) != 0
        };
        if !installed {
            return Err(UNAVAILABLE.into());
        }
        TARGET.with(|slot| slot.replace(Some(self.proxy.clone())));
        let guard = IconRegistration(h);
        if !add(h, self.testing) {
            return Err(UNAVAILABLE.into());
        }
        self.icon = Some(guard);
        Ok(true)
    }
    pub fn park(&mut self, w: &Window) {
        if self.enabled() && !self.parked && w.is_minimized() {
            self.parked = true;
            w.set_visible(false);
        }
    }
    pub fn activate(&mut self, w: &Window, how: Action) -> bool {
        if !self.enabled() {
            return false;
        }
        if how == Action::Restart {
            if add(w.hwnd() as HWND, self.testing) {
                return false;
            }
            self.detach();
        }
        self.show(w, how == Action::Compact);
        true
    }

    fn show(&mut self, w: &Window, small: bool) {
        let h = w.hwnd() as HWND;
        if small && self.normal.is_none() {
            let mut pos = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            // SAFETY: pos has the size Windows expects. Keep the normal
            // placement in workspace coordinates, including maximized state.
            if unsafe { GetWindowPlacement(h, &mut pos) } != 0 {
                pos.showCmd = if pos.flags & WPF_RESTORETOMAXIMIZED != 0 || w.is_maximized() {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNORMAL
                } as u32;
                self.normal = Some(pos);
            }
        }
        self.parked = false;
        w.set_visible(true);
        w.set_minimized(false);
        if small && self.compact() {
            w.set_maximized(false);
            w.set_min_inner_size(Some(LogicalSize::new(334., 300.)));
            w.set_resizable(false);
            w.set_maximizable(false);
            w.set_inner_size(LogicalSize::new(372., 328.));
            if !self.testing {
                near_corner(w)
            }
        } else if let Some(pos) = self.normal.take() {
            w.set_maximizable(true);
            w.set_resizable(true);
            w.set_min_inner_size(Some(LogicalSize::new(800., 560.)));
            // Do not let Windows auto-correct the off-screen regression
            // window to a visible position on the interactive desktop.
            if self.testing {
                w.set_outer_position(PhysicalPosition::new(-6000, -6000));
                w.set_inner_size(LogicalSize::new(1180., 786.));
            } else if unsafe { SetWindowPlacement(h, &pos) } == 0 {
                w.set_inner_size(LogicalSize::new(1180., 786.));
            }
        }
        if !self.testing {
            w.set_focus()
        }
    }
    #[cfg(feature = "workbench-check")]
    pub fn exercise(&self, w: &Window) -> bool {
        // Send only our own registered callback to the isolated test window.
        self.testing
            && self.enabled()
            && self.parked
            && unsafe {
                PostMessageW(
                    w.hwnd() as HWND,
                    CALLBACK,
                    0,
                    ((ID << 16) | NIN_SELECT) as LPARAM,
                ) != 0
            }
    }
}

fn near_corner(w: &Window) {
    let mut p = POINT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: stack locals receive plain coordinates, no ownership transfer.
    if unsafe {
        GetCursorPos(&mut p) == 0
            || GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info) == 0
    } {
        return;
    }
    let area = info.rcWork;
    let pad = (12. * w.scale_factor()) as i32;
    let size = w.outer_size();
    w.set_outer_position(PhysicalPosition::new(
        (area.right - size.width as i32 - pad).max(area.left),
        (area.bottom - size.height as i32 - pad).max(area.top),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_only_routes_its_version_four_notifications() {
        let route = |id, code| action(CALLBACK, 0, ((id << 16) | code) as LPARAM, 0xc0ff);
        assert_eq!(route(ID, NIN_SELECT), Some(Action::Compact));
        assert_eq!(route(ID, NIN_KEYSELECT), Some(Action::Compact));
        assert_eq!(route(ID, WM_CONTEXTMENU), Some(Action::Full));
        assert_eq!(route(1, NIN_SELECT), None);
        assert_eq!(route(ID, WM_MOUSEMOVE), None);
        assert_eq!(
            action(WM_SIZE, SIZE_MINIMIZED as usize, 0, 0),
            Some(Action::Minimize)
        );
        assert_eq!(action(0xc0ff, 0, 0, 0xc0ff), Some(Action::Restart));
        assert!(icon().is_some());
    }
}
