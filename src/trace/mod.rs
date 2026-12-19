//! Bounded task-local samples. Never a source of authorization for quarantine.
//! Process identity is established while the job is open. No history reader
//! opens a process by a recorded PID.
mod analysis;
mod capture;
mod live;
mod output;
mod storage;
#[cfg(test)]
mod tests;

pub use analysis::{Signal, Summary, Trend};
pub(crate) use capture::Recorder;
pub(crate) use output::for_history;
pub(crate) use output::run;
pub use output::{Resources, inspect, render, warning};
pub use storage::{Directories, DirectoryTrend, Usage};

use crate::{
    contracts::{Budget, DirectoryId},
    disk, ledger, store,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::Path,
};
use uuid::Uuid;

const FILE: &str = "trace.json";
// Version 2 keeps numeric directory composition, never relative file names.
const TRACE_VERSION: u32 = 2;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_MEMBERS: usize = 64;
const MAX_IDENTITIES: usize = 1024;
const MAX_POINTS: usize = 128;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub instance: u32,
    pub pid: u32,
    pub name: Option<String>,
    pub private_bytes: u64,
    pub working_set_bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    pub process_count: usize,
    pub private_bytes: Option<u64>,
    pub working_set_sum_bytes: Option<u64>,
    pub processes: Vec<Member>,
}
impl Memory {
    fn new(total: usize, processes: Vec<Member>) -> Self {
        let sum = |get: fn(&Member) -> u64| {
            if total != processes.len() {
                return None;
            }
            processes
                .iter()
                .try_fold(0_u64, |s, p| s.checked_add(get(p)))
        };
        Self {
            process_count: total,
            private_bytes: sum(|p| p.private_bytes),
            working_set_sum_bytes: sum(|p| p.working_set_bytes),
            processes,
        }
    }
    pub fn complete(&self) -> bool {
        self.private_bytes.is_some() && self.working_set_sum_bytes.is_some()
    }
}

/// Only exact totals are presented for comparison. A partial scan, a changed
/// identity or an unavailable allocation must never look like a decrease.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub logical_bytes: Option<u64>,
    pub allocated_bytes: Option<u64>,
    pub temp_bytes: Option<u64>,
    pub work_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breakdown: Option<Directories<Usage<u64>>>,
    pub shared: bool,
    pub warnings: Vec<String>,
}

impl Disk {
    fn unknown(code: &str) -> Self {
        Self {
            warnings: vec![code.to_owned()],
            ..Default::default()
        }
    }
    pub fn complete(&self) -> bool {
        self.logical_bytes.is_some() && self.allocated_bytes.is_some()
    }
    fn valid(&self, version: u32) -> bool {
        let expect_split = version >= 2 && !self.shared && self.logical_bytes.is_some();
        if self.warnings.len() > 48
            || !self.warnings.iter().all(|s| store::code(s))
            || self.breakdown.is_some() != expect_split
            || self
                .breakdown
                .as_ref()
                .is_some_and(|dirs| !dirs.valid(self))
        {
            return false;
        }
        match self.logical_bytes {
            None => {
                self.allocated_bytes.is_none()
                    && self.temp_bytes.is_none()
                    && self.work_bytes.is_none()
                    && !self.warnings.is_empty()
            }
            Some(_) if self.shared => self.temp_bytes.is_none() && self.work_bytes.is_none(),
            Some(n) => self
                .temp_bytes
                .zip(self.work_bytes)
                .is_some_and(|(a, b)| a.checked_add(b) == Some(n)),
        }
    }
}

/// Opt-in details kept separate from the serializable time series.
#[derive(Serialize)]
pub struct FileRanking {
    pub limit: usize,
    pub order: &'static str,
    pub files: Option<Vec<disk::RankedFile>>,
}

