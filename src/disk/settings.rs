//! Explicit local connector files only. The scanner never calls this module.
//! Pin the complete parent chain and keep the old file open exclusively during
//! opt-in changes. A concurrent writer can prevent publication, never be replaced.
use super::ntfs::{self, Access, Node, Root};
use crate::contracts::DirectoryId;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_READONLY, FILE_READ_ATTRIBUTES, FILE_WRITE_DATA,
};

pub(crate) const LIMIT: usize = 1024 * 1024;
const NAME: &str = "hooks.json";

pub(crate) struct Project {
    root: Root,
}

impl Project {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            root: ntfs::root(path)?,
        })
    }
    pub fn id(&self) -> DirectoryId {
        self.root.node.id
    }
    pub fn path(&self) -> &Path {
        &self.root.path
    }

    fn directory(&self) -> io::Result<Root> {
        let dir = ntfs::root(&self.root.path.join(".codex"))?;
        if !dir.contains_id(self.id()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(dir)
    }

    pub fn read(&self) -> io::Result<Option<Vec<u8>>> {
        match self
            .directory()
            .and_then(|dir| dir.node.named(NAME, false, Access::ReadConfig))
        {
            Ok(file) => file.config_contents(LIMIT).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Any edited configuration is retained verbatim under a new, non-executable
    /// backup name. Failure after the first rename leaves it there if another
    /// writer has claimed hooks.json. Never delete the new writer's file.
    pub fn publish(&self, expected: Option<&[u8]>, data: &[u8], backup: &str) -> io::Result<()> {
        if data.len() > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if expected.is_none() {
            match fs::create_dir(self.root.path.join(".codex")) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        let dir = self.directory()?;
        let original = if let Some(before) = expected {
            let file = dir.node.named(NAME, false, Access::EditConfig)?;
            if file.basic.FileAttributes & FILE_ATTRIBUTE_READONLY != 0
                || file.config_contents(LIMIT)? != before
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Some(file)
        } else {
            match dir.node.named(NAME, false, Access::Metadata) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                _ => return Err(io::ErrorKind::AlreadyExists.into()),
            }
            None
        };
        let staging = dir.path.join(format!("taskfoot-{}.part", Uuid::new_v4()));
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .access_mode(DELETE | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES)
            .share_mode(0)
            .open(staging)?;
        f.write_all(data)?;
        f.sync_all()?;
        let next = Node::from_file(f.into(), false)?;
        if let Some(ref file) = original {
            file.rename_to(&dir, backup)?;
        }
        if let Err(e) = next.rename_to(&dir, NAME) {
            if let Some(file) = original {
                let _ = file.rename_to(&dir, NAME);
            }
            return Err(e);
        }
        Ok(())
    }
}
