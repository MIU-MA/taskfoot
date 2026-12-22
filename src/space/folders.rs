use super::*;
use std::cmp::Reverse;

#[derive(Default, Serialize)]
pub(super) struct Coverage {
    pub cache_dirs: usize,
    pub cache_deferred: usize,
    pub cache_omitted: usize,
    pub inspected: usize,
    pub skipped: usize,
    pub deferred: usize,
    entries: usize,
}

struct Target {
    kind: Kind,
    name: String,
    path: PathBuf,
    parent: Option<DirectoryId>,
    id: DirectoryId,
}
struct Sampler<'a> {
    old: Option<&'a Point>,
    current: &'a mut Point,
    report: &'a mut Report,
    progress: &'a Progress,
    start: Instant,
    local: PathBuf,
}

pub(super) fn drive(path: &Path) -> Option<char> {
    let path = std::path::absolute(path).ok()?;
    match path.components().next()? {
        std::path::Component::Prefix(p) => match p.kind() {
            std::path::Prefix::Disk(d) => Some(d as char),
            _ => None,
        },
        _ => None,
    }
}

fn advice(kind: Kind, state: &str, shared: bool, protected: u64) -> &'static str {
    if state == "partial" {
        return "观察不完整，等写入结束再复测";
    }
    if state == "replaced" || state == "reappeared" {
        return "先核实来源，不能沿用之前的判断";
    }
    if shared {
        return "包含共享文件，保留并核对其他位置";
    }
    match kind {
        Kind::Docker => "保留虚拟盘，去 Docker Desktop 核对内部占用",
        Kind::Claude => "运行环境可能重新下载，保留会话和设置",
        _ if protected > 0 => "含受保护内容，展开查看，保留整个目录",
        Kind::Pip | Kind::Npm => "安装结束后复测，用包管理器核对缓存",
        Kind::App => "核对所属应用和存储设置，保留运行环境",
        Kind::Temp => "等任务结束后复测，检查是否仍有占用",
        _ if state == "smaller" => "同时核对盘符和回收站，确认空间去向",
        _ => "查看明细和占用，处理后再复测",
    }
}
fn compare(old: Option<&Memo>, now: &Memo) -> (&'static str, Option<i128>) {
    if !now.exact {
        return ("partial", None);
    }
    let Some(old) = old else {
        return ("first_seen", None);
    };
    if old.parent != now.parent {
        return ("replaced", None);
    }
    if old.gone {
        return ("reappeared", None);
    }
    if old.id != now.id {
        return ("replaced", None);
    }
    if !old.exact {
        return ("no_baseline", None);
    }
    // Hard links can change which child is credited for the file. Only
    // the ID-deduplicated folder total is meaningful across such samples.
    if now.kind == Kind::Child && (old.shared || now.shared) {
        return ("shared", None);
    }
    let change = diff(now.bytes, old.bytes);
    (
        match change.cmp(&0) {
            std::cmp::Ordering::Greater => "grown",
            std::cmp::Ordering::Less => "smaller",
            std::cmp::Ordering::Equal => "unchanged",
        },
        Some(change),
    )
}

