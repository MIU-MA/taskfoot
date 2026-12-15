use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use taskfoot::{contracts::*, disk};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Start {
    schema_version: u32,
    pub run_id: Uuid,
    pub label: String,
    pub started_at: String,
    home: DirectoryId,
    pub temp: DirectoryId,
}

pub struct History {
    pub start: Start,
    pub tmp: PathBuf,
    pub report: Option<ReportV1>,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn plain(f: &File, dir: bool) -> io::Result<()> {
    let m = f.metadata()?;
    if m.is_dir() != dir
        || m.file_attributes()
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_RECALL_ON_OPEN)
            != 0
    {
        return Err(invalid());
    }
    Ok(())
}

// Keep the controlled directory chain stable only during a state transaction.
pub(crate) struct StateDir {
    pub(crate) path: PathBuf,
    _guards: Vec<File>,
}
impl StateDir {
    fn open(id: Uuid, create: bool) -> io::Result<Self> {
        let mut path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?);
        if !path.is_absolute() {
            return Err(invalid());
        }
        disk::directory_id(&path)?;
        let mut guards = vec![];
        for part in ["", "TaskFoot", "runs", &id.to_string()] {
            if !part.is_empty() {
                path.push(part);
                if create
                    && let Err(e) = fs::create_dir(&path)
                    && (e.kind() != io::ErrorKind::AlreadyExists
                        || part != "TaskFoot" && part != "runs")
                {
                    return Err(e);
                }
            }
            let f = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            plain(&f, true)?;
            guards.push(f);
        }
        Ok(Self {
            path,
            _guards: guards,
        })
    }
    pub(crate) fn read<T: DeserializeOwned>(&self, name: &str) -> io::Result<T> {
        let f = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))?;
        plain(&f, false)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file owns this live handle, and info is writable.
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
        {
            return Err(invalid());
        }
        let mut data = Vec::new();
        f.take(128 * 1024 * 1024 + 1).read_to_end(&mut data)?;
        if data.len() > 128 * 1024 * 1024 {
            return Err(invalid());
        }
        serde_json::from_slice(&data).map_err(|_| invalid())
    }
    pub(crate) fn publish(&self, name: &str, data: &impl Serialize) -> io::Result<()> {
        let staging = self.path.join(format!("{}.part", Uuid::new_v4()));
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(&staging)?;
        f.write_all(&serde_json::to_vec(data)?)?;
        f.sync_all()?;
        drop(f);
        // This pinned, validated drive path is the only input. Rust File
        // accepts long paths automatically, but MoveFileExW needs a verbatim
        // prefix even when only the random staging name exceeds MAX_PATH.
        let full = std::path::absolute(&self.path)?;
        let wide = |p: &Path| {
            r"\\?\"
                .encode_utf16()
                .chain(p.as_os_str().encode_wide())
                .chain([0])
                .collect::<Vec<_>>()
        };
        let from = wide(&full.join(staging.file_name().ok_or_else(invalid)?));
        let to = wide(&full.join(name));
        // SAFETY: both strings are NUL terminated. Same directory, never overwrite.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub fn begin(run_id: Uuid, label: String) -> io::Result<History> {
    let dir = StateDir::open(run_id, true)?;
    let tmp = dir.path.join("tmp");
    fs::create_dir(&tmp)?;
    fs::create_dir(dir.path.join("work"))?;
    let start = Start {
        schema_version: 1,
        run_id,
        label,
        started_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| invalid())?,
        home: disk::directory_id(&dir.path)?,
        temp: disk::directory_id(&tmp)?,
    };
    dir.publish("started.json", &start)?;
    Ok(History {
        start,
        tmp,
        report: None,
    })
}

pub fn save(start: &Start, r: &ReportV1) -> io::Result<()> {
    checked(start)?.publish("report.json", r)
}
pub(crate) fn checked(start: &Start) -> io::Result<StateDir> {
    let dir = StateDir::open(start.run_id, false)?;
    if disk::directory_id(&dir.path)? != start.home || dir.read::<Start>("started.json")? != *start
    {
        return Err(invalid());
    }
    Ok(dir)
}

pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|s| !s.is_empty() && s != "..")
}

pub(crate) fn code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
}

