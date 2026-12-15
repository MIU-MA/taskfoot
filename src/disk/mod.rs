mod inventory;
mod ntfs;
mod rules;
pub mod safety;

use crate::contracts::*;
pub use inventory::{Inventory, ReviewGroup, ScanStats, SpaceRow};
use ntfs::{Entry as Item, Node};
use rules::Group;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry},
    io,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    thread,
    time::Instant,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use windows_sys::Win32::{
    Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
    Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
};

pub fn directory_id(root: &Path) -> io::Result<DirectoryId> {
    Ok(ntfs::root(root)?.node.id)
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
    let mut file = std::fs::File::create_new(guard.path.join(leaf))?;
    file.write_all(data)?;
    file.sync_all()
}

/// Keep run and verify on the same traversal policy and v1 history format.
pub fn scan(root: &Path, budget: Budget) -> io::Result<ScanResult> {
    Ok(walk(root, budget, 1, 0)?.0)
}

/// One handle-validated scan, one budget, one identity table. Never reopen
/// children by concatenating absolute paths or sum separate scan results.
pub fn inventory(root: &Path, budget: Budget) -> io::Result<Inventory> {
    inventory_with_space(root, budget, 0)
}

/// Optionally rank all top-level locations in the same identity pass.
pub fn inventory_with_space(
    root: &Path,
    budget: Budget,
    space_top: usize,
) -> io::Result<Inventory> {
    let started = Instant::now();
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let (result, coverage) = walk(root, budget, threads, space_top)?;
    Ok(Inventory::new(result, coverage, budget, started))
}

struct Coverage {
    space: Vec<SpaceRow>,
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
        for (&reason, &n) in &other.skips {
            *self.skips.entry(reason).or_default() += n
        }
    }
}

struct Frame {
    dir: Node,
    path: String,
    group: Group,
    entries: std::vec::IntoIter<Item>,
}

struct File {
    group: u32,
    branch: u32,
    bytes: u64,
    modified: i64,
    links: u32,
}

// Every checked child is constrained to the root volume. Keep all 128 file-ID
// bits but only one copy of each classification path. Independent buckets
// avoid reallocating the entire identity table at once during growth.
#[derive(Default)]
struct Index {
    buckets: [HashMap<[u8; 16], File>; 32],
    classes: Classes,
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

struct Scan {
    start: Instant,
    budget: Budget,
    remaining: AtomicUsize,
    files: Mutex<Index>,
}

fn walk(
    root: &Path,
    budget: Budget,
    max_workers: usize,
    space_top: usize,
) -> io::Result<(ScanResult, Coverage)> {
    if budget.max_entries > u32::MAX as usize / 2 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let state = Scan {
        start: Instant::now(),
        budget,
        remaining: AtomicUsize::new(budget.max_entries),
        files: Mutex::new(Index::default()),
    };
    let root = ntfs::root(root)?;
    let mut totals = Notes::default();
    let group = Group::root(&root.path);
    let root_dependency = matches!(group, Group::Dependency(_));
    let mut frame = state.frame(root.node, ".".to_owned(), group, &mut totals);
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
            state.branch(&frame, item, &mut local);
            global.merge(&local);
            if (local.has_candidate || space_top > 0)
                && (local.shared || !local.warnings.is_empty())
                && item.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
            {
                branches.push((item.name.clone(), local));
            }
        }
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
        for _ in 1..max_workers.min(frame.entries.len()) {
            if let Ok(handle) = thread::Builder::new().spawn_scoped(scope, work) {
                handles.push(handle);
            }
        }
        workers += handles.len();
        collect(work());
        for handle in handles {
            collect(handle.join().expect("scan worker panicked"));
        }
    });
    check_change(&frame.dir, &mut totals);
    let entries = budget.max_entries - state.remaining.load(Relaxed);
    let mut coverage = Coverage {
        space: Vec::new(),
        totals,
        branches,
        root_dependency,
        entries,
        workers,
    };
    let result = state.finish(&mut coverage, frame.entries.as_slice(), space_top)?;
    Ok((result, coverage))
}

fn check_change(dir: &Node, notes: &mut Notes) {
    match dir.changed() {
        Ok(true) => notes.warn("identity_changed"),
        Err(err) => notes.failure(err),
        _ => (),
    }
}

impl Scan {
    fn expired(&self, notes: &mut Notes) -> bool {
        if self.start.elapsed() < self.budget.max_duration {
            return false;
        }
        notes.warn("scan_limit");
        notes.warn("time_limit");
        true
    }

