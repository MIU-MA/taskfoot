//! Only for freshly created demo and benchmark profiles, never user history.
use std::{
    fs, io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk::{directory_id, inventory_with_space},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT,
    GetFileInformationByHandle,
};

// Only the disposable WebView in the synthetic desktop demos gets this
// environment. Browser maintenance must never write to the measured tree.
const TEMP: &str = "bench-tmp";
pub fn temporary(root: &Path) -> PathBuf {
    root.join("TaskFoot/WebView").join(TEMP)
}

// An empty scratch directory is normal. A longer run can leave a small
// browser transfer cache. Do not recursively clear unrecognised entries,
// even inside this benchmark's private directory.
struct Transfers {
    folders: Vec<(PathBuf, DirectoryId)>,
    files: Vec<PathBuf>,
}

fn scratch_layout(dir: &Path) -> io::Result<Option<Transfers>> {
    let mut known = Transfers {
        folders: Vec::new(),
        files: Vec::new(),
    };
    // The only non-default attribute seen on transfer files is HIDDEN.
    // Reject read-only, system, encrypted, reparse and all unknown flags.
    let folder = |path: &Path| -> io::Result<bool> {
        let bits = fs::symlink_metadata(path)?.file_attributes();
        Ok(bits & !FILE_ATTRIBUTE_ARCHIVE == FILE_ATTRIBUTE_DIRECTORY)
    };
    if !folder(dir)? {
        return Ok(None);
    }
    for part in fs::read_dir(dir)? {
        let part = part?;
        if !folder(&part.path())? {
            return Ok(None);
        }
        let name = part.file_name();
        let Some((pid, serial)) = name
            .to_str()
            .and_then(|s| s.strip_prefix("msedgeedge_BITS_"))
            .and_then(|s| s.split_once('_'))
        else {
            return Ok(None);
        };
        if ![pid, serial]
            .into_iter()
            .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        {
            return Ok(None);
        }
        known
            .folders
            .push((part.path(), directory_id(&part.path())?));
        for file in fs::read_dir(part.path())? {
            let file = file?;
            let bits = file.metadata()?.file_attributes();
            if bits & !(FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_HIDDEN) != 0
                || !file.file_type()?.is_file()
                || !file
                    .file_name()
                    .to_str()
                    .and_then(|s| s.strip_prefix("BIT"))
                    .and_then(|s| s.strip_suffix(".tmp"))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                return Ok(None);
            }
            known.files.push(file.path());
        }
    }
    Ok(Some(known))
}

