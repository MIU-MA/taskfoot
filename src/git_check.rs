//! Optional installed Git. Restrict status to the explicitly selected root.
//! No path names, process output, repository paths or arguments are logged.
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr,
    sync::{Arc, Weak, mpsc},
    thread,
    time::Duration,
};
use taskfoot::disk;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NoMarker,
    Clean,
    Dirty,
    Unknown,
    NotChecked,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Limitation {
    IndexUnavailable,
    SubmodulesUnchecked,
    IndexExclusions,
    CustomConfiguration,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Git {
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limitation: Option<Limitation>,
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
}
impl Git {
    pub fn new(state: State) -> Self {
        Self {
            state,
            limitation: None,
            staged: 0,
            unstaged: 0,
            untracked: 0,
        }
    }
    fn incomplete(reason: Limitation) -> Self {
        Self {
            limitation: Some(reason),
            ..Self::new(State::Unknown)
        }
    }
    pub fn hold_code(self) -> &'static str {
        match self.limitation {
            Some(Limitation::SubmodulesUnchecked) => "git_submodules",
            Some(Limitation::IndexExclusions) => "git_index_exclusions",
            Some(Limitation::IndexUnavailable) => "git_index_unavailable",
            Some(Limitation::CustomConfiguration) => "git_custom_configuration",
            None if self.state == State::Dirty => "git_dirty",
            None => "git_unknown",
        }
    }
    pub fn holds(self) -> bool {
        self.limitation.is_some() || !matches!(self.state, State::Clean | State::NoMarker)
    }
    pub fn summary(self) -> String {
        match self.state {
            State::Clean => "所选仓库未发现可见改动（不含忽略项）".into(),
            State::NoMarker => "所选根没有 .git 标志".into(),
            State::Dirty => format!(
                "有改动（暂存 {} · 未暂存 {} · 未跟踪 {}）",
                self.staged, self.unstaged, self.untracked
            ),
            State::Unknown => format!("{}，请保留", crate::ledger::explain(self.hold_code())),
            State::NotChecked => "本次未检查".into(),
        }
    }
}

fn installed() -> Option<PathBuf> {
    ["ProgramW6432", "ProgramFiles"]
        .iter()
        .filter_map(env::var_os)
        .chain(std::iter::once_with(program_files).flatten())
        .chain(env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && disk::directory_id(p).is_ok())
        .flat_map(|p| {
            [
                p.join("Git/cmd/git.exe"),
                p.join("Programs/Git/cmd/git.exe"),
            ]
        })
        .find(|p| p.is_file())
        .map(|wrapper| direct_git(&wrapper).unwrap_or(wrapper))
}

// The Orca worker receives a filtered environment without ProgramFiles.
// Use the Windows folder API rather than searching the workspace or PATH.
fn program_files() -> Option<std::ffi::OsString> {
    use std::{os::windows::ffi::OsStringExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::MAX_PATH,
        UI::Shell::{
            CSIDL_FLAG_DONT_VERIFY, CSIDL_PROGRAM_FILES, SHGFP_TYPE_CURRENT, SHGetFolderPathW,
        },
    };
    let mut buffer = [0u16; MAX_PATH as usize];
    // SAFETY: the output is a writable MAX_PATH-wide buffer. Both optional
    // handles are null and no create/redirect flags are requested.
    let result = unsafe {
        SHGetFolderPathW(
            null_mut(),
            (CSIDL_PROGRAM_FILES | CSIDL_FLAG_DONT_VERIFY) as i32,
            null_mut(),
            SHGFP_TYPE_CURRENT as u32,
            buffer.as_mut_ptr(),
        )
    };
    if result != 0 {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0)?;
    Some(std::ffi::OsString::from_wide(&buffer[..len]))
}

// Git for Windows supports launching its native binary by absolute path.
// Only consider a verified sibling of the installation already selected above.
// Leave PATH alone and keep the standard wrapper on other/ambiguous layouts.
fn direct_git(wrapper: &Path) -> Option<PathBuf> {
    let base = wrapper.parent()?.parent()?;
    let mut candidates = ["ucrt64", "mingw64"]
        .into_iter()
        .map(|s| base.join(s).join("bin/git.exe"))
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && ordinary(&m)));
    let bin = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    disk::directory_id(bin.parent()?).ok()?;
    Some(bin)
}
// This private job contains only the Git checks for ONE inspection. It is
// never the job used to observe a user's task. The worker may borrow the job
// while starting a check, but must not keep it alive over pipe reads or wait().
struct GitProbe(Weak<OwnedHandle>);

