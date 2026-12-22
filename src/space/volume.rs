use super::*;
use windows_sys::Win32::{
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
    System::{SystemInformation::GetSystemWindowsDirectoryW, WindowsProgramming::DRIVE_FIXED},
    UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW},
};

pub(super) fn system_drive() -> u8 {
    let mut name = [0u16; 32768];
    // SAFETY: Windows writes at most the number of UTF-16 units provided.
    let n = unsafe { GetSystemWindowsDirectoryW(name.as_mut_ptr(), name.len() as u32) };
    if (2..name.len() as u32).contains(&n) && name[1] == 58 {
        (name[0] as u8).to_ascii_uppercase()
    } else {
        b'C'
    }
}

// Hooks only need a volume-checked free-space reading. In particular, do
// not start a Shell apartment or query the recycle bin on a launch path.
pub(super) fn system_free() -> Option<(char, u64, u64)> {
    fixed_free(system_drive())
}

pub(crate) fn fixed_free(letter: u8) -> Option<(char, u64, u64)> {
    if !letter.is_ascii_uppercase() {
        return None;
    }
    let serial = discovery::volume(letter).ok()?;
    let path = [letter as u16, 58, 92, 0];
    let mut free = 0;
    // SAFETY: a terminated local root and a writable u64, optional outputs null.
    if unsafe {
        GetDriveTypeW(path.as_ptr()) == DRIVE_FIXED
            && GetDiskFreeSpaceExW(
                path.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
    } && discovery::volume(letter).ok() == Some(serial)
    {
        Some((letter as char, serial, free))
    } else {
        None
    }
}

pub(super) fn snapshot() -> Vec<Drive> {
    let mut rows = Vec::new();
    // SAFETY: returns the drive-letter bit mask without dereferencing a pointer.
    let mask = unsafe { GetLogicalDrives() };
    let system = system_drive();
    for letter in b'A'..=b'Z' {
        if mask & (1 << (letter - b'A')) == 0 {
            continue;
        }
        // QueryDosDevice validation rejects mapped drives and SUBST before
        // following any path. Do not expose volume serial numbers in reports.
        let Ok(serial) = discovery::volume(letter) else {
            continue;
        };
        let path = [letter as u16, 58, 92, 0];
        // SAFETY: path is a NUL-terminated drive root. Outputs are live until return.
        if unsafe { GetDriveTypeW(path.as_ptr()) } != DRIVE_FIXED {
            continue;
        }
        let (mut free, mut total) = (0, 0);
        if unsafe {
            GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
        } == 0
        {
            continue;
        }
        let mut bin = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: output matches the target architecture's SHQUERYRBINFO layout.
        let ok = unsafe { SHQueryRecycleBinW(path.as_ptr(), &mut bin) } == 0;
        if discovery::volume(letter).ok() != Some(serial) {
            continue;
        }
        rows.push(Drive {
            letter: letter as char,
            serial,
            free,
            total,
            bin: (ok && bin.i64Size >= 0 && bin.i64NumItems >= 0).then_some(Bin {
                logical_bytes: bin.i64Size as u64,
                items: bin.i64NumItems as u64,
            }),
        });
    }
    rows.sort_by_key(|d| d.letter as u8 != system);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_letter_different_volume_and_unknown_bin_do_not_create_deltas() {
        let drive = |serial, free, bin| Drive {
            letter: 'C',
            serial,
            free,
            total: 100,
            bin,
        };
        let old = Point {
            key: "drives".into(),
            revision: Uuid::new_v4(),
            time: 1,
            drives: vec![drive(
                1,
                15,
                Some(Bin {
                    logical_bytes: 11,
                    items: 2,
                }),
            )],
            folders: vec![],
            local_ids: vec![],
        };
        let read = |d: Drive| d.reading(Some(&old), b'C');
        let different = read(drive(
            2,
            90,
            Some(Bin {
                logical_bytes: 0,
                items: 0,
            }),
        ));
        assert_eq!(different.state, "replaced");
        assert_eq!(different.free_change_bytes, None);
        assert_eq!(different.recycle_change_bytes, None);
        let missing = read(drive(1, 11, None));
        assert_eq!(missing.free_change_bytes, Some(-4));
        assert_eq!(missing.recycle_change_bytes, None);
        let empty = read(drive(
            1,
            18,
            Some(Bin {
                logical_bytes: 0,
                items: 0,
            }),
        ));
        assert_eq!(empty.recycle_change_bytes, Some(-11));
        assert_eq!(empty.recycle_change_items, Some(-2));
        assert_eq!(empty.free_change_bytes, Some(3));
    }
}
