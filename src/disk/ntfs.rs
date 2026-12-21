//! Only the volume is opened by absolute name. Every lookup after that uses
//! one component relative to a live directory handle, including root validation.
use crate::contracts::DirectoryId;
use std::{
    ffi::{OsStr, OsString, c_void},
    io,
    mem::{offset_of, size_of},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_HANDLE_EOF, ERROR_NO_MORE_FILES, GetLastError, HANDLE, OBJ_CASE_INSENSITIVE,
        RtlNtStatusToDosError, SetLastError, UNICODE_STRING,
    },
    Storage::FileSystem::*,
    System::{IO::IO_STATUS_BLOCK, SystemInformation::GetSystemWindowsDirectoryW},
};

// The crate enables Win32, not WDK. NtOpenFile provides RootDirectory, which
// CreateFileW lacks. NtOpenFile never creates a missing component.
#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root: HANDLE,
    name: *const UNICODE_STRING,
    attributes: u32,
    security_descriptor: *const c_void,
    quality_of_service: *const c_void,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtOpenFile(
        file: *mut HANDLE,
        access: u32,
        attributes: *const ObjectAttributes,
        status: *mut IO_STATUS_BLOCK,
        share: u32,
        options: u32,
    ) -> i32;
}

const FILE_DIRECTORY_FILE: u32 = 1;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x20;
const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_OPEN_NO_RECALL: u32 = 0x0040_0000;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidInput.into()
}

pub(super) fn skip_reason(attrs: u32) -> Option<&'static str> {
    if attrs
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
    {
        Some("cloud_skipped")
    } else if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Some("reparse_skipped")
    } else {
        None
    }
}

pub(super) struct Node {
    handle: OwnedHandle,
    pub id: DirectoryId,
    pub basic: FILE_BASIC_INFO,
    pub standard: FILE_STANDARD_INFO,
}

