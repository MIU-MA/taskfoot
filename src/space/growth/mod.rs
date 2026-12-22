//! Short event observations. Only data collected from a fresh, trusted root
//! can become a location. The journal has no commands, user labels or paths.
mod sample;
mod summary;

use super::*;
use crate::{ledger::Source, store::StateDir};
use sha2::{Digest, Sha256};
use std::io::Write;
pub(super) use summary::Today;
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTimeEx};

const MAX_BYTES: usize = 2 * 1024 * 1024;
const LIMIT: usize = 96;
const DAY_MS: i64 = 86_400_000;

fn local_time(ms: i64) -> SYSTEMTIME {
    let time = time::OffsetDateTime::from_unix_timestamp(ms / 1000)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let utc = SYSTEMTIME {
        wYear: time.year() as u16,
        wMonth: time.month() as u16,
        wDay: time.day() as u16,
        wHour: time.hour() as u16,
        wMinute: time.minute() as u16,
        wSecond: time.second() as u16,
        ..Default::default()
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: both buffers are live, null selects the machine's current zone.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) } == 0 {
        return utc;
    }
    local
}
fn local_day(ms: i64) -> String {
    let t = local_time(ms);
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Start,
    End,
    Refresh,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Area {
    Codex,
    Claude,
    Docker,
    DockerUpdate,
    CodeUpdate,
    Node,
    Npm,
    Pip,
    OrcaLogs,
    Review,
    Build,
    Dependencies,
}

impl Area {
    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex 会话",
            Self::Claude => "Claude 本地环境",
            Self::Docker => "Docker 虚拟盘",
            Self::DockerUpdate => "Docker 更新包",
            Self::CodeUpdate => "VS Code 更新包",
            Self::Node => "Node 编译缓存",
            Self::Npm => "npm 缓存",
            Self::Pip => "pip 缓存",
            Self::OrcaLogs => "Orca 日志",
            Self::Review => "审查副本",
            Self::Build => "构建副本",
            Self::Dependencies => "依赖副本",
        }
    }
    fn temporary(self) -> bool {
        matches!(self, Self::Review | Self::Build | Self::Dependencies)
    }
}

