//! Explicit, small local snapshots of manually selected folders. Names loaded
//! from state are comparison keys only and are never used to open paths.
use crate::{
    cli::Reference,
    failure, ledger,
    report::{self, size},
    store::{self, StateDir},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk::{self, Inventory, SpaceRow},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

const FILE: &str = "baseline.json";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Saved {
    schema_version: u8,
    baseline_id: Uuid,
    home: DirectoryId,
    root: DirectoryId,
    observed_at: String,
    top: usize,
    #[serde(default)]
    by_allocated: bool,
    allocated_bytes: Option<u64>,
    complete: bool,
    logical_bytes: u64,
    warnings: Vec<String>,
    rows: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    identity: DirectoryId,
    directory: bool,
    bytes: u64,
    allocated_bytes: Option<u64>,
    files: u64,
    stamp: [u8; 32],
    shared: bool,
    complete: bool,
}
impl Entry {
    fn capture(r: &SpaceRow) -> Self {
        Entry {
            name: r.path.clone(),
            identity: r.identity,
            directory: r.kind == "directory",
            bytes: r.logical_bytes(),
            allocated_bytes: r.allocated_bytes,
            files: r.file_count,
            stamp: r.metadata_stamp(),
            shared: shared(r),
            complete: reliable(r),
        }
    }
}
fn shared(r: &SpaceRow) -> bool {
    r.protected_by_reason.contains_key("shared_file") || r.warnings.contains(&"shared_file")
}
fn reliable(r: &SpaceRow) -> bool {
    r.warnings
        .iter()
        .all(|&w| matches!(w, "project_detected" | "shared_file"))
}
impl Saved {
    pub fn matches(&self, root: DirectoryId) -> bool {
        self.root == root
    }
    pub fn summary(&self) -> Summary {
        Summary {
            baseline_id: self.baseline_id,
            observed_at: self.observed_at.clone(),
            top: self.top,
            logical_bytes: self.logical_bytes,
            allocated_bytes: self.allocated_bytes,
            complete: self.complete,
            space_order: self.order(),
            time: OffsetDateTime::parse(&self.observed_at, &Rfc3339).expect("validated timestamp"),
        }
    }
    fn order(&self) -> &'static str {
        if self.by_allocated {
            "allocated_bytes"
        } else {
            "logical_bytes"
        }
    }
    fn new(id: Uuid, home: DirectoryId, top: usize, data: &Inventory) -> Self {
        Self {
            schema_version: 1,
            baseline_id: id,
            home,
            root: data.root_id,
            observed_at: OffsetDateTime::now_utc().format(&Rfc3339).expect("UTC"),
            top,
            by_allocated: data.stats.space_order == Some("allocated_bytes"),
            allocated_bytes: data.stats.allocated_bytes,
            complete: data.scan.complete,
            logical_bytes: data.scan.logical_bytes,
            warnings: data.scan.warnings.clone(),
            rows: data.space.iter().map(Entry::capture).collect(),
        }
    }
    fn load(id: Uuid) -> Option<Self> {
        let dir = StateDir::baseline(id, false).ok()?;
        let s: Self = dir.read_limited(FILE, 512 * 1024).ok()?;
        if s.schema_version != 1
            || id != s.baseline_id
            || s.home != disk::directory_id(&dir.path).ok()?
            || !(1..=128).contains(&s.top)
            || s.rows.len() > s.top
            || s.observed_at.len() > 40
            || OffsetDateTime::parse(&s.observed_at, &Rfc3339).is_err()
            || s.warnings.len() > 64
            || s.warnings.iter().any(|w| !store::code(w))
            || s.complete != s.warnings.iter().all(|w| w == "project_detected")
            || s.rows.is_empty() && s.logical_bytes > 0
            || s.complete && s.by_allocated && s.allocated_bytes.is_none()
        {
            return None;
        }
        let mut seen = HashSet::new();
        let mut names = HashSet::new();
        let mut left = s.logical_bytes;
        let mut left_allocation = s.allocated_bytes;
        let mut previous = None;
        for r in &s.rows {
            let rank = if s.by_allocated {
                (r.allocated_bytes, r.bytes)
            } else {
                (Some(r.bytes), r.bytes)
            };
            if !disk::valid_location(&r.name)
                || !names.insert(&r.name)
                || !seen.insert(r.identity)
                || r.identity.volume != s.root.volume
                || r.identity == s.root
                || (r.bytes == 0 && (!s.by_allocated || r.allocated_bytes == Some(0)))
                || previous.is_some_and(|max| rank > max)
                || (s.complete && !r.complete)
                || r.files == 0
                || r.files > Budget::DEEP.max_entries as u64
            {
                return None;
            }
            left = left.checked_sub(r.bytes)?;
            if let Some(remaining) = left_allocation {
                left_allocation = Some(remaining.checked_sub(r.allocated_bytes?)?);
            }
            previous = Some(rank);
        }
        Some(s)
    }
}

