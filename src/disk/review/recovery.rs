//! An independent local recovery receipt. Never authorize a directory
//! supplied by the web view. No stored absolute project paths. A receipt
//! is published before the first move, so a crash cannot hide a held item.
use super::*;
use crate::store::StateDir;
use std::fs;

const LEAF: &str = "node_modules";
const FILE: &str = "recovery.json";
const MISSING: &str = "无法核对隔离目录，请到隔离与恢复刷新";
const PARENT: &str = "原项目已改名、被替换或无法重新定位。请核对原目录";
const WRITE: &str = "无法写入本机恢复记录，未移动依赖";
const OCCUPIED: &str = "原位置已有文件或目录，不能覆盖。请先核对新安装的依赖";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema_version: u32,
    id: Uuid,
    home: DirectoryId,
    parent: DirectoryId,
    location: [u8; 32],
    directory: DirectoryId,
    snapshot: Fingerprint,
}

fn location(root: &Root) -> [u8; 32] {
    Sha256::digest(root.path.as_os_str().as_encoded_bytes()).into()
}

pub(super) fn can_restore(parent: &Root) -> Check<()> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or(PARENT)?;
    let base = ntfs::root(Path::new(&local)).map_err(|_| PARENT)?;
    if base.node.id.volume != parent.node.id.volume {
        return Err(VOLUME);
    }
    let origin = base.node.parent_by_id(parent.node.id).map_err(|_| PARENT)?;
    if origin.path != parent.path {
        return Err(PARENT);
    }
    Ok(())
}

pub(super) fn hold(parent: &Root, dir: &Node, snapshot: &Fingerprint, p: &Progress) -> Check<()> {
    let id = Uuid::new_v4();
    let state = StateDir::recovery(Some(id), true).map_err(|_| WRITE)?;
    let home = ntfs::root(&state.path).map_err(|_| WRITE)?;
    if home.node.id.volume != dir.id.volume || home.contains_id(dir.id) {
        return Err(VOLUME);
    }
    let receipt = Receipt {
        schema_version: 1,
        id,
        home: home.node.id,
        parent: parent.node.id,
        location: location(parent),
        directory: dir.id,
        snapshot: snapshot.clone(),
    };
    state.publish(FILE, &receipt).map_err(|_| WRITE)?;
    if p.cancelled() || !matches!(dir.changed(), Ok(false)) {
        return Err(CHANGED);
    }
    dir.rename_to(&home, LEAF)
        .map_err(|_| "无法在同一卷隔离，请关闭占用程序并核对权限")?;
    Ok(())
}

fn load(id: Uuid) -> Check<(Root, Receipt)> {
    let state = StateDir::recovery(Some(id), false).map_err(|_| MISSING)?;
    let home = ntfs::root(&state.path).map_err(|_| MISSING)?;
    let r: Receipt = state.read_limited(FILE, 8192).map_err(|_| MISSING)?;
    if r.schema_version != 1
        || r.id != id
        || r.home != home.node.id
        || r.parent.volume != r.home.volume
        || r.directory.volume != r.home.volume
        || r.snapshot.files == 0
        || r.snapshot.files > r.snapshot.entries
        || r.snapshot.entries > 250_000
    {
        return Err(MISSING);
    }
    Ok((home, r))
}

fn destination(home: &Root, r: &Receipt) -> Check<Root> {
    let parent = home.node.parent_by_id(r.parent).map_err(|_| PARENT)?;
    if location(&parent) != r.location {
        return Err(PARENT);
    }
    allowed_location(&parent)?;
    Ok(parent)
}

#[derive(Serialize)]
pub struct HeldItem {
    pub id: Uuid,
    pub path: PathBuf,
    pub bytes: u64,
    pub origin: Option<PathBuf>,
}
pub fn held_items() -> (Vec<HeldItem>, usize) {
    let state = match StateDir::recovery(None, false) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (vec![], 0),
        _ => return (vec![], 1),
    };
    let Ok(records) = fs::read_dir(&state.path) else {
        return (vec![], 1);
    };
    let mut items = vec![];
    let mut uncertain = 0;
    for entry in records {
        let Some(id) = entry
            .ok()
            .and_then(|e| crate::contracts::parse_id(&e.file_name()))
        else {
            uncertain += 1;
            continue;
        };
        let Ok((home, r)) = load(id) else {
            uncertain += 1;
            continue;
        };
        match home.node.named(LEAF, true, Access::Metadata) {
            Ok(dir) if dir.id == r.directory => {
                let origin = destination(&home, &r).ok().map(|root| root.path.join(LEAF));
                items.push(HeldItem {
                    id,
                    path: home.path.join(LEAF),
                    bytes: r.snapshot.bytes,
                    origin,
                });
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => uncertain += 1,
        }
    }
    (items, uncertain)
}

#[derive(Serialize)]
pub struct HeldReview {
    pub path: PathBuf,
    pub origin: PathBuf,
    pub name: &'static str,
    pub bytes: u64,
    pub count: u64,
    pub seal: String,
    #[serde(skip)]
    pub recycle: Option<selection::Pinned>,
}

/// A restore uses a pinned handle and will never overwrite a new install.
/// Only an independently confirmed discard returns a pinned bin candidate.
pub fn manage_held(
    id: Uuid,
    restore: bool,
    approved: Option<&str>,
    p: &Progress,
) -> Check<HeldReview> {
    let (home, r) = load(id)?;
    // Bind the second pass to the *specific* persisted receipt and action
    // reviewed by the user. Never accept a digest provided by the webview.
    let seal = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(restore, &r)).map_err(|_| MISSING)?)
    );
    if approved.is_some_and(|expected| expected != seal) {
        return Err(CHANGED);
    }
    let commit = approved.is_some();
    let parent = destination(&home, &r)?;
    if restore
        && !matches!(parent.node.named(LEAF,true,Access::Metadata),Err(e) if e.kind()==io::ErrorKind::NotFound)
    {
        return Err(OCCUPIED);
    }
    let mode = if restore && commit {
        Access::Rename
    } else {
        Access::Test
    };
    let dir = home.node.named(LEAF, true, mode).map_err(|_| MISSING)?;
    if dir.id != r.directory {
        return Err(MISSING);
    }
    let probe = safety::probe_product(&dir, LEAF, &r.snapshot, true, p);
    let holders = lockers::describe(&home.path, home.node.id, &probe, p)?;
    if let Some(why) = conflict(&holders) {
        return Err(why);
    }
    if p.cancelled() || !matches!(dir.changed(), Ok(false)) {
        return Err(CHANGED);
    }
    let mut recycle = None;
    if commit {
        if restore {
            dir.rename_to(&parent, LEAF)
                .map_err(|_| "恢复失败，原位置可能已被占用。依赖仍在隔离区")?;
        } else {
            drop(dir);
            recycle = Some(selection::pin(&home.path, r.home, LEAF, r.directory, true)?);
        }
    }
    Ok(HeldReview {
        path: home.path.join(LEAF),
        origin: parent.path.join(LEAF),
        name: LEAF,
        bytes: r.snapshot.bytes,
        count: r.snapshot.files,
        seal,
        recycle,
    })
}
