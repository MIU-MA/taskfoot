//! Last verified cache measurements per sampled root. The journal contains
//! path digests, never a nested path that could be reused for navigation.
use super::*;
use crate::disk::cache::{Catalog, Sample};
use sha2::{Digest, Sha256};
use std::{cmp::Reverse, collections::HashMap};

const PER_ROOT: usize = 64;
const SHOW: usize = 12;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    key: String,
    id: DirectoryId,
    parent: Option<DirectoryId>,
    bytes: Option<u64>,
}

impl Memo {
    pub(super) fn largest_cache(&self) -> Option<u64> {
        self.caches.iter().filter_map(|c| c.bytes).max()
    }
}

pub(super) fn valid(memo: &Memo) -> bool {
    if memo.caches.is_empty() {
        return true;
    }
    let mut keys = HashSet::new();
    let valid_id = |id: DirectoryId| id.volume == memo.id.volume && id.file_id != [0; 16];
    memo.exact
        && !memo.gone
        && memo.kind != Kind::Child
        && memo.caches.len() <= PER_ROOT
        && memo.caches.iter().all(|b| {
            b.key.len() == 64
                && b.key.bytes().all(|v| v.is_ascii_hexdigit())
                && keys.insert(&b.key)
                && valid_id(b.id)
                && b.parent.map_or(b.id == memo.id, valid_id)
                && b.bytes.is_none_or(|n| n <= memo.bytes)
        })
}

#[derive(Serialize)]
pub(super) struct Reading {
    pub location: String,
    pub kind: Kind,
    pub drive: Option<char>,
    pub path: String,
    pub tool: &'static str,
    pub state: &'static str,
    pub previous_allocated_bytes: Option<u64>,
    pub allocated_bytes: Option<u64>,
    pub change_bytes: Option<i128>,
    pub root_change_bytes: Option<i128>,
    pub advice: &'static str,
    #[serde(skip)]
    pub target: Target,
}

/// Issued only from the current live scan. Recheck both folder IDs and
/// keep both paths pinned through the user's Explorer request.
pub struct Target {
    root: PathBuf,
    root_id: DirectoryId,
    relative: String,
    id: DirectoryId,
}
impl Target {
    pub(super) fn fixed(root: PathBuf, root_id: DirectoryId) -> Self {
        Self {
            root,
            root_id,
            relative: ".".into(),
            id: root_id,
        }
    }
    pub fn locate<T>(&self, show: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let base = disk::selection::directory(&self.root, self.root_id)?;
        let path = if self.relative == "." {
            self.root.clone()
        } else {
            base.path().join(&self.relative)
        };
        let folder = disk::selection::directory(&path, self.id)?;
        show(folder.path())
    }
}

fn state(
    root_state: &'static str,
    old: Option<&Saved>,
    now: &Sample,
) -> (&'static str, Option<i128>) {
    if matches!(root_state, "partial" | "replaced" | "reappeared") {
        return (root_state, None);
    }
    if now.shared {
        return ("shared", None);
    }
    if now.protected {
        return ("protected", None);
    }
    let Some(bytes) = now.allocated else {
        return ("partial", None);
    };
    let Some(old) = old else {
        return (
            if root_state == "no_baseline" {
                root_state
            } else {
                "first_seen"
            },
            None,
        );
    };
    if old.id != now.id || old.parent != now.parent {
        return ("replaced", None);
    }
    let Some(before) = old.bytes else {
        return ("no_baseline", None);
    };
    let change = diff(bytes, before);
    (
        match change.cmp(&0) {
            std::cmp::Ordering::Greater => "grown",
            std::cmp::Ordering::Less => "smaller",
            std::cmp::Ordering::Equal => "unchanged",
        },
        Some(change),
    )
}

fn advice(state: &str, tool: &str) -> &'static str {
    match state {
        "shared" => "包含共享文件，无法单独计算变化，请保留。",
        "protected" => "包含受保护内容，请保留并在原应用中核对。",
        "replaced" | "reappeared" => "同名位置发生变化，请重新核对来源。",
        "partial" => "扫描不完整，写入结束后再复测。",
        "first_seen" | "no_baseline" => "只有当前大小，再次复测才能判断变化。",
        "smaller" => "对照盘符余量和回收站，核对空间去向。",
        "grown" => match tool {
            "Webpack" | "Vite" | "Next.js" | "Parcel" | "Turborepo" => {
                "构建结束后再复测。若每次都涨，检查项目是否保留了多份构建缓存。"
            }
            "npm" | "pip" => "安装结束后再复测。需要管理缓存时，先用包管理器核对目录。",
            "浏览器" => "关闭相关应用后复测，优先用应用内的清理功能。",
            _ => "等任务结束再复测。持续增长时检查所属工具的缓存设置。",
        },
        _ => "本次大小未变，建议保留。",
    }
}