#[derive(Serialize)]
pub(crate) struct Summary {
    pub baseline_id: Uuid,
    pub observed_at: String,
    top: usize,
    logical_bytes: u64,
    allocated_bytes: Option<u64>,
    pub complete: bool,
    space_order: &'static str,
    #[serde(skip)]
    time: OffsetDateTime,
}
#[derive(Default)]
struct Catalog {
    rows: Vec<Summary>,
    invalid: usize,
    truncated: bool,
}
impl Catalog {
    fn complete(&self) -> bool {
        self.invalid == 0 && !self.truncated
    }
}
enum CatalogError {
    Root,
    Store,
}
fn catalog_error(e: CatalogError, as_json: bool) -> i32 {
    match e {
        CatalogError::Root => failure(
            as_json,
            4,
            "identity_changed",
            "原目录无法核实，无法按目录查找基线。",
        ),
        CatalogError::Store => failure(as_json, 3, "invalid_history", "无法安全读取基线登记目录。"),
    }
}
fn catalog(root: &Path) -> Result<Catalog, CatalogError> {
    use std::{
        fs, io,
        time::{Duration, Instant},
    };
    let expected = disk::directory_id(root).map_err(|_| CatalogError::Root)?;
    let mut results = Catalog::default();
    let parent = match StateDir::baseline_folder() {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(results),
        Err(_) => return Err(CatalogError::Store),
    };
    let stamp = || {
        fs::metadata(&parent.path)
            .and_then(|m| m.modified())
            .map_err(|_| CatalogError::Store)
    };
    let start = Instant::now();
    let before = stamp()?;
    let entries = fs::read_dir(&parent.path).map_err(|_| CatalogError::Store)?;
    for (i, item) in entries.enumerate() {
        if i >= 512 || start.elapsed() >= Duration::from_secs(5) {
            results.truncated = true;
            break;
        }
        let saved = (|| {
            let raw = item.ok()?.file_name();
            let name = raw.to_str()?;
            let id = Uuid::parse_str(name).ok()?;
            if id.to_string() != name {
                return None;
            }
            Saved::load(id)
        })();
        let Some(s) = saved else {
            results.invalid += 1;
            continue;
        };
        if s.root != expected {
            continue;
        }
        // Only keep the numeric summary for a matching directory. Never echo
        // stored relative names in a cross-history lookup.
        results.rows.push(s.summary());
    }
    if stamp()? != before {
        results.truncated = true;
    }
    if disk::directory_id(root).ok() != Some(expected) {
        return Err(CatalogError::Root);
    }
    results
        .rows
        .sort_by_key(|r| std::cmp::Reverse((r.time, r.baseline_id)));
    Ok(results)
}
pub fn list(root: &Path, top: usize, as_json: bool) -> i32 {
    let mut records = match catalog(root) {
        Ok(records) => records,
        Err(e) => return catalog_error(e, as_json),
    };
    let total = records.rows.len();
    let complete = records.complete();
    records.rows.truncate(top);
    if as_json {
        println!(
            "{}",
            json!({"schema_version":1,"scope":"manual_root","read_only":true,
            "found":total,"complete":complete,"invalid":records.invalid,"truncated":records.truncated,"items":records.rows})
        );
    } else {
        println!(
            "本地基线    同一目录可核对 {} 份 · 显示最近 {} 份 · 未重扫内容",
            total,
            records.rows.len()
        );
        for row in records.rows {
            println!(
                "  {}  {}  ·  {}\n    文件 {} · 分配 {} · 按{}选前 {} 处",
                row.baseline_id,
                row.observed_at,
                if row.complete { "完整" } else { "部分" },
                size(row.logical_bytes),
                optional(row.allocated_bytes),
                if row.space_order == "allocated_bytes" {
                    "分配量"
                } else {
                    "文件长度"
                },
                row.top
            );
        }
        if !complete {
            println!(
                "注意        有 {} 份记录无法核验，或列表达到上限、发生变化。请明确指定有效编号。",
                records.invalid
            );
        } else if total > 0 {
            println!("复测        在原目录运行 taskfoot changes --root . --since latest");
        } else {
            println!("同一目录下尚无基线。可在原目录运行 taskfoot baseline --root .");
        }
    }
    if complete { 0 } else { 4 }
}

