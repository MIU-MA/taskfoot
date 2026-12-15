mod inventory;
mod ntfs;
mod rules;
pub mod safety;

use crate::contracts::*;
pub use inventory::{Inventory, ReviewGroup, ScanStats};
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
    Ok(walk(root, budget, 1)?.0)
}

/// One handle-validated scan, one budget, one identity table. Never reopen
/// children by concatenating absolute paths or sum separate scan results.
pub fn inventory(root: &Path, budget: Budget) -> io::Result<Inventory> {
    let started = Instant::now();
    let threads = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let (result, coverage) = walk(root, budget, threads)?;
    Ok(Inventory::new(result, coverage, budget, started))
}

struct Coverage {
    totals: Notes,
    branches: HashMap<String, Notes>,
    root_dependency: bool,
    entries: usize,
    workers: usize,
}

#[derive(Default)]
struct Notes {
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
    group: Group,
    bytes: u64,
    modified: i64,
    links: u32,
}

struct Scan {
    start: Instant,
    budget: Budget,
    remaining: AtomicUsize,
    files: Mutex<HashMap<DirectoryId, File>>,
}

fn walk(root: &Path, budget: Budget, max_workers: usize) -> io::Result<(ScanResult, Coverage)> {
    let state = Scan {
        start: Instant::now(),
        budget,
        remaining: AtomicUsize::new(budget.max_entries),
        files: Mutex::new(HashMap::new()),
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
            let Some(item) = frame.entries.as_slice().get(next.fetch_add(1, Relaxed)) else {
                break;
            };
            let mut local = Notes::default();
            state.branch(&frame, item, &mut local);
            global.merge(&local);
            if local.has_candidate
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
    drop(frame);
    let entries = budget.max_entries - state.remaining.load(Relaxed);
    let coverage = Coverage {
        totals,
        branches,
        root_dependency,
        entries,
        workers,
    };
    let result = state.finish(&coverage.totals)?;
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
        let mut files = self.files.lock().expect("identity table poisoned");
        match files.entry(node.id) {
            Entry::Vacant(v) => {
                let group = if links > 1 {
                    Group::protected(parent, "shared_file")
                } else {
                    group
                };
                v.insert(File {
                    group,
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
                if !matches!(&first.group,Group::Protected(path,"shared_file") if path.as_ref()<=parent)
                {
                    first.group = Group::protected(parent, "shared_file");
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

    fn finish(self, notes: &Notes) -> io::Result<ScanResult> {
        let mut result = ScanResult::empty(Scope::ManualRoot);
        result.complete = notes.complete();
        result.warnings = notes.warnings.iter().map(|w| w.to_string()).collect();
        result.skipped_entries = notes.skips.values().sum();
        let files = self.files.into_inner().expect("identity table poisoned");
        let mut groups = HashMap::new();
        for file in files.into_values() {
            result.logical_bytes = result
                .logical_bytes
                .checked_add(file.bytes)
                .ok_or(io::ErrorKind::InvalidData)?;
            let (bytes, modified) = groups.entry(file.group).or_insert((0, file.modified));
            *bytes += file.bytes;
            *modified = file.modified.max(*modified);
        }
        for (group, (bytes, modified)) in groups {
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
