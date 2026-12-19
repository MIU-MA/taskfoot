//! Launch only a trusted, matching GUI in these synthetic desktop checks.
//! A private desktop gets paint messages without switching input desktops.
use std::{
    ffi::OsStr,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{JobObjects::*, StationsAndDesktops::*, Threading::*},
    UI::WindowsAndMessaging::SW_HIDE,
};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

pub struct Child {
    pub desktop: HDESK,
    pub process: HANDLE,
    pub(super) job: OwnedHandle,
}

// The test desktop and its scratch profile must outlive the browser, not
// just the host window. This private job imposes no limits or termination
// policy. A timeout preserves the entire fixture for inspection.
impl Child {
    pub fn accounting(&self) -> io::Result<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: valid private job and exactly one writable output structure.
        if unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    pub fn wait_empty(&self) -> io::Result<()> {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if self.accounting()?.ActiveProcesses == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "测试进程组未在 30 秒内退出，保留样本",
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: immediately follows successful initialization. The backing
        // storage and job handle remain alive for this entire scope.
        unsafe { DeleteProcThreadAttributeList(self.0) }
    }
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
    // SAFETY: fresh, unnamed job with the default access descriptor.
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut child = Child {
        // SAFETY: exclusively owned on success, closed on every return path.
        job: unsafe { OwnedHandle::from_raw_handle(job) },
        desktop: null_mut(),
        process: null_mut(),
    };
    let mut startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOEXW>() as u32,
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
        // Associate at creation, so even an immediate child remains
        // observable after the original GUI process has exited.
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(list, 1, 0, &mut bytes) == 0 {
            return Err(io::Error::last_os_error());
        }
        let attributes = Attributes(list);
        if UpdateProcThreadAttribute(
            attributes.0,
            0,
            PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
            (&raw const job).cast(),
            size_of::<HANDLE>(),
            null_mut(),
            null(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let startup = STARTUPINFOEXW {
            StartupInfo: startup,
            lpAttributeList: attributes.0,
        };
        let mut info = PROCESS_INFORMATION::default();
        if CreateProcessW(
            wide(exe).as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
            environment.map_or(null_mut(), |block| block.as_mut_ptr().cast()),
            wide(cwd).as_ptr(),
            &startup.StartupInfo,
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
