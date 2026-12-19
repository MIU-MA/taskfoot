//! Metadata-only probes. No data reads, shell commands or path-based deletes.
//! Only the two cache layouts below can produce a quarantine receipt.
mod locations;
use super::ntfs::{self, Access, Node};
use crate::contracts::{DirectoryId, Kind, ScanResult, Scope};
pub(super) use locations::probe_product;
pub use locations::{LocationProbe, probe_location, probe_locations};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM,
};

type Check<T> = Result<T, &'static str>;
const PATTERNS: [(&str, &str); 2] = [(".cache/prisma", "prisma"), (".vite/deps", "vite")];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Seal {
    pub path: String,
    pub kind: String,
    pub bytes: u64,
    pub files: usize,
    parent: DirectoryId,
    directory: DirectoryId,
    digest: String,
}

impl Seal {
    /// Match a reviewed directory identity only. This is not a substitute for
    /// the fresh content-layout and sharing tests before a restore.
    pub fn matches_held(&self, actual: DirectoryId) -> bool {
        valid_receipt(self) && self.directory == actual
    }

    pub fn held_at(&self, home: &Path, run: Uuid) -> bool {
        let path = home.join(format!("held-{}", self.token(run)));
        valid_receipt(self) && super::directory_id(&path).is_ok_and(|id| id == self.directory)
    }

    pub fn token(&self, run: Uuid) -> String {
        let mut hash = Sha256::new();
        hash.update(b"taskfoot:hold:v1");
        hash.update(run.as_bytes());
        hash.update(serde_json::to_vec(self).expect("serializable receipt"));
        format!("{:x}", hash.finalize())[..24].to_owned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckRow {
    pub path: String,
    pub kind: String,
    pub bytes: Option<u64>,
    pub sharing: String,
    pub lockfile: Option<String>,
    pub manifest: bool,
    pub basis: String,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Review {
    pub items: Vec<CheckRow>,
    pub truncated: bool,
}

fn cause(e: io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(32 | 33) => "in_use",
        Some(5) => "access_denied",
        Some(2 | 3) => "missing",
        _ => "unverified",
    }
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && path
            .split('/')
            .all(|s| ntfs::valid_name(s) && s != "." && s != ".." && !s.contains('~'))
}

pub fn valid_receipt(s: &Seal) -> bool {
    if !safe_relative(&s.path)
        || s.files == 0
        || s.bytes == 0
        || s.digest.len() != 64
        || !s.digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return false;
    }
    let Some((base, suffix)) = s.path.rsplit_once("node_modules/") else {
        return false;
    };
    (base.is_empty() || base.ends_with('/'))
        && PATTERNS
            .iter()
            .any(|&(layout, kind)| suffix == layout && s.kind == kind)
        && matches!(
            super::rules::Group::root(Path::new(base)),
            // Older versions issued receipts below these names. The fresh
            // scan blocks isolation, but restoring to the original is allowed.
            super::rules::Group::Other
                | super::rules::Group::Protected(_, "credentials" | "backup")
        )
}

// Test for an ordinary, nonempty, non-linked sibling. Its contents and the
// versions it pins are never assumed to be valid or locally available.
fn ordinary(parent: &Node, name: &str) -> bool {
    parent
        .named(name, false, Access::Metadata)
        .is_ok_and(|n| n.standard.NumberOfLinks == 1 && n.standard.EndOfFile > 0)
}
fn evidence(root: &Path, dep: &str) -> (bool, Option<String>) {
    if !safe_relative(dep) {
        return (false, None);
    }
    // A lock above this package could describe an unrelated project. Without
    // parsing workspace membership, only adjacent files are evidence.
    let path = root.join(dep);
    let Some(parent) = path.parent() else {
        return (false, None);
    };
    let Ok(dir) = ntfs::root(parent) else {
        return (false, None);
    };
    if !ordinary(&dir.node, "package.json") {
        return (false, None);
    }
    let lock = [
        "npm-shrinkwrap.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
    ]
    .into_iter()
    .find(|name| ordinary(&dir.node, name))
    .map(str::to_owned);
    (true, lock)
}

struct Budget {
    deadline: Instant,
    remaining: usize,
}
impl Budget {
    fn new() -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs(5),
            remaining: 100_000,
        }
    }
    fn spend(&mut self) -> Check<()> {
        if self.remaining == 0 || Instant::now() >= self.deadline {
            return Err("probe_limit");
        }
        self.remaining -= 1;
        Ok(())
    }

    // Share the remaining time and entries between manual review rows.
    // The caller returns unused entries, so a quick row benefits later ones.
    fn allot(&mut self, count: usize) -> Self {
        let now = Instant::now();
        let remaining = self.remaining / count;
        self.remaining -= remaining;
        Self {
            deadline: now + self.deadline.saturating_duration_since(now) / count as u32,
            remaining,
        }
    }
}