fn note(data: &Inventory) {
    for w in &data.scan.warnings {
        println!("注意        {}", ledger::explain(w));
    }
    println!("{}", report::tool_memory(data.stats.tool_memory));
}
pub fn save(root: &Path, top: usize, by_allocated: bool, as_json: bool) -> i32 {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let Ok(expected) = disk::outside_state(root, &local) else {
        return failure(
            as_json,
            2,
            "invalid_root",
            "请选择可读取的本地 NTFS 目录，范围不能与 TaskFoot 状态目录重叠。",
        );
    };
    let scan = if by_allocated {
        disk::inventory_by_allocation
    } else {
        disk::inventory_with_space
    };
    let Ok(data) = scan(root, Budget::DEEP, top) else {
        return failure(as_json, 4, "scan_failed", "本次盘点失败，未保存基线。");
    };
    if data.root_id != expected || disk::outside_state(root, &local).ok() != Some(expected) {
        return failure(as_json, 4, "identity_changed", "目录身份变化，未保存基线。");
    }
    let id = Uuid::new_v4();
    let write = || -> std::io::Result<Saved> {
        let dir = StateDir::baseline(id, true)?;
        let s = Saved::new(id, disk::directory_id(&dir.path)?, top, &data);
        dir.publish(FILE, &s)?;
        Ok(s)
    };
    let Ok(s) = write() else {
        return failure(
            as_json,
            3,
            "baseline_write_failed",
            "无法安全保存本地基线。",
        );
    };
    if as_json {
        println!(
            "{}",
            json!({"schema_version":1,"baseline_id":id,"scope":"manual_root","attribution":"unknown",
            "observed_at":s.observed_at,"top":top,"complete":s.complete,"logical_bytes":s.logical_bytes,
            "space_order":s.order(),"allocated_bytes":s.allocated_bytes,
            "warnings":s.warnings,"items":data.space,"stats":data.stats})
        );
    } else {
        println!(
            "已保存基线  {id}  · {} UTC",
            s.observed_at.trim_end_matches('Z')
        );
        println!(
            "手动盘点    {} · 已观察 {} · 保留前 {} 处摘要 · 归属未知",
            if s.complete {
                "完整"
            } else {
                "部分，无法计算总变化"
            },
            size(s.logical_bytes),
            s.rows.len()
        );
        println!(
            "NTFS 分配   {} · 按{}排序",
            optional(s.allocated_bytes),
            if s.by_allocated {
                "分配量"
            } else {
                "文件长度"
            }
        );
        for row in &s.rows {
            println!(
                "  文件 {} · 分配 {}  {}",
                size(row.bytes),
                optional(row.allocated_bytes),
                row.name
            );
        }
        note(&data);
        println!("复测        在原盘点目录运行 taskfoot changes --root . --since {id}");
        println!("本机基线持续保留，含相对名称与身份。请定期复核。");
    }
    if s.complete { 0 } else { 4 }
}

