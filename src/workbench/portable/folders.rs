//! Read-only, descriptor-relative Unix scanning. One filesystem per scan.
//! On these systems the Windows sharing/receipt checks are not available.
use super::{CHANGED, Progress, READ_ONLY, ResultData};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::{CStr, CString},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use taskfoot::contracts::safe_display;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

type Id = (libc::dev_t, libc::ino_t);
const OPEN: &str = "请选择可读取的本机子目录，避开系统位置、主目录和链接";

pub fn valid(path: &Path) -> bool {
    path.is_absolute()
        && path != Path::new("/")
        && path.to_str().is_some_and(safe_display)
        && !std::env::home_dir().is_some_and(|p| p.starts_with(path))
        && ![
            "/dev",
            "/proc",
            "/sys",
            "/System",
            "/etc",
            "/usr",
            "/bin",
            "/sbin",
            "/private/etc",
            "/boot",
        ]
        .iter()
        .any(|p| path.starts_with(p))
        && directory(path, false).is_ok()
}

/// Never descend through symbolic links, including at the state root.
pub fn directory(path: &Path, create: bool) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut parent = File::open("/")?;
    for part in path.components() {
        if part == Component::RootDir {
            continue;
        }
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let name = CString::new(name.as_bytes())?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        // SAFETY: the File and NUL-terminated name cover these relative calls.
        let open = || unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
        let mut fd = open();
        if fd < 0 && create && io::Error::last_os_error().kind() == io::ErrorKind::NotFound {
            let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
            if result < 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
                return Err(io::Error::last_os_error());
            }
            fd = open();
        }
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openat returned a newly owned descriptor.
        parent = unsafe { File::from_raw_fd(fd) };
    }
    Ok(parent)
}
struct Stream(*mut libc::DIR);
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            libc::closedir(self.0);
        }
    }
}
fn stat(parent: RawFd, name: &CStr) -> io::Result<libc::stat> {
    let mut st = std::mem::MaybeUninit::uninit();
    // SAFETY: fstatat writes all fields on success and never follows a link.
    unsafe {
        if libc::fstatat(
            parent,
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(st.assume_init())
    }
}
fn stream(fd: File) -> io::Result<Stream> {
    let fd = fd.into_raw_fd();
    // SAFETY: fdopendir assumes ownership on success.
    unsafe {
        let dir = libc::fdopendir(fd);
        if dir.is_null() {
            let err = io::Error::last_os_error();
            libc::close(fd);
            Err(err)
        } else {
            Ok(Stream(dir))
        }
    }
}
fn identity(dir: &File) -> io::Result<Id> {
    let m = dir.metadata()?;
    Ok((m.dev() as _, m.ino() as _))
}
pub fn stamp(path: &Path) -> io::Result<(u64, u64)> {
    let m = directory(path, false)?.metadata()?;
    Ok((m.dev(), m.ino()))
}
fn protected(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | "src"
            | "outputs"
            | "docker"
            | "volumes"
            | "credentials"
            | "secrets"
            | "backup"
            | "backups"
    ) || name.starts_with(".env")
        || name.contains(".sqlite")
        || [
            ".db", "-wal", "-shm", ".sql", ".vhdx", ".bak", ".pem", ".key",
        ]
        .iter()
        .any(|ext| name.ends_with(ext))
}
#[derive(Default)]
struct Row {
    name: String,
    dir: bool,
    logical: u64,
    allocated: u64,
    protected: u64,
    count: u64,
    modified: Option<i64>,
    reasons: BTreeMap<&'static str, u64>,
    id: Id,
}
struct Reader<'a> {
    deadline: Instant,
    max: usize,
    device: libc::dev_t,
    seen: HashSet<Id>,
    missed: usize,
    stopped: bool,
    p: &'a Progress,
    rows: Vec<Row>,
    logical: u64,
    allocated: u64,
    protected: u64,
}
impl Reader<'_> {
    fn walk(
        &mut self,
        dir: File,
        depth: usize,
        group: Option<usize>,
        guard: bool,
    ) -> io::Result<()> {
        if depth > 128 {
            self.missed += 1;
            return Ok(());
        }
        let meta = dir.metadata()?;
        let raw = dir.as_raw_fd();
        let folder = stream(dir)?;
        let guard = guard || stat(raw, c"PG_VERSION").is_ok();
        loop {
            if self.p.cancelled() || self.p.entries() >= self.max || Instant::now() >= self.deadline
            {
                self.stopped = true;
                break;
            }
            // SAFETY: copy the current name before the next call to readdir.
            let item = unsafe {
                #[cfg(target_os = "macos")]
                let err = libc::__error();
                #[cfg(target_os = "linux")]
                let err = libc::__errno_location();
                *err = 0;
                let item = libc::readdir(folder.0);
                if item.is_null() {
                    if *err != 0 {
                        self.missed += 1
                    }
                    break;
                }
                CStr::from_ptr((*item).d_name.as_ptr())
            };
            let Ok(name) = item.to_str() else {
                self.missed += 1;
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            self.p.count();
            if !safe_display(name) {
                self.missed += 1;
                continue;
            }
            let Ok(st) = stat(raw, item) else {
                self.missed += 1;
                continue;
            };
            let mode = st.st_mode & libc::S_IFMT;
            if st.st_dev != self.device || !matches!(mode, libc::S_IFDIR | libc::S_IFREG) {
                self.missed += 1;
                continue;
            }
            let id = (st.st_dev, st.st_ino);
            let is_dir = mode == libc::S_IFDIR;
            let index = group.unwrap_or_else(|| {
                self.rows.push(Row {
                    name: name.to_string(),
                    id,
                    dir: is_dir,
                    ..Default::default()
                });
                self.rows.len() - 1
            });
            let blocked = guard || protected(&name.to_lowercase());
            if is_dir {
                // SAFETY: no-follow open of a single name below a pinned directory.
                let fd = unsafe {
                    libc::openat(
                        raw,
                        item.as_ptr(),
                        libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_RDONLY | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    self.missed += 1;
                    continue;
                }
                let child = unsafe { File::from_raw_fd(fd) };
                if identity(&child).ok() != Some(id)
                    || self.walk(child, depth + 1, Some(index), blocked).is_err()
                {
                    self.missed += 1
                }
                if self.stopped {
                    break;
                }
            } else {
                if !self.seen.insert(id) {
                    continue;
                }
                let (Ok(bytes), Ok(blocks)) =
                    (u64::try_from(st.st_size), u64::try_from(st.st_blocks))
                else {
                    self.missed += 1;
                    continue;
                };
                let size = blocks.saturating_mul(512);
                let row = &mut self.rows[index];
                row.logical = row.logical.saturating_add(bytes);
                row.allocated = row.allocated.saturating_add(size);
                row.count += 1;
                row.modified = row.modified.max(Some(st.st_mtime));
                self.logical = self.logical.saturating_add(bytes);
                self.allocated = self.allocated.saturating_add(size);
                if blocked || st.st_nlink > 1 {
                    row.protected = row.protected.saturating_add(bytes);
                    self.protected = self.protected.saturating_add(bytes);
                    let key = if st.st_nlink > 1 {
                        "shared_file"
                    } else {
                        "protected"
                    };
                    *row.reasons.entry(key).or_default() += 1;
                }
            }
        }
        let after = stat(raw, c".")?;
        if meta.mtime() != after.st_mtime || meta.mtime_nsec() != after.st_mtime_nsec {
            self.missed += 1
        }
        Ok(())
    }
}
pub struct Browse {
    root: PathBuf,
    id: Id,
    rows: Vec<(String, Row)>,
}
impl Browse {
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn equivalent(&self, _: &Self) -> bool {
        false
    }
    pub fn scan(path: &Path, p: &Progress) -> Result<(Self, Value), String> {
        let root = std::path::absolute(path).map_err(|_| OPEN)?;
        if !valid(&root) {
            return Err(OPEN.into());
        }
        Self::read(root, p, false).map_err(|_| OPEN.into())
    }
    fn read(root: PathBuf, p: &Progress, brief: bool) -> io::Result<(Self, Value)> {
        let dir = directory(&root, false)?;
        let id = identity(&dir)?;
        let start = Instant::now();
        let mut reader = Reader {
            p,
            deadline: start
                + if brief {
                    Duration::from_millis(400)
                } else {
                    Duration::from_secs(30)
                },
            max: if brief { 16000 } else { 200000 },
            device: id.0,
            seen: HashSet::new(),
            rows: vec![],
            stopped: false,
            missed: 0,
            protected: 0,
            logical: 0,
            allocated: 0,
        };
        reader.walk(
            dir,
            0,
            None,
            root.iter()
                .any(|s| protected(&s.to_string_lossy().to_lowercase())),
        )?;
        let complete =
            !reader.stopped && reader.missed == 0 && identity(&directory(&root, false)?)? == id;
        let count = reader.rows.len();
        let mut keys = vec![];
        let mut rows = vec![];
        if !brief {
            reader
                .rows
                .sort_unstable_by_key(|r| std::cmp::Reverse(r.allocated.max(r.logical)));
            for row in reader.rows.into_iter().take(256) {
                let key = Uuid::new_v4().to_string();
                let modified = row
                    .modified
                    .and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok())
                    .and_then(|t| t.format(&Rfc3339).ok());
                rows.push(json!({"key":key,"name":row.name,"dir":row.dir,"count":row.count,"logical":row.logical,
                    "allocated":row.allocated,"modified":modified,"protected":row.protected,"reasons":row.reasons,"block":READ_ONLY}));
                keys.push((key, row));
            }
        }
        let view = json!({"root":root,"rows":rows,"logical":reader.logical,"allocated":reader.allocated,"complete":complete,
            "protected":reader.protected,"count":count,"skipped":reader.missed,"entries":p.entries(),
            "elapsed":start.elapsed().as_millis(),"reasons":{}});
        Ok((
            Self {
                root,
                id,
                rows: keys,
            },
            view,
        ))
    }
    pub fn measure(path: &Path, id: (u64, u64)) -> Option<(u64, u64)> {
        if stamp(path).ok() != Some(id) {
            return None;
        }
        let (_, v) = Self::read(path.to_owned(), &Progress::default(), true).ok()?;
        if v["complete"] != true || stamp(path).ok() != Some(id) {
            return None;
        }
        Some((v["logical"].as_u64()?, v["allocated"].as_u64()?))
    }
    pub fn drill(&self, key: &str, p: &Progress) -> Result<(Self, Value), String> {
        let path = self.target(key, true)?;
        let result = Self::scan(&path, p)?;
        if result.0.id
            != self
                .rows
                .iter()
                .find(|(k, _)| k == key)
                .ok_or(CHANGED)?
                .1
                .id
        {
            return Err(CHANGED.into());
        }
        Ok(result)
    }
    pub fn reveal(&self, key: &str) -> Result<(), String> {
        super::reveal(&self.target(key, false)?)
    }
    fn target(&self, key: &str, folder: bool) -> Result<PathBuf, String> {
        let row = &self.rows.iter().find(|(k, _)| key == k).ok_or(CHANGED)?.1;
        let root = directory(&self.root, false).map_err(|_| CHANGED)?;
        let name = CString::new(row.name.as_bytes()).map_err(|_| CHANGED)?;
        let attr = stat(root.as_raw_fd(), &name).map_err(|_| CHANGED)?;
        if identity(&root).ok() != Some(self.id)
            || row.id != (attr.st_dev, attr.st_ino)
            || folder && !row.dir
        {
            return Err(CHANGED.into());
        }
        Ok(self.root.join(&row.name))
    }
    pub fn probe(&self, _: &str, _: &Progress) -> ResultData {
        Err(READ_ONLY.into())
    }
    pub fn cart_item(
        &self,
        _: &str,
    ) -> Result<(PathBuf, taskfoot::contracts::DirectoryId, u64), String> {
        Err(READ_ONLY.into())
    }
    pub fn recycle(&self, _: &str, _: &Progress, _: bool) -> ResultData {
        Err(READ_ONLY.into())
    }
}