#[derive(Default)]
struct Manifest {
    hash: Sha256,
    bytes: u64,
    files: usize,
    recognized: bool,
    bundle: bool,
}

fn artifact(kind: &str, path: &str, is_dir: bool, siblings: &[ntfs::Entry]) -> bool {
    if kind == "dependency" {
        return true;
    }
    // The metadata scanner is more conservative than an extension check.
    // Its protections also take precedence inside a recognized cache.
    let name = path.rsplit('/').next().unwrap_or_default();
    let lower = name.to_lowercase();
    let group = super::rules::Group::Dependency("node_modules".into());
    let check = if is_dir {
        group.directory(&lower, path)
    } else {
        group.file(".", name, &lower, 0)
    };
    if !matches!(check, super::rules::Group::Dependency(_)) {
        return false;
    }
    if kind == "vite" {
        if is_dir || path.contains('/') {
            return false;
        }
        if matches!(path, "package.json" | "_metadata.json")
            || [".js", ".mjs", ".js.map", ".mjs.map"]
                .iter()
                .any(|ext| path.ends_with(ext))
        {
            return true;
        }
        // Only accept companion assets beside a same-stem JS bundle. They
        // cannot establish a cache by themselves, even with _metadata.json.
        return [".css", ".css.map", ".wasm", ".cjs", ".cjs.map"]
            .iter()
            .find_map(|ext| path.strip_suffix(ext))
            .is_some_and(|stem| {
                !stem.is_empty()
                    && [".js", ".mjs"].iter().any(|ext| {
                        let bundle = format!("{stem}{ext}");
                        siblings.binary_search_by(|e| e.name.cmp(&bundle)).is_ok()
                    })
            });
    }
    if kind != "prisma" {
        return false;
    }
    let parts: Vec<_> = path.split('/').collect();
    if parts[0] != "master"
        || parts.len() > 4
        || (parts.len() > 1
            && (parts[1].len() != 40 || !parts[1].bytes().all(|b| b.is_ascii_hexdigit())))
    {
        return false;
    }
    if parts.len() > 2
        && !parts[2]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    {
        return false;
    }
    if is_dir {
        return parts.len() <= 3;
    }
    if parts.len() != 4 {
        return false;
    }
    let n = parts[3].strip_suffix(".sha256").unwrap_or(parts[3]);
    let n = n.strip_suffix(".gz").unwrap_or(n);
    matches!(
        n,
        "query-engine" | "libquery-engine" | "schema-engine" | "migration-engine" | "prisma-fmt"
    ) || (parts[2] == "windows"
        && matches!(
            n,
            "query-engine.exe"
                | "schema-engine.exe"
                | "migration-engine.exe"
                | "prisma-fmt.exe"
                | "query_engine.dll.node"
                | "libquery_engine.dll.node"
        ))
}

fn check_cache_object(node: &Node) -> Check<()> {
    if node.basic.FileAttributes
        & (FILE_ATTRIBUTE_ENCRYPTED
            | FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_READONLY
            | FILE_ATTRIBUTE_SYSTEM)
        != 0
    {
        return Err("special_attributes");
    }
    if node.extra_stream().map_err(|_| "streams_unverified")? {
        return Err("named_stream");
    }
    Ok(())
}

