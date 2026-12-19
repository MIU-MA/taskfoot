//! Read-only evidence for the retained locations shown by scan --space.
//! The exclusive file handles are dropped before moving to the next file.
//! This path never launches Git or creates quarantine receipts.
use super::{Access, Check, Node, cause, check_cache_object, ntfs};
use crate::disk::review::Fingerprint;
use crate::disk::{Inventory, Progress, SpaceRow, inventory::FileSet, rules};
use serde::Serialize;
use std::{collections::BTreeSet, io, path::Path, time::Instant};
use std::{
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    thread,
    time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

struct Budget<'a> {
    progress: Option<&'a Progress>,
    deadline: Instant,
    remaining: AtomicUsize,
}
impl Budget<'_> {
    fn spend(&self) -> Check<()> {
        if let Some(p) = self.progress {
            if p.cancelled() {
                return Err("interrupted");
            }
            p.count();
        }
        if Instant::now() >= self.deadline
            || self
                .remaining
                .fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1))
                .is_err()
        {
            return Err("probe_limit");
        }
        Ok(())
    }
}
#[derive(Default, Debug, Serialize)]
pub struct LocationProbe {
    pub checked_paths: u64,
    pub busy_files: u64,
    /// Only available when all file identities/lengths/timestamps matched
    /// the scan and the location has no shared files.
    pub busy_logical_bytes: Option<u64>,
    pub busy_examples: Vec<String>,
    #[serde(skip)]
    pub(crate) conflicts: Vec<(String, crate::contracts::DirectoryId)>,
    pub warnings: BTreeSet<&'static str>,
    #[serde(skip)]
    files: FileSet,
    #[serde(skip)]
    bytes: u64,
    #[serde(skip)]
    conflict_lengths: u64,
    #[serde(skip)]
    product: Option<Fingerprint>,
    #[serde(skip)]
    packages: usize,
    #[serde(skip)]
    check_layout: bool,
}

