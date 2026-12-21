//! Positive evidence only: a readable executable path below the current
//! directory. No command lines, process history, PID or executable names
//! are retained. Unreadable processes cannot establish absence of users.
use super::Location;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    ProcessStatus::K32EnumProcesses,
    Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
};
pub(super) fn mark(rows: &mut [Location]) {
    let start = Instant::now();
    let mut pids = [0u32; 4096];
    let mut bytes = 0;
    // SAFETY: the initialized slice bounds the number of process IDs read.
    if unsafe { K32EnumProcesses(pids.as_mut_ptr(), size_of_val(&pids) as u32, &mut bytes) } == 0 {
        return;
    }
    let mut buf = vec![0u16; 32768];
    let paths: Vec<_> = rows
        .iter()
        .map(|r| r.path.as_ref().map(|p| p.to_string_lossy().to_lowercase()))
        .collect();
    for &pid in pids.iter().take(bytes as usize / size_of::<u32>()) {
        if start.elapsed() >= Duration::from_millis(350) {
            break;
        }
        // SAFETY: query-only access. Each successful OpenProcess transfers
        // exactly one handle to OwnedHandle, including on early continues.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            continue;
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut n = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buf.as_mut_ptr(), &mut n)
        } == 0
        {
            continue;
        }
        let Ok(image) = String::from_utf16(&buf[..n as usize]) else {
            continue;
        };
        let image = image.to_lowercase();
        for (path, row) in paths.iter().zip(rows.iter_mut()) {
            if path
                .as_ref()
                .is_some_and(|p| Path::new(&image).starts_with(p))
            {
                row.running = Some(true);
                row.advice = "有程序从这里运行，先保留，结束后复测";
            }
        }
    }
}