fn walk(
    node: &Node,
    rel: &str,
    kind: &str,
    manifest: &mut Manifest,
    budget: &mut Budget,
    depth: usize,
) -> Check<()> {
    if depth > 48 {
        return Err("probe_limit");
    }
    if kind != "dependency" {
        check_cache_object(node)?;
    }
    let mut items = Vec::new();
    let mut problem = None;
    node.entries(|item| {
        let e = match item {
            Ok(e) => e,
            Err(_) => {
                problem = Some("unverified");
                return false;
            }
        };
        if budget.spend().is_err() {
            problem = Some("probe_limit");
            return false;
        }
        if let Some(why) = ntfs::skip_reason(e.attrs) {
            problem = Some(why);
            return false;
        }
        items.push(e);
        true
    })
    .map_err(cause)?;
    if let Some(why) = problem {
        return Err(why);
    }
    items.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    for entry in &items {
        if Instant::now() >= budget.deadline {
            return Err("probe_limit");
        }
        let directory = entry.attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
        let child = node.checked_child(entry, Access::Test).map_err(cause)?;
        if let Some(reason) = ntfs::skip_reason(child.basic.FileAttributes) {
            return Err(reason);
        }
        let joined;
        let next = if rel.is_empty() {
            entry.name.as_str()
        } else {
            joined = format!("{rel}/{}", entry.name);
            &joined
        };
        if !artifact(kind, next, directory, &items) {
            return Err("unexpected_entry");
        }
        manifest.hash.update((next.len() as u64).to_le_bytes());
        manifest.hash.update(next.as_bytes());
        manifest.hash.update(child.id.file_id);
        manifest
            .hash
            .update(child.basic.FileAttributes.to_le_bytes());
        manifest
            .hash
            .update(child.basic.LastWriteTime.to_le_bytes());
        manifest.hash.update(child.basic.ChangeTime.to_le_bytes());
        manifest.hash.update(child.standard.EndOfFile.to_le_bytes());
        if directory {
            walk(&child, next, kind, manifest, budget, depth + 1)?;
        } else {
            if kind != "dependency" {
                check_cache_object(&child)?;
            }
            if child.standard.NumberOfLinks != 1 {
                return Err("shared_file");
            }
            manifest.recognized |= child.standard.EndOfFile > 0
                && ((kind == "vite" && next == "_metadata.json")
                    || (kind == "prisma"
                        && !next.ends_with(".sha256")
                        && (!next.ends_with(".gz")
                            || next.ends_with(".exe.gz")
                            || next.ends_with(".dll.node.gz"))));
            manifest.bundle |= kind == "vite"
                && child.standard.EndOfFile > 0
                && (next.ends_with(".js") || next.ends_with(".mjs"));
            manifest.files += 1;
            manifest.bytes = manifest
                .bytes
                .checked_add(child.standard.EndOfFile as u64)
                .ok_or("unverified")?;
        }
    }
    if node.changed().map_err(cause)? {
        return Err("identity_changed");
    }
    Ok(())
}

fn seal(
    parent: DirectoryId,
    node: &Node,
    path: &str,
    kind: &str,
    budget: &mut Budget,
) -> Check<Seal> {
    let mut manifest = Manifest::default();
    walk(node, "", kind, &mut manifest, budget, 0)?;
    if !manifest.recognized || manifest.bytes == 0 || kind == "vite" && !manifest.bundle {
        return Err("unexpected_entry");
    }
    Ok(Seal {
        path: path.into(),
        kind: kind.into(),
        bytes: manifest.bytes,
        files: manifest.files,
        parent,
        directory: node.id,
        digest: format!("{:x}", manifest.hash.finalize()),
    })
}

fn inspect_cache(
    root: &Path,
    path: &str,
    kind: &str,
    budget: &mut Budget,
    run_temp: Option<DirectoryId>,
) -> Check<Seal> {
    if !safe_relative(path) {
        return Err("unverified");
    }
    let (p, name) = path.rsplit_once('/').ok_or("unverified")?;
    let parent = ntfs::root(&root.join(p)).map_err(cause)?;
    let node = parent.node.named(name, true, Access::Test).map_err(cause)?;
    // An empty Git directory has no protected bytes. Check the ancestry
    // before issuing a receipt and repeat the check immediately before use.
    if run_temp.is_some_and(|base| !parent.marker_free(base)) {
        return Err("review_changed");
    }
    seal(parent.node.id, &node, path, kind, budget)
}

/// Only previously classified dependencies are inspected, and only under
/// the authorized root. A missing lock is not evidence of a redundant copy.
pub fn inspect(root: &Path, scan: &ScanResult, top: usize) -> (Review, Vec<Seal>) {
    inspect_with_budget(root, scan, top, Budget::new())
}