impl LocationProbe {
    pub fn complete(&self) -> bool {
        self.warnings
            .iter()
            .all(|key| matches!(*key, "shared_file" | "special_attributes" | "named_stream"))
    }
    pub fn sharing(&self) -> &'static str {
        if self.busy_files > 0 {
            "in_use"
        } else if self.complete() && self.checked_paths > 0 {
            "no_conflict_observed"
        } else {
            "unverified"
        }
    }
    fn warn(&mut self, code: &'static str) {
        self.warnings.insert(code);
    }
    fn error(&mut self, error: io::Error) {
        self.warn(if error.kind() == io::ErrorKind::InvalidData {
            "identity_changed"
        } else {
            cause(error)
        })
    }
    fn check_object(&mut self, node: &Node) {
        if let Err(why) = check_cache_object(node) {
            self.warn(why)
        }
    }
    fn file(
        &mut self,
        result: io::Result<Node>,
        parent: &str,
        parent_id: crate::contracts::DirectoryId,
        name: &str,
        metadata: impl FnOnce() -> io::Result<Node>,
    ) {
        let (file, busy) = match result {
            Ok(file) => (file, false),
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {
                self.checked_paths += 1;
                self.busy_files += 1;
                if self.busy_examples.len() < 2 {
                    self.busy_examples.push(rules::join(parent, name));
                }
                // A sharing conflict does not establish identity. Reopen
                // attributes only, checked against the pinned parent entry,
                // so one busy file cannot hide changes in this whole tree.
                match metadata() {
                    Ok(file) => (file, true),
                    Err(e) => {
                        self.error(e);
                        return;
                    }
                }
            }
            Err(e) => {
                self.error(e);
                return;
            }
        };
        if let Some(code) = ntfs::skip_reason(file.basic.FileAttributes) {
            self.warn(code);
            return;
        }
        if !busy {
            self.checked_paths += 1;
        }
        self.check_object(&file);
        if let Some(summary) = &mut self.product {
            summary.add(Fingerprint::entry(&file, parent_id, name));
        }
        if file.standard.NumberOfLinks != 1 {
            self.warn("shared_file");
        }
        let bytes = file.standard.EndOfFile as u64;
        if busy {
            self.conflict_lengths = self.conflict_lengths.saturating_add(bytes);
            if self.conflicts.len() < 32 {
                self.conflicts.push((rules::join(parent, name), file.id));
            }
        }
        self.files
            .observe(file.id.file_id, bytes, file.basic.LastWriteTime);
        self.bytes = self.bytes.saturating_add(bytes);
        match file.changed() {
            Ok(true) => self.warn("identity_changed"),
            Err(e) => self.error(e),
            _ => {}
        }
    }
    fn folder(&mut self, dir: &Node, path: &str, budget: &Budget<'_>, depth: u32) -> Check<()> {
        if depth >= 48 {
            return Err("depth_limit");
        }
        self.check_object(dir);
        let scope = depth == 1 && path.rsplit('/').next().is_some_and(|s| s.starts_with('@'));
        let mut dirs = Vec::new();
        let mut stop = None;
        dir.entries(|entry| {
            if let Err(why) = budget.spend() {
                stop = Some(why);
                return false;
            }
            let Ok(e) = entry else {
                self.warn("invalid_name");
                return true;
            };
            if self.check_layout
                && (depth == 0 || scope)
                && e.attrs & FILE_ATTRIBUTE_DIRECTORY == 0
                && (scope || !matches!(e.name.as_str(), ".package-lock.json" | ".yarn-integrity"))
            {
                self.warn("unexpected_entry");
            }
            if let Some(why) = ntfs::skip_reason(e.attrs) {
                self.warn(why);
            } else if e.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                dirs.push(e);
            } else {
                self.file(
                    dir.checked_child(&e, Access::Test),
                    path,
                    dir.id,
                    &e.name,
                    || dir.child(&e),
                );
            }
            true
        })
        .map_err(cause)?;
        if let Some(why) = stop {
            return Err(why);
        }
        for e in dirs {
            if budget.progress.is_some_and(Progress::cancelled) {
                return Err("interrupted");
            }
            if Instant::now() >= budget.deadline {
                return Err("probe_limit");
            }
            let child = match dir.child(&e) {
                Ok(n) => n,
                Err(e) => {
                    self.error(e);
                    continue;
                }
            };
            if let Some(why) = ntfs::skip_reason(child.basic.FileAttributes) {
                self.warn(why);
                continue;
            }
            if let Some(summary) = &mut self.product {
                summary.add(Fingerprint::entry(&child, dir.id, &e.name));
            }
            if self.check_layout
                && (scope
                    || depth == 0
                        && !e.name.starts_with('@')
                        && !matches!(e.name.as_str(), ".bin" | ".vite" | ".prisma" | ".cache"))
            {
                if super::ordinary(&child, "package.json") {
                    self.packages += 1;
                } else {
                    self.warn("unexpected_entry");
                }
            }
            if let Err(why) = self.folder(&child, &rules::join(path, &e.name), budget, depth + 1) {
                if matches!(why, "probe_limit" | "interrupted") {
                    return Err(why);
                }
                self.warn(why);
            }
        }
        if dir.changed().map_err(cause)? {
            return Err("identity_changed");
        }
        Ok(())
    }

    fn inspect(&mut self, root: &Node, row: &SpaceRow, budget: &Budget<'_>) -> Check<()> {
        budget.spend()?;
        let is_dir = row.kind == "directory";
        let child = root
            .named(&row.path, is_dir, Access::Metadata)
            .map_err(cause)?;
        if child.id != row.identity {
            return Err("identity_changed");
        }
        if is_dir {
            self.folder(&child, &row.path, budget, 0)?;
        } else {
            let test = root.named(&row.path, false, Access::Test);
            if test.as_ref().is_ok_and(|f| f.id != row.identity) {
                return Err("identity_changed");
            }
            self.file(test, ".", root.id, &row.path, || {
                let held = root.named(&row.path, false, Access::Metadata)?;
                if held.id != row.identity {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(held)
            });
        }
        if self.complete() && !self.warnings.contains("shared_file") {
            if self.checked_paths != row.file_count
                || self.bytes != row.logical_bytes()
                || !self.files.matches(row)
            {
                return Err("identity_changed");
            }
            if !row.warnings.contains(&"shared_file")
                && !row.protected_by_reason.contains_key("shared_file")
            {
                self.busy_logical_bytes = Some(self.conflict_lengths);
            }
        }
        Ok(())
    }
}