impl Sampler<'_> {
    fn add(
        &mut self,
        mut memo: Memo,
        path: Option<PathBuf>,
        protected: u64,
        warnings: Vec<String>,
        caches: disk::cache::Catalog,
    ) {
        let prev = self.old.and_then(|p| {
            p.folders
                .iter()
                .find(|r| r.kind == memo.kind && r.name == memo.name)
        });
        let (state, change_bytes) = compare(prev, &memo);
        if state == "replaced" {
            self.report.warn("identity_changed")
        }
        if !memo.exact {
            self.report.warn("location_partial")
        }
        let row = Location {
            kind: memo.kind,
            name: memo.name.clone(),
            state,
            drive: path.as_deref().and_then(drive),
            previous_allocated_bytes: prev.filter(|p| p.exact && !p.gone).map(|p| p.bytes),
            allocated_bytes: Some(memo.bytes),
            change_bytes,
            complete: memo.exact,
            running: None,
            protected_bytes: protected,
            shared: memo.shared,
            advice: advice(
                memo.kind,
                state,
                memo.shared || state == "shared",
                protected,
            ),
            warnings,
            path,
        };
        if !caches.rows.is_empty() || caches.omitted > 0 {
            cache::attach(caches, &mut memo, prev, &row, self.report);
        }
        self.report.locations.push(row);
        self.current.folders.push(memo);
    }

    fn previous(&self, kind: Kind) -> impl Iterator<Item = &Memo> {
        self.old
            .into_iter()
            .flat_map(|p| &p.folders)
            .filter(move |m| m.kind == kind)
    }

    fn missing(&mut self, kind: Kind, parent: Option<DirectoryId>, absent: impl Fn(&str) -> bool) {
        let lost: Vec<_> = self
            .previous(kind)
            .filter(|r| r.parent == parent && absent(&r.name))
            .filter(|r| !r.gone)
            .chain(
                self.previous(kind)
                    .filter(|r| r.gone && r.parent == parent && absent(&r.name)),
            )
            .take(5)
            .cloned()
            .collect();
        for mut m in lost {
            if self
                .current
                .folders
                .iter()
                .any(|r| r.kind == m.kind && r.name == m.name)
            {
                continue;
            }
            if !m.gone {
                self.report.locations.push(Location {
                    kind,
                    name: m.name.clone(),
                    state: "not_seen",
                    drive: None,
                    previous_allocated_bytes: m.exact.then_some(m.bytes),
                    allocated_bytes: None,
                    change_bytes: None,
                    complete: false,
                    running: None,
                    shared: false,
                    protected_bytes: 0,
                    advice: "未在原位置看到，核对回收站和其他盘",
                    warnings: vec![],
                    path: None,
                });
            }
            m.gone = true;
            m.caches.clear();
            self.current.folders.push(m);
        }
    }

    fn pick(&mut self, base: &Path, kind: Kind, cap: usize) -> Vec<Target> {
        let watch = self.previous(kind).map(|r| r.name.clone()).collect();
        let Ok(list) = discovery::list(base, self.progress, watch, true) else {
            self.report.warn("listing_unavailable");
            return vec![];
        };
        self.report.coverage.skipped += list.skipped;
        if list.truncated {
            self.report.warn("scope_limit")
        }
        self.missing(kind, Some(list.parent), |name| list.unseen.contains(name));
        if kind == Kind::App && !list.truncated && list.children.len() <= 4096 {
            self.current.local_ids = list.children.iter().map(|c| c.id).collect();
        }
        // A deep cache write need not update its application's top-level
        // modification time. Prefer revisiting a known large cache while
        // still reserving slots for newly created locations.
        let previous: std::collections::HashMap<_, _> = self
            .previous(kind)
            .map(|m| (m.name.as_str(), m.largest_cache()))
            .collect();
        let old_ids: HashSet<_> = self
            .old
            .into_iter()
            .flat_map(|p| p.local_ids.iter().copied())
            .collect();
        let week_ago = (now_ms() - 7 * 24 * 60 * 60 * 1000 + 11644473600000) * 10_000;
        let mut candidates = vec![];
        for c in list.children {
            let lower = c.name.to_ascii_lowercase();
            if kind == Kind::App
                && matches!(
                    lower.as_str(),
                    "taskfoot"
                        | "temp"
                        | "pip"
                        | "npm-cache"
                        | "docker"
                        | "claude-3p"
                        | "microsoft"
                        | "packages"
                )
            {
                continue;
            }
            let tracked = previous.get(c.name.as_str());
            let appeared = kind == Kind::App && !old_ids.is_empty() && !old_ids.contains(&c.id);
            if tracked.is_none() && !appeared && kind == Kind::App && c.created < week_ago {
                continue;
            }
            let recent = c.created.max(c.modified);
            let priority = if kind == Kind::Temp
                && tracked.is_none()
                && c.created >= week_ago
                && growth::development_copy(&c.name)
            {
                3
            } else if tracked.is_some_and(|b| b.is_some()) && !appeared {
                4
            } else if appeared {
                3
            } else if tracked.is_some() {
                2
            } else if c.created >= week_ago {
                1
            } else {
                0
            };
            candidates.push((Reverse((priority, tracked.copied().flatten(), recent)), c));
        }
        drop(previous);
        candidates.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        let count = candidates.len();
        let mut jobs = vec![];
        let mut similar = HashSet::new();
        // Preserve room for new folders even when the previous shortlist
        // is full. Repeated pip-* and random scratch names share a slot.
        let mut overflow = vec![];
        let mut tracked = 0;
        for (Reverse((priority, _, _)), c) in candidates {
            let prefix = c
                .name
                .split(['-', '_'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let repeat = kind == Kind::Temp
                && !similar.insert(
                    if prefix.len() >= 8 && prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
                        "#".to_owned()
                    } else {
                        prefix
                    },
                );
            let job = Target {
                kind,
                name: c.name.clone(),
                path: base.join(c.name),
                parent: Some(list.parent),
                id: c.id,
            };
            let revisiting = matches!(priority, 2 | 4);
            if repeat || revisiting && tracked >= cap / 2 {
                overflow.push(job);
                continue;
            }
            if revisiting {
                tracked += 1
            }
            jobs.push(job);
            if jobs.len() == cap {
                break;
            }
        }
        jobs.extend(overflow.into_iter().take(cap - jobs.len()));
        self.report.coverage.deferred += count - jobs.len();
        jobs
    }

    fn scan(&mut self, t: Target, manual: bool) -> Result<(), &'static str> {
        let remaining =
            Duration::from_secs(if manual { 25 } else { 16 }).saturating_sub(self.start.elapsed());
        if remaining.is_zero() || self.report.coverage.entries >= 350_000 {
            self.report.warn("scope_limit");
            self.report.coverage.deferred += 1;
            return Ok(());
        }
        if self.progress.cancelled() {
            return Err("已停止检查");
        }
        let budget = Budget {
            max_duration: remaining.min(Duration::from_secs(if manual {
                25
            } else if t.kind == Kind::App {
                8
            } else {
                4
            })),
            max_entries: if manual {
                250_000
            } else {
                100_000.min(350_000 - self.report.coverage.entries)
            },
        };
        let checked = || disk::outside_state(&t.path, &self.local).ok() == Some(t.id);
        let scan = checked()
            .then(|| discovery::measure(&t.path, budget, self.progress).ok())
            .flatten()
            .filter(|r| r.root_id == t.id && checked());
        let Some(scan) = scan else {
            if manual {
                return Err("原目录不可读或身份变化，未更新记录");
            }
            self.report.warn("location_unavailable");
            self.report.coverage.skipped += 1;
            return Ok(());
        };
        self.report.coverage.inspected += 1;
        self.report.coverage.entries += scan.entries_seen;
        self.report.coverage.skipped += scan.skipped_entries as usize;
        self.add(
            Memo {
                name: t.name,
                kind: t.kind,
                id: t.id,
                parent: t.parent,
                logical: scan.logical_bytes,
                bytes: scan.known_bytes,
                exact: scan.complete && scan.allocated_bytes.is_some(),
                gone: false,
                shared: scan.shared,
                caches: vec![],
            },
            Some(t.path.clone()),
            scan.protected_bytes,
            scan.warnings,
            scan.caches,
        );
        if manual {
            let watch: HashSet<_> = self
                .previous(Kind::Child)
                .filter(|m| m.parent == Some(t.id) && !scan.space.iter().any(|r| r.path == m.name))
                .map(|m| m.name.clone())
                .collect();
            if scan.complete && !watch.is_empty() {
                match discovery::list(&t.path, self.progress, watch, false) {
                    Ok(list) if list.parent == t.id && !list.truncated && list.skipped == 0 => {
                        self.missing(Kind::Child, Some(t.id), |s| list.unseen.contains(s))
                    }
                    _ => self.report.warn("listing_unavailable"),
                }
            }
            for row in scan.space.iter().take(8) {
                self.add(
                    Memo {
                        name: row.path.clone(),
                        kind: Kind::Child,
                        id: row.identity,
                        parent: Some(t.id),
                        logical: row.logical_bytes(),
                        bytes: row.allocation().known_bytes,
                        exact: scan.complete && row.allocated_bytes.is_some(),
                        gone: false,
                        shared: row.protected_by_reason.contains_key("shared_file")
                            || row.warnings.contains(&"shared_file"),
                        caches: vec![],
                    },
                    (row.kind == "directory").then(|| t.path.join(&row.path)),
                    row.protected_bytes(),
                    row.warnings.iter().map(|s| s.to_string()).collect(),
                    disk::cache::Catalog::default(),
                );
            }
        }
        Ok(())
    }
}