// Zero-length files are deliberately absent from the space ranking. Verify
// each known private transfer directly, including sharing and hard links.
impl Transfers {
    fn remove(self, dir: &Path, expected: DirectoryId) -> io::Result<bool> {
        let safe = || -> io::Result<bool> {
            if directory_id(dir)? != expected {
                return Ok(false);
            }
            for (path, id) in &self.folders {
                if directory_id(path)? != *id {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        if !safe()? {
            return Ok(false);
        }
        for path in &self.files {
            let f = match fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)
            {
                Ok(file) => file,
                Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => return Ok(false),
                Err(e) => return Err(e),
            };
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: the file is open for this call, and info is writable.
            if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if info.nNumberOfLinks != 1
                || info.dwFileAttributes
                    & !(FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_HIDDEN)
                    != 0
            {
                return Err(io::Error::other("测试传输文件发生变化，保留原样"));
            }
        }
        if !safe()? {
            return Ok(false);
        }
        for path in &self.files {
            fs::remove_file(path)?;
        }
        for (path, _) in self.folders {
            fs::remove_dir(path)?;
        }
        fs::remove_dir(dir)?;
        Ok(true)
    }
}

pub struct Profile {
    path: PathBuf,
    home: DirectoryId,
    id: DirectoryId,
    root: DirectoryId,
    scratch: DirectoryId,
    browser: DirectoryId,
    space: DirectoryId,
    cache_new: bool,
}
impl Profile {
    pub fn new(root: &Path) -> io::Result<Self> {
        let home = root.join("TaskFoot");
        let path = home.join("WebView");
        let checked = directory_id(&home)?;
        // The overview records one drive sample. Reserve its directory
        // before launch so cleanup cannot adopt an existing journal.
        let space = home.join("space");
        fs::create_dir(&space)?;
        fs::create_dir(&path)?;
        let id = directory_id(&path)?;
        // Register the browser folder before the runtime starts. A replacement
        // at this path is never part of our scratch data.
        let browser = path.join("EBWebView");
        fs::create_dir(&browser)?;
        let temp = temporary(root);
        fs::create_dir(&temp)?;
        Ok(Self {
            path,
            home: checked,
            id,
            root: directory_id(root)?,
            scratch: directory_id(&temp)?,
            browser: directory_id(&browser)?,
            space: directory_id(&space)?,
            cache_new: !root.join("Microsoft").try_exists()?,
        })
    }

    fn finish_space(&self, home: &Path) -> io::Result<()> {
        let changed = || io::Error::other("测试空间记录发生变化，保留样本");
        let path = home.join("space");
        let pinned =
            taskfoot::disk::selection::directory(&path, self.space).map_err(|_| changed())?;
        let mut expected = Transfers {
            files: vec![],
            folders: vec![],
        };
        for item in fs::read_dir(&path)? {
            let item = item?;
            if !item.file_type()?.is_file() {
                return Err(changed());
            }
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(item.path())?;
            let meta = file.metadata()?;
            if meta.file_attributes() & !(FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_NORMAL) != 0 {
                return Err(changed());
            }
            match item.file_name().to_str() {
                Some("write.lock") if meta.len() == 0 => {}
                Some(taskfoot::space::GROWTH_FILE) if meta.len() <= 2 * 1024 * 1024 => {
                    let data: serde_json::Value =
                        serde_json::from_reader(file).map_err(|_| changed())?;
                    if data["schema_version"] != taskfoot::space::GROWTH_VERSION
                        || data["home"] != serde_json::json!(self.space)
                        || !data["samples"].as_array().is_some_and(|s| {
                            !s.is_empty()
                                && s.iter().all(|sample| {
                                    if sample["phase"] == "refresh" {
                                        return sample["run_id"].is_null()
                                            && sample["source"].is_null();
                                    }
                                    // Starter and memory checks launch a real local probe.
                                    // Only accept event samples belonging to this profile.
                                    sample["source"] == "command"
                                        && matches!(sample["phase"].as_str(), Some("start" | "end"))
                                        && sample["run_id"]
                                            .as_str()
                                            .and_then(|id| uuid::Uuid::parse_str(id).ok())
                                            .is_some_and(|id| {
                                                directory_id(
                                                    &home.join("runs").join(id.to_string()),
                                                )
                                                .is_ok()
                                            })
                                })
                        })
                    {
                        return Err(changed());
                    }
                }
                Some(taskfoot::space::JOURNAL_FILE) if meta.len() <= 2 * 1024 * 1024 => {
                    let data: serde_json::Value =
                        serde_json::from_reader(file).map_err(|_| changed())?;
                    if data["schema_version"] != taskfoot::space::JOURNAL_VERSION
                        || data["home"] != serde_json::json!(self.space)
                    {
                        return Err(changed());
                    }
                }
                _ => return Err(changed()),
            }
            expected.files.push(item.path());
        }
        drop(pinned);
        // Reuse the private scratch checks for hard links and live handles.
        if !expected.remove(&path, self.space)? {
            return Err(changed());
        }
        Ok(())
    }
    // Only look for file names in this experiment's fresh WebView profile.
    // A recovered helper failure must not look like a clean stress run. Do
    // not open a dump or look outside the registered browser directory.
    pub fn check_reports(&self) -> io::Result<()> {
        let invalid = || io::Error::other("测试 WebView 目录发生变化，保留原样");
        let browser = self.path.join("EBWebView");
        let _browser =
            taskfoot::disk::selection::directory(&browser, self.browser).map_err(|_| invalid())?;
        let mut parent = browser;
        let mut pins = Vec::new();
        for name in ["Crashpad", "reports"] {
            parent.push(name);
            match fs::symlink_metadata(&parent) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e),
                Ok(_) => {}
            }
            let id = directory_id(&parent)?;
            pins.push(taskfoot::disk::selection::directory(&parent, id).map_err(|_| invalid())?);
        }
        let mut count = 0;
        for item in fs::read_dir(&parent)? {
            if item?
                .path()
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("dmp"))
            {
                count += 1;
            }
        }
        if count > 0 {
            return Err(io::Error::other(format!(
                "发现 {count} 份 WebView2 异常记录，本轮失败。保留本轮测试目录，请勿分享转储文件"
            )));
        }
        Ok(())
    }

    pub fn finish(self) -> io::Result<()> {
        self.check_reports()?;
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let error = || io::Error::other("测试 WebView 目录发生变化，保留原样");
        let temp = self.path.join(TEMP);
        let root = parent.parent().ok_or_else(error)?;
        let browser = self.path.join("EBWebView");
        let verified = |removed: bool| -> io::Result<()> {
            if directory_id(root)? != self.root
                || directory_id(parent)? != self.home
                || directory_id(&self.path)? != self.id
                || if removed {
                    temp.try_exists()?
                } else {
                    directory_id(&temp)? != self.scratch
                }
            {
                return Err(error());
            }
            Ok(())
        };
        // The browser may flush cache files for a moment after WM_CLOSE.
        let mut removed = false;
        let mut browser_removed = false;
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(200));
            verified(removed)?;
            let pinned =
                taskfoot::disk::selection::directory(&self.path, self.id).map_err(|_| error())?;
            if !browser_removed && directory_id(&browser)? != self.browser {
                return Err(error());
            }
            if fs::read_dir(&self.path)?
                .any(|e| !e.is_ok_and(|e| e.file_name() == "EBWebView" || e.file_name() == TEMP))
            {
                return Err(error());
            }
            let v = inventory_with_space(&self.path, Budget::default(), 2)?;
            if !v.scan.complete || v.root_id != self.id {
                continue;
            }
            if !removed {
                let transfers = scratch_layout(&temp)?.ok_or_else(error)?;
                verified(false)?;
                if !transfers.remove(&temp, self.scratch)? {
                    continue;
                }
                removed = true;
            }
            verified(true)?;
            if !browser_removed {
                if directory_id(&browser)? != self.browser {
                    return Err(error());
                }
                if fs::remove_dir_all(&browser).is_err() {
                    continue;
                }
                browser_removed = true;
            }
            drop(pinned);
            if fs::remove_dir(&self.path).is_ok() {
                if directory_id(root)? != self.root || directory_id(parent)? != self.home {
                    return Err(error());
                }
                self.finish_space(parent)?;
                // Windows sometimes creates these empty shell cache directories
                // in the brand new LOCALAPPDATA. Never remove any cache files.
                if self.cache_new {
                    for name in ["Microsoft/Windows/Caches", "Microsoft/Windows", "Microsoft"] {
                        let dir = root.join(name);
                        if dir.try_exists()? {
                            directory_id(&dir)?;
                            fs::remove_dir(dir)?;
                        }
                    }
                }
                return Ok(());
            }
        }
        Err(error())
    }
}