// Validate before rendering, especially when history was edited outside TaskFoot.
fn valid_report(r: &ReportV1) -> bool {
    let scan = &r.scan;
    let process = &r.process;
    let reviewed = scan
        .findings
        .iter()
        .try_fold(0u64, |sum, f| sum.checked_add(f.bytes));
    scan.balanced()
        && reviewed == Some(scan.review_bytes)
        && (!scan.complete || scan.skipped_entries == 0)
        && (r.status != Status::Complete
            || (scan.complete
                && process.coverage == Coverage::Job
                && process.remaining.is_some()
                && process.exit_code.is_some()
                && process.cpu_ms.is_some()
                && process.peak_commit_bytes.is_some()
                && process.observed_after_ms.is_some()))
        && (process.coverage != Coverage::Unavailable
            || (process.remaining.is_none()
                && process.cpu_ms.is_none()
                && process.peak_commit_bytes.is_none()))
        && process.remaining.iter().flatten().all(|p| {
            p.name
                .as_deref()
                .is_none_or(|n| valid_path(n) && !n.contains('/'))
        })
        && r.holds
            .iter()
            .chain(&scan.warnings)
            .chain(&process.warnings)
            .all(|w| code(w))
        && scan.findings.iter().all(|f| {
            valid_path(&f.path)
                && code(&f.reason)
                && f.modified_at
                    .as_ref()
                    .is_none_or(|s| OffsetDateTime::parse(s, &Rfc3339).is_ok())
        })
        && scan
            .protections
            .iter()
            .all(|p| valid_path(&p.path) && code(&p.reason))
}

pub(crate) fn registration(id: Uuid) -> io::Result<(StateDir, Start)> {
    let dir = StateDir::open(id, false)?;
    let start: Start = dir.read("started.json")?;
    if start.schema_version != 1
        || start.run_id != id
        || start.label.is_empty()
        || start.label.len() > 256
        || start.label.contains(['\\', '/', ':'])
        || start.label.chars().any(char::is_control)
        || start.home != disk::directory_id(&dir.path)?
        || OffsetDateTime::parse(&start.started_at, &Rfc3339).is_err()
    {
        return Err(invalid());
    }
    Ok((dir, start))
}

pub fn load(id: Uuid) -> io::Result<History> {
    let (dir, start) = registration(id)?;
    let report = match dir.read::<ReportV1>("report.json") {
        Ok(r) => {
            if r.schema_version != 1
                || r.run_id != id
                || r.label != start.label
                || r.started_at != start.started_at
                || r.scan.scope != Scope::RunTemp
                || !valid_report(&r)
            {
                return Err(invalid());
            }
            Some(r)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    Ok(History {
        start,
        tmp: dir.path.join("tmp"),
        report,
    })
}

pub(crate) fn list_ids() -> io::Result<Vec<Uuid>> {
    let mut path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?);
    if !path.is_absolute() {
        return Err(invalid());
    }
    disk::directory_id(&path)?;
    path.push("TaskFoot");
    path.push("runs");
    match disk::directory_id(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
        _ => {}
    }
    let mut ids = Vec::new();
    for entry in fs::read_dir(&path)? {
        let entry = entry?;
        let raw = entry.file_name();
        let Some(name) = raw.to_str() else { continue };
        if let Ok(id) = Uuid::parse_str(name)
            && id.to_string() == name
        {
            ids.push(id)
        }
    }
    Ok(ids)
}

pub fn measure(h: &History) -> Result<ScanResult, &'static str> {
    let matches = || disk::directory_id(&h.tmp).is_ok_and(|id| id == h.start.temp);
    if !matches() {
        return Err("identity_changed");
    }
    let mut s = disk::scan(&h.tmp, Budget::default()).map_err(|_| "scan_failed")?;
    if !matches() {
        return Err("identity_changed");
    }
    s.scope = Scope::RunTemp;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_impossible_totals_and_external_paths() {
        let mut report: ReportV1 =
            serde_json::from_str(include_str!("../../fixtures/contracts/report-v1.json")).unwrap();
        assert!(valid_report(&report));
        let prior = report.scan.findings[0].bytes;
        report.scan.findings[0].bytes = u64::MAX;
        assert!(!valid_report(&report));
        report.scan.findings[0].bytes = prior;
        for path in [
            r"C:\private",
            "../escape",
            "//escape",
            "dir/../secret",
            "a:b",
        ] {
            report.scan.findings[0].path = path.to_owned();
            assert!(!valid_report(&report));
        }
    }
    #[test]
    fn job_failure_is_partial_without_losing_the_exit_code() {
        let fixture: ReportV1 =
            serde_json::from_str(include_str!("../../fixtures/contracts/report-v1.json")).unwrap();
        let id = DirectoryId {
            volume: 1,
            file_id: [1; 16],
        };
        let start = Start {
            schema_version: 1,
            run_id: fixture.run_id,
            label: fixture.label,
            started_at: fixture.started_at,
            home: id,
            temp: id,
        };
        let process = RunObservation {
            exit_code: Some(7),
            coverage: Coverage::Unavailable,
            cpu_ms: None,
            peak_commit_bytes: None,
            observed_after_ms: None,
            remaining: None,
            warnings: vec!["job_unavailable".into()],
        };
        let report = crate::report::assemble(&start, process, 7, fixture.scan);
        assert!(valid_report(&report));
        assert_eq!(report.status, Status::Partial);
        assert_eq!(report.holds, ["unknown_processes"]);
        assert_eq!(report.process.exit_code, Some(7));
    }
}
