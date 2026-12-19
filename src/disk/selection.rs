//! Reopen a displayed item by file identity. The shell call requires a path,
//! so keep the parent and all its ancestors pinned through that call.
use super::{
    Inventory, Progress, SpaceRow,
    ntfs::{self, Access, Root},
    safety,
};
use crate::contracts::DirectoryId;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

pub struct Pinned {
    _parent: Root,
    path: PathBuf,
}

impl Pinned {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

const CHANGED: &str = "项目已变化或无法核对，请重新扫描";
const PROTECTED: &str = "这里有受保护、共享或未能核对的内容，请保留";
const MIXED: &str = "请进入文件夹，单独选择可确认的临时文件";
const UNMANAGED: &str = "这里是项目、应用或任务数据目录，请在原应用中处理";
const MOVABLE: &str = "仅支持单个临时文件、日志、大型归档，或只含临时文件和日志的文件夹";
pub(super) fn pin(
    parent: &Path,
    root_id: DirectoryId,
    name: &str,
    id: DirectoryId,
    is_dir: bool,
) -> Result<Pinned, &'static str> {
    let base = ntfs::root(parent).map_err(|_| CHANGED)?;
    if base.node.id != root_id {
        return Err(CHANGED);
    }
    let node = base
        .node
        .named(name, is_dir, Access::Metadata)
        .map_err(|_| CHANGED)?;
    if node.id != id {
        return Err(CHANGED);
    }
    let path = base.path.join(name);
    Ok(Pinned {
        _parent: base,
        path,
    })
}

pub fn selected(root: &Path, inventory: &Inventory, index: usize) -> Result<Pinned, &'static str> {
    let row = inventory.space.get(index).ok_or(CHANGED)?;
    pin(
        root,
        inventory.root_id,
        &row.path,
        row.identity,
        row.kind == "directory",
    )
}

pub fn isolated(path: &Path, proof: &safety::Seal) -> Result<Pinned, &'static str> {
    let parent = path.parent().ok_or(CHANGED)?;
    let base = ntfs::root(parent).map_err(|_| CHANGED)?;
    let name = path
        .file_name()
        .and_then(|p| p.to_str())
        .filter(|p| p.starts_with("held-"))
        .ok_or(CHANGED)?;
    let node = base
        .node
        .named(name, true, Access::Test)
        .map_err(|_| CHANGED)?;
    if !proof.matches_held(node.id) {
        return Err(CHANGED);
    }
    Ok(Pinned {
        path: base.path.join(name),
        _parent: base,
    })
}

pub(super) fn disposable(name: &str) -> bool {
    let name = name.to_lowercase();
    !name.starts_with('.')
        && !super::rules::wal_log(&name)
        && (name.ends_with(".tmp") || name.ends_with(".log"))
}
fn python(row: &SpaceRow) -> bool {
    row.path == "__pycache__" && row.bytecode && row.file_count > 0
}

fn source_exists(base: &Root, name: &str) -> bool {
    let Some((module, version)) = name
        .strip_suffix(".pyc")
        .and_then(|s| s.split_once(".cpython-"))
    else {
        return false;
    };
    let version =
        version.split_once(".opt-").map_or(
            version,
            |(v, opt)| if matches!(opt, "1" | "2") { v } else { "" },
        );
    if module.is_empty()
        || !(2..=4).contains(&version.len())
        || !version.bytes().all(|c| c.is_ascii_digit())
    {
        return false;
    }
    base.node
        .named(&format!("{module}.py"), false, Access::Metadata)
        .is_ok_and(|f| f.standard.NumberOfLinks == 1 && f.standard.EndOfFile > 0)
}
pub fn restriction(row: &SpaceRow) -> Option<&'static str> {
    if !row.protected_by_reason.is_empty() || row.protected_bytes() > 0 || !row.warnings.is_empty()
    {
        return Some(PROTECTED);
    }
    if !row.ecosystems.is_empty() && !python(row) {
        return Some("开发产物可能有本地改动，请在所属项目中复核");
    }
    if row.kind == "directory" {
        if row.dependency_bytes > 0
            || row.archive_bytes > 0
            || row.file_count == 0
            || row.path.starts_with('.')
            || !row.flat_logs && !python(row)
        {
            return Some(MIXED);
        }
    } else if row.dependency_bytes > 0 || (!disposable(&row.path) && row.archive_bytes == 0) {
        return Some(MOVABLE);
    }
    None
}

// The LocalAppData shortcut is for analysis. Browser and app profiles
// contain mutable storage with misleading extensions. Allow only the
// actual Temp child of the pinned local app-data directory, not a prefix.
fn in_profile(base: &Root, local: &Path) -> bool {
    let Ok(local) = ntfs::root(local) else {
        return true;
    };
    if base.contains_id(local.node.id)
        && !local
            .node
            .named("Temp", true, Access::Metadata)
            .is_ok_and(|temp| base.contains_id(temp.id))
    {
        return true;
    }
    let mut last_appdata = false;
    for component in base.path.iter() {
        let name = component.to_string_lossy().to_lowercase();
        if last_appdata && matches!(name.as_str(), "roaming" | "locallow")
            || matches!(
                name.as_str(),
                "node_modules" | ".venv" | ".svn" | ".hg" | "indexeddb" | "leveldb" | "rocksdb"
            )
        {
            return true;
        }
        last_appdata = name == "appdata";
    }
    false
}

