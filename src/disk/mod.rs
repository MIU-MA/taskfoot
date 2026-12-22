pub(crate) mod cache;
pub(crate) mod discovery;
mod ecology;
mod identity;
pub use ecology::Insights;
mod inventory;
pub mod lockers;
mod ntfs;
mod overview;
pub use overview::{DirectoryOverview, overview};
mod profile;
pub mod review;
mod rules;
pub mod safety;
pub mod selection;
pub(crate) mod settings;

use crate::contracts::*;
pub use inventory::{Allocation, Inventory, ReviewGroup, ScanStats, SpaceRow};
use ntfs::{Entry as Item, Node};
pub use profile::{Breakdown, Hint, OtherFile, RankedFile};
use rules::Group;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry},
    io,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::Instant,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use windows_sys::Win32::{
    Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_SPARSE_FILE,
    },
};

pub fn directory_id(root: &Path) -> io::Result<DirectoryId> {
    Ok(ntfs::root(root)?.node.id)
}

/// State writes must not contaminate an explicitly measured directory. Compare
/// directory identities along both pinned chains, including short-name aliases.
pub fn outside_state(root: &Path, local: &Path) -> io::Result<DirectoryId> {
    if !local.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let input = ntfs::root(root)?;
    let base = ntfs::root(local)?;
    if base.contains_id(input.node.id) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match base.node.named("TaskFoot", true, ntfs::Access::Metadata) {
        Ok(state) if input.contains_id(state.id) => return Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    Ok(input.node.id)
}

/// A second storage area must not write into the project being built.
/// Compare the complete pinned chains, including NTFS short-name aliases.
pub(crate) fn disjoint(a: &Path, b: &Path) -> io::Result<bool> {
    let a = ntfs::root(a)?;
    let b = ntfs::root(b)?;
    Ok(!a.contains_id(b.node.id) && !b.contains_id(a.node.id))
}

pub fn valid_location(name: &str) -> bool {
    ntfs::valid_name(name) && name.encode_utf16().count() <= 255
}

/// Keep the validated paths pinned only through suspended process creation.
/// Never reuse an existing Cargo target, including an empty directory or link.
pub(crate) struct LaunchGuard {
    _temp: ntfs::Root,
    _target: Option<ntfs::Root>,
}

pub(crate) fn prepare_launch(temp: &Path, cargo_target: bool) -> io::Result<LaunchGuard> {
    fn empty(path: &Path) -> io::Result<ntfs::Root> {
        let root = ntfs::root(path)?;
        let mut vacant = true;
        root.node.entries(|_| {
            vacant = false;
            false
        })?;
        if !vacant {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(root)
    }
    if !temp.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let tmp = empty(temp)?;
    let target = if cargo_target {
        let work = empty(&temp.with_file_name("work"))?;
        let path = work.path.join("cargo-target");
        std::fs::create_dir(&path)?;
        Some(empty(&path)?)
    } else {
        None
    };
    Ok(LaunchGuard {
        _temp: tmp,
        _target: target,
    })
}

/// Export only to a new plain file beneath a pinned local directory.
pub fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    write_new_outside(path, data, None)
}
pub fn write_new_outside(
    path: &Path,
    data: &[u8],
    excluded: Option<(&Path, DirectoryId)>,
) -> io::Result<()> {
    use std::io::Write;
    let leaf = path
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|s| ntfs::valid_name(s))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let guard = ntfs::root(parent)?;
    let _measured = excluded
        .map(|(root, expected)| -> io::Result<_> {
            let current = ntfs::root(root)?;
            if current.node.id != expected || guard.contains_id(expected) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            Ok(current)
        })
        .transpose()?;
    let mut file = std::fs::File::create_new(guard.path.join(leaf))?;
    file.write_all(data)?;
    file.sync_all()
}

/// Keep run and verify on the same traversal policy and v1 history format.
pub fn scan(root: &Path, budget: Budget) -> io::Result<ScanResult> {
    Ok(walk(root, budget, 1, None, Selection::Ranking, None)?.0)
}

/// One handle-validated scan, one budget, one identity table. Never reopen
/// children by concatenating absolute paths or sum separate scan results.
pub fn inventory(root: &Path, budget: Budget) -> io::Result<Inventory> {
    manual(root, budget, None, Selection::Ranking)
}

