//! Launch only a trusted, matching GUI in these synthetic desktop checks.
//! A private desktop gets paint messages without switching input desktops.
use std::{
    ffi::OsStr,
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{StationsAndDesktops::*, Threading::*},
    UI::WindowsAndMessaging::SW_HIDE,
};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

pub struct Child {
    pub desktop: HDESK,
    pub process: HANDLE,
}
impl Drop for Child {
    fn drop(&mut self) {
        // SAFETY: owned handles only. Never end a process here.
        unsafe {
            if !self.process.is_null() {
                CloseHandle(self.process);
            }
            if !self.desktop.is_null() {
                CloseDesktop(self.desktop);
            }
        }
    }
}

pub fn launch(
    exe: &Path,
    command: &OsStr,
    cwd: &Path,
    environment: Option<&mut [u16]>,
    private: bool,
) -> io::Result<(Child, u32)> {
    let mut name = wide(format!("TaskFoot-{}", uuid::Uuid::new_v4()));
    let mut command = wide(command);
    let mut child = Child {
        desktop: null_mut(),
        process: null_mut(),
    };
    let mut startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_HIDE as u16,
        ..Default::default()
    };
    // SAFETY: the environment (when supplied, a double-NUL-terminated block)
    // and all input strings live through CreateProcessW. No handles inherited.
    unsafe {
        if private {
            child.desktop = CreateDesktopW(
                name.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_READOBJECTS
                    | DESKTOP_WRITEOBJECTS
                    | DESKTOP_CREATEWINDOW
                    | DESKTOP_CREATEMENU
                    | DESKTOP_ENUMERATE,
                null(),
            );
            if child.desktop.is_null() {
                return Err(io::Error::last_os_error());
            }
            startup.lpDesktop = name.as_mut_ptr();
        }
        if environment
            .as_ref()
            .is_some_and(|block| !block.ends_with(&[0, 0]))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut info = PROCESS_INFORMATION::default();
        if CreateProcessW(
            wide(exe).as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            environment.map_or(null_mut(), |block| block.as_mut_ptr().cast()),
            wide(cwd).as_ptr(),
            &startup,
            &mut info,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(info.hThread);
        child.process = info.hProcess;
        Ok((child, info.dwProcessId))
    }
}