pub(super) fn collect(
    scope: &Scope,
    report: &mut Report,
    current: &mut Point,
    old: Option<&Point>,
    progress: &Progress,
    start: Instant,
) -> Result<(), &'static str> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("本机应用目录不可用")?;
    let mut s = Sampler {
        report,
        current,
        old,
        progress,
        start,
        local: local.clone(),
    };
    let source = match scope {
        Scope::Drives | Scope::Today => return Ok(()),
        Scope::Folder(root) => {
            let id = disk::outside_state(root, &local)
                .map_err(|_| "请选择可读的本地 NTFS 普通目录，避开系统、链接和状态目录")?;
            let path = std::path::absolute(root).map_err(|_| "目录无效")?;
            s.scan(
                Target {
                    path: path.clone(),
                    id,
                    parent: None,
                    kind: Kind::Folder,
                    name: "所选目录".into(),
                },
                true,
            )?;
            Some((path, Kind::Child))
        }
        Scope::Discover => {
            let temp = growth::discovery_temp(&local);
            let temp_ok = disk::outside_state(&temp, &local).is_ok();
            let mut jobs = vec![];
            let mut apps = s.pick(&local, Kind::App, 4).into_iter();
            let mut temps = if temp_ok {
                s.pick(&temp, Kind::Temp, 8)
            } else {
                s.report.warn("temp_unavailable");
                vec![]
            }
            .into_iter();
            for (kind, label, sub) in [
                (Kind::Pip, "pip 缓存", r"pip\Cache"),
                (Kind::Claude, "Claude 本地环境", "Claude-3p"),
                (Kind::Docker, "Docker 虚拟盘", r"Docker\wsl"),
                (Kind::Npm, "npm 缓存", "npm-cache"),
            ] {
                let path = local.join(sub);
                match disk::directory_id(&path) {
                    Ok(id) => jobs.push(Target {
                        kind,
                        name: label.into(),
                        path,
                        parent: None,
                        id,
                    }),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        s.missing(kind, None, |name| name == label);
                    }
                    Err(_) => {
                        s.report.coverage.skipped += 1;
                        s.report.warn("location_unavailable")
                    }
                }
            }
            for _ in 0..8 {
                jobs.extend(apps.next());
                jobs.extend(temps.next());
            }
            let mut seen = HashSet::new();
            for job in jobs {
                if seen.insert(job.id) {
                    s.scan(job, false)?
                }
            }
            temp_ok.then_some((temp, Kind::Temp))
        }
    };
    if progress.cancelled() {
        return Err("已停止检查");
    }
    if let Some((path, kind)) = source {
        let mut items = recycle::inspect(&path, progress);
        if items.partial {
            s.report.warn("recycle_partial")
        }
        let lost = s
            .previous(kind)
            .filter(|m| {
                s.current
                    .folders
                    .iter()
                    .any(|f| f.kind == kind && f.gone && f.name == m.name)
            })
            .collect::<Vec<_>>();
        items.correlate(&lost, old.map(|p| p.time));
        if kind == Kind::Temp {
            s.report.copy_bin =
                growth::annotate(&path, &mut items, s.report.observed_at_ms, progress);
        }
        items.limit();
        s.report.recycled = Some(items);
    }
    active::mark(&mut s.report.locations);
    cache::finish(s.report);
    s.report.locations.sort_by_key(|row| {
        let order = match row.state {
            _ if row.kind == Kind::Folder => 0,
            "grown" => 1,
            "reappeared" | "replaced" => 2,
            "smaller" | "not_seen" => 3,
            _ if row.allocated_bytes == Some(0) => 8,
            "first_seen" | "partial"
                if matches!(row.kind, Kind::App | Kind::Temp)
                    && row.allocated_bytes >= Some(64 * 1024 * 1024) =>
            {
                4
            }
            "first_seen" | "unchanged" => 5,
            "partial" => 6,
            _ => 7,
        };
        (
            order,
            Reverse(
                row.change_bytes
                    .filter(|n| *n != 0)
                    .map(|x| x.unsigned_abs())
                    .unwrap_or(u128::from(row.allocated_bytes.unwrap_or_default())),
            ),
        )
    });
    Ok(())
}
