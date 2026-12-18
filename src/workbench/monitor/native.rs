//! The visible Windows monitor only needs image names, identities and
//! counters. Keep no handles between refreshes, even for listed processes.
use super::{Reading, Snapshot, category};
use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, FILETIME, GetLastError, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        SystemInformation::{GetSystemTimeAsFileTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{
            ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetActiveProcessorGroupCount,
            GetProcessTimes, GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

const UNAVAILABLE: &str = "暂时读不到系统使用量，请刷新重试";
const TICKS_PER_SEC: f64 = 10_000_000.;

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}
#[derive(Clone, Copy)]
struct Times {
    total: u64,
    idle: u64,
}
impl Times {
    fn read() -> Option<Self> {
        let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
        // SAFETY: distinct, initialized FILETIME outputs. GetSystemTimes only
        // describes the calling group on machines with multiple groups.
        if unsafe {
            GetActiveProcessorGroupCount() != 1
                || GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0
        } {
            return None;
        }
        Some(Self {
            total: ticks(kernel) + ticks(user),
            idle: ticks(idle),
        })
    }
    fn load(self, old: Self) -> Option<f32> {
        let n = self.total.checked_sub(old.total)?;
        let work = n.checked_sub(self.idle.checked_sub(old.idle)?)?;
        (n != 0).then(|| (work as f64 * 100. / n as f64) as f32)
    }
}

#[derive(Clone, Copy)]
struct Counters {
    birth: u64,
    cpu: u64,
    bytes: u64,
}
fn counters(pid: u32, before: u64) -> Option<Counters> {
    let [mut birth, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    let mut mem = PROCESS_MEMORY_COUNTERS_EX::default();
    mem.cb = size_of_val(&mem) as u32;
    // SAFETY: OpenProcess transfers a fresh, limited-query handle. All output
    // values are fixed-size, and OwnedHandle closes even on an early return.
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return None;
        }
        let _guard = OwnedHandle::from_raw_handle(raw);
        if GetProcessTimes(raw, &mut birth, &mut exit, &mut kernel, &mut user) == 0
            || ticks(exit) != 0
            || ticks(birth) == 0
            || ticks(birth) > before
            || GetProcessMemoryInfo(raw, (&raw mut mem).cast(), mem.cb) == 0
        {
            return None;
        }
    }
    Some(Counters {
        birth: ticks(birth),
        cpu: ticks(kernel) + ticks(user),
        bytes: mem.WorkingSetSize as u64,
    })
}
fn changes(
    current: Counters,
    last: Option<&Counters>,
    elapsed: Option<Duration>,
    cores: usize,
) -> (Option<i128>, Option<f32>) {
    let Some((old, span)) = last.zip(elapsed).filter(|(prev, dt)| {
        prev.birth == current.birth && *dt < Duration::from_secs(8) && !dt.is_zero()
    }) else {
        return (None, None);
    };
    let diff = i128::from(current.bytes) - i128::from(old.bytes);
    let cpu = current.cpu.checked_sub(old.cpu).map(|ticks| {
        (ticks as f64 * 100. / (TICKS_PER_SEC * span.as_secs_f64() * cores.max(1) as f64))
            .clamp(0., 100.) as f32
    });
    (Some(diff), cpu)
}