impl GitProbe {
    fn spawn(&self, command: &mut Command) -> Option<Child> {
        let job = self.0.upgrade()?;
        let mut child = command.spawn().ok()?;
        // SAFETY: both handles are live and the process handle came directly
        // from this spawn. Never look up or terminate anything by PID or name.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(child)
    }
}

fn bounded(
    timeout: Duration,
    check: impl FnOnce(GitProbe) -> Option<Git> + Send + 'static,
) -> Option<Git> {
    // SAFETY: unnamed, non-inheritable job with a single owning handle.
    let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: CreateJobObjectW returned a new, valid handle.
    let job = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw) });
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: limits is the fixed-size structure for the selected info class.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return None;
    }
    let probe = GitProbe(Arc::downgrade(&job));
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(check(probe));
        })
        .ok()?;
    let result = rx.recv_timeout(timeout);
    // Cancel even if blocked reading stdout. Closing the job also revokes
    // the worker's ability to start a later command after this deadline.
    drop(job);
    if matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
        // Give the existing Child::wait path time to reap, without turning
        // a stalled filesystem call into an unbounded wait for the caller.
        let _ = rx.recv_timeout(Duration::from_millis(200));
    }
    result.ok().flatten()
}

fn start(probe: &GitProbe, git: &Path, root: &Path, args: &[&str]) -> Option<Child> {
    let mut cmd = Command::new(git);
    for (k, _) in env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(root)
        .creation_flags(0x08000000)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            // Explicit metadata and working tree disable upward discovery.
            // A broken marker must not turn into the parent's clean status.
            "--git-dir=.git",
            "--work-tree=.",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.preloadIndex=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    probe.spawn(&mut cmd)
}
fn invoke(probe: &GitProbe, git: &Path, root: &Path, args: &[&str]) -> Option<(i32, Vec<u8>)> {
    let mut child = start(probe, git, root, args)?;
    let mut data = Vec::new();
    let read = child.stdout.take()?.take(1_048_577).read_to_end(&mut data);
    let code = child.wait().ok()?.code()?;
    (read.is_ok() && data.len() <= 1_048_576).then_some((code, data))
}

// Parse only the status letter and index mode. The NUL-delimited path may
// contain arbitrary text. Bound a single record and never retain a path list.
fn index_coverage(probe: &GitProbe, git: &Path, root: &Path) -> Option<Limitation> {
    let Some(mut child) = start(
        probe,
        git,
        root,
        &["ls-files", "--stage", "-v", "-z", "--", "."],
    ) else {
        return Some(Limitation::IndexUnavailable);
    };
    let read = (|| -> Option<Option<Limitation>> {
        let mut stream = BufReader::new(child.stdout.take()?);
        let mut line = Vec::new();
        let mut issue = None;
        for _ in 0..=200_000 {
            line.clear();
            if stream.by_ref().take(65_536).read_until(0, &mut line).ok()? == 0 {
                return Some(issue);
            }
            if line.last() != Some(&0) || line.len() < 11 || line[1] != b' ' || line[8] != b' ' {
                return None;
            }
            if &line[2..8] == b"160000" {
                issue = Some(Limitation::SubmodulesUnchecked);
            } else if line[0] == b'S' || line[0].is_ascii_lowercase() {
                issue.get_or_insert(Limitation::IndexExclusions);
            } else if !matches!(line[0], b'H' | b'M') {
                return None;
            }
        }
        None
    })();
    match (child.wait(), read) {
        (Ok(status), Some(result)) if status.success() => result,
        _ => Some(Limitation::IndexUnavailable),
    }
}

fn ordinary(m: &fs::Metadata) -> bool {
    m.file_attributes()
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        == 0
}

// A .git file is a redirection. Only accept the standard, reciprocal
// linked-worktree markers on local NTFS. Never hand Git an arbitrary target.
fn marker(path: &Path) -> Option<String> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() || !ordinary(&m) || m.len() > 16_384 {
        return None;
    }
    let mut text = String::new();
    f.take(16_385).read_to_string(&mut text).ok()?;
    let text = text.trim_end_matches(['\r', '\n']);
    (!text.is_empty() && taskfoot::contracts::safe_display(text)).then(|| text.to_owned())
}

