//! Shallow discovery uses the same pinned NTFS directory and name checks
//! as the full scanner. Timestamps only affect which children to inspect.
use super::{DirectoryOverview, Progress, ntfs, overview};
use crate::contracts::{Budget, DirectoryId};
use std::{
    collections::HashSet,
    io,
    path::Path,
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

pub(crate) fn volume(letter: u8) -> io::Result<u64> {
    Ok(ntfs::Node::volume(letter)?.id.volume)
}

pub(crate) struct Child {
    pub name: String,
    pub id: DirectoryId,
    pub created: i64,
    pub modified: i64,
}
pub(crate) struct Listing {
    pub parent: DirectoryId,
    pub children: Vec<Child>,
    pub unseen: HashSet<String>,
    pub skipped: usize,
    pub truncated: bool,
}
/// Check names against the pinned listing itself. A top-N view can omit
/// empty folders, smaller files, shared objects and ineligible entries.
pub(crate) fn list(
    path: &Path,
    progress: &Progress,
    watch: HashSet<String>,
    directories: bool,
) -> io::Result<Listing> {
    list_bounded(path, progress, watch, directories, Duration::from_secs(2))
}

pub(crate) fn list_bounded(
    path: &Path,
    progress: &Progress,
    watch: HashSet<String>,
    directories: bool,
    limit: Duration,
) -> io::Result<Listing> {
    let root = ntfs::root(path)?;
    let parent = root.node.id;
    let mut listing = Listing {
        parent,
        children: Vec::new(),
        unseen: watch,
        skipped: 0,
        truncated: false,
    };
    let start = Instant::now();
    let mut seen = 0;
    // A case-only rename is insufficient evidence of absence on Windows.
    // Keep original spelling for the comparison keys used by callers.
    let mut watched = std::collections::HashMap::<String, Vec<String>>::new();
    for name in &listing.unseen {
        watched
            .entry(name.to_lowercase())
            .or_default()
            .push(name.clone());
    }
    root.node.entries_timed(|entry, created, modified| {
        seen += 1;
        if seen > 32_768 || start.elapsed() >= limit || progress.cancelled() {
            listing.truncated = true;
            return false;
        }
        let Ok(e) = entry else {
            listing.skipped += 1;
            listing.unseen.clear();
            return true;
        };
        if !watched.is_empty()
            && let Some(names) = watched.remove(&e.name.to_lowercase())
        {
            for name in names {
                listing.unseen.remove(&name);
            }
        }
        if !directories {
            return !listing.unseen.is_empty();
        }
        if e.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
            if ntfs::skip_reason(e.attrs).is_some() || e.file_id == [0; 16] {
                listing.skipped += 1;
            } else {
                listing.children.push(Child {
                    name: e.name,
                    id: DirectoryId {
                        volume: parent.volume,
                        file_id: e.file_id,
                    },
                    created,
                    modified,
                });
            }
        }
        true
    })?;
    if listing.truncated {
        listing.unseen.clear();
    }
    Ok(listing)
}

pub(crate) fn measure(
    path: &Path,
    budget: Budget,
    progress: &Progress,
) -> io::Result<DirectoryOverview> {
    overview::bounded(path, budget, progress, true)
}