impl Reading {
    fn priority(&self) -> (u8, Reverse<u128>, &str, &str) {
        let rank = match self.state {
            "grown" => 0,
            "replaced" | "reappeared" => 1,
            "smaller" => 2,
            "first_seen" | "no_baseline" | "unchanged" => 3,
            _ => 5,
        };
        let size = self
            .change_bytes
            .filter(|v| *v != 0)
            .map(i128::unsigned_abs)
            .unwrap_or(u128::from(self.allocated_bytes.unwrap_or_default()));
        (rank, Reverse(size), &self.location, &self.path)
    }

    pub fn render(&self) {
        let state = match self.state {
            "protected" => "受保护".into(),
            "shared" => "共享文件".into(),
            "partial" => "部分结果".into(),
            "replaced" | "reappeared" => "原位置已变化".into(),
            "first_seen" => "首次看到".into(),
            "no_baseline" => "上次不可比".into(),
            _ => delta(self.change_bytes),
        };
        let before = self
            .previous_allocated_bytes
            .map(|n| format!("{} → ", size(n)))
            .unwrap_or_default();
        let current = self
            .allocated_bytes
            .map(size)
            .unwrap_or_else(|| "未知".into());
        let drive = self.drive.map(|d| format!("{d} 盘 · ")).unwrap_or_default();
        let label = if self.path == "." && self.location == format!("{} 缓存", self.tool) {
            self.location.clone()
        } else {
            format!("{} · {} 缓存", self.location, self.tool)
        };
        println!("  {drive}{label} · {before}{current} · {state}");
        if self.path != "." {
            println!("    {}", self.path);
        }
        println!("    {}", self.advice);
    }
}

pub(super) fn attach(
    catalog: Catalog,
    memo: &mut Memo,
    prior: Option<&Memo>,
    root: &Location,
    report: &mut Report,
) {
    let Some(path) = root.path.as_ref() else {
        return;
    };
    let old: HashMap<_, _> = prior
        .into_iter()
        .flat_map(|p| &p.caches)
        .map(|p| (p.key.as_str(), p))
        .collect();
    let mut rows = vec![];
    report.coverage.cache_dirs += catalog.rows.len();
    if catalog.omitted > 0 {
        report.coverage.cache_omitted += catalog.omitted;
        report.warn("cache_limit");
    }
    for sample in catalog.rows {
        let key = format!("{:x}", Sha256::digest(sample.path.as_bytes()));
        let previous = old.get(key.as_str()).copied();
        let (state, change_bytes) = state(root.state, previous, &sample);
        if state == "replaced" {
            report.warn("identity_changed");
        }
        let point = Saved {
            key,
            id: sample.id,
            parent: sample.parent,
            bytes: sample
                .allocated
                .filter(|_| !sample.shared && !sample.protected),
        };
        let reading = Reading {
            location: root.name.clone(),
            kind: root.kind,
            drive: root.drive,
            tool: sample.tool,
            path: sample.path.clone(),
            state,
            change_bytes,
            previous_allocated_bytes: previous
                .filter(|_| change_bytes.is_some())
                .and_then(|p| p.bytes),
            allocated_bytes: sample.allocated.filter(|_| root.complete),
            root_change_bytes: root.change_bytes,
            advice: advice(state, sample.tool),
            target: Target {
                root: path.clone(),
                root_id: memo.id,
                relative: sample.path,
                id: sample.id,
            },
        };
        rows.push((reading, point));
    }
    if memo.exact {
        // Keep the same large caches across successive observations even if
        // the display order changes. A 'first seen' row must not evict a
        // comparable row merely because it wasn't in the previous journal.
        rows.sort_unstable_by(|a, b| {
            b.1.bytes
                .cmp(&a.1.bytes)
                .then_with(|| a.0.path.cmp(&b.0.path))
        });
        report.coverage.cache_deferred += rows.len().saturating_sub(PER_ROOT);
        memo.caches = rows.iter().take(PER_ROOT).map(|(_, p)| p.clone()).collect();
    }
    rows.sort_unstable_by(|a, b| a.0.priority().cmp(&b.0.priority()));
    report
        .caches
        .extend(rows.into_iter().take(SHOW).map(|(r, _)| r));
}

pub(super) fn finish(report: &mut Report) {
    report
        .caches
        .sort_unstable_by(|a, b| a.priority().cmp(&b.priority()));
    report.caches.truncate(SHOW);
    for cache in &mut report.caches {
        if report
            .locations
            .iter()
            .any(|l| l.kind == cache.kind && l.name == cache.location && l.running == Some(true))
            && matches!(
                cache.state,
                "grown" | "unchanged" | "first_seen" | "smaller"
            )
        {
            cache.advice = "所属目录中有程序运行，请保留，结束后再复测。";
        }
    }
}
