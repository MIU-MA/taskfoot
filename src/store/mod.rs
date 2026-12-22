use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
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
    pub(crate) home: DirectoryId,
    pub temp: DirectoryId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) guard: Option<crate::guard::Binding>,
}

impl Start {
    pub(crate) fn data_id(&self) -> DirectoryId {
        self.guard
            .as_ref()
            .and_then(|g| g.location.as_ref())
            .map_or(self.home, |s| s.home)
    }

    pub(crate) fn data_path(&self, dir: &StateDir) -> io::Result<PathBuf> {
        match self.guard.as_ref().and_then(|g| g.location.as_ref()) {
            Some(s) => crate::guard::data_path(s, self.run_id),
            None => Ok(dir.path.clone()),
        }
    }

    pub(crate) fn pin_data(&self, dir: &StateDir) -> io::Result<disk::selection::Pinned> {
        if let Some(s) = self.guard.as_ref().and_then(|g| g.location.as_ref()) {
            return crate::guard::pin_location(s, self.run_id);
        }
        disk::selection::directory(&dir.path, self.home).map_err(|_| invalid())
    }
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
        Self::in_area(Some(id), create, "runs")
    }
    pub(crate) fn browser() -> io::Result<Self> {
        Self::in_area(None, true, "WebView")
    }
    pub(crate) fn connections(create: bool) -> io::Result<Self> {
        Self::in_area(None, create, "connections")
    }
    pub(crate) fn guard(create: bool) -> io::Result<Self> {
        Self::in_area(None, create, "guard")
    }
    pub(crate) fn space(create: bool) -> io::Result<Self> {
        Self::in_area(None, create, "space")
    }
    /// Only private settings and space journals use a writer lock. Never take a file
    /// name from the journal itself. Serialize compare-and-publish on disk.
    pub(crate) fn lock_space(&self) -> io::Result<File> {
        if self
            .path
            .file_name()
            .is_none_or(|n| n != "space" && n != "guard")
        {
            return Err(invalid());
        }
        let guard = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join("write.lock"))?;
        plain(&guard, false)?;
        Ok(guard)
    }
    pub(crate) fn plugin(id: Uuid, create: bool) -> io::Result<Self> {
        Self::in_area(Some(id), create, "plugins")
    }
    pub(crate) fn baseline(id: Uuid, create: bool) -> io::Result<Self> {
        Self::in_area(Some(id), create, "baselines")
    }
    pub(crate) fn baseline_folder() -> io::Result<Self> {
        Self::in_area(None, false, "baselines")
    }
    pub(crate) fn recovery(id: Option<Uuid>, create: bool) -> io::Result<Self> {
        Self::in_area(id, create, "recovery")
    }
    fn in_area(id: Option<Uuid>, create: bool, area: &'static str) -> io::Result<Self> {
        let mut path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?);
        if !path.is_absolute() {
            return Err(invalid());
        }
        disk::directory_id(&path)?;
        let mut guards = vec![];
        let name = id.map(|i| i.to_string());
        for part in ["", "TaskFoot", area].into_iter().chain(name.as_deref()) {
            if !part.is_empty() {
                path.push(part);
                if create
                    && let Err(e) = fs::create_dir(&path)
                    && (e.kind() != io::ErrorKind::AlreadyExists
                        || part != "TaskFoot" && part != area)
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
        self.read_limited(name, 128 * 1024 * 1024)
    }
    pub(crate) fn read_limited<T: DeserializeOwned>(
        &self,
        name: &str,
        limit: usize,
    ) -> io::Result<T> {
        serde_json::from_slice(&self.read_bytes(name, limit)?).map_err(|_| invalid())
    }
    pub(crate) fn read_bytes(&self, name: &str, limit: usize) -> io::Result<Vec<u8>> {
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
        f.take(limit as u64 + 1).read_to_end(&mut data)?;
        if data.len() > limit {
            return Err(invalid());
        }
        Ok(data)
    }
    pub(crate) fn publish(&self, name: &str, data: &impl Serialize) -> io::Result<()> {
        self.publish_bytes(name, &serde_json::to_vec(data)?, false)
    }
    pub(crate) fn publish_bytes(&self, name: &str, data: &[u8], replace: bool) -> io::Result<()> {
        let replace_allowed = match self.path.file_name().and_then(|n| n.to_str()) {
            Some("guard") => name.starts_with("project-") && name.ends_with(".json"),
            Some("connections") => name.starts_with("orca-") && name.ends_with(".json"),
            Some("space") => matches!(name, crate::space::JOURNAL_FILE | crate::space::GROWTH_FILE),
            _ => false,
        };
        if !disk::valid_location(name) || replace && !replace_allowed {
            return Err(invalid());
        }
        let staging = self.path.join(format!("{}.part", Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .access_mode(FILE_GENERIC_WRITE | DELETE)
            .share_mode(0)
            .open(staging)?;
        let result = file
            .write_all(data)
            .and_then(|()| file.sync_all())
            .and_then(|()| publish_staged(&file, &self.path.join(name), replace));
        if result.is_err() {
            // Best effort, preserving the publication error. This handle still
            // refers to our create_new file, never the destination or a peer's part.
            let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
            // SAFETY: file is open with DELETE access, with a live, fixed-size input.
            unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileDispositionInfo,
                    ptr::from_ref(&disposition).cast(),
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                );
            }
        }
        result
    }
}

