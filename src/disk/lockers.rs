//! On-demand Restart Manager query for pinned files, never directory names.
//! Nothing here restarts, shuts down, or requests termination of any process.
use super::{
    Inventory, Progress,
    ntfs::{self, Access},
    safety, selection,
};
use serde::Serialize;
use std::{collections::BTreeMap, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS},
    System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
        RmStartSession,
    },
};

#[derive(Debug, Serialize)]
pub struct Holders {
    pub checked: u64,
    pub busy: u64,
    pub exact: bool,
    pub files: Vec<String>,
    pub apps: Vec<Locker>,
    pub warnings: Vec<&'static str>,
}
#[derive(Debug, Serialize)]
pub struct Locker {
    pub pid: u32,
    pub name: String,
}

struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: own one successful RmStartSession, closed on every return.
        unsafe {
            RmEndSession(self.0);
        }
    }
}
fn query(names: &[Vec<u16>]) -> Result<Vec<Locker>, ()> {
    if names.is_empty() {
        return Ok(vec![]);
    }
    let mut handle = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let names: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
    // SAFETY: all file strings live through registration, the key buffer is
    // CCH_RM_SESSION_KEY+1 and each list buffer matches its count.
    unsafe {
        if RmStartSession(&mut handle, 0, key.as_mut_ptr()) != ERROR_SUCCESS {
            return Err(());
        }
        let _session = Session(handle);
        if RmRegisterResources(
            handle,
            names.len() as u32,
            names.as_ptr(),
            0,
            ptr::null(),
            0,
            ptr::null(),
        ) != ERROR_SUCCESS
        {
            return Err(());
        }
        let mut size = 8;
        for _ in 0..4 {
            let mut need = 0;
            let mut entries = vec![RM_PROCESS_INFO::default(); size as usize];
            let mut reason = 0;
            let status = RmGetList(
                handle,
                &mut need,
                &mut size,
                entries.as_mut_ptr(),
                &mut reason,
            );
            if status == ERROR_MORE_DATA && need <= 512 {
                size = need;
                continue;
            }
            if status != ERROR_SUCCESS || size as usize > entries.len() {
                return Err(());
            }
            let mut lockers = BTreeMap::new();
            for row in entries.into_iter().take(size as usize) {
                let pid = row.Process.dwProcessId;
                let end = row
                    .strAppName
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(row.strAppName.len());
                let mut name = String::from_utf16_lossy(&row.strAppName[..end]);
                if name.is_empty()
                    || name.contains(['\\', '/'])
                    || !crate::contracts::safe_display(&name)
                {
                    name = "未命名进程".into();
                }
                if pid != 0 {
                    lockers.insert(pid, Locker { pid, name });
                }
            }
            return Ok(lockers.into_values().collect());
        }
    }
    Err(())
}

pub fn inspect(
    root: &Path,
    view: &Inventory,
    index: usize,
    p: &Progress,
) -> Result<Holders, &'static str> {
    let _pinned = selection::selected(root, view, index)?;
    let probe = safety::probe_location(root, view, index, p);
    describe(root, view.root_id, &probe, p)
}
pub(super) fn describe(
    root: &Path,
    root_id: crate::contracts::DirectoryId,
    probe: &safety::LocationProbe,
    p: &Progress,
) -> Result<Holders, &'static str> {
    if p.cancelled() {
        return Err("已停止检查");
    }
    let mut files = vec![];
    let mut names = vec![];
    let mut guards = vec![];
    let mut warnings: Vec<_> = probe.warnings.iter().copied().collect();
    for (relative, id) in &probe.conflicts {
        let path = root.join(relative);
        let Some((parent, name)) = path.parent().zip(path.file_name().and_then(|n| n.to_str()))
        else {
            continue;
        };
        let Ok(anchor) = ntfs::root(parent) else {
            continue;
        };
        if !anchor.contains_id(root_id) {
            continue;
        }
        let Ok(file) = anchor.node.named(name, false, Access::Metadata) else {
            continue;
        };
        if file.id != *id {
            continue;
        }
        names.push(
            anchor
                .path
                .join(name)
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect(),
        );
        files.push(relative.clone());
        // Restart Manager counts our transient FILE_READ_ATTRIBUTES handle,
        // too. Keep the parent pinned, but release our file handle before
        // querying. A genuine independent lock in this process still counts.
        guards.push((anchor, file.id, file.basic.ChangeTime));
    }
    if probe.busy_files > names.len() as u64 {
        warnings.push("lock_sample_limit")
    }
    let apps = query(&names).unwrap_or_else(|()| {
        warnings.push("lock_query_failed");
        vec![]
    });
    // A path-based shell API cannot attest an identity. If a conflicting file
    // changed while it ran, withhold attribution rather than name a bystander.
    let stable = guards
        .iter()
        .zip(&files)
        .all(|((dir, id, changed_at), relative)| {
            let name = relative.rsplit('/').next().unwrap_or_default();
            dir.node
                .named(name, false, Access::Metadata)
                .is_ok_and(|v| {
                    v.id == *id
                        && v.basic.ChangeTime == *changed_at
                        && matches!(v.changed(), Ok(false))
                })
        });
    if !stable {
        warnings.push("identity_changed")
    }
    let apps = if stable { apps } else { vec![] };
    Ok(Holders {
        checked: probe.checked_paths,
        busy: probe.busy_files,
        exact: warnings.is_empty() && (probe.busy_files == 0 || !apps.is_empty()),
        files,
        apps,
        warnings,
    })
}
