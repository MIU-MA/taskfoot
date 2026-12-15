use std::{fs::File, path::Path};
use taskfoot::disk::directory_id;

// Only point an empty synthetic directory at a peer in the same test fixture.
pub fn link(base: &Path, junction: &Path, outside: &Path) {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::GENERIC_WRITE,
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
        System::{
            IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT,
            SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
        },
    };
    assert!(junction.starts_with(base) && outside.starts_with(base));
    for dir in [base, junction, outside] {
        directory_id(dir).unwrap();
    }
    assert!(junction.read_dir().unwrap().next().is_none());
    // Construct a mount-point reparse buffer without a shell or symlink privilege.
    let target = outside.to_str().unwrap();
    let substitute: Vec<u16> = format!(r"\??\{target}").encode_utf16().collect();
    let print: Vec<u16> = target.encode_utf16().collect();
    let sub_bytes = (substitute.len() * 2) as u16;
    let print_bytes = (print.len() * 2) as u16;
    let mut data = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for value in [
        12 + sub_bytes + print_bytes,
        0,
        0,
        sub_bytes,
        sub_bytes + 2,
        print_bytes,
    ]
    .into_iter()
    .chain(substitute)
    .chain([0])
    .chain(print)
    .chain([0])
    {
        data.extend(value.to_le_bytes());
    }
    let handle = File::options()
        .access_mode(GENERIC_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(junction)
        .unwrap();
    let mut returned = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            data.as_ptr().cast(),
            data.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    drop(handle);
}