#[derive(Default)]
pub(super) struct Sampler {
    previous: HashMap<u32, Counters>,
    times: Option<Times>,
    at: Option<Instant>,
}
impl Sampler {
    pub(super) fn read(&mut self, limit: usize) -> Result<Snapshot, String> {
        let now = Instant::now();
        let elapsed = self.at.map(|at| now.duration_since(at));
        let times = Times::read();
        let cpu = times
            .zip(self.times)
            .filter(|_| elapsed.is_some_and(|d| d < Duration::from_secs(8)))
            .and_then(|(t, old)| t.load(old));
        let mut status = MEMORYSTATUSEX::default();
        status.dwLength = size_of_val(&status) as u32;
        let mut before = FILETIME::default();
        // SAFETY: no thread, module or heap enumeration. The handle and
        // PROCESSENTRY32W are local to this call and never enter a snapshot.
        let (list, cores) = unsafe {
            if GlobalMemoryStatusEx(&mut status) == 0 {
                return Err(UNAVAILABLE.into());
            }
            let cores = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS);
            GetSystemTimeAsFileTime(&mut before);
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if raw == INVALID_HANDLE_VALUE {
                return Err(UNAVAILABLE.into());
            }
            (OwnedHandle::from_raw_handle(raw), cores.max(1) as usize)
        };
        let before = ticks(before);
        let mut item = PROCESSENTRY32W::default();
        item.dwSize = size_of_val(&item) as u32;
        let mut rows = vec![];
        let mut next = HashMap::new();
        let mut skipped = 0;
        // SAFETY: valid ToolHelp snapshot and a correctly sized entry.
        if unsafe { Process32FirstW(list.as_raw_handle(), &mut item) } == 0 {
            return Err(UNAVAILABLE.into());
        }
        loop {
            let pid = item.th32ProcessID;
            if let Some(n) = item.szExeFile.iter().position(|ch| *ch == 0)
                && n <= 150
                && let Ok(name) = String::from_utf16(&item.szExeFile[..n])
                && let Some(group) = category(&name)
            {
                if let Some(current) = counters(pid, before) {
                    let (delta, cpu) = changes(current, self.previous.get(&pid), elapsed, cores);
                    // The WebView compares PID + creation time. Epoch
                    // microseconds fit exactly in a JS Number.
                    let started = current.birth.saturating_sub(116_444_736_000_000_000) / 10;
                    let parent = item.th32ParentProcessID;
                    rows.push(Reading {
                        name,
                        group,
                        pid,
                        parent: (parent != 0).then_some(parent),
                        started,
                        bytes: current.bytes,
                        cpu,
                        delta,
                    });
                    next.insert(pid, current);
                } else {
                    skipped += 1;
                }
            }
            // SAFETY: the same borrowed snapshot and entry are still alive.
            unsafe {
                if Process32NextW(list.as_raw_handle(), &mut item) == 0 {
                    if GetLastError() != ERROR_NO_MORE_FILES {
                        return Err(UNAVAILABLE.into());
                    }
                    break;
                }
            }
        }
        self.previous = next;
        self.at = Some(now);
        self.times = times;
        let sum = rows.iter().map(|r| u128::from(r.bytes)).sum();
        let count = rows.len();
        rows.sort_unstable_by_key(|p| (std::cmp::Reverse(p.bytes), p.pid));
        rows.truncate(limit.min(2048));
        Ok(Snapshot {
            rows,
            count,
            sum,
            skipped,
            total: status.ullTotalPhys,
            used: status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
            cpu,
            cores,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_use_all_cores_and_ignore_reuse_and_suspend() {
        let last = Counters {
            birth: 1,
            cpu: 1,
            bytes: 100,
        };
        let current = Counters {
            birth: 1,
            cpu: 10_000_001,
            bytes: 60,
        };
        let read = |p, t| changes(p, Some(&last), Some(Duration::from_secs(t)), 4);
        assert_eq!(read(current, 2), (Some(-40), Some(12.5)));
        assert_eq!(
            read(
                Counters {
                    birth: 2,
                    ..current
                },
                2
            ),
            (None, None)
        );
        assert_eq!(read(current, 8), (None, None));
        assert_eq!(read(current, 0), (None, None));
        let old = Times {
            total: 1000,
            idle: 100,
        };
        assert_eq!(
            Times {
                total: 1100,
                idle: 175
            }
            .load(old),
            Some(25.)
        );
        assert_eq!(old.load(old), None);
        assert_eq!(
            Times {
                total: 1100,
                idle: 260
            }
            .load(old),
            None
        );
    }
}
