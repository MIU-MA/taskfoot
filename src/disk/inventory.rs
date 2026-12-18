//! Manual-scan reporting is deliberately separate from the v1 run report.
//! Aggregate only final, identity-deduplicated findings, before applying Top N.
use super::{Breakdown, OtherFile};
use super::{Budget, Coverage, FILE_ATTRIBUTE_DIRECTORY, Group, Item, Kind, Notes, ScanResult};
use crate::contracts::{DirectoryId, Finding};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    time::Instant,
};

#[derive(Debug, Serialize)]
pub struct Inventory {
    #[serde(skip)]
    pub insights: super::Insights,
    #[serde(skip)]
    pub root_id: DirectoryId,
    pub schema_version: u32,
    pub attribution: &'static str,
    #[serde(flatten)]
    pub scan: ScanResult,
    pub stats: ScanStats,
    pub review_groups: Vec<ReviewGroup>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub space: Vec<SpaceRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_files: Vec<OtherFile>,
}

/// For default data streams only. A missing reading never contributes a
/// fabricated zero. Keep the known subtotal separate when any reading fails.
#[derive(Default, Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct Allocation {
    pub known_bytes: u64,
    pub unknown_files: u64,
    pub sparse_files: u64,
    pub compressed_files: u64,
}
impl Allocation {
    pub fn bytes(&self) -> Option<u64> {
        (self.unknown_files == 0).then_some(self.known_bytes)
    }
    pub(super) fn observe(&mut self, file: &super::File) -> std::io::Result<()> {
        if let Ok(n) = u64::try_from(file.allocation) {
            self.known_bytes = self
                .known_bytes
                .checked_add(n)
                .ok_or(std::io::ErrorKind::InvalidData)?;
        } else {
            self.unknown_files += 1;
        }
        self.sparse_files += u64::from(file.sparse);
        self.compressed_files += u64::from(file.compressed);
        Ok(())
    }
}
#[derive(Default, Clone, Copy, Debug, Serialize)]
pub(super) struct Location {
    pub allocation: Allocation,
    pub logical_bytes: u64,
    pub review_bytes: u64,
    pub protected_bytes: u64,
    pub other_bytes: u64,
}

