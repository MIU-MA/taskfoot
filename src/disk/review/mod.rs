//! Development folders retained by the interactive scan. This is separate
//! from top-level rankings, exports and task billing. A folder name alone
//! never authorizes a move. A fresh, exact, bounded probe is always required.
mod recovery;
use super::{
    Frame, Group, Progress, lockers,
    ntfs::{self, Access, Node, Root},
    safety, selection,
};
use crate::{contracts::DirectoryId, git_check};
pub use recovery::{HeldReview, held_items, manage_held};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

type Check<T> = Result<T, &'static str>;
const CHANGED: &str = "目录或重装依据已变化，请重新扫描";
const SNAPSHOT: &str = "文件清单与扫描时不一致，或检查未完成。请重新扫描";
const SHARED: &str = "含共享文件或硬链接，保留整份依赖";
const VOLUME: &str = "和本机隔离区不在同一卷，不能原地隔离";
const MANAGED: &str = "属于应用、系统、任务或上层项目，保留原件";
const MAX_FOLDERS: usize = 2048;
const MAX_RESULTS: usize = 64;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProductKind {
    Node,
    Rust,
    Python,
}
impl ProductKind {
    pub(super) fn detect(name: &str) -> Option<Self> {
        match name {
            "node_modules" => Some(Self::Node),
            "target" => Some(Self::Rust),
            ".venv" | "venv" => Some(Self::Python),
            _ => None,
        }
    }
    fn markers(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Node => (
                "package.json",
                &[
                    "package-lock.json",
                    "npm-shrinkwrap.json",
                    "pnpm-lock.yaml",
                    "yarn.lock",
                    "bun.lock",
                    "bun.lockb",
                ],
            ),
            Self::Rust => ("Cargo.toml", &["Cargo.lock"]),
            Self::Python => ("pyproject.toml", &["uv.lock", "poetry.lock", "pdm.lock"]),
        }
    }
}