fn disk_sample(
    path: &Path,
    ids: [DirectoryId; 3],
    budget: Budget,
    progress: Option<&disk::Progress>,
    ranking: Option<&mut FileRanking>,
) -> Disk {
    let limit = ranking.as_ref().map_or(0, |r| r.limit);
    let (data, files) = match disk::run_storage(path, ids, budget, progress, limit) {
        Ok(v) => v,
        Err(e) => {
            return Disk::unknown(match e.kind() {
                io::ErrorKind::InvalidData | io::ErrorKind::NotFound => "identity_changed",
                io::ErrorKind::Interrupted => "cancelled",
                io::ErrorKind::PermissionDenied => "permission_denied",
                _ => "scan_failed",
            });
        }
    };
    if !data.scan.complete {
        let mut s = Disk::unknown("incomplete_scan");
        s.warnings.extend(data.scan.warnings);
        return s;
    }
    let usage = |n: &str, id: DirectoryId| {
        data.space
            .iter()
            .find(|r| r.path == n && r.identity == id && r.kind == "directory")
            .map(Usage::from)
    };
    let (Some(temp), Some(work)) = (usage("tmp", ids[1]), usage("work", ids[2])) else {
        return Disk::unknown("identity_changed");
    };
    let shared = data
        .scan
        .protections
        .iter()
        .any(|p| p.reason == "shared_file");
    let mut warnings = Vec::new();
    if shared {
        warnings.push("linked_storage".into())
    }
    if data.stats.allocated_bytes.is_none() {
        warnings.push("allocation_unavailable".into())
    }
    let sample = Disk {
        logical_bytes: Some(data.scan.logical_bytes),
        allocated_bytes: data.stats.allocated_bytes,
        temp_bytes: (!shared).then_some(temp.logical_bytes),
        work_bytes: (!shared).then_some(work.logical_bytes),
        breakdown: (!shared).then_some(Directories { temp, work }),
        shared,
        warnings,
    };
    if sample.valid(TRACE_VERSION) {
        if sample.complete()
            && let Some(result) = ranking
        {
            result.files = Some(files);
        }
        sample
    } else {
        Disk::unknown("incomplete_scan")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub after_exit: bool,
    /// A discarded interval is not continuous evidence.
    pub gap_before: bool,
    /// Relative to start while running, relative to root exit afterwards.
    pub offset_ms: u64,
    pub memory: Option<Memory>,
    pub disk: Disk,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub schema_version: u32,
    #[serde(default)]
    pub provisional: bool,
    pub run_id: Uuid,
    pub root_elapsed_ms: u64,
    pub watch_seconds: u64,
    pub coarsened: bool,
    pub sampler_failed: bool,
    pub points: Vec<Point>,
}

impl Trace {
    fn valid(&self) -> bool {
        if !matches!(self.schema_version, 1 | TRACE_VERSION)
            || !(self.watch_seconds == 0 || (2..=3600).contains(&self.watch_seconds))
            || self.points.is_empty()
            || self.points.len() > MAX_POINTS
        {
            return false;
        }
        let mut previous = None;
        let mut known = HashMap::new();
        for p in &self.points {
            if !p.disk.valid(self.schema_version)
                || (p.gap_before && (!self.coarsened || previous.is_none()))
                || (!p.after_exit && p.offset_ms > self.root_elapsed_ms)
                || (p.after_exit
                    && (p.offset_ms < if self.watch_seconds == 0 { 0 } else { 2000 }
                        || self.root_elapsed_ms.checked_add(p.offset_ms).is_none()))
                || previous.is_some_and(|v| v >= (p.after_exit, p.offset_ms))
            {
                return false;
            }
            previous = Some((p.after_exit, p.offset_ms));
            if let Some(m) = &p.memory {
                if m.processes.len() > MAX_MEMBERS
                    || m.process_count < m.processes.len()
                    || m.process_count > 1 << 20
                {
                    return false;
                }
                let mut pids = HashSet::new();
                let mut ids = HashSet::new();
                for entry in &m.processes {
                    if entry.instance == 0
                        || entry.instance > MAX_IDENTITIES as u32
                        || entry.pid == 0
                        || !ids.insert(entry.instance)
                        || !pids.insert(entry.pid)
                        || entry.name.as_ref().is_some_and(|s| {
                            s.len() > 128
                                || !disk::valid_location(s)
                                || !crate::contracts::safe_display(s)
                        })
                        || known
                            .insert(entry.instance, entry.pid)
                            .is_some_and(|v| v != entry.pid)
                    {
                        return false;
                    }
                }
                let check = Memory::new(m.process_count, m.processes.clone());
                if check.private_bytes != m.private_bytes
                    || check.working_set_sum_bytes != m.working_set_sum_bytes
                {
                    return false;
                }
            }
        }
        self.points.last().is_some_and(|p| {
            p.after_exit || (self.provisional && p.offset_ms == self.root_elapsed_ms)
        })
    }
    pub fn complete(&self) -> bool {
        !self.provisional
            && !self.sampler_failed
            && self
                .points
                .iter()
                .all(|p| p.memory.as_ref().is_some_and(Memory::complete) && p.disk.complete())
    }
    pub(crate) fn save(&self, start: &store::Start) -> io::Result<()> {
        let data = serde_json::to_vec(self)?;
        if self.provisional
            || self.run_id != start.run_id
            || !self.valid()
            || data.len() > MAX_BYTES
        {
            return Err(ledger::invalid());
        }
        store::checked(start)?.publish_bytes(FILE, &data, false)
    }
}

pub(crate) fn load(history: &store::History) -> io::Result<Option<Trace>> {
    read(history, MAX_BYTES)
}

/// The timeline intentionally omits process names, PIDs and per-sample data.
/// Bound the work on large histories. The selected task can still load a full trace.
pub(crate) fn preview(history: &store::History) -> Option<Preview> {
    let trace = preview_trace(history)?;
    let a = trace.summary();
    synopsis(&trace, &a)
}

pub(crate) fn preview_trace(history: &store::History) -> Option<Trace> {
    read(history, 128 * 1024)
        .ok()?
        .or_else(|| live::read(history, &live::active(history)?))
}

pub(crate) fn synopsis(trace: &Trace, a: &Summary) -> Option<Preview> {
    let last = trace.points.last()?;
    Some(Preview {
        provisional: trace.provisional,
        samples: a.samples,
        after_ms: a.last_after_ms,
        last_process_count: a.last_process_count,
        last_private_bytes: a.last_private_bytes,
        logical_bytes: last.disk.logical_bytes,
        allocated_bytes: last.disk.allocated_bytes,
        growing_at_end: a.growing_at_end,
        rising_floor_at_end: a.rising_floor_at_end,
        slow_rise_at_end: a.slow_rise_at_end,
        high_plateau_at_end: a.high_plateau_at_end,
        growth_before_exit: a.growth_before_exit,
        complete: trace.complete(),
    })
}

#[derive(Serialize)]
pub struct Preview {
    pub provisional: bool,
    pub samples: usize,
    pub after_ms: Option<u64>,
    pub last_process_count: Option<usize>,
    pub last_private_bytes: Option<u64>,
    pub logical_bytes: Option<u64>,
    pub allocated_bytes: Option<u64>,
    pub growing_at_end: usize,
    pub rising_floor_at_end: usize,
    pub slow_rise_at_end: usize,
    pub high_plateau_at_end: usize,
    pub growth_before_exit: bool,
    pub complete: bool,
}
impl Preview {
    pub fn state(&self) -> &'static str {
        match self.last_process_count {
            Some(_) if self.growing_at_end > 0 => "末次仍增长",
            Some(_) if self.rising_floor_at_end > 0 => "内存低位抬升",
            Some(_) if self.slow_rise_at_end > 0 => "内存缓慢抬升",
            Some(_) if self.high_plateau_at_end > 0 => "增长后高位趋稳",
            _ if self.provisional => "正在采样",
            Some(0) if self.growth_before_exit => "增长后退出",
            Some(0) if self.samples == 1 => "未见残留进程",
            Some(0) => "进程已退出",
            Some(_) => "末次仍运行",
            None => "进程未知",
        }
    }
}

fn read(history: &store::History, limit: usize) -> io::Result<Option<Trace>> {
    let Some(report) = &history.report else {
        return Ok(None);
    };
    match store::checked(&history.start)?.read_limited::<Trace>(FILE, limit) {
        Ok(trace)
            if trace.run_id == history.start.run_id
                && !trace.provisional
                && trace.root_elapsed_ms == report.elapsed_ms
                && trace.valid()
                && (report.process.coverage == crate::contracts::Coverage::Job
                    || trace.points.iter().all(|p| p.memory.is_none())) =>
        {
            Ok(Some(trace))
        }
        Ok(_) => Err(ledger::invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