    // Each entry is reserved at enumeration. All threads share the same
    // atomic counter. Already-reserved ordinary files can still be measured.
    fn frame(&self, dir: Node, path: String, mut group: Group, notes: &mut Notes) -> Frame {
        let mut entries = Vec::new();
        let mut incomplete = false;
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
                let Ok(entry) = entry else {
                    notes.skip("invalid_name");
                    return true;
                };
                let name = entry.name.to_lowercase();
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
        // An unlisted sibling could be PG_VERSION. No descendant of an
        // incomplete listing can become a review candidate.
        if incomplete && !matches!(group, Group::Protected(..)) {
            group = Group::protected(&path, "incomplete_tree");
        }
        Frame {
            dir,
            path,
            group,
            entries: entries.into_iter(),
        }
    }

    fn branch(&self, root: &Frame, item: &Item, notes: &mut Notes) {
        let Some(first) = self.visit(root, item, 1, notes) else {
            return;
        };
        let mut stack = vec![first];
        while !self.expired(notes) {
            let depth = stack.len() + 1;
            let Some(frame) = stack.last_mut() else { break };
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

    fn visit(&self, frame: &Frame, entry: &Item, depth: usize, notes: &mut Notes) -> Option<Frame> {
        if entry.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && self.remaining.load(Relaxed) == 0 {
            notes.limit("entry_limit");
            return None;
        }
        let child = match frame.dir.child(entry) {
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
            Some(self.frame(child, path, group, notes))
        } else {
            let bytes = child.standard.EndOfFile as u64;
            let group = frame.group.file(&frame.path, &entry.name, &name, bytes);
            self.record(child, group, &frame.path, notes);
            None
        }
    }

    fn record(&self, node: Node, group: Group, parent: &str, notes: &mut Notes) {
        let links = node.standard.NumberOfLinks;
        let bytes = node.standard.EndOfFile as u64;
        let modified = node.basic.LastWriteTime;
        notes.shared |= links > 1;
        notes.has_candidate |=
            links == 1 && matches!(group, Group::Dependency(_) | Group::Archive(_));
        // No filesystem access is performed under this lock.
        let mut index = self.files.lock().expect("identity table poisoned");
        let key = node.id.file_id;
        let bucket = key[0] as usize % index.buckets.len();
        let Index { buckets, classes } = &mut *index;
        match buckets[bucket].entry(key) {
            Entry::Vacant(v) => {
                let tag = if links > 1 {
                    classes.intern(Group::protected(parent, "shared_file"))
                } else {
                    classes.intern(group)
                };
                v.insert(File {
                    group: tag,
                    branch: notes.branch,
                    bytes,
                    modified,
                    links,
                });
            }
            Entry::Occupied(mut v) => {
                let first = v.get_mut();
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
                {
                    notes.warn("identity_changed");
                    first.bytes = first.bytes.min(bytes);
                }
            }
        }
    }

    fn finish(
        self,
        coverage: &mut Coverage,
        root: &[Item],
        space_top: usize,
    ) -> io::Result<ScanResult> {
        let notes = &coverage.totals;
        let mut result = ScanResult::empty(Scope::ManualRoot);
        result.complete = notes.complete();
        result.warnings = notes.warnings.iter().map(|w| w.to_string()).collect();
        result.skipped_entries = notes.skips.values().sum();
        let Index {
            buckets,
            classes:
                Classes {
                    groups: labels,
                    labels: lookup,
                },
        } = self.files.into_inner().expect("identity table poisoned");
        drop(lookup);
        let mut space = if space_top > 0 {
            vec![inventory::Location::default(); root.len()]
        } else {
            vec![]
        };
        let mut groups = vec![None::<(u64, i64)>; labels.len()];
        for file in buckets.into_iter().flat_map(HashMap::into_values) {
            result.logical_bytes = result
                .logical_bytes
                .checked_add(file.bytes)
                .ok_or(io::ErrorKind::InvalidData)?;
            if let Some(location) = space.get_mut(file.branch as usize) {
                location.add(&labels[file.group as usize], file.bytes);
            }
            let (bytes, modified) = groups[file.group as usize].get_or_insert((0, file.modified));
            *bytes += file.bytes;
            *modified = file.modified.max(*modified);
        }
        coverage.space = inventory::rank(space, root, space_top, &coverage.branches);
        for (group, summary) in labels.into_iter().zip(groups) {
            let Some((bytes, modified)) = summary else {
                continue;
            };
            match group {
                Group::Other => result.other_bytes += bytes,
                Group::Protected(path, reason) => {
                    result.protected_bytes += bytes;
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