// One small, order-independent signature per tree. Bind names and parent
// IDs as well as file IDs: a rename inside the same tree must be noticed.
// It describes metadata only. Never read files or claim equal contents.
#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Fingerprint {
    entries: u64,
    files: u64,
    bytes: u64,
    digest: [u8; 32],
}
pub(super) struct Entry {
    digest: [u8; 32],
    bytes: Option<u64>,
    shared: bool,
    modified: i64,
}
impl Fingerprint {
    pub(super) fn entry(node: &Node, parent: DirectoryId, name: &str) -> Entry {
        let mut hash = Sha256::new();
        hash.update(parent.file_id);
        hash.update(node.id.file_id);
        hash.update(node.basic.FileAttributes.to_le_bytes());
        hash.update(node.basic.CreationTime.to_le_bytes());
        hash.update(node.basic.LastWriteTime.to_le_bytes());
        hash.update(node.basic.ChangeTime.to_le_bytes());
        hash.update(node.standard.EndOfFile.to_le_bytes());
        hash.update(node.standard.NumberOfLinks.to_le_bytes());
        hash.update(name.as_bytes());
        Entry {
            digest: hash.finalize().into(),
            bytes: (!node.standard.Directory).then_some(node.standard.EndOfFile as u64),
            shared: !node.standard.Directory && node.standard.NumberOfLinks != 1,
            modified: node.basic.LastWriteTime,
        }
    }
    pub(super) fn add(&mut self, entry: Entry) {
        self.entries += 1;
        if let Some(bytes) = entry.bytes {
            self.files += 1;
            self.bytes = self.bytes.saturating_add(bytes);
        }
        for (byte, v) in self.digest.iter_mut().zip(entry.digest) {
            *byte ^= v;
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Catalog {
    pub items: Vec<Product>,
    pub truncated: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Product {
    path: String,
    kind: ProductKind,
    #[serde(skip)]
    parent: DirectoryId,
    #[serde(skip)]
    directory: DirectoryId,
    #[serde(skip)]
    snapshot: Fingerprint,
    #[serde(skip)]
    newest: i64,
    modified: Option<String>,
    bytes: u64,
    files: u64,
    block: Option<&'static str>,
    #[serde(flatten)]
    evidence: Evidence,
}

impl Catalog {
    pub(super) fn begin(
        &mut self,
        kind: ProductKind,
        parent: DirectoryId,
        frame: &Frame,
    ) -> Option<usize> {
        if self.items.len() >= MAX_FOLDERS || frame.path.len() > 2048 {
            self.truncated = true;
            return None;
        }
        let index = self.items.len();
        self.items.push(Product {
            path: frame.path.clone(),
            kind,
            parent,
            directory: frame.dir.id,
            newest: 0,
            modified: None,
            bytes: 0,
            files: 0,
            block: matches!(frame.group, Group::Protected(..))
                .then_some("数据目录或扫描范围不完整，请保留"),
            snapshot: Fingerprint::default(),
            evidence: Evidence::default(),
        });
        Some(index)
    }
    pub(super) fn child(&mut self, index: usize, entry: Entry, group: &Group) {
        let item = &mut self.items[index];
        if entry.shared {
            item.block.get_or_insert(SHARED);
        } else if let Some(bytes) = entry.bytes {
            item.bytes = item.bytes.saturating_add(bytes);
            item.newest = item.newest.max(entry.modified);
            item.files += 1;
        }
        if item.kind == ProductKind::Node
            && let Group::Protected(_, reason) = group
        {
            item.block.get_or_insert(match *reason {
                "credentials" | "environment" => "含凭据或环境配置，保留整份依赖",
                "database" | "postgres_data" => "含数据库或数据目录，保留整份依赖",
                "outputs" | "backup" => "含交付成果或备份，保留整份依赖",
                "git" => "含独立 Git 仓库，保留整份依赖",
                _ => "含受保护内容或未能完整读取，保留整份依赖",
            });
        }
        item.snapshot.add(entry);
    }
    pub(super) fn finish(mut self) -> Self {
        self.items.retain(|i| i.snapshot.files > 0);
        self.items
            .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
        self.truncated |= self.items.len() > MAX_RESULTS;
        self.items.truncate(MAX_RESULTS);
        self
    }
    /// Inspect only adjacent marker metadata within the explicitly selected
    /// root. No package manager, repository command or process probe on scan.
    pub fn describe(&mut self, root: &Path, id: DirectoryId, progress: &Progress) {
        let start = std::time::Instant::now();
        for item in &mut self.items {
            item.modified = super::timestamp(item.newest);
            if progress.cancelled() || start.elapsed().as_secs() >= 2 {
                item.block
                    .get_or_insert("重装线索检查超时，请单独扫描所在项目");
                continue;
            }
            match item.open(root, id) {
                Ok((parent, _)) => {
                    item.evidence = Evidence::read(&parent.node, item.kind);
                    if let Some(reason) = item.evidence.hold(item.kind) {
                        item.block.get_or_insert(reason);
                    }
                }
                Err(why) => {
                    item.block.get_or_insert(why);
                }
            }
        }
        self.items.sort_by_key(|i| i.block.is_some());
    }
}

#[derive(Default, Debug, PartialEq, Eq, Serialize)]
struct Evidence {
    manifest: Option<&'static str>,
    locks: Vec<&'static str>,
    #[serde(skip)]
    fingerprint: Fingerprint,
    #[serde(skip)]
    git: Option<DirectoryId>,
    #[serde(skip)]
    uncertain: Option<&'static str>,
}
impl Evidence {
    fn read(dir: &Node, kind: ProductKind) -> Self {
        let mut fingerprint = Fingerprint::default();
        // A missing marker and a marker we cannot verify are different.
        // In particular, a second, inaccessible lock must never be ignored.
        let mut uncertain = None;
        let git = match dir.named(".git", true, Access::Metadata) {
            Ok(repo) => Some(repo.id),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            _ => {
                uncertain = Some("Git 工作树链接或状态无法核对，请从工作树体检查看");
                None
            }
        };
        let mut present = |name: &str| {
            let file = match dir.named(name, false, Access::Metadata) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
                _ => {
                    uncertain.get_or_insert("无法读取同级清单或锁文件的属性，请先核对");
                    return false;
                }
            };
            if file.standard.EndOfFile == 0
                || file.standard.NumberOfLinks != 1
                || !matches!(file.extra_stream(), Ok(false))
                || !matches!(file.changed(), Ok(false))
            {
                uncertain.get_or_insert("同级清单或锁文件为空、共享或含特殊数据，请先核对");
                return false;
            }
            fingerprint.add(Fingerprint::entry(&file, dir.id, name));
            true
        };
        let (name, locks) = kind.markers();
        let manifest = present(name).then_some(name);
        let locks = locks.iter().copied().filter(|s| present(s)).collect();
        Self {
            manifest,
            locks,
            fingerprint,
            git,
            uncertain,
        }
    }
    fn hold(&self, kind: ProductKind) -> Option<&'static str> {
        match kind {
            ProductKind::Rust => Some("构建目录可能有唯一的程序或交付物，仅检查占用"),
            ProductKind::Python => Some("虚拟环境可能有本地安装包和脚本，仅检查占用"),
            _ if self.uncertain.is_some() => self.uncertain,
            _ if self.manifest.is_none() => Some("没有可核对的同级 package.json，无法判断能否重装"),
            _ if self.locks.is_empty() => Some("没有可核对的同级依赖锁文件，无法确认版本"),
            _ if self.locks.len() > 1 => Some("有多份依赖锁文件，请先核对实际使用的包管理器"),
            _ => None,
        }
    }
}

impl Product {
    fn open(&self, root: &Path, id: DirectoryId) -> Check<(Root, Node)> {
        let anchor = ntfs::root(root).map_err(|_| CHANGED)?;
        if anchor.node.id != id {
            return Err(CHANGED);
        }
        let path = anchor.path.join(&self.path);
        let name = self.path.rsplit('/').next().ok_or(CHANGED)?;
        let parent = ntfs::root(path.parent().ok_or(CHANGED)?).map_err(|_| CHANGED)?;
        if parent.node.id != self.parent || !parent.contains_id(id) {
            return Err(CHANGED);
        }
        let dir = parent
            .node
            .named(name, true, Access::Metadata)
            .map_err(|_| CHANGED)?;
        if dir.id != self.directory {
            return Err(CHANGED);
        }
        Ok((parent, dir))
    }
    pub fn locate(&self, root: &Path, id: DirectoryId) -> Check<selection::Pinned> {
        let (parent, _) = self.open(root, id)?;
        selection::pin(
            &parent.path,
            self.parent,
            self.path.rsplit('/').next().ok_or(CHANGED)?,
            self.directory,
            true,
        )
    }
}

#[derive(Debug, Serialize)]
pub struct Assessment {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub count: u64,
    pub git: Option<&'static str>,
    pub block: Option<&'static str>,
    pub holders: lockers::Holders,
    pub isolated: bool,
}

fn allowed_location(parent: &Root) -> Check<()> {
    if !matches!(Group::root(&parent.path), Group::Other)
        || !parent.separate_package()
        || selection::restricted(parent)
        || parent
            .path
            .iter()
            .any(|s| s.to_string_lossy().contains('~'))
    {
        return Err(MANAGED);
    }
    Ok(())
}
fn check_git(parent: &Root, expected: Option<DirectoryId>) -> Check<&'static str> {
    if expected.is_none() {
        return Ok("未发现 Git 仓库，无法核对手工改动");
    }
    let repo = parent
        .node
        .named(".git", true, Access::Metadata)
        .map_err(|_| CHANGED)?;
    if Some(repo.id) != expected {
        return Err(CHANGED);
    }
    if !git_check::valid_git_root(&parent.path) {
        return Err("Git 仓库无法核验，请保留");
    }
    git_check::check_modules(&parent.path)
}

fn conflict(holders: &lockers::Holders) -> Option<&'static str> {
    if holders.busy > 0 {
        return Some("文件正在使用，请先正常退出有关程序再检查");
    }
    if holders.exact && holders.checked > 0 {
        return None;
    }
    let reasons = &holders.warnings;
    Some(if reasons.contains(&"shared_file") {
        SHARED
    } else if reasons.contains(&"reparse_skipped") {
        "包含链接或目录联接，不能整包处理"
    } else if reasons.contains(&"named_stream") || reasons.contains(&"special_attributes") {
        "含特殊属性或额外数据流，请保留"
    } else if reasons.contains(&"probe_limit") {
        "检查达到时间或数量上限，未能完整核对"
    } else if reasons.contains(&"unexpected_entry") {
        "目录中有无法辨认的内容，不能确认都是第三方包"
    } else {
        SNAPSHOT
    })
}

