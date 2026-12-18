//! UI-thread one-shot timer for both window modes.
//!
//! Wry pumps Win32 messages while creating a view *between* two tao
//! run_return calls. A pending tao WaitUntil can then enter its runner with
//! no registered event handler. Keep tao in Wait, cancel our own timer on
//! each transition, and only post ordinary (bufferable) user events.
use super::Notice;
use std::{cell::RefCell, time::Instant};
use tao::{event_loop::EventLoopProxy, platform::windows::WindowExtWindows, window::Window};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{KillTimer, SetTimer, WM_TIMER},
    },
};

const ID: usize = 0x54465741;
struct Target {
    hwnd: HWND,
    proxy: EventLoopProxy<Notice>,
    due: Option<Instant>,
}
thread_local! {
    static TARGET:RefCell<Option<Target>>=const{RefCell::new(None)};
}

pub(super) struct Wakeup(HWND);
impl Wakeup {
    pub(super) fn new(
        window: &Window,
        proxy: EventLoopProxy<Notice>,
    ) -> windows::core::Result<Self> {
        let hwnd = window.hwnd() as HWND;
        TARGET.with(|slot| {
            // SAFETY: one host window, installed and detached on its owner
            // thread. No pointers into Rust state are stored by Windows.
            if slot.borrow().is_some() || unsafe { SetWindowSubclass(hwnd, Some(hook), ID, 0) } == 0
            {
                return Err(windows::core::Error::empty());
            }
            slot.replace(Some(Target {
                hwnd,
                proxy,
                due: None,
            }));
            Ok(Self(hwnd))
        })
    }

    pub(super) fn schedule(&self, due: Option<Instant>) -> bool {
        TARGET.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(target) = slot.as_mut().filter(|t| t.hwnd == self.0) else {
                return false;
            };
            if target.due == due {
                return true;
            }
            // SAFETY: the timer is local to our own HWND. A replacement
            // using this same ID cancels the previous schedule. No TIMERPROC.
            unsafe {
                if let Some(at) = due {
                    let ms = at.saturating_duration_since(Instant::now()).as_millis();
                    if SetTimer(
                        self.0,
                        ID,
                        (ms + 1).clamp(10, i32::MAX as u128) as u32,
                        None,
                    ) == 0
                    {
                        return false;
                    }
                } else {
                    KillTimer(self.0, ID);
                }
            }
            target.due = due;
            true
        })
    }
}
impl Drop for Wakeup {
    fn drop(&mut self) {
        // SAFETY: matching installation. Stale WM_TIMER messages may still
        // be queued. The next registration also checks its own deadline.
        unsafe {
            KillTimer(self.0, ID);
            RemoveWindowSubclass(self.0, Some(hook), ID);
        }
        let _ = TARGET.try_with(|slot| slot.replace(None));
    }
}
unsafe extern "system" fn hook(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg != WM_TIMER || w != ID {
        // SAFETY: unmodified arguments to the next window procedure.
        return unsafe { DefSubclassProc(hwnd, msg, w, l) };
    }
    let _ = TARGET.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut()
            && let Some(t) = guard.as_mut()
            && t.hwnd == hwnd
            && t.due.is_some()
        {
            // The UI rechecks the exact deadline and reschedules early wakes.
            // SAFETY: only cancel the timer registered by this instance.
            unsafe {
                KillTimer(hwnd, ID);
            }
            t.due = None;
            let _ = t.proxy.send_event(Notice::Wake);
        }
    });
    0
}
