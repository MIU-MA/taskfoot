//! A user-triggered, bounded comparison. Drive, shell and NTFS observations
//! have different semantics. No summing across scopes or guessing writers.
mod active;
mod cache;
pub use cache::Target as CacheTarget;
mod folders;
mod growth;
pub(crate) use growth::event;
mod journal;
mod recycle;
mod volume;
pub(crate) use volume::fixed_free;

use crate::{
    contracts::{Budget, DirectoryId},
    disk::{self, Progress, discovery},
    report::size,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

// Also used by the local desktop benchmark to verify its own fresh journal.
pub const JOURNAL_FILE: &str = "observations-v2.json";
pub const JOURNAL_VERSION: u8 = 2;
pub const GROWTH_FILE: &str = "growth-v1.json";
pub const GROWTH_VERSION: u8 = 1;

pub enum Scope {
    Drives,
    Today,
    Discover,
    Folder(PathBuf),
}
impl Scope {
    fn name(&self) -> &'static str {
        match self {
            Self::Drives => "drives",
            Self::Today => "today",
            Self::Discover => "discover",
            Self::Folder(_) => "folder",
        }
    }
}

fn now_ms() -> i64 {
    (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

// Contending writers can each need one full read, validation and disk flush.
// Retry only sharing/lock violations. Never retry a scan, user command, or a
// stale revision. Wall-clock bounds keep a wedged journal off the hook path.
fn retry_sharing<T>(budget: Duration, mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let started = Instant::now();
    loop {
        match op() {
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) && started.elapsed() < budget => {
                std::thread::sleep(Duration::from_millis(4));
            }
            result => return result,
        }
    }
}

pub(crate) fn write_lock(dir: &crate::store::StateDir) -> io::Result<std::fs::File> {
    retry_sharing(Duration::from_millis(400), || dir.lock_space())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Point {
    key: String,
    revision: Uuid,
    time: i64,
    drives: Vec<Drive>,
    folders: Vec<Memo>,
    local_ids: Vec<DirectoryId>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Drive {
    letter: char,
    serial: u64,
    free: u64,
    total: u64,
    bin: Option<Bin>,
}
#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct Bin {
    logical_bytes: u64,
    items: u64,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
enum Kind {
    App,
    Temp,
    Pip,
    Npm,
    Claude,
    Docker,
    Folder,
    Child,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Memo {
    name: String,
    kind: Kind,
    id: DirectoryId,
    parent: Option<DirectoryId>,
    logical: u64,
    bytes: u64,
    exact: bool,
    gone: bool,
    #[serde(default)]
    shared: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    caches: Vec<cache::Saved>,
}

#[derive(Serialize)]
struct VolumeReading {
    drive: char,
    system: bool,
    total_bytes: u64,
    free_bytes: u64,
    previous_free_bytes: Option<u64>,
    free_change_bytes: Option<i128>,
    recycle: Option<Bin>,
    recycle_change_bytes: Option<i128>,
    recycle_change_items: Option<i128>,
    state: &'static str,
}

impl Drive {
    fn reading(&self, old: Option<&Point>, system: u8) -> VolumeReading {
        let same_letter = old.and_then(|s| s.drives.iter().find(|d| d.letter == self.letter));
        let before = same_letter.filter(|d| d.serial == self.serial);
        let previous_free_bytes = before.map(|d| d.free);
        let pair = self.bin.zip(before.and_then(|d| d.bin));
        VolumeReading {
            drive: self.letter,
            system: self.letter as u8 == system,
            total_bytes: self.total,
            free_bytes: self.free,
            previous_free_bytes,
            free_change_bytes: previous_free_bytes.map(|v| diff(self.free, v)),
            recycle: self.bin,
            recycle_change_bytes: pair.map(|(a, b)| diff(a.logical_bytes, b.logical_bytes)),
            recycle_change_items: pair.map(|(a, b)| diff(a.items, b.items)),
            state: if before.is_some() {
                "comparable"
            } else if same_letter.is_some() {
                "replaced"
            } else {
                "first_seen"
            },
        }
    }
}

#[derive(Serialize)]
struct Location {
    kind: Kind,
    name: String,
    state: &'static str,
    drive: Option<char>,
    previous_allocated_bytes: Option<u64>,
    allocated_bytes: Option<u64>,
    change_bytes: Option<i128>,
    complete: bool,
    // Only emit true for positive evidence. An unreadable process or an
    // open data file cannot be ruled out by looking at executable paths.
    running: Option<bool>,
    protected_bytes: u64,
    shared: bool,
    advice: &'static str,
    warnings: Vec<String>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

#[derive(Serialize)]
pub struct Report {
    schema_version: u8,
    scope: &'static str,
    summary: String,
    observed_at_ms: i64,
    previous_at_ms: Option<i64>,
    elapsed_ms: u128,
    saved: bool,
    pub complete: bool,
    drives: Vec<VolumeReading>,
    locations: Vec<Location>,
    caches: Vec<cache::Reading>,
    recycled: Option<recycle::Recycled>,
    warnings: Vec<&'static str>,
    coverage: folders::Coverage,
    #[serde(skip_serializing_if = "Option::is_none")]
    today: Option<growth::Today>,
    #[serde(skip)]
    copy_bin: Vec<growth::CopyBin>,
    #[serde(skip)]
    bin_complete: bool,
}

impl Report {
    // Use the same wording for the CLI, the workbench and exported evidence.
    // Do not add nested locations or assign a volume change to one folder.
    fn takeaway(&self) -> String {
        if matches!(self.scope, "drives" | "today") {
            if let Some(text) = self.today.as_ref().and_then(growth::Today::headline) {
                return text;
            }
            return "想知道哪里变大了，可以抽查应用、缓存和临时目录。".into();
        }
        if let Some(c) = self.caches.first().filter(|c| c.state == "grown") {
            if c.path == "." {
                return format!("{}{}。{}", c.location, delta(c.change_bytes), c.advice);
            }
            return format!(
                "{} 下的 {} 缓存{}，上层目录合计{}。{}",
                c.location,
                c.tool,
                delta(c.change_bytes),
                delta(c.root_change_bytes),
                c.advice
            );
        }
        let grown = self
            .locations
            .iter()
            .filter(|r| r.state == "grown")
            .max_by_key(|r| (r.kind != Kind::Folder, r.change_bytes));
        if let Some(r) = grown {
            return format!("{} {}。{}", r.name, delta(r.change_bytes), r.advice);
        }
        if let Some(row) = self.locations.iter().find(|r| r.state == "reappeared") {
            return format!("{} 再次出现。先核对来源，可能是应用重建了文件。", row.name);
        }
        if let Some(row) = self.locations.iter().find(|r| r.state == "smaller") {
            return format!(
                "{} {}。对照盘符余量和回收站，确认空间去向。",
                row.name,
                delta(row.change_bytes)
            );
        }
        if self.previous_at_ms.is_none() {
            return if self.saved {
                "已记录当前占用。安装或构建结束后复测，就能看到变化。"
            } else {
                "只有当前占用。需要先保存一次同范围记录，才能判断增长。"
            }
            .into();
        }
        if self.locations.iter().any(|r| r.state == "first_seen") {
            return "首次看到的位置还不能计算增长，复测后再判断。".into();
        }
        if self.locations.iter().any(|r| r.state == "not_seen") {
            return "有项目已不在原处。请核对回收站和其他盘。".into();
        }
        if self.locations.iter().any(|r| r.change_bytes.is_some()) {
            "可比位置未见增长。仍有疑问时，选择具体目录复测。".into()
        } else {
            "没有可比的位置，请检查范围和读取提示。".into()
        }
    }
    /// Only the local workbench receives the current scan paths. Never
    /// serialize paths from an old journal or from recycled shell items.
    pub fn workbench(&self) -> serde_json::Value {
        let mut value = serde_json::json!(self);
        for (i, row) in self.locations.iter().enumerate() {
            if let Some(path) = row.path.as_ref() {
                value["locations"][i]["root"] = serde_json::json!(path.to_str());
                if row.kind == Kind::Temp
                    && let Some(group) = growth::family(&row.name)
                {
                    value["locations"][i]["area"] = serde_json::json!(group);
                }
            }
        }
        value
    }

    /// Replace the bounded set of reveal targets only on a successful scan.
    pub fn into_workbench(
        self,
        targets: &mut std::collections::HashMap<Uuid, CacheTarget>,
    ) -> serde_json::Value {
        let mut value = self.workbench();
        targets.clear();
        if let Some(today) = &self.today {
            today.add_targets(&mut value, targets);
        }
        for (i, row) in self.caches.into_iter().enumerate() {
            let key = Uuid::new_v4();
            value["caches"][i]["key"] = serde_json::json!(key);
            targets.insert(key, row.target);
        }
        value
    }
    fn warn(&mut self, key: &'static str) {
        if !self.warnings.contains(&key) {
            self.warnings.push(key)
        }
        self.complete = false;
    }
}
fn diff(current: u64, before: u64) -> i128 {
    i128::from(current) - i128::from(before)
}

pub fn observe(scope: Scope, save: bool, progress: &Progress) -> Result<Report, &'static str> {
    let start = Instant::now();
    let key = journal::key(&scope).map_err(|_| "目录路径无效")?;
    let daily = matches!(scope, Scope::Today);
    let previous = if daily {
        Ok(None)
    } else {
        journal::previous(&key)
    };
    let old = previous.as_ref().ok().and_then(Option::as_ref);
    let mut point = Point {
        key,
        revision: Uuid::new_v4(),
        time: now_ms(),
        drives: volume::snapshot(),
        folders: vec![],
        local_ids: vec![],
    };
    if point.drives.is_empty() {
        return Err("没有读到本机固定 NTFS 盘的余量");
    }
    let system = volume::system_drive();
    let mut report = Report {
        schema_version: 1,
        scope: scope.name(),
        summary: String::new(),
        observed_at_ms: point.time,
        previous_at_ms: old.map(|s| s.time),
        elapsed_ms: 0,
        saved: false,
        complete: true,
        drives: point
            .drives
            .iter()
            .map(|d| d.reading(old, system))
            .collect(),
        locations: vec![],
        caches: vec![],
        recycled: None,
        warnings: vec![],
        coverage: folders::Coverage::default(),
        today: None,
        copy_bin: vec![],
        bin_complete: false,
    };
    if report.drives.iter().any(|r| r.recycle.is_none()) {
        report.warn("recycle_unavailable")
    }
    if report.drives.iter().any(|r| r.state == "replaced") {
        report.warn("volume_changed")
    }
    if previous.is_err() {
        report.warn("history_unavailable")
    }
    if !matches!(scope, Scope::Drives | Scope::Today) {
        folders::collect(&scope, &mut report, &mut point, old, progress, start)?;
    }
    let extra = if matches!(scope, Scope::Discover) {
        growth::refresh(&report, &point, progress)
    } else {
        None
    };
    if progress.cancelled() {
        return Err("已停止检查，未保存本次结果");
    }
    if save && !daily && previous.is_ok() {
        match journal::record(point, old.map(|p| p.revision)) {
            Ok(()) => report.saved = true,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => report.warn("concurrent_update"),
            Err(_) => report.warn("history_write_failed"),
        }
    }
    growth::attach(&mut report, extra, progress);
    report.summary = report.takeaway();
    report.elapsed_ms = start.elapsed().as_millis();
    Ok(report)
}

fn delta(value: Option<i128>) -> String {
    match value {
        None => "暂无可比读数".into(),
        Some(0) => "无变化".into(),
        Some(v) => format!(
            "{} {}",
            if v > 0 { "增加" } else { "减少" },
            size(v.unsigned_abs() as u64)
        ),
    }
}
fn render(report: &Report) {
    let daily = report.scope == "today";
    if daily {
        if let Some(today) = &report.today {
            today.render(true);
        }
        println!("当前盘符余量");
    } else if let Some(at) = report.previous_at_ms {
        let seconds = (report.observed_at_ms - at).max(0) / 1000;
        println!(
            "与上次同范围记录相比 · 间隔 {} 分 {} 秒",
            seconds / 60,
            seconds % 60
        );
    } else {
        println!("本次范围还没有上次读数。")
    }
    for v in &report.drives {
        println!(
            "{} 盘可用    {} / {}{}",
            v.drive,
            size(v.free_bytes),
            size(v.total_bytes),
            if daily {
                String::new()
            } else {
                format!(" · {}", delta(v.free_change_bytes))
            }
        );
        if let Some(bin) = v.recycle {
            println!(
                "  回收站    {} 项 · {} 文件内容{}",
                bin.items,
                size(bin.logical_bytes),
                if daily {
                    String::new()
                } else {
                    format!(" · {}", delta(v.recycle_change_bytes))
                }
            );
        } else {
            println!("  回收站    未能读取")
        }
    }
    if !daily && let Some(today) = &report.today {
        today.render(false);
    }
    if !matches!(report.scope, "drives" | "today") {
        println!("建议        {}", report.summary);
    }
    if !report.caches.is_empty() {
        println!(
            "缓存明细    已识别 {} 处，列出 {} 处，大小已包含在上层目录中",
            report.coverage.cache_dirs,
            report.caches.len()
        );
        for c in &report.caches {
            c.render();
        }
        if report.coverage.cache_deferred > 0 {
            println!(
                "            {} 处超出缓存记录上限，可单独选择目录复测",
                report.coverage.cache_deferred
            );
        }
    }
    if !report.locations.is_empty() {
        println!("值得查看    按 NTFS 分配量分别核对，各处可能重叠");
        for row in &report.locations {
            let change = match row.state {
                "first_seen" => "首次看到".to_owned(),
                "replaced" => "同名目录已换，无法比较".into(),
                "reappeared" => "同名位置再次出现".into(),
                "not_seen" => "未在原位置看到".into(),
                "partial" => "部分结果".into(),
                "shared" => "涉及共享文件，单项不可比".into(),
                "no_baseline" => "上次记录不完整".into(),
                _ => delta(row.change_bytes),
            };
            println!(
                "  {} · {} · {}  {}",
                row.name,
                row.allocated_bytes
                    .map(size)
                    .unwrap_or_else(|| "未知".into()),
                change,
                row.advice
            );
        }
    }
    if let Some(bin) = &report.recycled {
        println!(
            "来自所查目录的回收站记录 · 已见 {} 项 · {}，最多列出 5 项",
            bin.matched,
            bin.logical_bytes
                .map(size)
                .unwrap_or_else(|| "大小未知".into())
        );
        for item in &bin.items {
            println!(
                "  {} · {}{}",
                item.name,
                item.logical_bytes
                    .map(size)
                    .unwrap_or_else(|| "大小未知".into()),
                if item.possible_match {
                    " · 与原记录可能对应"
                } else {
                    ""
                }
            );
        }
    }
    if report.scope == "discover" {
        let c = &report.coverage;
        println!(
            "抽查        近期目录及常用位置 {} 处，跳过 {} 项，未全面扫描",
            c.inspected, c.skipped
        );
    }
    if !report.complete {
        println!(
            "部分结果    {}",
            report
                .warnings
                .iter()
                .map(|k| explain(k))
                .collect::<Vec<_>>()
                .join(" · ")
        );
    }
    println!(
        "{}。可用空间受同期写入影响，移入回收站仍占原盘。",
        if report.saved {
            "已保存本次读数，重新运行相同命令可复测"
        } else {
            "未更新历史"
        }
    );
}
fn explain(key: &str) -> &'static str {
    match key {
        "recycle_unavailable" | "recycle_partial" => "回收站信息不全",
        "volume_changed" => "同盘符卷已更换",
        "history_unavailable" => "历史无法核验，已保留原记录",
        "history_write_failed" | "concurrent_update" => "未能保存，请重试",
        "scope_limit" => "达到抽查预算",
        "cache_limit" => "部分缓存超出记录范围，请选择具体目录复测",
        "identity_changed" => "位置身份发生变化",
        "growth_unavailable" => "今日记录无法核验，已保留原件",
        "growth_write_failed" => "今日记录写入失败，请稍后复测",
        _ => "部分位置不可比或无法完整读取",
    }
}
pub(crate) fn run(scope: Scope, save: bool, json: bool) -> i32 {
    let report = match observe(scope, save, &Progress::default()) {
        Ok(report) => report,
        Err(message) => return crate::failure(json, 4, "space_unavailable", message),
    };
    if json {
        println!("{}", serde_json::json!(report))
    } else {
        render(&report)
    }
    if report.complete { 0 } else { 4 }
}
