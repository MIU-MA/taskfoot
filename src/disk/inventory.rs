//! Manual-scan reporting is deliberately separate from the v1 run report.
//! Aggregate only final, identity-deduplicated findings, before applying Top N.
use super::{Budget, Coverage, FILE_ATTRIBUTE_DIRECTORY, Group, Item, Kind, Notes, ScanResult};
use crate::contracts::Finding;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    time::Instant,
};

#[derive(Debug, Serialize)]
pub struct Inventory {
    pub schema_version: u32,
    pub attribution: &'static str,
    #[serde(flatten)]
    pub scan: ScanResult,
    pub stats: ScanStats,
    pub review_groups: Vec<ReviewGroup>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub space: Vec<SpaceRow>,
}

#[derive(Default, Clone, Copy, Debug, Serialize)]
pub(super) struct Location {
    pub logical_bytes: u64,
    pub review_bytes: u64,
    pub protected_bytes: u64,
    pub other_bytes: u64,
}

impl Location {
    pub(super) fn add(&mut self, group: &Group, bytes: u64) {
        self.logical_bytes += bytes;
        match group {
            Group::Dependency(_) | Group::Archive(_) => self.review_bytes += bytes,
            Group::Protected(_, _) => self.protected_bytes += bytes,
            Group::Other => self.other_bytes += bytes,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SpaceRow {
    pub path: String,
    pub kind: &'static str,
    #[serde(flatten)]
    pub(super) usage: Location,
    pub warnings: Vec<&'static str>,
}

impl SpaceRow {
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
) -> Vec<SpaceRow> {
    let mut keys: Vec<_> = (0..usage.len())
        .filter(|&i| usage[i].logical_bytes > 0)
        .collect();
    let order = |&a: &usize, &b: &usize| {
        usage[b]
            .logical_bytes
            .cmp(&usage[a].logical_bytes)
            .then_with(|| root[a].name.cmp(&root[b].name))
    };
    if keys.len() > top {
        keys.select_nth_unstable_by(top, order);
        keys.truncate(top);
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

#[derive(Debug, Default, Serialize)]
pub struct ScanStats {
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
            schema_version: 1,
            space: coverage.space,
            attribution: "unknown",
            scan,
            stats,
            review_groups,
        }
    }
}