pub fn scope_block(path: &Path) -> Option<&'static str> {
    let Ok(base) = ntfs::root(path) else {
        return Some(CHANGED);
    };
    if !base.unmanaged() || restricted(&base) {
        Some(UNMANAGED)
    } else {
        None
    }
}

pub(super) fn restricted(base: &Root) -> bool {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return true;
    };
    let first = base
        .path
        .iter()
        .nth(2)
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    matches!(
        first.as_str(),
        "program files"
            | "program files (x86)"
            | "programdata"
            | "recovery"
            | "system volume information"
            | "perflogs"
    ) || in_profile(base, Path::new(&local))
        || super::outside_state(&base.path, Path::new(&local)).is_err()
}

/// Validate against the actual view, including file IDs, sizes, write times,
/// alternative streams, sharing and an allow list. A partial scan of *other*
/// branches never dispenses with a complete probe of the selected subtree.
pub fn for_recycle(
    root: &Path,
    inventory: &Inventory,
    index: usize,
    progress: &Progress,
) -> Result<Pinned, &'static str> {
    let row = inventory.space.get(index).ok_or(CHANGED)?;
    if let Some(reason) = restriction(row) {
        return Err(reason);
    }
    let item = selected(root, inventory, index)?;
    let base = &item._parent;
    if let Some(reason) = scope_block(root) {
        return Err(reason);
    }
    if row.kind == "directory" {
        let folder = base
            .node
            .named(&row.path, true, Access::Metadata)
            .map_err(|_| CHANGED)?;
        let mut seen = 0;
        let mut valid = true;
        folder
            .entries(|e| {
                seen += 1;
                valid = !progress.cancelled()
                    && seen <= row.file_count
                    && e.is_ok_and(|child| {
                        child.attrs & FILE_ATTRIBUTE_DIRECTORY == 0
                            && ntfs::skip_reason(child.attrs).is_none()
                            && (if python(row) {
                                source_exists(base, &child.name)
                            } else {
                                disposable(&child.name)
                            })
                    });
                valid
            })
            .map_err(|_| MIXED)?;
        if !valid
            || seen != row.file_count
            || folder.id != row.identity
            || folder.changed().unwrap_or(true)
        {
            return Err(MIXED);
        }
    }
    let probe = safety::probe_location(&base.path, inventory, index, progress);
    if probe.busy_files > 0 {
        return Err("文件正被使用，请等相关程序退出后再试");
    }
    if !probe.warnings.is_empty()
        || probe.sharing() != "no_conflict_observed"
        || progress.cancelled()
    {
        return Err("未能完整核对文件或发现变化，请关闭占用后重新扫描");
    }
    let last = base
        .node
        .named(&row.path, row.kind == "directory", Access::Test)
        .map_err(|_| CHANGED)?;
    if last.id != row.identity {
        return Err(CHANGED);
    }
    Ok(item)
}

pub fn ranked(
    root: &Path,
    view: &Inventory,
    entry: &super::RankedFile,
) -> Result<Pinned, &'static str> {
    let path = root.join(&entry.path);
    let name = path.file_name().and_then(|n| n.to_str()).ok_or(CHANGED)?;
    let parent = ntfs::root(path.parent().ok_or(CHANGED)?).map_err(|_| CHANGED)?;
    if !parent.contains_id(view.root_id) {
        return Err(CHANGED);
    }
    let file = parent
        .node
        .named(name, false, Access::Metadata)
        .map_err(|_| CHANGED)?;
    if file.id.file_id != entry.id || file.standard.NumberOfLinks != 1 {
        return Err(CHANGED);
    }
    Ok(Pinned {
        path: parent.path.join(name),
        _parent: parent,
    })
}

/// Pin the actual target as well as its ancestors during a drill or a
/// jump from a receipt. A same-name replacement is not the recorded folder.
pub fn directory(path: &Path, id: DirectoryId) -> Result<Pinned, &'static str> {
    let node = ntfs::root(path).map_err(|_| CHANGED)?;
    if node.node.id != id {
        return Err(CHANGED);
    }
    Ok(Pinned {
        path: node.path.clone(),
        _parent: node,
    })
}

#[test]
fn redirected_local_data_only_allows_the_real_temp_child() {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    super::directory_id(&target).unwrap();
    let tree = target.join(format!("profile-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&tree).unwrap();
    let identity = super::directory_id(&tree).unwrap();
    let local = tree.join("relocated");
    for (part, blocked) in [
        ("relocated/Browser/User Data", true),
        ("relocated/Temporary", true),
        ("relocated/cache/Temp", true),
        ("relocated/Temp", false),
        ("relocated/Temp/node_modules/part", true),
        ("relocated/Temp/sandbox", false),
        ("AppData/Roaming/custom", true),
        ("AppData/LocalLow/custom", true),
        ("Downloads/sample", false),
    ] {
        let path = tree.join(part);
        std::fs::create_dir_all(&path).unwrap();
        assert_eq!(
            in_profile(&ntfs::root(&path).unwrap(), &local),
            blocked,
            "{part}"
        );
    }
    assert_eq!(super::directory_id(&tree).unwrap(), identity);
    std::fs::remove_dir_all(&tree).unwrap();
}