#[derive(Serialize)]
struct Change<'a> {
    path: &'a str,
    current_path: Option<&'a str>,
    state: &'static str,
    before_bytes: u64,
    after_bytes: Option<u64>,
    decrease_bytes: Option<i128>,
    before_allocated_bytes: Option<u64>,
    after_allocated_bytes: Option<u64>,
    allocated_decrease_bytes: Option<i128>,
    same_observed_metadata: Option<bool>,
    original_name_reused: bool,
}
fn delta(before: u64, after: u64) -> i128 {
    before as i128 - after as i128
}
fn change<'a>(old: &'a Entry, data: &'a Inventory, complete: bool) -> Change<'a> {
    let same_name = data.space.iter().find(|r| r.path == old.name).or_else(|| {
        data.space
            .iter()
            .find(|r| r.path.to_lowercase() == old.name.to_lowercase())
    });
    let reuse = same_name.is_some_and(|r| r.identity != old.identity);
    let mut row = Change {
        path: &old.name,
        current_path: None,
        state: "unverified",
        before_bytes: old.bytes,
        after_bytes: None,
        decrease_bytes: None,
        before_allocated_bytes: old.allocated_bytes,
        after_allocated_bytes: None,
        allocated_decrease_bytes: None,
        same_observed_metadata: None,
        original_name_reused: reuse,
    };
    let Some(now) = data
        .space
        .iter()
        .find(|r| r.identity == old.identity && (r.kind == "directory") == old.directory)
    else {
        row.state = if reuse {
            "replaced"
        } else if data.scan.complete {
            "not_seen"
        } else {
            "unverified"
        };
        return row;
    };
    if old.shared || shared(now) {
        row.state = "shared";
        return row;
    }
    row.current_path = Some(&now.path);
    if !reliable(now)
        || (now.kind == "file" && now.file_count == 0)
        || (now.file_count == 0 && !data.scan.complete)
    {
        row.state = "partial";
        return row;
    }
    row.after_bytes = Some(now.logical_bytes());
    row.after_allocated_bytes = now.allocated_bytes;
    if !old.complete {
        row.state = "partial";
        return row;
    }
    let same = old.stamp == now.metadata_stamp()
        && old.files == now.file_count
        && old.bytes == now.logical_bytes();
    row.same_observed_metadata = Some(same);
    if old.name != now.path {
        row.state = "renamed";
        return row;
    }
    row.state = if same { "same_metadata" } else { "changed" };
    if complete {
        row.decrease_bytes = Some(delta(old.bytes, now.logical_bytes()));
        row.allocated_decrease_bytes = old
            .allocated_bytes
            .zip(now.allocated_bytes)
            .map(|(a, b)| delta(a, b));
    }
    row
}

fn amount(n: Option<i128>) -> String {
    match n {
        Some(0) => "总量未变".to_owned(),
        Some(x) if x > 0 => format!("减少 {}", size(x as u64)),
        Some(x) => format!("增加 {}", size((-x) as u64)),
        None => "变化量未知".to_owned(),
    }
}
fn optional(bytes: Option<u64>) -> String {
    bytes.map(size).unwrap_or_else(|| "未知".into())
}
fn label(state: &str) -> &'static str {
    match state {
        "same_metadata" => "已观察文件的身份、长度、修改时间未变",
        "changed" => "文件计量或元数据有变化",
        "renamed" => "在另一个名称下见到原对象",
        "replaced" => "同名位置已被其他对象使用",
        "shared" => "含共享文件，不比较单处",
        "not_seen" => "本次未在顶层见到原对象",
        "not_in_baseline" => "基线排行未收录，可能早已存在",
        "observation_changed" => "复核时文件已变化，无法比较",
        "partial" => "仅部分观测",
        _ => "无法核实",
    }
}
/// Review the *current* selection. Do not expose any previous names, file
/// identities or stamps in the report. An unseen item is not necessarily new.
#[derive(Serialize)]
pub(crate) struct History {
    state: &'static str,
    same_observed_metadata: Option<bool>,
    decrease_bytes: Option<i128>,
    allocated_decrease_bytes: Option<i128>,
}
impl History {
    pub fn unstable() -> Self {
        Self {
            state: "observation_changed",
            same_observed_metadata: None,
            decrease_bytes: None,
            allocated_decrease_bytes: None,
        }
    }

    pub fn changed(&self) -> bool {
        matches!(self.state, "changed" | "renamed" | "replaced")
            || self.allocated_decrease_bytes.is_some_and(|n| n != 0)
    }
    pub fn describe(&self) -> String {
        let mut message = label(self.state).to_owned();
        if let Some(n) = self.decrease_bytes {
            message.push_str(&format!(" · 文件{}", amount(Some(n))));
        }
        if let Some(n) = self.allocated_decrease_bytes.filter(|&n| n != 0) {
            message.push_str(&format!(" · 分配{}", amount(Some(n))));
        }
        message
    }
}
impl Saved {
    pub fn history(&self, row: &SpaceRow, data: &Inventory) -> History {
        history_for(&self.rows, self.complete, row, data)
    }
}
fn history_for(rows: &[Entry], complete: bool, row: &SpaceRow, data: &Inventory) -> History {
    let prior = rows
        .iter()
        .find(|r| r.identity == row.identity && r.directory == (row.kind == "directory"));
    let Some(old) = prior else {
        let reused = rows
            .iter()
            .any(|r| r.name.to_lowercase() == row.path.to_lowercase());
        return History {
            state: if reused {
                "replaced"
            } else {
                "not_in_baseline"
            },
            same_observed_metadata: None,
            decrease_bytes: None,
            allocated_decrease_bytes: None,
        };
    };
    let c = change(old, data, complete && data.scan.complete);
    History {
        state: c.state,
        same_observed_metadata: c.same_observed_metadata,
        decrease_bytes: c.decrease_bytes,
        allocated_decrease_bytes: c.allocated_decrease_bytes,
    }
}