// Name patterns are hints only. A copy's size, flags and identity still come
// from the scanner. Never infer ownership or eligibility for removal.
pub(super) fn development_copy(name: &str) -> bool {
    family(name).is_some()
}
pub(super) fn family(name: &str) -> Option<Area> {
    let lower = name.to_ascii_lowercase();
    let parts = || lower.split(['-', '_', '.', ' ']);
    let numbered = |s: &str, key: &str| {
        s.strip_prefix(key)
            .is_some_and(|tail| tail.is_empty() || tail.as_bytes()[0].is_ascii_digit())
    };
    if parts().any(|p| numbered(p, "review")) {
        Some(Area::Review)
    } else if lower == "node_modules"
        || lower.starts_with("node_modules-")
        || parts().any(|p| numbered(p, "deps") || p == "dependencies")
    {
        Some(Area::Dependencies)
    } else if parts().any(|p| numbered(p, "build") || p == "target" || p == "dist") {
        Some(Area::Build)
    } else {
        None
    }
}
fn fingerprint(name: &str) -> [u8; 16] {
    let mut result = [0; 16];
    result.copy_from_slice(&Sha256::digest(name.as_bytes())[..16]);
    result
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reading {
    area: Area,
    drive: char,
    id: DirectoryId,
    name: Option<[u8; 16]>,
    bytes: u64,
    logical: u64,
    complete: bool,
    shared: bool,
    protected: bool,
}
impl Reading {
    fn exact(&self) -> bool {
        self.complete && !self.shared
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sample {
    time: i64,
    day: String,
    phase: Phase,
    source: Option<Source>,
    run_id: Option<Uuid>,
    drive: char,
    serial: u64,
    free: u64,
    temp: Option<DirectoryId>,
    limited: bool,
    rows: Vec<Reading>,
}

impl Sample {
    fn valid(&self) -> bool {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        self.time > 0
            && self.time <= now_ms()
            && self.day.len() == 10
            && self.day.bytes().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
            && self.drive.is_ascii_uppercase()
            && self.run_id.is_some() == (self.phase != Phase::Refresh)
            && self.run_id.is_some() == self.source.is_some()
            && self.temp.is_none_or(|id| id.file_id != [0; 16])
            && self.rows.len() <= 20
            && self.rows.iter().all(|r| {
                r.drive.is_ascii_uppercase()
                    && r.id.file_id != [0; 16]
                    && ids.insert(r.id)
                    && names.insert((r.area, r.name))
                    && r.area.temporary() == r.name.is_some()
                    && (r.name.is_none() || self.temp.is_some_and(|t| t.volume == r.id.volume))
            })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    schema_version: u8,
    home: DirectoryId,
    samples: Vec<Sample>,
    trimmed_day: Option<String>,
}

impl Book {
    fn load(dir: &StateDir) -> io::Result<Self> {
        let home = disk::directory_id(&dir.path)?;
        let data: Self = match retry_sharing(Duration::from_millis(40), || {
            dir.read_limited(GROWTH_FILE, MAX_BYTES)
        }) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self {
                schema_version: GROWTH_VERSION,
                home,
                samples: vec![],
                trimmed_day: None,
            },
            Err(e) => return Err(e),
        };
        let mut keys = HashSet::new();
        if data.home != home
            || data.schema_version != GROWTH_VERSION
            || data.samples.len() > LIMIT
            || !data
                .samples
                .windows(2)
                .all(|pair| pair[0].time <= pair[1].time)
            || data
                .samples
                .iter()
                .any(|p| !p.valid() || p.run_id.is_some_and(|id| !keys.insert((id, p.phase))))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(data)
    }

    fn append(&mut self, sample: Sample) -> bool {
        if sample.run_id.is_some()
            && self
                .samples
                .iter()
                .any(|s| s.run_id == sample.run_id && s.phase == sample.phase)
        {
            return false;
        }
        self.samples.push(sample);
        self.samples.sort_by_key(|s| s.time);
        let newest = self.samples.last().unwrap();
        let cutoff = newest.time.saturating_sub(7 * DAY_MS);
        let day = newest.day.clone();
        self.samples.retain(|s| s.time >= cutoff);
        while self.samples.len() > LIMIT {
            // Keep the first reading today even during a burst of events.
            let index = usize::from(self.samples[0].day == day);
            self.samples.remove(index);
            if index == 1 {
                self.trimmed_day = Some(day.clone());
            }
        }
        true
    }
}

fn read() -> io::Result<Option<Book>> {
    match StateDir::space(false) {
        Ok(dir) => Book::load(&dir).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn publish(sample: Sample) -> io::Result<Book> {
    if !sample.valid() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let dir = StateDir::space(true)?;
    // Scan outside this critical section. Always merge against the current
    // generation so simultaneous hooks cannot roll back each other's events.
    let _lock = write_lock(&dir)?;
    let mut book = Book::load(&dir)?;
    if book.append(sample) {
        let data = serde_json::to_vec(&book)?;
        if data.len() > MAX_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // A read-only command can briefly hold a no-delete reader. Retry
        // publication under the lock without rescanning or dropping events.
        retry_sharing(Duration::from_millis(60), || {
            dir.publish_bytes(GROWTH_FILE, &data, true)
        })?;
    }
    Ok(book)
}

// A missing drive, contention or a damaged optional history must not change
// the command's exit code or a host's decision about a prompt.
pub(crate) fn event(run_id: Uuid, source: Source, finished: bool) {
    if std::env::var_os("TASKFOOT_GROWTH").is_some_and(|v| v == "0") {
        return;
    }
    let phase = if finished { Phase::End } else { Phase::Start };
    if let Some(s) = sample::quick(run_id, source, phase) {
        if let Err(err) = publish(s) {
            let reason = if matches!(err.raw_os_error(), Some(32 | 33)) {
                "记录正被占用"
            } else {
                "记录不可读或无法写入"
            };
            let _ = writeln!(io::stderr(), "TaskFoot 今日账单未保存本次采样，{reason}。");
        }
    } else {
        let _ = writeln!(io::stderr(), "TaskFoot 今日账单未取得系统盘读数。");
    }
}

pub(super) fn attach(report: &mut Report, extra: Option<Sample>, progress: &Progress) {
    if report.scope == "folder" {
        return;
    }
    let mut book = match read() {
        Ok(b) => b,
        Err(_) => {
            report.warn("growth_unavailable");
            return;
        }
    };
    let mut preview = None;
    if let Some(s) = extra {
        if report.saved && !progress.cancelled() {
            match publish(s) {
                Ok(b) => book = Some(b),
                Err(_) => report.warn("growth_write_failed"),
            }
        } else {
            preview = Some(s);
        }
    }
    let points = book.as_ref().map_or(&[][..], |b| b.samples.as_slice());
    let mut samples: Vec<_> = points
        .iter()
        .filter(|p| p.time <= report.observed_at_ms && report.observed_at_ms - p.time <= 7 * DAY_MS)
        .collect();
    samples.extend(preview.as_ref());
    if matches!(report.scope, "drives" | "today") {
        if let Some(root) = sample::temporary_root()
            && disk::directory_id(&root).is_ok()
        {
            let mut bin = recycle::inspect(&root, progress);
            report.bin_complete = !bin.partial;
            report.copy_bin =
                summary::recycled(&root, &mut bin, &samples, report.observed_at_ms, progress);
        }
    } else {
        report.bin_complete = report.recycled.as_ref().is_some_and(|b| !b.partial);
    }
    report.today = Some(summary::build(
        &samples,
        report,
        book.as_ref().and_then(|b| b.trimmed_day.as_deref()),
        preview.is_some(),
    ));
}

pub(super) use sample::{discovery_temp, refresh};
pub(super) use summary::CopyBin;

pub(super) fn annotate(
    root: &Path,
    bin: &mut recycle::Recycled,
    now: i64,
    progress: &Progress,
) -> Vec<CopyBin> {
    let saved = read().ok().flatten();
    let points = saved.as_ref().map_or(&[][..], |b| b.samples.as_slice());
    let samples = points
        .iter()
        .filter(|p| p.time <= now && now - p.time <= 7 * DAY_MS)
        .collect::<Vec<_>>();
    summary::recycled(root, bin, &samples, now, progress)
}