/// Optionally rank all top-level locations in the same identity pass.
pub fn inventory_with_space(
    root: &Path,
    budget: Budget,
    space_top: usize,
) -> io::Result<Inventory> {
    manual(root, budget, Some(space_top), Selection::Ranking)
}
/// Only the ordering of top-level locations changes. Review thresholds always
/// refer to logical content lengths, including for sparse files.
pub fn inventory_by_allocation(root: &Path, budget: Budget, top: usize) -> io::Result<Inventory> {
    manual(root, budget, Some(top), Selection::Allocated)
}

/// One fresh scan. Supplement its current ranking with prior top-level names
/// and identities, even if a matching location is now empty. Saved names are
/// lookup keys only, never filesystem arguments.
pub fn inventory_tracking(
    root: &Path,
    top: usize,
    prior: &[(DirectoryId, &str)],
    by_allocated: bool,
) -> io::Result<Inventory> {
    if !(1..=128).contains(&top) || prior.len() > top {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    manual(
        root,
        Budget::DEEP,
        Some(top),
        Selection::Track(prior, by_allocated),
    )
}
/// Include empty top-level items so a replaced or emptied quarantine directory
/// is not confused with a successful restore.
pub fn inventory_layout(root: &Path) -> io::Result<Inventory> {
    manual(root, Budget::DEEP, Some(256), Selection::Layout)
}

/// One bounded identity table for the two registered directories. Never traverse
/// metadata, receipts, held files or arbitrary siblings of tmp and work.
pub(crate) fn run_storage(
    root: &Path,
    expected: [DirectoryId; 3],
    budget: Budget,
    progress: Option<&Progress>,
    file_limit: usize,
) -> io::Result<(Inventory, Vec<RankedFile>)> {
    if file_limit > 128 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let started = Instant::now();
    let (scan, mut coverage) = walk(
        root,
        budget,
        1,
        Some(2),
        Selection::Run(expected, file_limit),
        progress,
    )?;
    let ranked = std::mem::take(&mut coverage.ranked);
    Ok((Inventory::new(scan, coverage, budget, started), ranked))
}
#[derive(Clone, Copy)]
enum Selection<'a> {
    Ranking,
    Allocated,
    Interactive,
    Overview { caches: bool },
    Track(&'a [(DirectoryId, &'a str)], bool),
    Layout,
    Run([DirectoryId; 3], usize),
}
impl Selection<'_> {
    fn allocated(self) -> bool {
        matches!(
            self,
            Self::Allocated | Self::Interactive | Self::Overview { .. } | Self::Track(_, true)
        )
    }
}
fn manual(
    root: &Path,
    budget: Budget,
    space_top: Option<usize>,
    selection: Selection<'_>,
) -> io::Result<Inventory> {
    observed(root, budget, space_top, selection, None)
}