/// In-memory bookmark for F5. It is not a file, a saved baseline ID, or a
/// capability to open the previous names. At most two top lists are retained.
pub struct Previous {
    root: DirectoryId,
    bytes: u64,
    allocated: Option<u64>,
    complete: bool,
    rows: Vec<Entry>,
}
pub struct Difference {
    pub total: Option<i128>,
    pub allocated: Option<i128>,
    pub reason: Option<&'static str>,
    pub rows: Vec<ChangeLine>,
    pub unmatched: usize,
}
pub struct ChangeLine {
    pub changed: bool,
    pub short: Option<String>,
    pub detail: String,
}
impl Previous {
    pub fn capture(data: &Inventory) -> Self {
        Self {
            root: data.root_id,
            bytes: data.scan.logical_bytes,
            allocated: data.stats.allocated_bytes,
            complete: data.scan.complete,
            rows: data.space.iter().map(Entry::capture).collect(),
        }
    }
    pub fn compare(&self, now: &Inventory) -> Difference {
        let reason = if self.root != now.root_id {
            Some("同名根目录的卷或文件身份已改变。")
        } else if !self.complete || !now.scan.complete {
            Some("有一次扫描不完整，无法给出精确变化量。")
        } else {
            None
        };
        if let Some(reason) = reason {
            return Difference {
                total: None,
                allocated: None,
                reason: Some(reason),
                rows: vec![],
                unmatched: 0,
            };
        }
        let rows = now
            .space
            .iter()
            .map(|row| {
                let h = history_for(&self.rows, true, row, now);
                let short = match h.state {
                    "renamed" => Some("位置已改名".into()),
                    "replaced" => Some("同名已替换".into()),
                    "changed" if h.decrease_bytes == Some(0) => Some("元数据变化".into()),
                    "changed" => Some(amount(h.decrease_bytes)),
                    _ if h.allocated_decrease_bytes.is_some_and(|n| n != 0) => {
                        Some("分配量变化".into())
                    }
                    _ => None,
                };
                let detail = if h.state == "not_in_baseline" {
                    "上次排行未收录，不能判断是否新增。".into()
                } else {
                    h.describe()
                };
                ChangeLine {
                    changed: h.changed(),
                    short,
                    detail,
                }
            })
            .collect();
        let unmatched = self
            .rows
            .iter()
            .filter(|old| !now.space.iter().any(|r| r.identity == old.identity))
            .count();
        Difference {
            total: Some(delta(self.bytes, now.scan.logical_bytes)),
            allocated: self
                .allocated
                .zip(now.stats.allocated_bytes)
                .map(|(a, b)| delta(a, b)),
            reason: None,
            rows,
            unmatched,
        }
    }
}

pub(crate) fn resolve(root: &Path, requested: Reference, as_json: bool) -> Result<Saved, i32> {
    let id = if let Reference::Id(id) = requested {
        id
    } else {
        let cat = catalog(root).map_err(|e| catalog_error(e, as_json))?;
        if !cat.complete() {
            return Err(failure(
                as_json,
                4,
                "baseline_list_incomplete",
                "无法核实最新基线，请用 baselines 查看可用编号并明确指定。",
            ));
        }
        let Some(first) = cat.rows.first() else {
            return Err(failure(
                as_json,
                3,
                "baseline_missing",
                "同一目录还没有有效基线。先用 baseline 保存一份。",
            ));
        };
        first.baseline_id
    };
    Saved::load(id).ok_or_else(|| {
        failure(
            as_json,
            3,
            "invalid_baseline",
            "基线缺失、格式错误或状态目录不可信。",
        )
    })
}

