use crate::contracts::{Coverage, Remaining, RunObservation};
use std::{
    ffi::OsString,
    io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::ERROR_MORE_DATA,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_PROCESS_ID_LIST,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
            JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation,
            QueryInformationJobObject,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

pub(super) struct Job(OwnedHandle);

impl Job {
    pub(super) fn new() -> Option<Self> {
        // Anonymous, non-inheritable, default limits. Closing this handle
        // leaves any surviving processes alone.
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        (!raw.is_null()).then(|| Self(unsafe { OwnedHandle::from_raw_handle(raw) }))
    }

    pub(super) fn assign(&self, process: &OwnedHandle) -> bool {
        unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) != 0 }
    }

    pub(super) fn observe(&self, after_ms: u64) -> RunObservation {
        let pids = self.pids();
        let cpu_ms = self.cpu_ms();
        let peak_commit_bytes = self.peak_commit_bytes();
        // Names are best effort. Keep the snapshot PID even if it exits
        // between the list query and the image query.
        let remaining = pids.map(|ids| {
            ids.into_iter()
                .map(|pid| Remaining {
                    pid,
                    name: self.name(pid),
                })
                .collect()
        });
        observation(after_ms, cpu_ms, peak_commit_bytes, remaining)
    }

    fn cpu_ms(&self) -> Option<u64> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: information classes match the writable structures and sizes.
        let ok = unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let user = u64::try_from(info.TotalUserTime).ok()?;
        let kernel = u64::try_from(info.TotalKernelTime).ok()?;
        Some(user.checked_add(kernel)? / 10_000)
    }

    fn peak_commit_bytes(&self) -> Option<u64> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let ok = unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            )
        };
        (ok != 0).then_some(info.PeakJobMemoryUsed as u64)
    }

    fn pids(&self) -> Option<Vec<u32>> {
        // Two DWORD counts followed by a variable-length ULONG_PTR array.
        const HEADER: usize = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList);
        const WORDS: usize = HEADER / size_of::<usize>();
        // Bound retries and allocation even if the job keeps growing.
        for shift in 4..=20 {
            let mut words = vec![0usize; WORDS + (1 << shift)];
            let bytes = size_of_val(words.as_slice()) as u32;
            // SAFETY: pointer-aligned, initialized backing storage includes
            // the header and at least the first PID for the entire query.
            let list = words.as_mut_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
            let ok = unsafe {
                QueryInformationJobObject(
                    self.0.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    list.cast(),
                    bytes,
                    null_mut(),
                )
            };
            if ok == 0 {
                if io::Error::last_os_error().raw_os_error() == Some(ERROR_MORE_DATA as i32) {
                    continue;
                }
                return None;
            }
            let header = unsafe { &*list };
            let count = header.NumberOfProcessIdsInList;
            if count < header.NumberOfAssignedProcesses {
                continue;
            }
            return words[WORDS..]
                .get(..count as usize)?
                .iter()
                .map(|&n| u32::try_from(n).ok())
                .collect();
        }
        None
    }

    fn name(&self, pid: u32) -> Option<String> {
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: OpenProcess gave us an owned handle. Check membership on
        // this same handle before reading the image in case the PID was reused.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut member = 0;
        if unsafe { IsProcessInJob(process.as_raw_handle(), self.0.as_raw_handle(), &mut member) }
            == 0
            || member == 0
        {
            return None;
        }
        let mut path = vec![0u16; 32_768];
        let mut len = path.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len)
        } == 0
        {
            return None;
        }
        let image = OsString::from_wide(path.get(..len as usize)?);
        Some(
            Path::new(&image)
                .file_name()?
                .to_string_lossy()
                .into_owned(),
        )
    }
}

fn observation(
    after_ms: u64,
    cpu_ms: Option<u64>,
    peak_commit_bytes: Option<u64>,
    remaining: Option<Vec<Remaining>>,
) -> RunObservation {
    let mut warnings = vec![];
    if remaining.is_none() {
        warnings.push("remaining_unavailable".into());
    }
    if cpu_ms.is_none() {
        warnings.push("cpu_unavailable".into());
    }
    if peak_commit_bytes.is_none() {
        warnings.push("peak_commit_unavailable".into());
    }
    RunObservation {
        exit_code: None,
        coverage: Coverage::Job,
        cpu_ms,
        peak_commit_bytes,
        observed_after_ms: Some(after_ms),
        remaining,
        warnings,
    }
}

#[cfg(test)]
#[test]
fn missing_metrics_are_independent() {
    let no_cpu = observation(2000, None, Some(42), Some(vec![]));
    assert_eq!(no_cpu.warnings, ["cpu_unavailable"]);
    assert!(no_cpu.cpu_ms.is_none());
    assert_eq!(no_cpu.peak_commit_bytes, Some(42));
    assert!(no_cpu.remaining.unwrap().is_empty());

    let no_memory = observation(2000, Some(0), None, Some(vec![]));
    assert_eq!(no_memory.warnings, ["peak_commit_unavailable"]);
    assert_eq!(no_memory.cpu_ms, Some(0));
    assert!(no_memory.peak_commit_bytes.is_none());
    assert!(no_memory.remaining.unwrap().is_empty());

    let no_pids = observation(2000, Some(7), Some(42), None);
    assert_eq!(no_pids.warnings, ["remaining_unavailable"]);
    assert!(no_pids.remaining.is_none());
    assert_eq!(no_pids.cpu_ms, Some(7));
    assert_eq!(no_pids.peak_commit_bytes, Some(42));
    assert_eq!(no_pids.coverage, Coverage::Job);
}