/// One token per user-initiated operation. Never fabricate a complete result
/// when Stop wins a race with a finishing directory reader.
#[derive(Default)]
pub struct Progress {
    stop: AtomicBool,
    seen: AtomicUsize,
}
impl Progress {
    pub fn cancel(&self) {
        self.stop.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn entries(&self) -> usize {
        self.seen.load(Relaxed)
    }
    fn count(&self) {
        self.seen.fetch_add(1, Relaxed);
    }
}

/// Keep the union of the two bounded rankings so sorting is instant and
/// the file length and allocation views refer to one observation.
pub fn interactive(root: &Path, progress: &Progress) -> io::Result<Inventory> {
    observed(
        root,
        Budget::DEEP,
        Some(128),
        Selection::Interactive,
        Some(progress),
    )
}

/// Bounded interactive scan for per-worktree artifact & ecosystem breakdown.
pub fn interactive_bounded(
    root: &Path,
    budget: Budget,
    progress: Option<&Progress>,
) -> io::Result<Inventory> {
    observed(root, budget, Some(32), Selection::Interactive, progress)
}

fn observed(
    root: &Path,
    budget: Budget,
    space_top: Option<usize>,
    selection: Selection<'_>,
    progress: Option<&Progress>,
) -> io::Result<Inventory> {
    let started = Instant::now();
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let (result, coverage) = walk(root, budget, threads, space_top, selection, progress)?;
    Ok(Inventory::new(result, coverage, budget, started))
}

struct Coverage {
    caches: cache::Catalog,
    insights: Insights,
    root: DirectoryId,
    allocation: Option<Allocation>,
    space_order: Option<&'static str>,
    location_count: usize,
    space: Vec<SpaceRow>,
    other_types: Vec<Breakdown>,
    other_files: Vec<OtherFile>,
    ranked: Vec<RankedFile>,
    totals: Notes,
    branches: HashMap<String, Notes>,
    root_dependency: bool,
    entries: usize,
    workers: usize,
}

#[derive(Default)]
struct Notes {
    branch: u32,
    warnings: BTreeSet<&'static str>,
    skips: BTreeMap<&'static str, u64>,
    shared: bool,
    has_candidate: bool,
}

impl Notes {
    fn warn(&mut self, code: &'static str) {
        self.warnings.insert(code);
    }
    fn complete(&self) -> bool {
        self.warnings.iter().all(|&w| w == "project_detected")
    }
    fn skip(&mut self, code: &'static str) {
        self.warn(code);
        *self.skips.entry(code).or_default() += 1;
    }
    fn failure(&mut self, err: io::Error) {
        let sharing = matches!(err.raw_os_error(), Some(code)
            if code == ERROR_SHARING_VIOLATION as i32 || code == ERROR_LOCK_VIOLATION as i32);
        self.skip(match err.kind() {
            io::ErrorKind::PermissionDenied => "permission_denied",
            io::ErrorKind::InvalidData
            | io::ErrorKind::NotFound
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::IsADirectory => "identity_changed",
            _ if sharing => "sharing_violation",
            _ => "identity_unavailable",
        });
    }
    fn limit(&mut self, reason: &'static str) {
        self.warn("scan_limit");
        self.skip(reason)
    }
    fn merge(&mut self, other: &Self) {
        self.warnings.extend(other.warnings.iter().copied());
        self.shared |= other.shared;
        self.has_candidate |= other.has_candidate;
        for (&reason, &n) in &other.skips {
            *self.skips.entry(reason).or_default() += n
        }
    }
}

struct Frame {
    cache: Option<cache::Slot>,
    product: Option<usize>,
    ecology: ecology::Kind,
    dir: Node,
    path: String,
    group: Group,
    entries: std::vec::IntoIter<Item>,
}

struct File {
    // Negative means unavailable. Avoid the extra tag word of Option<u64>
    // in the per-file table, which may grow to one million entries.
    allocation: i64,
    compressed: bool,
    sparse: bool,
    group: u32,
    branch: u32,
    bytes: u64,
    modified: i64,
    links: u32,
    hint: Hint,
    ecology: ecology::Kind,
    flat_log: bool,
    pyc: bool,
}

// Every checked child is constrained to the root volume. Keep all 128 file-ID
// bits but only one copy of each classification path. Store actual file
// records separately from empty hash slots.
#[derive(Default)]
struct Index {
    caches: cache::Catalog,
    products: review::Catalog,
    files: identity::Table<File>,
    classes: Classes,
    candidates: profile::Candidates,
    top_files: profile::Candidates,
    top_allocated: profile::Candidates,
}

#[derive(Default)]
struct Classes {
    groups: Vec<Group>,
    labels: HashMap<Group, u32>,
}

impl Classes {
    fn intern(&mut self, group: Group) -> u32 {
        // Repeated files in one directory often have the same classification.
        if self.groups.last() == Some(&group) {
            return (self.groups.len() - 1) as u32;
        }
        match self.labels.entry(group) {
            Entry::Occupied(slot) => *slot.get(),
            Entry::Vacant(slot) => {
                let key = self.groups.len() as u32;
                self.groups.push(slot.key().clone());
                slot.insert(key);
                key
            }
        }
    }
}

struct Scan<'a> {
    cache_root: Option<String>,
    interactive: bool,
    overview: bool,
    progress: Option<&'a Progress>,
    // None for manual scans. Zero keeps the default sampler name-free.
    run_file_limit: Option<usize>,
    start: Instant,
    budget: Budget,
    remaining: AtomicUsize,
    files: Mutex<Index>,
    space_top: Option<usize>,
}

/// Readers that finish their root entries can help with a wide sibling
/// group lower down the remaining branch. Never exceed the original reader
/// limit and never recursively spawn from inside such a group.
struct Readers {
    max: usize,
    idle: AtomicUsize,
    peak: AtomicUsize,
    groups: AtomicUsize,
}
impl Readers {
    fn reserve(&self) -> usize {
        if self.idle.load(Relaxed) == 0 || self.groups.load(Relaxed) == 0 {
            return 0;
        }
        let available = self.idle.swap(0, Relaxed);
        if available > 0
            && self
                .groups
                .fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1))
                .is_err()
        {
            self.release(available);
            return 0;
        }
        available
    }
    fn release(&self, count: usize) {
        self.idle.fetch_add(count, Relaxed);
    }
}