pub fn compare(root: &Path, requested: Reference, as_json: bool) -> i32 {
    let s = match resolve(root, requested, as_json) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let id = s.baseline_id;
    let read = || {
        if disk::directory_id(root).ok()? != s.root {
            return None;
        }
        let prior: Vec<_> = s
            .rows
            .iter()
            .map(|r| (r.identity, r.name.as_str()))
            .collect();
        let data = disk::inventory_tracking(root, s.top, &prior, s.by_allocated).ok()?;
        (data.root_id == s.root && disk::directory_id(root).ok()? == s.root).then_some(data)
    };
    let Some(data) = read() else {
        if as_json {
            println!(
                "{}",
                json!({"schema_version":1,"baseline_id":id,"scope":"manual_root","attribution":"unknown","comparable":false,
                "before_bytes":s.logical_bytes,"after_bytes":null,"decrease_bytes":null,"warnings":["identity_changed"],"items":[],
                "before_allocated_bytes":s.allocated_bytes,"after_allocated_bytes":null,"allocated_decrease_bytes":null})
            );
        } else {
            println!("无法比较    原目录丢失、身份不符或无法重新核验。变化量未知。");
        }
        return 4;
    };
    let comparable = data.scan.complete && s.complete;
    let decrease = comparable.then(|| delta(s.logical_bytes, data.scan.logical_bytes));
    let allocation_delta = s
        .allocated_bytes
        .zip(data.stats.allocated_bytes)
        .filter(|_| comparable)
        .map(|(a, b)| delta(a, b));
    let rows: Vec<_> = s
        .rows
        .iter()
        .map(|r| change(r, &data, comparable))
        .collect();
    let current: Vec<_> = data
        .space
        .iter()
        .filter(|r| r.logical_bytes() > 0 || (s.by_allocated && r.allocated_bytes != Some(0)))
        .take(s.top)
        .collect();
    let entrants: Vec<_> = current
        .iter()
        .filter(|r| !s.rows.iter().any(|old| old.identity == r.identity))
        .collect();
    if as_json {
        println!(
            "{}",
            json!({"schema_version":1,"baseline_id":id,"scope":"manual_root","attribution":"unknown","observed_at":s.observed_at,
            "comparable":comparable,"before_complete":s.complete,"after_complete":data.scan.complete,
            "before_bytes":s.logical_bytes,"after_bytes":data.scan.logical_bytes,"decrease_bytes":decrease,
            "space_order":s.order(),"before_allocated_bytes":s.allocated_bytes,"after_allocated_bytes":data.stats.allocated_bytes,
            "allocated_decrease_bytes":allocation_delta,
            "before_warnings":s.warnings,"warnings":data.scan.warnings,"items":rows,"entered_top":entrants,"stats":data.stats})
        );
    } else {
        println!(
            "目录留存    {}  ·  {} → {}  ·  {}",
            amount(decrease),
            size(s.logical_bytes),
            size(data.scan.logical_bytes),
            if comparable {
                "同一目录，两次完整"
            } else {
                "含部分结果，仅列观察值"
            }
        );
        println!("原基线      {id}  ·  {}", s.observed_at);
        println!(
            "NTFS 分配   {} · {} → {}",
            amount(allocation_delta),
            optional(s.allocated_bytes),
            optional(data.stats.allocated_bytes)
        );
        for r in &rows {
            let now = r
                .current_path
                .filter(|p| *p != r.path)
                .map(|p| format!(" → {p}"))
                .unwrap_or_default();
            let detail = match r.decrease_bytes {
                Some(n) if n != 0 => format!(" · 文件{}", amount(Some(n))),
                _ => String::new(),
            };
            let detail = if let Some(n) = r.allocated_decrease_bytes.filter(|&n| n != 0) {
                format!("{detail} · 分配{}", amount(Some(n)))
            } else {
                detail
            };
            println!(
                "  {}{}  ·  {}{}{}",
                r.path,
                now,
                label(r.state),
                detail,
                if r.original_name_reused && r.state == "renamed" {
                    " · 原名称也已被占用"
                } else {
                    ""
                }
            );
        }
        if !entrants.is_empty() {
            println!("本次进入前 {} 处（可能原本就存在）", s.top);
            for row in entrants {
                println!(
                    "  文件 {} · 分配 {}  {}",
                    size(row.logical_bytes()),
                    optional(row.allocated_bytes),
                    row.path
                );
            }
        }
        for w in &s.warnings {
            println!("此前        {}", ledger::explain(w));
        }
        note(&data);
        println!(
            "只比较目录内的去重留存。变化量不能说明磁盘释放量，元数据相同不能证明内容相同或可以删除。"
        );
    }
    if comparable { 0 } else { 4 }
}
