//! Memory of our test window and the children verified by Group::observe.
//! Both short and long tests use the same counters and completeness rule.
use super::{Group, check, test_desktop, ticks};
use std::{io, os::windows::io::AsRawHandle};
use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE, WAIT_TIMEOUT},
    System::{
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
        },
        Threading::{GetProcessTimes, WaitForSingleObject},
    },
};

#[derive(Clone, Copy, Default)]
pub(super) struct Usage {
    pub working_set: u64,
    pub private: u64,
    pub private_working_set: Option<u64>,
    pub cpu: u64,
}

impl Usage {
    fn add(&mut self, other: Self) {
        self.working_set += other.working_set;
        self.private += other.private;
        self.private_working_set = self
            .private_working_set
            .zip(other.private_working_set)
            .map(|(a, b)| a + b);
        self.cpu += other.cpu;
    }

    pub fn resident(&self) -> String {
        self.private_working_set.map_or_else(
            || "未知".to_string(),
            |v| format!("{:.2} MiB", v as f64 / 1048576.),
        )
    }
}

pub(super) struct Reading {
    pub born: u64,
    pub peak: u64,
    pub usage: Usage,
}

fn private_resident(m: &PROCESS_MEMORY_COUNTERS_EX2) -> Option<u64> {
    // Older PSAPI implementations may only populate the EX prefix even
    // when a larger output buffer is accepted. Zero is a valid measurement.
    (m.cb as usize == size_of_val(m) && m.PrivateWorkingSetSize <= m.WorkingSetSize)
        .then_some(m.PrivateWorkingSetSize as u64)
}

pub(super) fn read(handle: HANDLE) -> io::Result<Reading> {
    let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
        PrivateWorkingSetSize: usize::MAX,
        ..Default::default()
    };
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: borrowed original process handle. Each writable output matches
    // the requested structure. Reject a measurement spanning process exit.
    unsafe {
        let (working_set, private, peak, private_working_set) =
            if GetProcessMemoryInfo(handle, (&raw mut m).cast(), size_of_val(&m) as u32) != 0 {
                (
                    m.WorkingSetSize,
                    m.PrivateUsage,
                    m.PeakWorkingSetSize,
                    private_resident(&m),
                )
            } else {
                let mut ex = PROCESS_MEMORY_COUNTERS_EX::default();
                if GetProcessMemoryInfo(handle, (&raw mut ex).cast(), size_of_val(&ex) as u32) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                (
                    ex.WorkingSetSize,
                    ex.PrivateUsage,
                    ex.PeakWorkingSetSize,
                    None,
                )
            };
        if GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) == 0 {
            return Err(io::Error::last_os_error());
        }
        check(ticks(end) == 0, "采样时进程退出")?;
        Ok(Reading {
            born: ticks(start),
            peak: peak as u64,
            usage: Usage {
                working_set: working_set as u64,
                private: private as u64,
                private_working_set,
                cpu: ticks(kernel) + ticks(user),
            },
        })
    }
}

// Query just the benchmark's private job, including nested WebView jobs.
// A stale parent PID in the system process table is not a membership test.
pub(super) fn members(child: &test_desktop::Child) -> io::Result<Vec<u32>> {
    use windows_sys::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_PROCESS_ID_LIST, JobObjectBasicProcessIdList, QueryInformationJobObject,
    };
    const HEADER: usize =
        std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) / size_of::<usize>();
    // Our GUI normally has fewer than ten members. Do not accept a
    // truncated list if a future runtime exceeds this bounded buffer.
    let mut words = [0usize; HEADER + 256];
    let ptr = words.as_mut_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
    // SAFETY: the initialized handle-sized buffer covers the fixed header
    // and the variable-length PID array, with the required alignment.
    unsafe {
        if QueryInformationJobObject(
            child.job.as_raw_handle(),
            JobObjectBasicProcessIdList,
            ptr.cast(),
            size_of_val(&words) as u32,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: header is initialized, and ids below are bounded by words.
    let header = unsafe { &*ptr };
    let count = header.NumberOfProcessIdsInList as usize;
    check(
        count == header.NumberOfAssignedProcesses as usize && count <= words.len() - HEADER,
        "未能读取完整的测试作业成员",
    )?;
    let mut ids = words[HEADER..HEADER + count]
        .iter()
        .map(|n| u32::try_from(*n).map_err(|_| io::ErrorKind::InvalidData.into()))
        .collect::<io::Result<Vec<_>>>()?;
    ids.sort_unstable();
    check(
        ids.first().is_none_or(|id| *id != 0) && ids.windows(2).all(|pair| pair[0] != pair[1]),
        "测试作业成员无效",
    )?;
    Ok(ids)
}

impl Group {
    pub fn measure(&self, host: &Reading) -> (Usage, usize) {
        let mut sum = host.usage;
        let mut sampled = 1;
        for child in &self.children {
            if let Ok(item) = read(child.as_raw_handle()) {
                sum.add(item.usage);
                sampled += 1;
            }
        }
        (sum, sampled)
    }

    pub fn count(&self) -> usize {
        self.members.len()
    }

    fn same_group(&self, sampled: usize, active: u32, now: &[u32]) -> bool {
        sampled == self.count() && sampled == active as usize && now == self.members
    }

    pub fn complete(&self, sampled: usize, active: u32, child: &test_desktop::Child) -> bool {
        // A replacement can keep the count unchanged. Check the actual
        // member list again, and that the handles from the first read
        // have not signalled, before trusting either the sums or a wait.
        let Ok(now) = members(child) else {
            return false;
        };
        self.same_group(sampled, active, &now) && self.children.len()+1 == sampled
            // SAFETY: original handles, retained for this entire check.
            && unsafe {WaitForSingleObject(child.process,0)==WAIT_TIMEOUT &&
                self.children.iter().all(|h| WaitForSingleObject(h.as_raw_handle(),0)==WAIT_TIMEOUT)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_extension_is_not_zero_or_a_partial_total() {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            WorkingSetSize: 1024,
            ..Default::default()
        };
        assert_eq!(private_resident(&m), None);
        m.cb = size_of_val(&m) as u32;
        m.PrivateWorkingSetSize = usize::MAX;
        assert_eq!(private_resident(&m), None);
        m.PrivateWorkingSetSize = 0;
        assert_eq!(private_resident(&m), Some(0));
        m.PrivateWorkingSetSize = 768;
        let mut reading = Usage {
            private_working_set: private_resident(&m),
            ..Default::default()
        };
        reading.add(reading);
        assert_eq!(reading.private_working_set, Some(1536));
        reading.add(Usage::default());
        assert_eq!(reading.private_working_set, None);
    }

    #[test]
    fn require_both_counts_even_for_a_single_window() {
        let group = Group {
            members: vec![3, 9],
            threads: 1,
            children: vec![],
        };
        assert!(group.same_group(2, 2, &[3, 9]));
        assert!(!group.same_group(1, 2, &[3, 9]));
        assert!(!group.same_group(2, 1, &[3, 9]));
        assert!(!group.same_group(1, 1, &[3]));
        assert!(!group.same_group(2, 2, &[3, 10]));
        assert!(!group.same_group(2, 2, &[3, 9, 11]));
    }
}
