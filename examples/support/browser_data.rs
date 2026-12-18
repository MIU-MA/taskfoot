//! Only for freshly created demo and benchmark profiles, never user history.
use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk::{directory_id, inventory},
};

pub struct Profile {
    path: PathBuf,
    home: DirectoryId,
    id: DirectoryId,
    root: DirectoryId,
    cache_new: bool,
}
impl Profile {
    pub fn new(root: &Path) -> io::Result<Self> {
        let home = root.join("TaskFoot");
        let path = home.join("WebView");
        let checked = directory_id(&home)?;
        fs::create_dir(&path)?;
        let id = directory_id(&path)?;
        Ok(Self {
            path,
            home: checked,
            id,
            root: directory_id(root)?,
            cache_new: !root.join("Microsoft").try_exists()?,
        })
    }
    pub fn finish(self) -> io::Result<()> {
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let error = || io::Error::other("测试 WebView 目录发生变化，保留原样");
        let verified = || -> io::Result<()> {
            if directory_id(parent)? != self.home || directory_id(&self.path)? != self.id {
                return Err(error());
            }
            Ok(())
        };
        // The browser may flush cache files for a moment after WM_CLOSE.
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(200));
            verified()?;
            if fs::read_dir(&self.path)?
                .any(|e| e.is_err() || e.unwrap().file_name() != "EBWebView")
            {
                return Err(error());
            }
            let v = inventory(&self.path, Budget::default())?;
            if !v.scan.complete || v.root_id != self.id {
                continue;
            }
            verified()?;
            if fs::remove_dir_all(&self.path).is_ok() {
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