fn walk(
    root: &Path,
    budget: Budget,
    max_workers: usize,
    space_top: Option<usize>,
    selection: Selection<'_>,
    progress: Option<&Progress>,
) -> io::Result<(ScanResult, Coverage)> {
    if budget.max_entries > u32::MAX as usize / 2 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut state = Scan {
        interactive: matches!(selection, Selection::Interactive),
        overview: matches!(selection, Selection::Overview { .. }),
        cache_root: None,
        progress,
        run_file_limit: match selection {
            Selection::Run(_, limit) => Some(limit),
            _ => None,
        },
        start: Instant::now(),
        budget,
        remaining: AtomicUsize::new(budget.max_entries),
        files: Mutex::new(Index::default()),
        space_top,
    };
    if progress.is_some_and(Progress::cancelled) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let root = ntfs::root(root)?;
    let mut totals = Notes::default();
    let group = Group::root(&root.path);
    let root_dependency = matches!(group, Group::Dependency(_));
    let root_id = root.node.id;
    if let Selection::Run([home, ..], _) = selection
        && home != root_id
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let ecology = if state.interactive {
        ecology::Kind::Other.inside(
            &root
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase(),
        )
    } else {
        ecology::Kind::Other
    };
    let mut frame = state.frame(root.node, ".".to_owned(), group, &mut totals, ecology);
    if matches!(selection, Selection::Overview { caches: true }) {
        let leaf = |p: &Path| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        };
        let parent = root.path.parent().map(leaf).unwrap_or_default();
        let name = leaf(&root.path);
        frame.cache = state.cache_slot(&parent, &name, &frame, None, None);
        state.cache_root = Some(name);
    }
    if let Selection::Run([_, tmp, work], _) = selection {
        let mut entries: Vec<_> = frame
            .entries
            .filter(|e| matches!(e.name.as_str(), "tmp" | "work"))
            .collect();
        if totals.warnings.contains("scan_limit") {
            // A cut-off listing cannot prove that a registered name is missing.
            // Visit neither subtree. Keep the limit warning and still recheck
            // both bindings by handle below, even when the budget is zero.
            entries.clear();
        } else if entries.len() != 2
            || [("tmp", tmp), ("work", work)]
                .iter()
                .any(|(name, expected)| {
                    expected.volume != root_id.volume
                        || !entries.iter().any(|e| {
                            e.name == *name
                                && e.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
                                && e.file_id == expected.file_id
                        })
                })
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // Node::child checks the directory IDs again on the opened handles.
        frame.entries = entries.into_iter();
    }
    // Handle root files (including standalone archives) and a directly
    // visible dependency tree before descending into unrelated subtrees.
    frame.entries.as_mut_slice().sort_by_key(|e| {
        if e.attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
            0
        } else if e.name.eq_ignore_ascii_case("node_modules") {
            1
        } else {
            2
        }
    });
    let next = AtomicUsize::new(0);
    let primary = max_workers.min(frame.entries.len()).max(1);
    let readers = Readers {
        max: max_workers,
        idle: AtomicUsize::new(max_workers - primary),
        peak: AtomicUsize::new(1),
        groups: AtomicUsize::new(8),
    };
    let work = || {
        let mut global = Notes::default();
        let mut branches = Vec::new();
        while !state.expired(&mut global) {
            let branch = next.fetch_add(1, Relaxed);
            let Some(item) = frame.entries.as_slice().get(branch) else {
                break;
            };
            let mut local = Notes {
                branch: branch as u32,
                ..Notes::default()
            };
            state.branch(&frame, item, 1, &mut local, Some(&readers));
            global.merge(&local);
            if (local.has_candidate || space_top.unwrap_or(0) > 0)
                && (local.shared || !local.warnings.is_empty())
                && (item.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
                    || matches!(
                        selection,
                        Selection::Track(..)
                            | Selection::Layout
                            | Selection::Interactive
                            | Selection::Overview { .. }
                    ))
            {
                branches.push((item.name.clone(), local));
            }
        }
        readers.release(1);
        (global, branches)
    };
    let mut branches = HashMap::new();
    let mut workers = 1;
    let mut collect = |(summary, children): (Notes, Vec<(String, Notes)>)| {
        totals.merge(&summary);
        branches.extend(children);
    };
    // The calling thread participates. A failed thread allocation simply
    // leaves more entries for the other readers to claim.
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 1..primary {
            if let Ok(handle) = thread::Builder::new().spawn_scoped(scope, work) {
                handles.push(handle);
            } else {
                readers.release(1);
            }
        }
        workers += handles.len();
        collect(work());
        for handle in handles {
            collect(handle.join().expect("scan worker panicked"));
        }
    });
    if progress.is_some_and(Progress::cancelled) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    check_change(&frame.dir, &mut totals);
    if let Selection::Run([_, tmp, work], _) = selection {
        // All sample opens are parent-relative, file-ID checked and no-follow.
        // Names below the registered home were shared for deletion. Refuse
        // the entire result if either binding changed during collection.
        for (name, id) in [("tmp", tmp), ("work", work)] {
            if !frame
                .dir
                .named(name, true, ntfs::Access::Sample)
                .is_ok_and(|v| v.id == id)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
    }
    let entries = budget.max_entries - state.remaining.load(Relaxed);
    let mut coverage = Coverage {
        caches: cache::Catalog::default(),
        insights: Insights::default(),
        root: root_id,
        allocation: space_top.map(|_| Allocation::default()),
        space_order: space_top.map(|_| {
            if selection.allocated() {
                "allocated_bytes"
            } else {
                "logical_bytes"
            }
        }),
        location_count: 0,
        space: Vec::new(),
        other_types: Vec::new(),
        other_files: Vec::new(),
        ranked: Vec::new(),
        totals,
        branches,
        root_dependency,
        entries,
        workers: workers.max(readers.peak.load(Relaxed)),
    };
    let result = state.finish(&mut coverage, frame.entries.as_slice(), selection)?;
    Ok((result, coverage))
}