// Rename the still-exclusive staging handle, without a close/reopen window.
// Only mutable registrations and bounded space journals can be replaced.
fn publish_staged(file: &File, target: &Path, replace: bool) -> io::Result<()> {
    let full = std::path::absolute(target)?;
    let Some(Component::Prefix(prefix)) = full.components().next() else {
        return Err(invalid());
    };
    let mut wide: Vec<u16> = match prefix.kind() {
        Prefix::Disk(_) => r"\\?\".encode_utf16().collect(),
        Prefix::VerbatimDisk(_) => Vec::new(),
        _ => return Err(invalid()),
    };
    wide.extend(full.as_os_str().encode_wide());
    if wide.len() >= 32760 {
        return Err(invalid());
    }
    let length = size_of::<FILE_RENAME_INFO>() + wide.len() * 2;
    let mut buffer = vec![0u64; length.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: the zeroed, aligned buffer holds the structure and the entire
    // UTF-16 tail. RootDirectory is null. Both ends are in the pinned directory.
    let ok = unsafe {
        (*info).Anonymous.ReplaceIfExists = replace;
        (*info).FileNameLength = (wide.len() * 2) as u32;
        ptr::copy_nonoverlapping(
            wide.as_ptr(),
            ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            wide.len(),
        );
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            length as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn begin(run_id: Uuid, label: String) -> io::Result<History> {
    begin_with(run_id, label, None)
}
pub(crate) fn begin_with(
    run_id: Uuid,
    label: String,
    plan: Option<&crate::guard::Plan>,
) -> io::Result<History> {
    let dir = StateDir::open(run_id, true)?;
    let placement = plan.map(|p| p.create(run_id)).transpose()?;
    let data = placement
        .as_ref()
        .and_then(|v| v.1.as_ref())
        .map_or(dir.path.as_path(), |p| p.path());
    let tmp = data.join("tmp");
    fs::create_dir(&tmp)?;
    fs::create_dir(data.join("work"))?;
    let start = Start {
        schema_version: 1,
        run_id,
        label,
        started_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| invalid())?,
        home: disk::directory_id(&dir.path)?,
        temp: disk::directory_id(&tmp)?,
        guard: placement.map(|v| v.0),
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
        && safe_display(path)
        && (path == "." || path.split('/').all(disk::valid_location))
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
    let start: Start = dir.read_limited("started.json", 32 * 1024)?;
    if start.schema_version != 1
        || start.guard.as_ref().is_some_and(|b| !b.valid(start.temp))
        || start.run_id != id
        || start.label.is_empty()
        || start.label.len() > 256
        || start.label.contains(['\\', '/', ':'])
        || !safe_display(&start.label)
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
        tmp: start.data_path(&dir)?.join("tmp"),
        start,
        report,
    })
}

pub(crate) fn runs_root() -> io::Result<Option<PathBuf>> {
    let mut path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?);
    if !path.is_absolute() {
        return Err(invalid());
    }
    disk::directory_id(&path)?;
    path.push("TaskFoot");
    path.push("runs");
    match disk::directory_id(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(_) => Ok(Some(path)),
    }
}
pub(crate) fn list_ids() -> io::Result<Vec<Uuid>> {
    let parent = match StateDir::in_area(None, false, "runs") {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut ids = Vec::new();
    for entry in fs::read_dir(&parent.path)? {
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
    let dir = checked(&h.start).map_err(|_| "identity_changed")?;
    let _pin = h.start.pin_data(&dir).map_err(|_| "identity_changed")?;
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

    struct Scratch(PathBuf, DirectoryId);
    impl Scratch {
        fn new() -> Self {
            let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
            disk::directory_id(&target).unwrap();
            let dir = target.join(Uuid::new_v4().to_string());
            fs::create_dir(&dir).unwrap();
            let id = disk::directory_id(&dir).unwrap();
            Self(dir, id)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            if disk::directory_id(&self.0).ok() == Some(self.1) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
    }

    #[test]
    fn publishing_to_a_verbatim_directory_does_not_duplicate_the_prefix() {
        let scratch = Scratch::new();
        let path = fs::canonicalize(&scratch.0).unwrap();
        assert!(path.as_os_str().to_string_lossy().starts_with(r"\\?\"));
        let dir = StateDir {
            path,
            _guards: vec![],
        };
        dir.publish_bytes("report.json", b"first", false).unwrap();
        assert_eq!(dir.read_bytes("report.json", 10).unwrap(), b"first");
    }

    #[test]
    fn racing_publishers_leave_one_intact_report_and_no_staging_files() {
        let scratch = Scratch::new();
        let dir = StateDir {
            path: scratch.0.clone(),
            _guards: vec![],
        };
        let ready = std::sync::Barrier::new(2);
        let write = |payload: &[u8]| {
            ready.wait();
            dir.publish_bytes("report.json", payload, false).is_ok()
        };
        let (first, second) = std::thread::scope(|scope| {
            let one = scope.spawn(|| write(b"one"));
            let two = write(b"two");
            (one.join().unwrap(), two)
        });
        assert_ne!(first, second);
        assert_eq!(
            dir.read_bytes("report.json", 3).unwrap(),
            if first { b"one" } else { b"two" }
        );
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
    }

    #[test]
    fn failed_publication_preserves_target_and_unrelated_part_files() {
        let scratch = Scratch::new();
        let path = scratch.0.join("connections");
        fs::create_dir(&path).unwrap();
        let dir = StateDir {
            path,
            _guards: vec![],
        };
        let name = "orca-synthetic.json";
        let unrelated = dir.path.join(format!("{}.part", Uuid::new_v4()));
        fs::write(&unrelated, b"other").unwrap();
        dir.publish_bytes(name, b"original", false).unwrap();
        assert!(dir.publish_bytes(name, b"conflict", false).is_err());
        let busy = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.path.join(name))
            .unwrap();
        assert!(dir.publish_bytes(name, b"conflict", true).is_err());
        drop(busy);
        assert_eq!(dir.read_bytes(name, 32).unwrap(), b"original");
        assert_eq!(fs::read(&unrelated).unwrap(), b"other");
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 2);
        dir.publish_bytes(name, b"updated", true).unwrap();
        assert_eq!(dir.read_bytes(name, 32).unwrap(), b"updated");
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 2);
    }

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
            guard: None,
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
