//! Name-based location hints. Never authorize a change from a folder name.
use super::{Allocation, File, Group, RankedFile, SpaceRow, timestamp};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Other,
    Node,
    Target,
    Env,
    Bytecode,
    Tree,
}
impl Kind {
    pub fn inside(self, leaf: &str) -> Self {
        match (self, leaf) {
            (Self::Other, "node_modules") => Self::Node,
            (Self::Other, "target") => Self::Target,
            (Self::Other, ".venv" | "venv") => Self::Env,
            (Self::Other, "__pycache__") => Self::Bytecode,
            (Self::Other, "worktrees" | ".worktrees") => Self::Tree,
            _ => self,
        }
    }
    pub fn linked(self) -> Self {
        if self == Self::Other {
            Self::Tree
        } else {
            self
        }
    }
    fn key(self) -> Option<&'static str> {
        match self {
            Self::Other => None,
            Self::Node => Some("node"),
            Self::Target => Some("rust"),
            Self::Env => Some("venv"),
            Self::Bytecode => Some("pycache"),
            Self::Tree => Some("worktrees"),
        }
    }
}
#[derive(Default, Debug, Serialize, PartialEq, Eq)]
pub struct Amount {
    pub logical: u64,
    pub allocated: Option<u64>,
    pub files: u64,
    pub protected: u64,
    pub modified: Option<String>,
    #[serde(skip)]
    allocation: Allocation,
    #[serde(skip)]
    stamp: Option<i64>,
}
#[derive(Default, Debug)]
pub struct Insights {
    pub products: super::review::Catalog,
    pub by_size: Vec<RankedFile>,
    pub by_allocation: Vec<RankedFile>,
    pub ecosystems: BTreeMap<&'static str, Amount>,
}
impl Insights {
    pub(super) fn observe(&mut self, file: &File, group: &Group) -> std::io::Result<()> {
        let Some(key) = file.ecology.key() else {
            return Ok(());
        };
        let entry = self.ecosystems.entry(key).or_default();
        entry.logical += file.bytes;
        entry.allocation.observe(file)?;
        entry.allocated = entry.allocation.bytes();
        entry.files += 1;
        if matches!(group, Group::Protected(..)) {
            entry.protected += file.bytes
        }
        if entry.stamp.is_none_or(|s| s < file.modified) {
            entry.stamp = Some(file.modified);
            entry.modified = timestamp(file.modified);
        }
        Ok(())
    }
}
impl SpaceRow {
    pub(super) fn slice(&mut self, file: &File, group: &Group) {
        let index = match group {
            Group::Dependency(_) => 0,
            Group::Archive(_) => 1,
            Group::Protected(..) => 2,
            Group::Other => 3,
        };
        if let Ok(alloc) = u64::try_from(file.allocation) {
            self.parts[index] += alloc
        }
        self.flat_logs &= file.flat_log;
        self.bytecode &= file.pyc;
        if let Some(key) = file.ecology.key() {
            *self.ecosystems.entry(key).or_default() += file.bytes
        }
    }
}