fn linked(root: &Path) -> Option<()> {
    let declaration = marker(&root.join(".git"))?;
    let dir = Path::new(declaration.strip_prefix("gitdir: ")?);
    let worktrees = dir.parent()?;
    if !dir.is_absolute()
        || worktrees.file_name()? != "worktrees"
        || worktrees.parent()?.file_name()? != ".git"
    {
        return None;
    }
    disk::directory_id(dir).ok()?;
    if marker(&dir.join("commondir"))? != "../.." {
        return None;
    }
    let returned = marker(&dir.join("gitdir"))?;
    let back = Path::new(&returned);
    if !back.is_absolute()
        || back.file_name()? != ".git"
        || disk::directory_id(back.parent()?).ok()? != disk::directory_id(root).ok()?
    {
        return None;
    }
    Some(())
}

fn tracked(root: &Path, probe: &GitProbe) -> Option<Git> {
    let git = installed()?;
    // A repo-defined external clean/process filter could run code on status.
    // Decline the check in this case. Ignore submodule worktrees as well.
    let (status, _) = invoke(
        probe,
        &git,
        root,
        &[
            "config",
            "--no-includes",
            "--name-only",
            "--get-regexp",
            r"^(filter\.|core\.worktree$|diff\.external$|include\.|includeif\.)",
        ],
    )?;
    if status != 1 {
        return Some(Git::incomplete(Limitation::CustomConfiguration));
    }
    if let Some(why) = index_coverage(probe, &git, root) {
        return Some(Git::incomplete(why));
    }
    let (status, items) = invoke(
        probe,
        &git,
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=normal",
            "--ignore-submodules=all",
            "--",
            ".",
        ],
    )?;
    if status != 0 {
        return None;
    }
    let mut out = Git::new(State::Clean);
    for row in items.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        if row.len() < 4 || row[2] != b' ' {
            return None;
        }
        out.state = State::Dirty;
        if row.starts_with(b"??") {
            out.untracked += 1;
            continue;
        }
        out.staged += usize::from(row[0] != b' ');
        out.unstaged += usize::from(row[1] != b' ');
    }
    Some(out)
}

pub fn inspect(path: &Path) -> Git {
    let unknown = Git::new(State::Unknown);
    let Ok(identity) = disk::directory_id(path) else {
        return unknown;
    };
    match fs::symlink_metadata(path.join(".git")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Git::new(State::NoMarker),
        Ok(m)
            if ordinary(&m)
                && m.is_dir()
                && matches!(fs::symlink_metadata(path.join(".git/commondir")), Err(e) if e.kind()==io::ErrorKind::NotFound) =>
            {}
        Ok(m) if ordinary(&m) && m.is_file() && linked(path).is_some() => {}
        _ => return unknown,
    }
    let root = path.to_path_buf();
    let response = bounded(Duration::from_secs(3), move |probe| tracked(&root, &probe));
    if disk::directory_id(path).ok() != Some(identity) {
        return unknown;
    }
    response.unwrap_or(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::windows::io::AsHandle};
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

    #[test]
    fn timeout_reaps_the_blocked_probe_and_spares_an_identical_peer() {
        const HELPER: &str = "TASKFOOT_TEST_GIT_PIPE";
        if env::var_os(HELPER).is_some() {
            // Remain alive with stdout open until the owner releases stdin.
            io::stdin().read_exact(&mut [0]).unwrap();
            return;
        }
        let helper = || {
            let mut cmd = Command::new(env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "git_check::tests::timeout_reaps_the_blocked_probe_and_spares_an_identical_peer",
            ])
            .env(HELPER, "1")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
            cmd
        };
        let mut peer = helper().spawn().unwrap();
        let (started, child_info) = mpsc::channel();
        let (reaped, finished) = mpsc::channel();
        let result = bounded(Duration::from_millis(500), move |probe| {
            let mut child = probe.spawn(&mut helper())?;
            let handle = child.as_handle().try_clone_to_owned().unwrap();
            started.send((handle, child.stdin.take().unwrap())).unwrap();
            let _ = io::copy(&mut child.stdout.take().unwrap(), &mut io::sink());
            child.wait().unwrap();
            reaped.send(probe.0.upgrade().is_none()).unwrap();
            Some(Git::new(State::Clean))
        });
        assert!(
            result.is_none(),
            "a late result cannot certify a clean tree"
        );
        let (handle, _still_blocked) = child_info.try_recv().unwrap();
        // SAFETY: a duplicate of the exact child handle remains live.
        assert_eq!(
            unsafe { WaitForSingleObject(handle.as_raw_handle(), 1000) },
            WAIT_OBJECT_0
        );
        assert!(finished.recv_timeout(Duration::from_secs(1)).unwrap());
        assert!(peer.try_wait().unwrap().is_none());
        peer.stdin.take().unwrap().write_all(&[1]).unwrap();
        assert!(peer.wait().unwrap().success());
    }
}