fn inspect_with_budget(
    root: &Path,
    scan: &ScanResult,
    top: usize,
    mut pool: Budget,
) -> (Review, Vec<Seal>) {
    let mut result = Review::default();
    let mut seals = Vec::new();
    let run_temp = if scan.scope == Scope::RunTemp {
        let Ok(base) = super::directory_id(root) else {
            result.truncated = true;
            return (result, seals);
        };
        Some(base)
    } else {
        None
    };
    let limit = scan.findings.len().min(top).min(128);
    result.truncated = scan.findings.len() > limit;
    for (idx, f) in scan.findings[..limit].iter().enumerate() {
        let rel = &f.path;
        let valid = (rel == "." && f.kind == Kind::Dependency) || safe_relative(rel);
        if !valid || pool.spend().is_err() {
            // The inventory already knows the relative location and size.
            // Preserve that evidence even when no further opens are allowed.
            result.truncated = true;
            result.items.push(CheckRow {
                path: rel.clone(),
                kind: if f.kind == Kind::Archive {
                    "archive"
                } else {
                    "dependency"
                }
                .into(),
                bytes: Some(f.bytes),
                sharing: if valid { "probe_limit" } else { "unverified" }.into(),
                lockfile: None,
                manifest: false,
                basis: "hold".into(),
            });
            continue;
        }
        if f.kind == Kind::Archive {
            let active = (|| {
                let (p, name) = rel.rsplit_once('/').unwrap_or(("", rel));
                let parent = ntfs::root(&root.join(p)).map_err(cause)?;
                let node = parent
                    .node
                    .named(name, false, Access::Test)
                    .map_err(cause)?;
                if node.standard.NumberOfLinks != 1 || node.standard.EndOfFile as u64 != f.bytes {
                    return Err("identity_changed");
                }
                Ok("no_conflict_observed")
            })();
            result.items.push(CheckRow {
                path: rel.clone(),
                kind: "archive".into(),
                bytes: Some(f.bytes),
                sharing: active.unwrap_or_else(|w| w).into(),
                lockfile: None,
                manifest: false,
                basis: "unique_archive_possible".into(),
            });
            continue;
        }
        let mut budget = pool.allot(if run_temp.is_some() { 1 } else { limit - idx });
        let (manifest, lockfile) = evidence(root, rel);
        let mut caches = Vec::new();
        for (layout, kind) in PATTERNS {
            let path = if rel == "." {
                layout.to_owned()
            } else {
                format!("{rel}/{layout}")
            };
            let check = inspect_cache(root, &path, kind, &mut budget, run_temp);
            if matches!(check, Err("missing")) {
                continue;
            }
            let hint = match &check {
                Ok(_) => "no_conflict_observed",
                Err(w) => *w,
            };
            caches.push(CheckRow {
                path,
                kind: kind.to_owned(),
                bytes: check.as_ref().ok().map(|s| s.bytes),
                sharing: hint.to_owned(),
                lockfile: lockfile.clone(),
                manifest,
                basis: if check.is_ok() {
                    "cache_layout"
                } else {
                    "hold"
                }
                .into(),
            });
            if run_temp.is_some()
                && let Ok(s) = check
                && valid_receipt(&s)
            {
                seals.push(s)
            }
        }
        let sharing = (|| {
            let base = ntfs::root(&root.join(rel)).map_err(cause)?;
            let mut summary = Manifest::default();
            walk(&base.node, "", "dependency", &mut summary, &mut budget, 0)?;
            // The probe sees every file, while findings exclude protected bytes.
            // Below a directly selected dependency the paths never start "./".
            let expected = if rel == "." {
                f.bytes.checked_add(scan.protected_bytes)
            } else {
                // The scanner sorts protections by path. Avoid a full pass for
                // every dependency, and exclude siblings like node_modules-old.
                let start = scan.protections.partition_point(|p| p.path < *rel);
                scan.protections[start..]
                    .iter()
                    .map_while(|p| p.path.strip_prefix(rel).map(|tail| (tail, p.bytes)))
                    .filter(|(tail, _)| tail.is_empty() || tail.starts_with('/'))
                    .try_fold(f.bytes, |total, (_, bytes)| total.checked_add(bytes))
            };
            if expected != Some(summary.bytes) {
                return Err("identity_changed");
            }
            Ok("no_conflict_observed")
        })()
        .unwrap_or_else(|w| w);
        pool.remaining += budget.remaining;
        let basis = if lockfile.is_some() {
            "manifest_and_lock"
        } else if manifest {
            "manifest_only"
        } else {
            "rebuild_unknown"
        };
        result.items.push(CheckRow {
            path: rel.clone(),
            kind: "dependency".into(),
            bytes: Some(f.bytes),
            sharing: sharing.into(),
            lockfile,
            manifest,
            basis: basis.into(),
        });
        result.items.extend(caches);
    }
    if result.items.iter().any(|r| r.sharing == "probe_limit") {
        result.truncated = true;
    }
    (result, seals)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Intent {
    Preview,
    Hold,
    Restore,
}

/// Move between a per-run cache location and a fixed sibling of tmp. Both
/// ends are pinned. The directory itself is renamed by handle, without
/// replacing a destination and without recursive copy/remove fallbacks.
pub fn apply(
    home: &Path,
    tmp_id: DirectoryId,
    run: Uuid,
    proof: &Seal,
    intent: Intent,
) -> Check<&'static str> {
    if !valid_receipt(proof) {
        return Err("invalid_evidence");
    }
    let parent = ntfs::root(home).map_err(cause)?;
    let tmp = home.join("tmp");
    let anchor = ntfs::root(&tmp).map_err(cause)?;
    if anchor.node.id != tmp_id {
        return Err("identity_changed");
    }
    let (rel, leaf) = proof.path.rsplit_once('/').ok_or("invalid_evidence")?;
    let original = ntfs::root(&tmp.join(rel)).map_err(cause)?;
    if original.node.id != proof.parent {
        return Err("identity_changed");
    }
    let held = format!("held-{}", proof.token(run));
    let exists = |d: &Node, name: &str| -> Check<bool> {
        match d.named(name, true, Access::Metadata) {
            Ok(node) if node.id == proof.directory => Ok(true),
            Ok(_) => Err("occupied_or_changed"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(cause(e)),
        }
    };
    let in_vault = exists(&parent.node, &held)?;
    let in_place = exists(&original.node, leaf)?;
    if in_vault == in_place {
        return Err("identity_changed");
    }
    if (intent == Intent::Hold && in_vault) || (intent == Intent::Restore && !in_vault) {
        return Err("wrong_state");
    }
    if !in_vault && !original.marker_free(tmp_id) {
        return Err("review_changed");
    }
    let (from, source, to, dest) = if in_vault {
        (&parent, held.as_str(), &original, leaf)
    } else {
        (&original, leaf, &parent, held.as_str())
    };
    let mode = if intent == Intent::Preview {
        Access::Test
    } else {
        Access::Rename
    };
    let target = from.node.named(source, true, mode).map_err(cause)?;
    if target.id != proof.directory
        || seal(
            original.node.id,
            &target,
            &proof.path,
            &proof.kind,
            &mut Budget::new(),
        )? != *proof
    {
        return Err("identity_changed");
    }
    if intent == Intent::Preview {
        return Ok(if in_vault { "isolated" } else { "eligible" });
    }
    target.rename_to(to, dest).map_err(cause)?;
    drop(target);
    if !exists(&to.node, dest)? {
        return Err("verify_destination");
    }
    Ok(if in_vault { "restored" } else { "isolated" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::Finding;

    #[test]
    fn an_exhausted_probe_keeps_every_requested_row_without_claiming_success() {
        let mut scan = ScanResult::empty(Scope::ManualRoot);
        for i in 0..6 {
            scan.findings.push(Finding {
                path: format!("sample-{i}/node_modules"),
                kind: Kind::Dependency,
                bytes: 100 - i,
                modified_at: None,
                reason: "dependency_tree".into(),
            });
        }
        let mut pool = Budget::new();
        pool.remaining = 100;
        let mut first = pool.allot(5);
        assert_eq!(first.remaining, 20);
        first.remaining = 0;
        assert_eq!(first.spend(), Err("probe_limit"));
        assert_eq!(pool.allot(4).remaining, 20);
        pool.deadline = Instant::now();
        let (review, receipts) = inspect_with_budget(Path::new(""), &scan, 5, pool);
        assert!(review.truncated && receipts.is_empty());
        assert_eq!(review.items.len(), 5);
        for (row, expected) in review.items.iter().zip(&scan.findings) {
            assert_eq!(row.path, expected.path);
            assert_eq!(row.bytes, Some(expected.bytes));
            assert_eq!(row.sharing, "probe_limit");
            assert_eq!(row.basis, "hold");
        }
    }
}
