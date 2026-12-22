//! The shell owns the recycle bin. Never walk its filesystem, resolve a
//! recycled pathname or treat name/time matches as proof of identity.
use super::*;
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        UI::Shell::{
            BHID_EnumItems, FOLDERID_RecycleBinFolder, IEnumShellItems, IShellItem, IShellItem2,
            KF_FLAG_DEFAULT, PropertiesSystem::PSGetPropertyKeyFromName, SHGetKnownFolderItem,
        },
    },
    core::{Interface, PCWSTR, w},
};

#[derive(Serialize, Default)]
pub(super) struct Recycled {
    pub items: Vec<Item>,
    pub partial: bool,
    pub matched: usize,
    pub logical_bytes: Option<u64>,
}
#[derive(Serialize)]
pub(super) struct Item {
    pub name: String,
    // Never match a regular file or a link to a directory observation.
    #[serde(skip)]
    pub directory: bool,
    pub logical_bytes: Option<u64>,
    pub deleted_at_ms: Option<i64>,
    pub possible_match: bool,
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: only constructed after a successful CoInitializeEx here.
        unsafe { CoUninitialize() }
    }
}

fn key(property: PCWSTR) -> windows::core::Result<PROPERTYKEY> {
    let mut k = PROPERTYKEY::default();
    // SAFETY: all callers pass a NUL-terminated static property name.
    unsafe { PSGetPropertyKeyFromName(property, &mut k)? };
    Ok(k)
}
fn string(item: &IShellItem2, k: &PROPERTYKEY) -> Option<String> {
    // SAFETY: the shell allocates this string with the COM task allocator.
    unsafe {
        let ptr = item.GetString(k).ok()?;
        if ptr.is_null() {
            return None;
        }
        let result = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        result
    }
}

pub(super) fn inspect(parent: &Path, progress: &Progress) -> Recycled {
    let mut result = Recycled::default();
    if collect(parent, progress, &mut result).is_err() {
        result.partial = true
    }
    result
}
fn collect(parent: &Path, progress: &Progress, result: &mut Recycled) -> windows::core::Result<()> {
    let start = Instant::now();
    let expected = parent.to_string_lossy();
    // SAFETY: this thread owns the COM apartment for the duration of the
    // enumeration. Every interface is dropped before the apartment guard.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apt = Apartment;
        let bin: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = bin.BindToHandler(None, &BHID_EnumItems)?;
        let from = key(w!("System.Recycle.DeletedFrom"))?;
        let date = key(w!("System.Recycle.DateDeleted"))?;
        let size = key(w!("System.Size"))?;
        let attributes = key(w!("System.FileAttributes"))?;
        let name = key(w!("System.ItemNameDisplay"))?;
        for _ in 0..1024 {
            if progress.cancelled() || start.elapsed() >= Duration::from_millis(900) {
                break;
            }
            let mut slot = [None];
            items.Next(&mut slot, None)?;
            let Some(item) = slot[0].take() else {
                return Ok(());
            };
            let item: IShellItem2 = item.cast()?;
            let Some(original) = string(&item, &from) else {
                result.partial = true;
                continue;
            };
            if !original
                .trim_end_matches('\\')
                .eq_ignore_ascii_case(expected.trim_end_matches('\\'))
            {
                continue;
            }
            let Some(name) = string(&item, &name).filter(|s| disk::valid_location(s)) else {
                result.partial = true;
                continue;
            };
            let deleted_at_ms = item
                .GetFileTime(&date)
                .ok()
                .and_then(|t| {
                    let ticks = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
                    i64::try_from(ticks / 10_000)
                        .ok()?
                        .checked_sub(11644473600000)
                })
                .filter(|&t| t > 0 && t <= now_ms());
            result.matched += 1;
            let attrs = item.GetUInt32(&attributes);
            if attrs.is_err() {
                result.partial = true;
            }
            result.items.push(Item {
                name,
                directory: attrs.is_ok_and(|v| {
                    use windows_sys::Win32::Storage::FileSystem::{
                        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
                    };
                    v & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
                        == FILE_ATTRIBUTE_DIRECTORY
                }),
                logical_bytes: item.GetUInt64(&size).ok(),
                deleted_at_ms,
                possible_match: false,
            });
        }
    }
    result.partial = true;
    Ok(())
}

impl Recycled {
    pub fn correlate(&mut self, lost: &[&Memo], since: Option<i64>) {
        // Count before the display limit. Never substitute zero for a
        // missing size or infer physical space from Shell file lengths.
        self.logical_bytes = self
            .items
            .iter()
            .try_fold(0u64, |sum, item| sum.checked_add(item.logical_bytes?));
        if !self.partial
            && let Some(start) = since
        {
            for item in &mut self.items {
                item.possible_match = item.directory
                    && item.deleted_at_ms.is_some_and(|t| t >= start)
                    && lost.iter().any(|r| {
                        r.exact
                            && !r.gone
                            && !r.shared
                            && r.name == item.name
                            && Some(r.logical) == item.logical_bytes
                    });
            }
            let mut counts = std::collections::HashMap::new();
            for item in &self.items {
                *counts.entry(item.name.as_str()).or_insert(0) += 1;
            }
            let ambiguous: HashSet<String> = counts
                .into_iter()
                .filter(|(_, n)| *n > 1)
                .map(|(s, _)| s.to_owned())
                .collect();
            for item in &mut self.items {
                item.possible_match &= !ambiguous.contains(&item.name)
            }
        }
    }
    pub(super) fn limit(&mut self) {
        self.items
            .sort_by_key(|r| std::cmp::Reverse((r.possible_match, r.deleted_at_ms)));
        self.items.truncate(5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unique_complete_recent_records_can_be_a_possible_match() {
        let mut previous = Memo {
            name: "sample".into(),
            kind: Kind::Child,
            id: DirectoryId {
                volume: 1,
                file_id: [1; 16],
            },
            parent: None,
            logical: 8191,
            bytes: 8192,
            exact: true,
            shared: false,
            gone: false,
            caches: vec![],
        };
        let check = |m: &Memo, deleted, size, copies, partial| {
            let mut bin = Recycled {
                items: (0..copies)
                    .map(|_| Item {
                        name: "sample".into(),
                        directory: true,
                        logical_bytes: size,
                        deleted_at_ms: deleted,
                        possible_match: false,
                    })
                    .collect(),
                matched: copies,
                logical_bytes: None,
                partial,
            };
            bin.correlate(&[m], Some(100));
            bin.limit();
            assert_eq!(bin.logical_bytes, size.map(|s| s * copies as u64));
            assert_eq!(bin.items.len(), copies.min(5));
            bin.items.iter().any(|r| r.possible_match)
        };
        assert!(check(&previous, Some(110), Some(8191), 1, false));
        for (deleted, length, count, partial) in [
            (Some(99), Some(8191), 1, false),
            (None, Some(8191), 1, false),
            (Some(110), Some(8192), 1, false),
            (Some(110), None, 1, false),
            (Some(110), Some(8191), 2, false),
            (Some(110), Some(8191), 7, false),
            (Some(110), Some(8191), 1, true),
        ] {
            assert!(!check(&previous, deleted, length, count, partial));
        }
        previous.shared = true;
        assert!(!check(&previous, Some(110), Some(8191), 1, false));
        previous.shared = false;
        previous.gone = true;
        assert!(!check(&previous, Some(110), Some(8191), 1, false));
    }
}