fn check_change(dir: &Node, notes: &mut Notes) {
    match dir.changed() {
        Ok(true) => notes.warn("identity_changed"),
        Err(err) => notes.failure(err),
        _ => (),
    }
}

impl Scan<'_> {
    fn expired(&self, notes: &mut Notes) -> bool {
        if self.progress.is_some_and(Progress::cancelled) {
            return true;
        }
        if self.start.elapsed() < self.budget.max_duration {
            return false;
        }
        notes.warn("scan_limit");
        notes.warn("time_limit");
        true
    }

    // Each entry is reserved at enumeration. All threads share the same
    // atomic counter. Already-reserved ordinary files can still be measured.
    fn frame(
        &self,
        dir: Node,
        path: String,
        mut group: Group,
        notes: &mut Notes,
        mut ecology: ecology::Kind,
    ) -> Frame {
        let mut entries = Vec::new();
        let mut incomplete = false;
        let (mut current, mut database_files) = (false, false);
        if !self.expired(notes) {
            let listing = dir.entries(|entry| {
                if self.expired(notes) {
                    incomplete = true;
                    return false;
                }
                if self
                    .remaining
                    .fetch_update(Relaxed, Relaxed, |v| v.checked_sub(1))
                    .is_err()
                {
                    notes.limit("entry_limit");
                    incomplete = true;
                    return false;
                }
                if let Some(progress) = self.progress {
                    progress.count();
                }
                let Ok(entry) = entry else {
                    notes.skip("invalid_name");
                    return true;
                };
                let name = entry.name.to_lowercase();
                if self.interactive
                    && path != "."
                    && name == ".git"
                    && entry.attrs & FILE_ATTRIBUTE_DIRECTORY == 0
                {
                    ecology = ecology.linked();
                }
                if entry.attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
                    current |= name == "current";
                    database_files |= name == "lock"
                        || rules::manifest(&name)
                        || name.ends_with(".sst")
                        || name.ends_with(".ldb")
                        || rules::wal_log(&name);
                }
                if name == "pg_version" {
                    group = Group::protected(&path, "postgres_data");
                }
                if name == ".git" || (matches!(group, Group::Other) && rules::project_marker(&name))
                {
                    notes.warn("project_detected");
                }
                if let Some(reason) = ntfs::skip_reason(entry.attrs) {
                    notes.skip(reason);
                } else {
                    entries.push(entry);
                }
                true
            });
            if let Err(err) = listing {
                notes.failure(err);
                incomplete = true;
            }
        }
        // Only use entries from this directory. Do not follow a pointer
        // stored inside CURRENT and do not probe outside this scan.
        if current && database_files && !matches!(group, Group::Protected(..)) {
            group = Group::protected(&path, "database");
        }
        // An unlisted sibling could be PG_VERSION. No descendant of an
        // incomplete listing can become a review candidate.
        if incomplete && !matches!(group, Group::Protected(..)) {
            group = Group::protected(&path, "incomplete_tree");
        }
        Frame {
            cache: None,
            product: None,
            ecology,
            dir,
            path,
            group,
            entries: entries.into_iter(),
        }
    }

    fn branch(
        &self,
        root: &Frame,
        item: &Item,
        at: usize,
        notes: &mut Notes,
        readers: Option<&Readers>,
    ) {
        let Some(first) = self.visit(root, item, at, notes) else {
            return;
        };
        let mut stack = vec![first];
        while !self.expired(notes) {
            let depth = stack.len() + at;
            let Some(frame) = stack.last_mut() else { break };
            if frame.entries.len() >= 64
                && let Some(readers) = readers
                && self.siblings(frame, depth, notes, readers)
            {
                check_change(&frame.dir, notes);
                stack.pop();
                continue;
            }
            let Some(entry) = frame.entries.next() else {
                check_change(&frame.dir, notes);
                stack.pop();
                continue;
            };
            if let Some(child) = self.visit(frame, &entry, depth, notes) {
                stack.push(child);
            }
        }
    }

    // The frame and its ancestors remain pinned by the caller. Group
    // protection (including PG_VERSION) was decided by the complete parent
    // listing before dispatch. All readers use the same identity table,
    // global budget, depth and top-level attribution.
    fn siblings(&self, frame: &Frame, depth: usize, notes: &mut Notes, readers: &Readers) -> bool {
        let slots = readers.reserve();
        if slots == 0 {
            return false;
        }
        let entries = frame.entries.as_slice();
        let next = AtomicUsize::new(0);
        let branch = notes.branch;
        let work = || {
            let mut local = Notes {
                branch,
                ..Notes::default()
            };
            while !self.expired(&mut local) {
                let Some(item) = entries.get(next.fetch_add(1, Relaxed)) else {
                    break;
                };
                self.branch(frame, item, depth, &mut local, None);
            }
            local
        };
        thread::scope(|scope| {
            let mut helpers = Vec::new();
            for _ in 0..slots {
                if let Ok(handle) = thread::Builder::new().spawn_scoped(scope, work) {
                    helpers.push(handle);
                }
            }
            readers
                .peak
                .fetch_max(readers.max - slots + helpers.len(), Relaxed);
            notes.merge(&work());
            for helper in helpers {
                notes.merge(&helper.join().expect("scan worker panicked"));
            }
        });
        readers.release(slots);
        true
    }

    fn visit(&self, frame: &Frame, entry: &Item, depth: usize, notes: &mut Notes) -> Option<Frame> {
        if entry.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && self.remaining.load(Relaxed) == 0 {
            notes.limit("entry_limit");
            return None;
        }
        let node = if self.run_file_limit.is_some() {
            frame.dir.checked_child(entry, ntfs::Access::Sample)
        } else {
            frame.dir.child(entry)
        };
        let child = match node {
            Ok(node) => node,
            Err(err) => {
                notes.failure(err);
                return None;
            }
        };
        if let Some(reason) = ntfs::skip_reason(child.basic.FileAttributes) {
            notes.skip(reason);
            return None;
        }
        let name = entry.name.to_lowercase();
        if child.standard.Directory {
            if depth >= 256 {
                notes.limit("depth_limit");
                return None;
            }
            let path = rules::join(&frame.path, &entry.name);
            let group = frame.group.directory(&name, &path);
            let mut next = self.frame(child, path, group, notes, frame.ecology.inside(&name));
            if let Some(root_name) = &self.cache_root {
                let parent = if frame.path == "." {
                    // The selected root itself can be .cache or node_modules.
                    root_name
                } else {
                    frame.path.rsplit('/').next().unwrap_or_default()
                };
                next.cache = self.cache_slot(parent, &name, &next, Some(frame.dir.id), frame.cache);
            }
            if self.interactive {
                next.product = frame.product;
                if let Some(i) = frame.product {
                    let entry = review::Fingerprint::entry(&next.dir, frame.dir.id, &entry.name);
                    let mut index = self.files.lock().expect("identity table poisoned");
                    index.products.child(i, entry, &next.group);
                } else if matches!(frame.group, Group::Other)
                    && let Some(kind) = review::ProductKind::detect(&name)
                {
                    let mut index = self.files.lock().expect("identity table poisoned");
                    next.product = index.products.begin(kind, frame.dir.id, &next);
                }
            }
            Some(next)
        } else {
            let bytes = child.standard.EndOfFile as u64;
            let group = frame.group.file(&frame.path, &entry.name, &name, bytes);
            let hint =
                if !self.overview && self.space_top.is_some() && matches!(group, Group::Other) {
                    Hint::infer(&frame.path, &name)
                } else {
                    Hint::Unknown
                };
            self.record(child, group, frame, &entry.name, hint, notes);
            None
        }
    }

    fn record(
        &self,
        node: Node,
        group: Group,
        frame: &Frame,
        name: &str,
        hint: Hint,
        notes: &mut Notes,
    ) {
        let parent = frame.path.as_str();
        let links = node.standard.NumberOfLinks;
        let bytes = node.standard.EndOfFile as u64;
        let allocation = if self.space_top.is_some() {
            node.allocation().unwrap_or(-1)
        } else {
            -1
        };
        let compressed = node.basic.FileAttributes & FILE_ATTRIBUTE_COMPRESSED != 0;
        let sparse = node.basic.FileAttributes & FILE_ATTRIBUTE_SPARSE_FILE != 0;
        let modified = node.basic.LastWriteTime;
        notes.shared |= links > 1;
        notes.has_candidate |=
            links == 1 && matches!(group, Group::Dependency(_) | Group::Archive(_));
        let fingerprint = frame
            .product
            .map(|i| (i, review::Fingerprint::entry(&node, frame.dir.id, name)));
        // No filesystem access is performed under this lock.
        let mut index = self.files.lock().expect("identity table poisoned");
        if let Some((i, entry)) = fingerprint {
            index.products.child(i, entry, &group);
        }
        let key = node.id.file_id;
        let protected = matches!(group, Group::Protected(..));
        let Index {
            files,
            classes,
            candidates,
            top_files,
            top_allocated,
            ..
        } = &mut *index;
        if let Some(first) = files.insert_or_existing(key, || {
            let tag = if links > 1 {
                classes.intern(Group::protected(parent, "shared_file"))
            } else {
                if self.interactive
                    && !matches!(group, Group::Protected(..))
                    && let Ok(used) = u64::try_from(allocation)
                {
                    top_files.consider(50, (bytes, used), key, parent, name);
                    top_allocated.consider(50, (used, bytes), key, parent, name);
                }
                if let Some(limit) = self.run_file_limit {
                    if limit > 0
                        && !matches!(group, Group::Protected(..))
                        && let Ok(allocated) = u64::try_from(allocation)
                    {
                        candidates.consider(limit, (allocated, bytes), key, parent, name);
                    }
                } else if !self.overview
                    && let Some(top) = self.space_top
                    && matches!(group, Group::Other)
                {
                    candidates.consider(top.min(128), (bytes, 0), key, parent, name);
                }
                classes.intern(if self.overview {
                    overview::category(group)
                } else {
                    group
                })
            };
            let direct = self.interactive && !parent.contains('/');
            File {
                ecology: frame.ecology,
                flat_log: direct && selection::disposable(name),
                pyc: direct && name.ends_with(".pyc"),
                allocation,
                compressed,
                sparse,
                group: tag,
                branch: notes.branch,
                bytes,
                modified,
                links,
                hint,
            }
        }) {
            notes.shared = true;
            // Choose a stable parent for a shared object, independent
            // of the order in which workers observe its names.
            let prev = &classes.groups[first.group as usize];
            if !matches!(prev,Group::Protected(path,"shared_file") if (path.as_ref(),first.branch)<=(parent,notes.branch))
            {
                // Even a concurrent rename observed twice with only
                // one link must never be published for review.
                first.group = classes.intern(Group::protected(parent, "shared_file"));
                first.branch = notes.branch;
            }
            if first.links != links
                || links == 1
                || first.bytes != bytes
                || first.modified != modified
                || first.allocation != allocation
            {
                notes.warn("identity_changed");
                first.bytes = first.bytes.min(bytes);
                first.allocation = -1;
            }
            if let Some(slot) = frame.cache {
                index.caches.shared(slot);
            }
        } else if let Some(slot) = frame.cache {
            index.caches.file(slot, allocation, links, protected);
        }
    }

    fn finish(
        self,
        coverage: &mut Coverage,
        root: &[Item],
        selection: Selection<'_>,
    ) -> io::Result<ScanResult> {
        let notes = &coverage.totals;
        let mut result = ScanResult::empty(Scope::ManualRoot);
        result.complete = notes.complete();
        result.warnings = notes.warnings.iter().map(|w| w.to_string()).collect();
        result.skipped_entries = notes.skips.values().sum();
        let mut index = self.files.into_inner().expect("identity table poisoned");
        coverage.caches = std::mem::take(&mut index.caches).finish();
        let candidates = std::mem::take(&mut index.candidates);
        if self.interactive {
            coverage.insights.products = std::mem::take(&mut index.products).finish();
            coverage.insights.by_size = std::mem::take(&mut index.top_files).ranked(&index);
            coverage.insights.by_allocation =
                std::mem::take(&mut index.top_allocated).ranked(&index);
        }
        if self.run_file_limit.is_some() {
            if result.complete {
                coverage.ranked = candidates.ranked(&index);
            }
        } else {
            coverage.other_files = candidates.collect(&index);
        }
        let Index {
            files,
            classes:
                Classes {
                    groups: labels,
                    labels: lookup,
                },
            ..
        } = index;
        drop(lookup);
        // Pick the top locations using final deduplicated bytes before allocating
        // per-type statistics. Both passes are over the in-memory identity table.
        let mut selected = HashMap::new();
        if let Some(top) = self.space_top
            && top > 0
        {
            let mut space = vec![inventory::Location::default(); root.len()];
            for f in files.values() {
                space[f.branch as usize].add(&labels[f.group as usize], f)?;
            }
            coverage.location_count = space.iter().filter(|r| r.visible(selection)).count();
            coverage.space = inventory::rank(
                space,
                root,
                top,
                &coverage.branches,
                coverage.root.volume,
                selection,
            );
            for (index, row) in coverage.space.iter().enumerate() {
                selected.insert(row.branch, index);
            }
        }
        let mut groups = vec![None::<(u64, i64)>; labels.len()];
        for (id, file) in files.into_records() {
            result.logical_bytes = result
                .logical_bytes
                .checked_add(file.bytes)
                .ok_or(io::ErrorKind::InvalidData)?;
            if let Some(allocation) = &mut coverage.allocation {
                allocation.observe(&file)?;
                let category = &labels[file.group as usize];
                if self.interactive {
                    coverage.insights.observe(&file, category)?
                }
                if !self.overview && matches!(category, Group::Other) {
                    profile::add(&mut coverage.other_types, &file);
                }
                if let Some(&i) = selected.get(&file.branch) {
                    let row = &mut coverage.space[i];
                    if self.interactive {
                        row.slice(&file, category)
                    }
                    row.stamp.observe(id, file.bytes, file.modified);
                    row.file_count += 1;
                    row.latest = Some(row.latest.unwrap_or(file.modified).max(file.modified));
                    match category {
                        Group::Other if self.overview => {}
                        Group::Other => profile::add(&mut row.other_types, &file),
                        Group::Protected(_, reason) => {
                            *row.protected_by_reason.entry(*reason).or_default() += file.bytes
                        }
                        Group::Dependency(_) => row.dependency_bytes += file.bytes,
                        Group::Archive(_) => row.archive_bytes += file.bytes,
                    }
                }
            }
            let (bytes, modified) = groups[file.group as usize].get_or_insert((0, file.modified));
            *bytes += file.bytes;
            *modified = file.modified.max(*modified);
        }
        if selection.allocated() && coverage.allocation.is_some_and(|a| a.unknown_files > 0) {
            result.complete = false;
            result.warnings.push("allocation_unavailable".into());
        }
        profile::finish(&mut coverage.other_types);
        for row in &mut coverage.space {
            profile::finish(&mut row.other_types);
            row.modified_at = row.latest.and_then(timestamp);
        }
        for (group, summary) in labels.into_iter().zip(groups) {
            let Some((bytes, modified)) = summary else {
                continue;
            };
            match group {
                Group::Other => result.other_bytes += bytes,
                Group::Protected(path, reason) => {
                    result.protected_bytes += bytes;
                    if self.overview {
                        continue;
                    }
                    result.protections.push(Protection {
                        path: path.to_string(),
                        reason: reason.into(),
                        bytes,
                    });
                }
                Group::Dependency(ref path) | Group::Archive(ref path) => {
                    let (kind, reason) = if matches!(group, Group::Dependency(_)) {
                        (Kind::Dependency, "dependency_tree")
                    } else {
                        (Kind::Archive, "large_archive")
                    };
                    result.review_bytes += bytes;
                    if self.overview {
                        continue;
                    }
                    result.findings.push(Finding {
                        path: path.to_string(),
                        kind,
                        reason: reason.into(),
                        bytes,
                        modified_at: timestamp(modified),
                    });
                }
            }
        }
        result
            .findings
            .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
        result
            .protections
            .sort_unstable_by(|a, b| (&a.path, &a.reason).cmp(&(&b.path, &b.reason)));
        result.warnings.sort_unstable();
        Ok(result)
    }
}

fn timestamp(ticks: i64) -> Option<String> {
    // Windows FILETIME counts 100 ns units since 1601-01-01 UTC.
    let unix_nanos = (i128::from(ticks) - 116_444_736_000_000_000) * 100;
    OffsetDateTime::from_unix_timestamp_nanos(unix_nanos)
        .ok()?
        .format(&Rfc3339)
        .ok()
}