impl Product {
    /// Same checks for preview and commit. Commit opens the source by
    /// handle with rename rights before the probe and never reopens by name.
    pub fn assess(
        &self,
        root: &Path,
        id: DirectoryId,
        p: &Progress,
        commit: bool,
    ) -> Check<Assessment> {
        if p.cancelled() {
            return Err("已取消检查");
        }
        let (parent, current) = self.open(root, id)?;
        let name = self.path.rsplit('/').next().ok_or(CHANGED)?;
        let mut block = self.block.or_else(|| self.evidence.hold(self.kind));
        if Evidence::read(&parent.node, self.kind) != self.evidence {
            return Err(CHANGED);
        }
        let mut git = None;
        if block.is_none() {
            if self.kind != ProductKind::Node || name != "node_modules" {
                block = Some("只支持标准 node_modules 依赖目录");
            } else if let Err(reason) = allowed_location(&parent) {
                block = Some(reason);
            } else if !commit {
                match check_git(&parent, self.evidence.git) {
                    Ok(summary) => git = Some(summary),
                    Err(reason) => block = Some(reason),
                }
            }
        }
        if block.is_none()
            && let Err(reason) = recovery::can_restore(&parent)
        {
            block = Some(reason);
        }
        if commit && let Some(why) = block {
            return Err(why);
        }
        drop(current);
        let mode = if commit {
            Access::Rename
        } else {
            Access::Metadata
        };
        let dir = parent
            .node
            .named(name, true, mode)
            .map_err(|_| "依赖目录正在使用或已变化，请重新扫描")?;
        if dir.id != self.directory {
            return Err(CHANGED);
        }
        let probe = safety::probe_product(
            &dir,
            name,
            &self.snapshot,
            self.kind == ProductKind::Node,
            p,
        );
        let holders = lockers::describe(&parent.path, self.parent, &probe, p)?;
        block = block.or_else(|| conflict(&holders));
        if commit {
            if let Some(why) = block {
                return Err(why);
            }
            // Scanning thousands of files can take seconds. Check the
            // working tree again close to the move, on the same package.
            allowed_location(&parent)?;
            git = Some(check_git(&parent, self.evidence.git)?);
            if p.cancelled()
                || !matches!(dir.changed(), Ok(false))
                || Evidence::read(&parent.node, self.kind) != self.evidence
            {
                return Err(CHANGED);
            }
            recovery::hold(&parent, &dir, &self.snapshot, p)?;
        }
        Ok(Assessment {
            path: parent.path.join(name),
            name: self.path.clone(),
            bytes: self.bytes,
            count: self.files,
            git,
            block,
            holders,
            isolated: commit,
        })
    }
}
