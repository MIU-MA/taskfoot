//! Only for freshly created demo and benchmark profiles, never user history.
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk::{Progress, directory_id, inventory_with_space, safety},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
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
fn scratch_layout(dir: &Path) -> io::Result<bool> {
    // The only non-default attribute seen on transfer files is HIDDEN.
    // Reject read-only, system, encrypted, reparse and all unknown flags.
    let folder = |path: &Path| -> io::Result<bool> {
        let bits = fs::symlink_metadata(path)?.file_attributes();
        Ok(bits & !FILE_ATTRIBUTE_ARCHIVE == FILE_ATTRIBUTE_DIRECTORY)
    };
    if !folder(dir)? {
        return Ok(false);
    }
    for part in fs::read_dir(dir)? {
        let part = part?;
        if !folder(&part.path())? {
            return Ok(false);
        }
        let name = part.file_name();
        let Some((pid, serial)) = name
            .to_str()
            .and_then(|s| s.strip_prefix("msedgeedge_BITS_"))
            .and_then(|s| s.split_once('_'))
        else {
            return Ok(false);
        };
        if ![pid, serial]
            .into_iter()
            .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        {
            return Ok(false);
        }
        directory_id(&part.path())?;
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
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub struct Profile {
    path: PathBuf,
    home: DirectoryId,
    id: DirectoryId,
    root: DirectoryId,
    scratch: DirectoryId,
    cache_new: bool,
}
impl Profile {
    pub fn new(root: &Path) -> io::Result<Self> {
        let home = root.join("TaskFoot");
        let path = home.join("WebView");
        let checked = directory_id(&home)?;
        fs::create_dir(&path)?;
        let id = directory_id(&path)?;
        let temp = temporary(root);
        fs::create_dir(&temp)?;
        Ok(Self {
            path,
            home: checked,
            id,
            root: directory_id(root)?,
            scratch: directory_id(&temp)?,
            cache_new: !root.join("Microsoft").try_exists()?,
        })
    }
    pub fn finish(self) -> io::Result<()> {
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let error = || io::Error::other("测试 WebView 目录发生变化，保留原样");
        let temp = self.path.join(TEMP);
        let verified = |removed: bool| -> io::Result<()> {
            if directory_id(parent)? != self.home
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
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(200));
            verified(removed)?;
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
                if !scratch_layout(&temp)? {
                    return Err(error());
                }
                if let Some(i) = v.space.iter().position(|r| r.path == TEMP) {
                    let probe = safety::probe_location(&self.path, &v, i, &Progress::default());
                    if probe.warnings.iter().any(|&w| w != "special_attributes")
                        || probe.busy_files > 0
                    {
                        continue;
                    }
                } else if fs::read_dir(&temp)?.next().is_some() {
                    return Err(error());
                }
                verified(false)?;
                fs::remove_dir_all(&temp)?;
                removed = true;
            }
            verified(true)?;
            let browser = self.path.join("EBWebView");
            if browser.try_exists()? {
                directory_id(&browser)?;
                if fs::remove_dir_all(&browser).is_err() {
                    continue;
                }
            }
            if fs::remove_dir(&self.path).is_ok() {
                let root = parent.parent().ok_or_else(error)?;
                if directory_id(root)? != self.root {
                    return Err(error());
                }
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
