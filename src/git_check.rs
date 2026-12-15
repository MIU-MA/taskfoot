//! Optional installed Git. Restrict status to the explicitly selected root.
//! No path names, process output, repository paths or arguments are logged.
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Read},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
use taskfoot::disk;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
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
pub struct Git {
    pub state: State,
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
}
impl Git {
    pub fn new(state: State) -> Self {
        Self {
            state,
            staged: 0,
            unstaged: 0,
            untracked: 0,
        }
    }
    pub fn holds(self) -> bool {
        !matches!(self.state, State::Clean | State::NoMarker)
    }
    pub fn summary(self) -> String {
        match self.state {
            State::Clean => "未发现改动".into(),
            State::NoMarker => "所选根没有 .git 标志".into(),
            State::Dirty => format!(
                "有改动（暂存 {} · 未暂存 {} · 未跟踪 {}）",
                self.staged, self.unstaged, self.untracked
            ),
            State::Unknown => "无法确认，请保留".into(),
            State::NotChecked => "本次未检查".into(),
        }
    }
}

fn installed() -> Option<PathBuf> {
    ["ProgramW6432", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .flat_map(|p| {
            [
                p.join("Git/cmd/git.exe"),
                p.join("Programs/Git/cmd/git.exe"),
            ]
        })
        .find(|p| p.is_file())
}
fn invoke(git: &Path, root: &Path, args: &[&str]) -> Option<(i32, Vec<u8>)> {
    let mut cmd = Command::new(git);
    for (k, _) in env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let mut child = cmd
        .current_dir(root)
        .creation_flags(0x08000000)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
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
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut data = Vec::new();
    let read = child.stdout.take()?.take(1_048_577).read_to_end(&mut data);
    let code = child.wait().ok()?.code()?;
    (read.is_ok() && data.len() <= 1_048_576).then_some((code, data))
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
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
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

fn tracked(root: &Path) -> Option<Git> {
    let git = installed()?;
    // A repo-defined external clean/process filter could run code on status.
    // Decline the check in this case. Ignore submodule worktrees as well.
    let (status, _) = invoke(
        &git,
        root,
        &[
            "config",
            "--name-only",
            "--get-regexp",
            r"^(filter\.|core\.worktree$|diff\.external$|include\.|includeif\.)",
        ],
    )?;
    if status != 1 {
        return None;
    }
    let (status, items) = invoke(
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
    let (tx, rx) = mpsc::sync_channel(1);
    // A slow check is inconclusive. Never terminate a user's process.
    if thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(tracked(&root));
        })
        .is_err()
    {
        return unknown;
    }
    let response = rx.recv_timeout(Duration::from_secs(3)).ok().flatten();
    if disk::directory_id(path).ok() != Some(identity) {
        return unknown;
    }
    response.unwrap_or(unknown)
}