impl Location {
    pub(super) fn visible(&self, selection: super::Selection<'_>) -> bool {
        self.logical_bytes > 0
            || matches!(
                selection,
                super::Selection::Layout | super::Selection::Run(..)
            )
            || selection.allocated()
                && (self.allocation.known_bytes > 0 || self.allocation.unknown_files > 0)
    }
    pub(super) fn add(&mut self, group: &Group, file: &super::File) -> std::io::Result<()> {
        let bytes = file.bytes;
        self.allocation.observe(file)?;
        self.logical_bytes = self
            .logical_bytes
            .checked_add(bytes)
            .ok_or(std::io::ErrorKind::InvalidData)?;
        match group {
            Group::Dependency(_) | Group::Archive(_) => self.review_bytes += bytes,
            Group::Protected(_, _) => self.protected_bytes += bytes,
            Group::Other => self.other_bytes += bytes,
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct SpaceRow {
    #[serde(skip)]
    pub parts: [u64; 4],
    #[serde(skip)]
    pub ecosystems: BTreeMap<&'static str, u64>,
    #[serde(skip)]
    pub(super) flat_logs: bool,
    #[serde(skip)]
    pub(super) bytecode: bool,
    pub allocated_bytes: Option<u64>,
    pub dependency_bytes: u64,
    pub archive_bytes: u64,
    #[serde(skip)]
    pub(super) stamp: FileSet,
    #[serde(skip)]
    pub identity: DirectoryId,
    pub file_count: u64,
    pub modified_at: Option<String>,
    #[serde(skip)]
    pub(super) latest: Option<i64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub protected_by_reason: BTreeMap<&'static str, u64>,
    #[serde(skip)]
    pub(super) branch: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_types: Vec<Breakdown>,
    pub path: String,
    pub kind: &'static str,
    #[serde(flatten)]
    pub(super) usage: Location,
    pub warnings: Vec<&'static str>,
}

impl SpaceRow {
    pub fn allocation(&self) -> Allocation {
        self.usage.allocation
    }
    /// A change signal over observed file identities, lengths and modification
    /// times. It never certifies equal contents or permits any mutation.
    pub fn metadata_stamp(&self) -> [u8; 32] {
        self.stamp.0
    }
    pub fn logical_bytes(&self) -> u64 {
        self.usage.logical_bytes
    }
    pub fn review_bytes(&self) -> u64 {
        self.usage.review_bytes
    }
    pub fn protected_bytes(&self) -> u64 {
        self.usage.protected_bytes
    }
    pub fn other_bytes(&self) -> u64 {
        self.usage.other_bytes
    }
}

pub(super) fn rank(
    usage: Vec<Location>,
    root: &[Item],
    top: usize,
    notes: &HashMap<String, Notes>,
    volume: u64,
    selection: super::Selection<'_>,
) -> Vec<SpaceRow> {
    let mut keys: Vec<_> = (0..usage.len())
        .filter(|&i| usage[i].visible(selection))
        .collect();
    let logical = |&a: &usize, &b: &usize| {
        usage[b]
            .logical_bytes
            .cmp(&usage[a].logical_bytes)
            .then_with(|| root[a].name.cmp(&root[b].name))
    };
    let order = |&a: &usize, &b: &usize| {
        if selection.allocated() {
            let allocated = usage[b]
                .allocation
                .bytes()
                .cmp(&usage[a].allocation.bytes());
            if !allocated.is_eq() {
                return allocated;
            }
        }
        logical(&a, &b)
    };
    if keys.len() > top {
        keys.select_nth_unstable_by(top, order);
        if matches!(selection, super::Selection::Interactive) {
            // Reuse the partition buffer, keeping just a small copy of the
            // selected keys. Some compressed files rank in only one view.
            let physical = keys[..top].to_vec();
            keys.select_nth_unstable_by(top, logical);
            keys.truncate(top);
            keys.extend(physical);
            keys.sort_unstable();
            keys.dedup();
        } else {
            keys.truncate(top);
        }
    }
    if let super::Selection::Track(prior, _) = selection
        && !prior.is_empty()
    {
        use std::collections::HashSet;
        let mut ids: HashSet<_> = prior
            .iter()
            .filter(|(id, _)| id.volume == volume)
            .map(|(id, _)| id.file_id)
            .collect();
        let mut names: HashSet<_> = prior.iter().map(|(_, name)| name.to_lowercase()).collect();
        // At most one new index per name or identity. A large hard-link set
        // must not expand the small, user-selected result limit.
        for (i, entry) in root.iter().enumerate() {
            let matched_id = ids.remove(&entry.file_id);
            let matched_path = names.remove(&entry.name.to_lowercase());
            if matched_id || matched_path {
                keys.push(i);
            }
            if ids.is_empty() && names.is_empty() {
                break;
            }
        }
        keys.sort_unstable();
        keys.dedup();
    }
    keys.sort_unstable_by(order);
    keys.into_iter()
        .map(|i| {
            let e = &root[i];
            let mut warnings = Vec::new();
            if let Some(n) = notes.get(&e.name) {
                warnings.extend(n.warnings.iter().copied());
                if n.shared {
                    warnings.push("shared_file");
                }
            }
            SpaceRow {
                parts: [0; 4],
                ecosystems: BTreeMap::new(),
                flat_logs: true,
                bytecode: true,
                allocated_bytes: usage[i].allocation.bytes(),
                dependency_bytes: 0,
                archive_bytes: 0,
                stamp: FileSet::default(),
                identity: DirectoryId {
                    volume,
                    file_id: e.file_id,
                },
                file_count: 0,
                latest: None,
                modified_at: None,
                protected_by_reason: BTreeMap::new(),
                branch: i as u32,
                other_types: Vec::new(),
                path: e.name.clone(),
                kind: if e.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                    "directory"
                } else {
                    "file"
                },
                usage: usage[i],
                warnings,
            }
        })
        .collect()
}

/// Unordered set comparison across enumeration orders. This value is local
/// to an explicit comparison and is not part of normal JSON exports.
#[derive(Default, Debug)]
pub(super) struct FileSet([u8; 32]);
impl FileSet {
    pub fn observe(&mut self, id: [u8; 16], size: u64, modified: i64) {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(id);
        digest.update(size.to_le_bytes());
        digest.update(modified.to_le_bytes());
        for (sum, b) in self.0.iter_mut().zip(digest.finalize()) {
            *sum ^= b;
        }
    }
    pub fn matches(&self, row: &SpaceRow) -> bool {
        self.0 == row.stamp.0
    }
}

#[derive(Debug, Default, Serialize)]
pub struct ScanStats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocated_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocation: Option<Allocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_order: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_hint_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_types: Vec<Breakdown>,
    pub tool_memory: Option<crate::memory::ToolMemory>,
    pub elapsed_ms: u64,
    pub entries_seen: usize,
    pub max_entries: usize,
    pub max_seconds: u64,
    pub workers: usize,
    pub skipped_by_reason: BTreeMap<&'static str, u64>,
    pub protected_by_reason: BTreeMap<String, u64>,
    pub finding_count: usize,
    pub review_group_count: usize,
    pub dependency_count: usize,
    pub dependency_bytes: u64,
    pub archive_count: usize,
    pub archive_bytes: u64,
}

#[derive(Default, Debug, Serialize)]
pub struct ReviewGroup {
    pub path: String,
    pub kind: &'static str,
    pub review_bytes: u64,
    pub dependency_bytes: u64,
    pub archive_bytes: u64,
    pub finding_count: usize,
    pub modified_at: Option<String>,
    // Needed when the highest ranked directory has many small items,
    // none of which make it into the global Top N individual findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub largest_finding: Option<Finding>,
    pub protected_bytes: u64,
    pub protected_by_reason: BTreeMap<String, u64>,
    pub warnings: Vec<&'static str>,
    pub skipped_entries: u64,
}

fn first(path: &str) -> &str {
    path.split_once('/').map_or(path, |(name, _)| name)
}

impl Inventory {
    pub(super) fn new(
        scan: ScanResult,
        coverage: Coverage,
        budget: Budget,
        started: Instant,
    ) -> Self {
        let mut rows = HashMap::new();
        let mut stats = ScanStats {
            allocated_bytes: coverage.allocation.and_then(|a| a.bytes()),
            allocation: coverage.allocation,
            space_order: coverage.space_order,
            location_count: (!coverage.space.is_empty()).then_some(coverage.location_count),
            other_hint_bytes: (!coverage.other_types.is_empty()).then(|| {
                coverage
                    .other_types
                    .iter()
                    .filter(|t| !t.kind.ambiguous())
                    .map(|t| t.bytes)
                    .sum()
            }),
            other_types: coverage.other_types,
            entries_seen: coverage.entries,
            max_entries: budget.max_entries,
            max_seconds: budget.max_duration.as_secs(),
            workers: coverage.workers,
            finding_count: scan.findings.len(),
            ..Default::default()
        };
        for f in &scan.findings {
            let path = first(&f.path);
            let row = rows.entry(path).or_insert_with(|| {
                let archive = f.kind == Kind::Archive && path == f.path;
                let mut group = ReviewGroup {
                    path: path.into(),
                    kind: if archive { "archive" } else { "directory" },
                    largest_finding: (path != f.path).then(|| f.clone()),
                    ..Default::default()
                };
                // A selection inside node_modules is one group named ".".
                let alerts = if coverage.root_dependency {
                    Some(&coverage.totals)
                } else {
                    coverage.branches.get(path)
                };
                if let Some(notes) = alerts {
                    group.skipped_entries = notes.skips.values().sum();
                    group.warnings.extend(notes.warnings.iter().copied());
                    if notes.shared {
                        group.warnings.push("shared_file");
                    }
                }
                group
            });
            row.review_bytes += f.bytes;
            row.finding_count += 1;
            // UTC RFC3339 timestamps from the same formatter. Drop the Z so a
            // whole second sorts before a later fraction of that second.
            if let Some(t) = &f.modified_at
                && row
                    .modified_at
                    .as_ref()
                    .is_none_or(|old| t.trim_end_matches('Z') > old.trim_end_matches('Z'))
            {
                row.modified_at = Some(t.clone());
            }
            match f.kind {
                Kind::Dependency => {
                    stats.dependency_count += 1;
                    stats.dependency_bytes += f.bytes;
                    row.dependency_bytes += f.bytes;
                }
                Kind::Archive => {
                    stats.archive_count += 1;
                    stats.archive_bytes += f.bytes;
                    row.archive_bytes += f.bytes;
                }
            }
        }
        // Root archives are individual files. Never attach unrelated
        // protected files at the root to those rows.
        for p in &scan.protections {
            *stats
                .protected_by_reason
                .entry(p.reason.clone())
                .or_default() += p.bytes;
            let key = if coverage.root_dependency {
                "."
            } else {
                first(&p.path)
            };
            if let Some(row) = rows.get_mut(key) {
                row.protected_bytes += p.bytes;
                *row.protected_by_reason.entry(p.reason.clone()).or_default() += p.bytes;
            }
        }
        let mut review_groups: Vec<_> = rows.into_values().collect();
        review_groups.sort_unstable_by(|a, b| {
            b.review_bytes
                .cmp(&a.review_bytes)
                .then(a.path.cmp(&b.path))
        });
        stats.review_group_count = review_groups.len();
        stats.skipped_by_reason = coverage.totals.skips;
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        stats.tool_memory = crate::memory::ToolMemory::current();
        Self {
            insights: coverage.insights,
            root_id: coverage.root,
            schema_version: 1,
            space: coverage.space,
            other_files: coverage.other_files,
            attribution: "unknown",
            scan,
            stats,
            review_groups,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interactive_union_keeps_sparse_and_large_allocations_without_duplicates() {
        let mut locations = Vec::new();
        let mut roots = Vec::new();
        for (i, (logical, allocated)) in [(300, 0), (200, 210), (90, 240), (80, 80)]
            .into_iter()
            .enumerate()
        {
            let mut usage = Location {
                logical_bytes: logical,
                ..Location::default()
            };
            usage.allocation.known_bytes = allocated;
            locations.push(usage);
            roots.push(Item {
                name: i.to_string(),
                attrs: 0,
                file_id: [i as u8; 16],
            });
        }
        let rows = rank(
            locations,
            &roots,
            2,
            &HashMap::new(),
            1,
            super::super::Selection::Interactive,
        );
        assert_eq!(
            rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
            ["2", "1", "0"]
        );
    }
    #[test]
    fn unknown_allocation_is_neither_zero_nor_a_ranked_known_total() {
        let mut unknown = Location {
            logical_bytes: 1024,
            ..Location::default()
        };
        unknown.allocation.known_bytes = 64;
        unknown.allocation.unknown_files = 1;
        let zero = Location {
            logical_bytes: 512,
            ..Location::default()
        };
        let root = vec![
            Item {
                name: "unknown".into(),
                attrs: 0,
                file_id: [1; 16],
            },
            Item {
                name: "known".into(),
                attrs: 0,
                file_id: [2; 16],
            },
        ];
        let rows = rank(
            vec![unknown, zero],
            &root,
            2,
            &HashMap::new(),
            7,
            super::super::Selection::Allocated,
        );
        assert_eq!(rows[0].allocated_bytes, Some(0));
        assert_eq!(rows[1].allocated_bytes, None);
        assert_eq!(rows[1].allocation().known_bytes, 64);
        assert_eq!(rows[1].allocation().unknown_files, 1);
    }
}
