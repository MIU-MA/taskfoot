//! Shell file drops while the WebView (and its OLE drop target) are absent.
use super::{Mail, Notice, Reply};
use std::{cell::RefCell, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr};
use tao::{event_loop::EventLoopProxy, platform::windows::WindowExtWindows, window::Window};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{Shell::*, WindowsAndMessaging::WM_DROPFILES},
};

const ID: usize = 0x544648;
thread_local! {
    static RECEIVER: RefCell<Option<(EventLoopProxy<Notice>,Uuid)>>=const {RefCell::new(None)};
}
pub struct Registration(HWND);
impl Registration {
    pub fn new(window: &Window, proxy: EventLoopProxy<Notice>, id: Uuid) -> Option<Self> {
        let h = window.hwnd() as HWND;
        // SAFETY: subclass and slot are only installed on this UI thread.
        unsafe {
            if SetWindowSubclass(h, Some(hook), ID, 0) == 0 {
                return None;
            }
            RECEIVER.with(|r| r.replace(Some((proxy, id))));
            DragAcceptFiles(h, 1);
        }
        Some(Self(h))
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            DragAcceptFiles(self.0, 0);
            RemoveWindowSubclass(self.0, Some(hook), ID);
        }
        let _ = RECEIVER.try_with(|r| r.replace(None));
    }
}

unsafe extern "system" fn hook(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: the shell owns the HDROP until DragFinish. Bound the UTF-16
    // length and forward only one path for normal read-only scope checks.
    unsafe {
        if msg != WM_DROPFILES {
            return DefSubclassProc(h, msg, w, l);
        }
        let handle = w as HDROP;
        if DragQueryFileW(handle, u32::MAX, ptr::null_mut(), 0) == 1 {
            let len = DragQueryFileW(handle, 0, ptr::null_mut(), 0);
            if (1..32768).contains(&len) {
                let mut buf = vec![0; len as usize + 1];
                if DragQueryFileW(handle, 0, buf.as_mut_ptr(), len + 1) == len {
                    let data = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
                    let _ = RECEIVER.try_with(|slot| {
                        if let Ok(slot) = slot.try_borrow()
                            && let Some((proxy, id)) = &*slot
                        {
                            let _ = proxy.send_event(Notice::Home(Box::new(Mail {
                                token: *id,
                                result: Ok(Reply::Drop(data)),
                            })));
                        }
                    });
                }
            }
        }
        DragFinish(handle);
        0
    }
}
