//! Read-only folder ranking. Unlike a full Inventory this type cannot be
//! passed to any cleanup preview. Keep the same walk and identity table.
use super::{Progress, Selection, SpaceRow, rules::Group, selection, walk};
use crate::contracts::{Budget, DirectoryId, Warning};
use std::{
    io,
    path::Path,
    sync::{Arc, LazyLock},
};

pub struct DirectoryOverview {
    pub(crate) caches: super::cache::Catalog,
    pub root_id: DirectoryId,
    pub complete: bool,
    pub warnings: Vec<Warning>,
    pub skipped_entries: u64,
    pub entries_seen: usize,
    pub allocated_bytes: Option<u64>,
    pub(crate) logical_bytes: u64,
    pub(crate) known_bytes: u64,
    pub(crate) shared: bool,
    pub(crate) protected_bytes: u64,
    pub location_count: usize,
    pub space: Vec<SpaceRow>,
}

impl DirectoryOverview {
    pub fn locate(&self, root: &Path, index: usize) -> Result<selection::Pinned, &'static str> {
        let row = self.space.get(index).ok_or("请重新盘点")?;
        selection::pin(
            root,
            self.root_id,
            &row.path,
            row.identity,
            row.kind == "directory",
        )
    }
}

pub fn overview(root: &Path, progress: &Progress) -> io::Result<DirectoryOverview> {
    bounded(root, Budget::DEEP, progress, false)
}

pub(super) fn bounded(
    root: &Path,
    budget: Budget,
    progress: &Progress,
    caches: bool,
) -> io::Result<DirectoryOverview> {
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let (summary, coverage) = walk(
        root,
        budget,
        threads,
        Some(128),
        Selection::Overview { caches },
        Some(progress),
    )?;
    if progress.cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(DirectoryOverview {
        caches: coverage.caches,
        root_id: coverage.root,
        complete: summary.complete,
        warnings: summary.warnings,
        skipped_entries: summary.skipped_entries,
        entries_seen: coverage.entries,
        allocated_bytes: coverage.allocation.and_then(|a| a.bytes()),
        logical_bytes: summary.logical_bytes,
        known_bytes: coverage.allocation.map_or(0, |a| a.known_bytes),
        shared: coverage.totals.shared,
        protected_bytes: summary.protected_bytes,
        location_count: coverage.location_count,
        space: coverage.space,
    })
}

// A per-file category only needs its kind and protection reason in this
// projection. Top-level path/ID, file ID and branch are stored separately.
// Shared files must retain the original parent for stable attribution.
pub(super) fn category(group: Group) -> Group {
    static EMPTY: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));
    match group {
        Group::Protected(_, "shared_file") | Group::Other => group,
        Group::Protected(_, why) => Group::Protected(EMPTY.clone(), why),
        Group::Dependency(_) => Group::Dependency(EMPTY.clone()),
        Group::Archive(_) => Group::Archive(EMPTY.clone()),
    }
}
