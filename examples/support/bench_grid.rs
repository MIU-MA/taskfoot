//! Only the benchmark owns this synthetic grid. Match each original object
//! before removing it, without recursing over any names added by other tools.
use super::{check, directory_id};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use taskfoot::{contracts::DirectoryId, disk::selection};
use windows_sys::Win32::Storage::FileSystem::*;

const BODY: [u8; 128] = [0; 128];

#[derive(PartialEq)]
struct Tag(DirectoryId, i64);

fn tag(file: &File) -> io::Result<Tag> {
    let mut id = FILE_ID_INFO::default();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: both output objects match the SDK size. These are local,
    // ordinary files on the verified NTFS test volume.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of_val(&id) as u32,
        ) == 0
            || GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0
    } {
        return Err(io::Error::last_os_error());
    }
    check(
        id.FileId.Identifier != [0; 16]
            && info.nNumberOfLinks == 1
            && info.nFileSizeHigh == 0
            && info.nFileSizeLow == BODY.len() as u32
            && info.dwFileAttributes & !(FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_ARCHIVE) == 0,
        "测试文件类型、链接或长度已变化",
    )?;
    let modified = (i64::from(info.ftLastWriteTime.dwHighDateTime) << 32)
        | i64::from(info.ftLastWriteTime.dwLowDateTime);
    Ok(Tag(
        DirectoryId {
            volume: id.VolumeSerialNumber,
            file_id: id.FileId.Identifier,
        },
        modified,
    ))
}
fn pin(path: &Path, id: DirectoryId) -> io::Result<selection::Pinned> {
    selection::directory(path, id).map_err(io::Error::other)
}
fn remove_sample(path: &Path, expected: &Tag) -> io::Result<()> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES | DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(0)
        .open(path)?;
    check(&tag(&file)? == expected, "测试文件已被替换或改写，保留原样")?;
    let mark = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: this is the same exclusive handle just verified. No re-open by path.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const mark).cast(),
            size_of_val(&mark) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub struct Grid {
    files: Vec<Tag>,
    dirs: Vec<(PathBuf, DirectoryId)>,
}

impl Grid {
    pub fn create(data: &Path, id: DirectoryId) -> io::Result<Self> {
        let _sample = pin(data, id)?;
        let mut grid = Self {
            files: Vec::with_capacity(10_000),
            dirs: Vec::with_capacity(400),
        };
        for i in 0..100 {
            let mut dir = data.to_owned();
            let mut guards = vec![];
            for part in [&*format!("case-{i}"), "node_modules", "dep", "src"] {
                dir.push(part);
                fs::create_dir(&dir)?;
                let id = directory_id(&dir)?;
                guards.push(pin(&dir, id)?);
                grid.dirs.push((dir.clone(), id));
            }
            for j in 0..100 {
                let path = dir.join(format!("chunk-{j}.js"));
                File::create_new(&path)?.write_all(&BODY)?;
                // Windows finalizes the write timestamp on closing the writer.
                let file = File::options()
                    .access_mode(FILE_READ_ATTRIBUTES)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(path)?;
                grid.files.push(tag(&file)?);
            }
        }
        Ok(grid)
    }

    pub fn finish(self, data: &Path, id: DirectoryId) -> io::Result<()> {
        let _sample = pin(data, id)?;
        for (i, part) in self.dirs.chunks_exact(4).enumerate() {
            let (leaf, expected) = &part[3];
            let _pin = pin(leaf, *expected)?;
            for j in 0..100 {
                remove_sample(
                    &leaf.join(format!("chunk-{j}.js")),
                    &self.files[i * 100 + j],
                )?;
            }
        }
        for (dir, id) in self.dirs.iter().rev() {
            check(directory_id(dir)? == *id, "样本子目录已变化")?;
            fs::remove_dir(dir)?;
        }
        Ok(())
    }
}

#[test]
fn changed_grid_file_is_preserved() {
    let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    let _base = pin(&parent, directory_id(&parent).unwrap()).unwrap();
    let root = parent.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let lock = pin(&root, directory_id(&root).unwrap()).unwrap();
    let path = root.join("chunk-0.js");
    File::create_new(&path).unwrap().write_all(&BODY).unwrap();
    let original = tag(&File::open(&path).unwrap()).unwrap();
    let keep = root.join("held.js");
    fs::rename(&path, &keep).unwrap();
    File::create_new(&path).unwrap().write_all(&BODY).unwrap();
    assert!(remove_sample(&path, &original).is_err());
    let other = tag(&File::open(&path).unwrap()).unwrap();
    remove_sample(&path, &other).unwrap();
    remove_sample(&keep, &original).unwrap();
    drop(lock);
    fs::remove_dir(&root).unwrap();
}