// All info types below are fixed-size, initialized Win32 output structures.
macro_rules! info {
    ($handle:expr, $class:ident, $ty:ty) => {{
        let mut result = <$ty>::default();
        // SAFETY: the caller pairs each class with its corresponding type.
        if unsafe {
            GetFileInformationByHandleEx(
                $handle.as_raw_handle(),
                $class,
                ptr::from_mut(&mut result).cast(),
                size_of::<$ty>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        result
    }};
}

impl Node {
    fn open(parent: Option<&Self>, name: &OsStr, directory: bool, list: bool) -> io::Result<Self> {
        Self::open_as(parent, name, directory, list, Access::Metadata)
    }

    fn open_as(
        parent: Option<&Self>,
        name: &OsStr,
        directory: bool,
        list: bool,
        mode: Access,
    ) -> io::Result<Self> {
        let mut wide: Vec<u16> = name.encode_wide().collect();
        let len = u16::try_from(wide.len() * 2).map_err(|_| invalid())?;
        let name = UNICODE_STRING {
            Length: len,
            MaximumLength: len,
            Buffer: wide.as_mut_ptr(),
        };
        let object = ObjectAttributes {
            length: size_of::<ObjectAttributes>() as u32,
            root: parent.map_or(ptr::null_mut(), |p| p.handle.as_raw_handle()),
            name: &name,
            attributes: OBJ_CASE_INSENSITIVE,
            security_descriptor: ptr::null(),
            quality_of_service: ptr::null(),
        };
        let mut handle = ptr::null_mut();
        let options = FILE_OPEN_REPARSE_POINT
            | FILE_SYNCHRONOUS_IO_NONALERT
            | if directory {
                FILE_DIRECTORY_FILE
            } else {
                FILE_NON_DIRECTORY_FILE | FILE_OPEN_NO_RECALL
            };
        let mut access = FILE_READ_ATTRIBUTES | SYNCHRONIZE;
        if directory && list {
            access |= FILE_LIST_DIRECTORY;
        }
        // Normal scans pin directory names. A running task must remain free
        // to rename its own scratch directories while we sample them.
        let share = match mode {
            Access::Sample => FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            Access::Metadata => {
                FILE_SHARE_READ | FILE_SHARE_WRITE | if directory { 0 } else { FILE_SHARE_DELETE }
            }
            Access::Test => {
                // Check sharing without reading data. Never request write access.
                access |= FILE_READ_DATA;
                0
            }
            Access::ReadConfig => {
                access |= FILE_READ_DATA;
                FILE_SHARE_READ
            }
            Access::EditConfig => {
                access |= FILE_READ_DATA | DELETE;
                0
            }
            Access::Rename => {
                access |= DELETE;
                0
            }
        };
        // SAFETY: all input pointers and the optional parent handle live through
        // this synchronous open. No content is read and nothing is created.
        let status = unsafe {
            NtOpenFile(
                &mut handle,
                access,
                &object,
                &mut IO_STATUS_BLOCK::default(),
                share,
                options,
            )
        };
        if status < 0 {
            return Err(io::Error::from_raw_os_error(
                unsafe { RtlNtStatusToDosError(status) } as i32,
            ));
        }
        // SAFETY: successful NtOpenFile transfers one owned handle.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        Self::from_file(handle, directory)
    }

    pub(super) fn from_file(handle: OwnedHandle, directory: bool) -> io::Result<Self> {
        let basic = info!(handle, FileBasicInfo, FILE_BASIC_INFO);
        let standard = info!(handle, FileStandardInfo, FILE_STANDARD_INFO);
        let identity = info!(handle, FileIdInfo, FILE_ID_INFO);
        let id = DirectoryId {
            volume: identity.VolumeSerialNumber,
            file_id: identity.FileId.Identifier,
        };
        if id.file_id == [0; 16]
            || standard.DeletePending
            || standard.Directory != directory
            || standard.EndOfFile < 0
            || standard.NumberOfLinks == 0
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            handle,
            id,
            basic,
            standard,
        })
    }

    pub(super) fn config_contents(&self, limit: usize) -> io::Result<Vec<u8>> {
        use std::io::Read;
        if self.standard.NumberOfLinks != 1
            || self.standard.Directory
            || self.standard.EndOfFile as u64 > limit as u64
            || skip_reason(self.basic.FileAttributes).is_some()
            || self.extra_stream()?
        {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        std::fs::File::from(self.handle.try_clone()?)
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as i64 != self.standard.EndOfFile {
            return Err(invalid());
        }
        Ok(bytes)
    }

    pub fn child(&self, entry: &Entry) -> io::Result<Self> {
        self.checked_child(entry, Access::Metadata)
    }

    pub(super) fn checked_child(&self, entry: &Entry, mode: Access) -> io::Result<Self> {
        let directory = entry.attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
        let child = Self::open_as(
            Some(self),
            OsStr::new(&entry.name),
            directory,
            directory,
            mode,
        )?;
        if child.id.volume != self.id.volume || child.id.file_id != entry.file_id {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(child)
    }

    pub(super) fn named(&self, name: &str, directory: bool, mode: Access) -> io::Result<Self> {
        if !valid_name(name) || name == "." || name == ".." {
            return Err(invalid());
        }
        let child = Self::open_as(Some(self), OsStr::new(name), directory, directory, mode)?;
        if child.id.volume != self.id.volume || skip_reason(child.basic.FileAttributes).is_some() {
            return Err(invalid());
        }
        Ok(child)
    }

    /// Query the same pinned, non-reparse default stream. FileStandardInfo
    /// alone can describe the logical extent of a sparse or compressed file.
    pub(super) fn allocation(&self) -> io::Result<i64> {
        let bytes = if self.basic.FileAttributes
            & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED)
            != 0
        {
            info!(self.handle, FileCompressionInfo, FILE_COMPRESSION_INFO).CompressedFileSize
        } else {
            self.standard.AllocationSize
        };
        if bytes < 0 { Err(invalid()) } else { Ok(bytes) }
    }
    pub fn changed(&self) -> io::Result<bool> {
        let now = info!(self.handle, FileBasicInfo, FILE_BASIC_INFO);
        Ok(now.ChangeTime != self.basic.ChangeTime
            || now.FileAttributes != self.basic.FileAttributes)
    }

    /// A movable object must have no extra NTFS data streams. One unnamed
    /// data stream on a file or no stream on a directory is sufficient.
    /// Any second record is a hold; never read or record stream contents.
    pub(super) fn extra_stream(&self) -> io::Result<bool> {
        let mut data = [0u64; 128];
        // SAFETY: live handle, aligned buffer and exact length. On success
        // Windows can set ERROR_HANDLE_EOF for a streamless directory.
        let (ok, code) = unsafe {
            SetLastError(0);
            let ok = GetFileInformationByHandleEx(
                self.handle.as_raw_handle(),
                FileStreamInfo,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
            );
            (ok, GetLastError())
        };
        if code == ERROR_HANDLE_EOF && self.standard.Directory && data[0] == 0 {
            return Ok(false);
        }
        if ok == 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        // SAFETY: the fixed header fits in the initialized u64 array.
        let first = unsafe { &*data.as_ptr().cast::<FILE_STREAM_INFO>() };
        if first.NextEntryOffset != 0 {
            return Ok(true);
        }
        let start = offset_of!(FILE_STREAM_INFO, StreamName);
        let bytes = first.StreamNameLength as usize;
        if bytes == 0 || !bytes.is_multiple_of(2) || start + bytes > size_of_val(&data) {
            return Err(invalid());
        }
        // SAFETY: the bounded UTF-16 tail remains inside the aligned buffer.
        let name = unsafe {
            std::slice::from_raw_parts(data.as_ptr().byte_add(start).cast::<u16>(), bytes / 2)
        };
        Ok(!name.iter().copied().eq("::$DATA".encode_utf16()))
    }

    /// Source is the exact object opened with DELETE access. The caller
    /// pins both parents through this call. Windows must refuse a collision.
    pub(super) fn rename_to(&self, parent: &Root, name: &str) -> io::Result<()> {
        if !valid_name(name)
            || name == "."
            || name == ".."
            || parent.node.id.volume != self.id.volume
        {
            return Err(invalid());
        }
        // parent.path comes from the validated handle, with its original
        // verbatim drive prefix stripped. Restore it for the Win32 call.
        let wide: Vec<u16> = r"\\?\"
            .encode_utf16()
            .chain(parent.path.join(name).as_os_str().encode_wide())
            .collect();
        if wide.len() >= 32760 {
            return Err(invalid());
        }
        let length = size_of::<FILE_RENAME_INFO>() + wide.len() * 2;
        let mut data = vec![0_u64; length.div_ceil(8)];
        let info = data.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: the u64 buffer is aligned and includes the variable UTF-16
        // tail and terminator. Zero means ReplaceIfExists=false and null root.
        let ok = unsafe {
            (*info).FileNameLength = (wide.len() * 2) as u32;
            ptr::copy_nonoverlapping(
                wide.as_ptr(),
                ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
                wide.len(),
            );
            SetFileInformationByHandle(
                self.handle.as_raw_handle(),
                FileRenameInfo,
                info.cast(),
                length as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn final_path(&self) -> io::Result<PathBuf> {
        let mut buf = vec![0; 32768];
        // SAFETY: supplied buffer size is expressed in UTF-16 units.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                self.handle.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED,
            )
        } as usize;
        if n < 7 || n >= buf.len() || !buf.starts_with(&[92, 92, 63, 92]) {
            return Err(invalid());
        }
        Ok(OsString::from_wide(&buf[4..n]).into())
    }

    /// Reopen an approved parent on the same local volume. The private
    /// recovery record need not contain its absolute path. Revalidate the
    /// entire normalized path and the full ID before using the directory.
    pub(super) fn parent_by_id(&self, expected: DirectoryId) -> io::Result<Root> {
        if expected.volume != self.id.volume || expected.file_id == [0; 16] {
            return Err(invalid());
        }
        let descriptor = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: ExtendedFileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 {
                ExtendedFileId: FILE_ID_128 {
                    Identifier: expected.file_id,
                },
            },
        };
        // SAFETY: the volume hint stays open, descriptor matches its tag.
        let handle = unsafe {
            OpenFileById(
                self.handle.as_raw_handle(),
                &descriptor,
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            )
        };
        if handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful OpenFileById returns a newly owned handle.
        let dir = Self::from_file(unsafe { OwnedHandle::from_raw_handle(handle) }, true)?;
        if dir.id != expected || skip_reason(dir.basic.FileAttributes).is_some() {
            return Err(invalid());
        }
        let pinned = root(&dir.final_path()?)?;
        if pinned.node.id != expected {
            return Err(invalid());
        }
        Ok(pinned)
    }

    pub(super) fn volume(letter: u8) -> io::Result<Self> {
        let drive = [letter as u16, 58, 0];
        let mut buf = [0; 1024];
        // SAFETY: drive is NUL terminated and buf is writable.
        if unsafe { QueryDosDeviceW(drive.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let end = buf.iter().position(|&u| u == 0).ok_or_else(invalid)?;
        let target = String::from_utf16(&buf[..end]).map_err(|_| invalid())?;
        // Reject mapped drives, SUBST and redirects before opening anything.
        if !target
            .strip_prefix(r"\Device\HarddiskVolume")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(invalid());
        }
        let volume = Self::open(None, OsStr::new(&format!("{target}\\")), true, false)?;
        let mut fs = [0u16; 16];
        // SAFETY: only the filesystem name buffer is requested.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                volume.handle.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                fs.as_mut_ptr(),
                fs.len() as u32,
            )
        };
        if ok == 0
            || fs[..5] != [78, 84, 70, 83, 0]
            || skip_reason(volume.basic.FileAttributes).is_some()
        {
            return Err(invalid());
        }
        Ok(volume)
    }

    // Read one batch of names and IDs from the handle itself. Returning false
    // from visit stops iteration immediately, even in a huge single directory.
    pub fn entries(&self, mut visit: impl FnMut(io::Result<Entry>) -> bool) -> io::Result<()> {
        self.entries_timed(|entry, _, _| visit(entry))
    }

    pub(super) fn entries_timed(
        &self,
        mut visit: impl FnMut(io::Result<Entry>, i64, i64) -> bool,
    ) -> io::Result<()> {
        let mut buffer = [0u64; 2048];
        loop {
            // SAFETY: buffer is 8-byte aligned and its full byte size is passed.
            if unsafe {
                GetFileInformationByHandleEx(
                    self.handle.as_raw_handle(),
                    FileIdExtdDirectoryInfo,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(&buffer) as u32,
                )
            } == 0
            {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                    return Ok(());
                }
                return Err(err);
            }
            let mut pos = 0;
            loop {
                if pos + size_of::<FILE_ID_EXTD_DIR_INFO>() > size_of_val(&buffer) {
                    return Err(invalid());
                }
                // SAFETY: record starts at a validated aligned offset in a
                // zero-initialized buffer. The flexible tail is bounded below.
                let record = unsafe {
                    &*buffer
                        .as_ptr()
                        .byte_add(pos)
                        .cast::<FILE_ID_EXTD_DIR_INFO>()
                };
                let next = record.NextEntryOffset as usize;
                let start = pos + offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
                let bytes = record.FileNameLength as usize;
                if bytes == 0
                    || !bytes.is_multiple_of(2)
                    || start + bytes > size_of_val(&buffer)
                    || (next != 0 && (!next.is_multiple_of(8) || pos + next < start + bytes))
                {
                    return Err(invalid());
                }
                // SAFETY: the name is inside the same aligned allocation.
                let name = unsafe {
                    std::slice::from_raw_parts(
                        buffer.as_ptr().byte_add(start).cast::<u16>(),
                        bytes / 2,
                    )
                };
                if name != [46] && name != [46, 46] {
                    let entry = String::from_utf16(name)
                        .map_err(|_| invalid())
                        .and_then(|name| {
                            if !valid_name(&name) {
                                return Err(invalid());
                            }
                            Ok(Entry {
                                name,
                                attrs: record.FileAttributes,
                                file_id: record.FileId.Identifier,
                            })
                        });
                    if !visit(entry, record.CreationTime, record.LastWriteTime) {
                        return Ok(());
                    }
                }
                if next == 0 {
                    break;
                }
                pos += next;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Access {
    Metadata,
    Sample,
    Test,
    Rename,
    ReadConfig,
    EditConfig,
}

pub(super) struct Entry {
    pub name: String,
    pub attrs: u32,
    pub file_id: [u8; 16],
}

pub(super) fn valid_name(name: &str) -> bool {
    // A DOS device basename stays reserved even with an extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "NUL" | "AUX" | "CON" | "PRN" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    {
        return false;
    }
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains(['\\', '/', ':', '<', '>', '"', '|', '?', '*'])
        && crate::contracts::safe_display(name)
}

fn check_scope(path: &Path) -> io::Result<()> {
    let normalized = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let actual = normalized(path);
    let mut buf = [0; 32768];
    // SAFETY: buffer length is expressed in UTF-16 units.
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(invalid());
    }
    let system = normalized(Path::new(&OsString::from_wide(&buf[..n])));
    let home = std::env::home_dir().ok_or_else(invalid)?;
    let home = normalized(&home);
    if actual == home
        || home.starts_with(&format!("{actual}\\"))
        || system.starts_with(&format!("{actual}\\"))
        || actual == system
        || actual.starts_with(&format!("{system}\\"))
        || matches!(
            actual.split('\\').nth(1),
            None | Some("windows" | "system volume information" | "$recycle.bin")
        )
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) struct Root {
    pub node: Node,
    pub path: PathBuf,
    ancestors: Vec<Node>,
}

impl Root {
    // Only used when reviewing a user-requested move. Check marker names
    // against already pinned directories without indexing their contents.
    pub(super) fn unmanaged(&self) -> bool {
        self.ancestors.iter().skip(1).chain([&self.node]).all(|node|{
            [".git",".svn",".hg","PG_VERSION","CURRENT","Cargo.toml","package.json","pyproject.toml","go.mod","pom.xml"].iter().all(|name|{
                matches!(node.named(name,false,Access::Metadata),Err(e) if e.kind()==io::ErrorKind::NotFound)
            })
        })
    }

    pub(super) fn contains_id(&self, id: DirectoryId) -> bool {
        self.node.id == id || self.ancestors.iter().any(|n| n.id == id)
    }

    // A nested package may belong to an outer worktree or a managed data
    // directory. Do not let a missing .git at the package imply a clean tree.
    pub(super) fn separate_package(&self) -> bool {
        let absent = |dir: &Node, marker: &str| {
            matches!(dir.named(marker,false,Access::Metadata),
            Err(e) if e.kind()==io::ErrorKind::NotFound)
        };
        self.ancestors
            .iter()
            .skip(1)
            .all(|dir| [".git", "package.json"].iter().all(|s| absent(dir, s)))
            && self
                .ancestors
                .iter()
                .skip(1)
                .chain([&self.node])
                .all(|dir| {
                    [".svn", ".hg", "PG_VERSION", "CURRENT"]
                        .iter()
                        .all(|s| absent(dir, s))
                })
    }

    /// Check pinned components from the approved root downwards only.
    /// Treat an inaccessible marker (even an empty .git directory) as a hold.
    pub(super) fn marker_free(&self, base: DirectoryId) -> bool {
        let mut inside = false;
        for node in self.ancestors.iter().chain([&self.node]) {
            inside |= node.id == base;
            if inside {
                for marker in [".git", "PG_VERSION"] {
                    if !matches!(node.named(marker, false, Access::Metadata),
                                 Err(e) if e.kind() == io::ErrorKind::NotFound)
                    {
                        return false;
                    }
                }
            }
        }
        inside
    }
}

pub(super) fn root(input: &Path) -> io::Result<Root> {
    if input.as_os_str().is_empty() || input.has_root() != input.is_absolute() {
        return Err(invalid());
    }
    for component in input.components() {
        match component {
            Component::Prefix(p)
                if !matches!(p.kind(), Prefix::Disk(_)) || !input.is_absolute() =>
            {
                return Err(invalid());
            }
            Component::ParentDir => return Err(invalid()),
            Component::Normal(n) if !n.to_str().is_some_and(valid_name) => return Err(invalid()),
            _ => {}
        }
    }
    let absolute = std::path::absolute(input)?;
    let mut parts = absolute.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(invalid());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(invalid());
    };
    if parts.next() != Some(Component::RootDir) || parts.as_path().as_os_str().is_empty() {
        return Err(invalid());
    }
    check_scope(&absolute)?;
    let mut node = Node::volume(letter)?;
    let mut ancestors = Vec::new();
    let mut parts = parts.peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(invalid());
        };
        if !name.to_str().is_some_and(valid_name) {
            return Err(invalid());
        }
        let child = Node::open(Some(&node), name, true, parts.peek().is_none())?;
        if skip_reason(child.basic.FileAttributes).is_some() || child.id.volume != node.id.volume {
            return Err(invalid());
        }
        ancestors.push(node);
        node = child;
    }
    let path = node.final_path()?;
    check_scope(&path)?;
    Ok(Root {
        node,
        path,
        ancestors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_and_reparse_attributes_are_not_opened_as_regular_files() {
        for attr in [
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            assert_eq!(
                skip_reason(attr | FILE_ATTRIBUTE_DIRECTORY),
                Some("cloud_skipped")
            );
        }
        assert_eq!(
            skip_reason(FILE_ATTRIBUTE_REPARSE_POINT),
            Some("reparse_skipped")
        );
        assert_eq!(skip_reason(FILE_ATTRIBUTE_ARCHIVE), None);
    }
}