/// Probe one exact product, including busy files. Another branch being
/// unreadable is fine, but this entire subtree must match its own scan.
pub(crate) fn probe_product(
    dir: &Node,
    name: &str,
    snapshot: &Fingerprint,
    node_layout: bool,
    progress: &Progress,
) -> LocationProbe {
    let budget = Budget {
        deadline: Instant::now() + Duration::from_secs(35),
        remaining: AtomicUsize::new(250_000),
        progress: Some(progress),
    };
    let mut probe = LocationProbe {
        product: Some(Fingerprint::default()),
        check_layout: node_layout,
        ..Default::default()
    };
    if let Err(why) = probe.folder(dir, name, &budget, 0) {
        probe.warn(why);
    }
    if probe.product.as_ref() != Some(snapshot) {
        probe.warn("identity_changed");
    }
    if node_layout && probe.packages == 0 {
        probe.warn("unexpected_entry");
    }
    probe
}

/// The desktop checks only the selected item. Its expected identity and
/// metadata are from the displayed scan, never from an editable path.
pub fn probe_location(
    root: &Path,
    inventory: &Inventory,
    index: usize,
    progress: &Progress,
) -> LocationProbe {
    let budget = Budget {
        deadline: Instant::now() + Duration::from_secs(15),
        remaining: AtomicUsize::new(200_000),
        progress: Some(progress),
    };
    let mut result = LocationProbe::default();
    match (ntfs::root(root), inventory.space.get(index)) {
        (Ok(dir), Some(row)) if dir.node.id == inventory.root_id => {
            if let Err(why) = result.inspect(&dir.node, row, &budget) {
                result.warn(why);
            }
        }
        _ => result.warn("identity_changed"),
    }
    result
}

/// Probe independent locations with the smallest file counts first. Return
/// results in rank order. All readers share a single wall and entry limit.
pub fn probe_locations(root: &Path, inventory: &Inventory, seconds: u64) -> Vec<LocationProbe> {
    let rows = &inventory.space;
    let budget = Budget {
        progress: None,
        deadline: Instant::now() + Duration::from_secs(seconds.min(30)),
        remaining: AtomicUsize::new(200_000),
    };
    let guard = ntfs::root(root)
        .ok()
        .filter(|d| d.node.id == inventory.root_id);
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_key(|&i| rows[i].file_count);
    // Serialise known aliases to avoid observing our own sharing test.
    let aliases = rows.iter().any(|r| {
        r.warnings.contains(&"shared_file") || r.protected_by_reason.contains_key("shared_file")
    });
    let lanes = if aliases {
        1
    } else {
        thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4)
            .min(rows.len())
    };
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(&i) = order.get(next.fetch_add(1, Relaxed)) {
            let mut found = LocationProbe::default();
            if let Some(dir) = &guard {
                if let Err(why) = found.inspect(&dir.node, &rows[i], &budget) {
                    found.warn(why);
                }
            } else {
                found.warn("identity_changed");
            }
            done.push((i, found));
        }
        done
    };
    let mut done = thread::scope(|scope| {
        let mut tasks = Vec::new();
        for _ in 1..lanes {
            if let Ok(t) = thread::Builder::new().spawn_scoped(scope, work) {
                tasks.push(t)
            }
        }
        let mut results = work();
        for task in tasks {
            results.extend(task.join().expect("location worker panicked"))
        }
        results
    });
    done.sort_unstable_by_key(|r| r.0);
    done.into_iter().map(|(_, probe)| probe).collect()
}
