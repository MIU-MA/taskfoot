//! Aggregates only. No paths or object IDs enter a trace. These numbers come
//! from the same deduplicated scan as the total, never a pair of later walks.
use super::{Disk, Point, Trace, analysis::delta};
use crate::disk::SpaceRow;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Directories<T> {
    pub temp: T,
    pub work: T,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Usage<T> {
    pub file_count: T,
    pub logical_bytes: T,
    pub allocated_bytes: Option<T>,
    pub dependency_bytes: T,
    pub archive_bytes: T,
    pub protected_bytes: T,
    pub other_bytes: T,
}

impl From<&SpaceRow> for Usage<u64> {
    fn from(row: &SpaceRow) -> Self {
        Self {
            file_count: row.file_count,
            logical_bytes: row.logical_bytes(),
            allocated_bytes: row.allocated_bytes,
            dependency_bytes: row.dependency_bytes,
            archive_bytes: row.archive_bytes,
            protected_bytes: row.protected_bytes(),
            other_bytes: row.other_bytes(),
        }
    }
}

impl Usage<u64> {
    fn valid(&self, logical: Option<u64>) -> bool {
        let buckets = [
            self.dependency_bytes,
            self.archive_bytes,
            self.protected_bytes,
            self.other_bytes,
        ];
        Some(self.logical_bytes) == logical
            && buckets.iter().filter(|&&v| v > 0).count() as u64 <= self.file_count
            && (self.file_count > 0 || self.allocated_bytes == Some(0))
            && buckets.into_iter().try_fold(0, u64::checked_add) == logical
    }

    fn change(&self, to: &Self) -> Usage<i128> {
        let diff = |a: u64, b: u64| i128::from(b) - i128::from(a);
        Usage {
            file_count: diff(self.file_count, to.file_count),
            logical_bytes: diff(self.logical_bytes, to.logical_bytes),
            allocated_bytes: delta(self.allocated_bytes, to.allocated_bytes),
            dependency_bytes: diff(self.dependency_bytes, to.dependency_bytes),
            archive_bytes: diff(self.archive_bytes, to.archive_bytes),
            protected_bytes: diff(self.protected_bytes, to.protected_bytes),
            other_bytes: diff(self.other_bytes, to.other_bytes),
        }
    }
}

impl Directories<Usage<u64>> {
    pub(super) fn valid(&self, disk: &Disk) -> bool {
        !disk.shared
            && self.temp.valid(disk.temp_bytes)
            && self.work.valid(disk.work_bytes)
            && self
                .temp
                .file_count
                .checked_add(self.work.file_count)
                .is_some()
            && match (self.temp.allocated_bytes, self.work.allocated_bytes) {
                (Some(a), Some(b)) => a
                    .checked_add(b)
                    .is_some_and(|v| Some(v) == disk.allocated_bytes),
                _ => disk.allocated_bytes.is_none(),
            }
    }

    pub(super) fn change(&self, to: &Self) -> Directories<Usage<i128>> {
        Directories {
            temp: self.temp.change(&to.temp),
            work: self.work.change(&to.work),
        }
    }
}

// A missing reading invalidates the first-to-last change for that metric.
// Adjacent growth elsewhere in the same trace can still be reported.
pub(super) fn changes(points: &[Point]) -> Option<Directories<Usage<i128>>> {
    if points.len() < 2 || points.iter().any(|p| p.gap_before) {
        return None;
    }
    let mut result = points
        .first()?
        .disk
        .breakdown?
        .change(&points.last()?.disk.breakdown?);
    for p in points {
        let dirs = p.disk.breakdown?;
        if dirs.temp.allocated_bytes.is_none() {
            result.temp.allocated_bytes = None;
        }
        if dirs.work.allocated_bytes.is_none() {
            result.work.allocated_bytes = None;
        }
    }
    Some(result)
}

#[derive(Debug, Serialize)]
pub struct Interval {
    pub from_ms: u64,
    pub to_ms: u64,
    pub change: Usage<i128>,
}

#[derive(Debug, Serialize)]
pub struct DirectoryTrend {
    pub max_sampled_logical_bytes: u64,
    pub max_sampled_allocated_bytes: Option<u64>,
    pub largest_file_growth: Option<Interval>,
    pub largest_allocation_growth: Option<Interval>,
}

impl Trace {
    /// Compare adjacent observed samples only. Ties retain the first interval.
    /// The two peaks may occur at different times and must never be summed.
    pub(super) fn directory_trends(&self) -> Option<Directories<DirectoryTrend>> {
        let one = |select: fn(&Directories<Usage<u64>>) -> Usage<u64>| {
            let mut max_logical = None;
            let mut max_allocated = None;
            let mut previous: Option<(u64, Usage<u64>)> = None;
            let mut largest_file_growth = None;
            let mut largest_allocation_growth = None;
            let mut file_record = 0;
            let mut allocation_record = 0;
            for p in &self.points {
                let Some(dirs) = &p.disk.breakdown else {
                    previous = None;
                    continue;
                };
                let current = select(dirs);
                let to_ms = self.time(p);
                max_logical = max_logical.max(Some(current.logical_bytes));
                max_allocated = max_allocated.max(current.allocated_bytes);
                if let Some((from_ms, before)) = previous
                    && !p.gap_before
                {
                    let change = before.change(&current);
                    let interval = || Interval {
                        from_ms,
                        to_ms,
                        change,
                    };
                    if change.logical_bytes > file_record {
                        file_record = change.logical_bytes;
                        largest_file_growth = Some(interval());
                    }
                    if let Some(bytes) = change.allocated_bytes
                        && bytes > allocation_record
                    {
                        allocation_record = bytes;
                        largest_allocation_growth = Some(interval());
                    }
                }
                previous = Some((to_ms, current));
            }
            Some(DirectoryTrend {
                max_sampled_logical_bytes: max_logical?,
                max_sampled_allocated_bytes: max_allocated,
                largest_file_growth,
                largest_allocation_growth,
            })
        };
        Some(Directories {
            temp: one(|d| d.temp)?,
            work: one(|d| d.work)?,
        })
    }
}
