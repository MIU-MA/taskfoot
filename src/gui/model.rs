//! Window-independent state. A worker returns owned values, never HWNDs,
//! handles, raw pointers or authority over the currently edited path.
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::Instant,
};
use taskfoot::{
    contracts::{Comparison, safe_display},
    desktop::{self, Decision, Denied, Manage, Timeline, Vault, explain},
    disk::{
        self, Inventory, Progress,
        safety::{self, LocationProbe},
    },
};
use uuid::Uuid;

pub const TOP: usize = 128;

/// Reading a single receipt must not enumerate the timeline or choose
/// another run when the requested entry is missing.
#[derive(Debug, PartialEq)]
pub enum Entry {
    Inventory(Option<String>),
    History,
    Bill(Uuid),
}
impl Entry {
    pub fn startup(args: &[std::ffi::OsString]) -> Option<(Self, super::draw::Theme)> {
        use super::draw::Theme;
        let (rest, theme) = match args {
            [arg, rest @ ..] if arg == "--light" => (rest, Theme::Light),
            [arg, rest @ ..] if arg == "--dark" => (rest, Theme::Dark),
            _ => (args, Theme::default()),
        };
        Self::parse(rest).map(|entry| (entry, theme))
    }
    pub fn parse(args: &[std::ffi::OsString]) -> Option<Self> {
        match args {
            [] => Some(Self::History),
            [flag] if flag == "--scan" => Some(Self::Inventory(None)),
            [flag] if flag == "--history" => Some(Self::History),
            [flag, v] if flag == "--bill" || flag == "--trace" => {
                taskfoot::contracts::parse_id(v).map(Self::Bill)
            }
            [path] => {
                let s = path.to_str()?;
                input_path(s)?;
                Some(Self::Inventory(Some(s.into())))
            }
            _ => None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Scan,
    History,
    Vault,
    Guide,
    Plan,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    All,
    Review,
    Protected,
    Changed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Page(Page),
    AllTasks,
    HelpLink,
    Pick,
    Temp,
    MaskPath,
    Theme(super::draw::Theme),
    Scan,
    Stop,
    Order,
    Reverse,
    Filter(Filter),
    Row(usize),
    Copy,
    Check,
    Details,
    ResourceDetails,
    Remeasure,
    MemoryMetric,
    GroupMetric,
    DiskMetric,
    NextProcess,
    CommandFilter,
    Verify,
    Plan,
    Apply,
    Refresh,
    Up,
    Down,
    Coverage,
    Changes,
    Back,
}

pub fn size(n: u64) -> String {
    let unit = 1024u64;
    if n < unit {
        return format!("{n} B");
    }
    let mut value = n as f64;
    let mut label = "B";
    for u in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            break;
        }
        value /= 1024.;
        label = u;
    }
    let compact = format!("{value:.2}");
    format!(
        "{} {label}",
        compact.trim_end_matches('0').trim_end_matches('.')
    )
}
pub fn amount(n: Option<u64>) -> String {
    n.map(size).unwrap_or_else(|| "未知".into())
}
pub fn duration(ms: u64) -> String {
    match ms {
        0 => "不足 1 ms".into(),
        1..1000 => format!("{ms} ms"),
        _ => format!("{:.2} 秒", ms as f64 / 1000.),
    }
}
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
pub fn input_path(raw: &str) -> Option<PathBuf> {
    let raw = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    let p = Path::new(raw);
    (p.is_absolute()
        && safe_display(raw)
        && !raw.contains('"')
        && !raw.ends_with([' ', '.'])
        && matches!(p.components().next(),Some(std::path::Component::Prefix(pre))
            if matches!(pre.kind(),std::path::Prefix::Disk(_)))
        && !p
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir)))
    .then(|| p.to_path_buf())
}

#[derive(Default, Debug)]
pub struct Cursor {
    pub selected: usize,
    pub first: usize,
}
impl Cursor {
    pub fn select(&mut self, index: usize, len: usize, visible: usize) {
        let visible = visible.max(1);
        self.selected = index.min(len.saturating_sub(1));
        self.first = self.start(len, visible);
    }
    pub fn start(&self, len: usize, visible: usize) -> usize {
        if len <= visible {
            return 0;
        }
        let selected = self.selected.min(len.saturating_sub(1));
        self.first
            .min(selected)
            .max((selected + 1).saturating_sub(visible.max(1)))
    }
    pub fn page(&mut self, next: bool, len: usize, visible: usize) {
        let visible = visible.max(1);
        let start = self.start(len, visible);
        if (next && start.saturating_add(visible) >= len) || (!next && start == 0) {
            return;
        }
        self.first = if next {
            start + visible
        } else {
            start.saturating_sub(visible)
        };
        self.selected = self.first;
    }
}

pub struct Snapshot {
    pub path: PathBuf,
    pub data: Arc<Inventory>,
    pub allocated: bool,
    pub difference: Option<desktop::Difference>,
    pub probes: Vec<Option<LocationProbe>>,
    pub filter: Filter,
    pub expanded: bool,
    pub counts: [usize; 4],
    pub ascending: bool,
    pub indices: Vec<usize>,
    pub cursor: Cursor,
}
impl Snapshot {
    fn new(
        path: PathBuf,
        mut data: Inventory,
        allocated: bool,
        previous: Option<desktop::Previous>,
    ) -> Self {
        // Compact the presentation. The shared scanner has already aggregated
        // every byte and protection by location. No full path index is kept.
        data.scan.protections = Vec::new();
        data.scan.findings.truncate(TOP);
        data.scan.findings.shrink_to_fit();
        data.review_groups.truncate(TOP);
        data.review_groups.shrink_to_fit();
        let n = data.space.len();
        let difference = previous.map(|old| old.compare(&data));
        let mut result = Self {
            path,
            difference,
            data: Arc::new(data),
            allocated,
            probes: (0..n).map(|_| None).collect(),
            filter: Filter::All,
            expanded: true,
            counts: [0; 4],
            ascending: false,
            indices: Vec::with_capacity(TOP),
            cursor: Cursor::default(),
        };
        result.filter(Filter::All);
        result
    }
    pub fn current(&self) -> Option<usize> {
        self.indices.get(self.cursor.selected).copied()
    }
    pub fn limited(&self) -> bool {
        self.data.stats.location_count.is_some_and(|n| n > TOP)
    }
    pub fn filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.cursor = Cursor::default();
        self.expanded = true;
        let rows = &self.data.space;
        let mut order: Vec<_> = (0..rows.len())
            .filter(|&i| self.allocated || rows[i].logical_bytes() > 0)
            .collect();
        order.sort_unstable_by(|&a, &b| {
            let (a, b) = (&rows[a], &rows[b]);
            (if self.allocated {
                b.allocated_bytes.cmp(&a.allocated_bytes)
            } else {
                std::cmp::Ordering::Equal
            })
            .then_with(|| b.logical_bytes().cmp(&a.logical_bytes()))
            .then_with(|| a.path.cmp(&b.path))
        });
        // Both directions and all counters refer to the same retained top
        // locations. Never advertise the smallest entries of an unbounded tree.
        order.truncate(TOP);
        self.counts = [0; 4];
        self.indices.clear();
        for i in order {
            let row = &rows[i];
            let flags = [
                true,
                row.review_bytes() > 0,
                !row.protected_by_reason.is_empty(),
                self.change(i).is_some_and(|v| v.changed),
            ];
            for (n, flag) in self.counts.iter_mut().zip(flags) {
                *n += usize::from(flag);
            }
            if flags[filter as usize] {
                self.indices.push(i);
            }
        }
        if self.ascending {
            self.indices.reverse();
        }
    }
    pub fn reverse(&mut self) {
        self.ascending = !self.ascending;
        self.indices.reverse();
        self.cursor = Cursor::default();
        self.expanded = true;
    }
    pub fn toggle_row(&mut self, row: usize, visible: usize) {
        if row >= self.indices.len() {
            return;
        }
        self.expanded = self.cursor.selected != row || !self.expanded;
        self.cursor.select(row, self.indices.len(), visible);
    }
    pub fn change(&self, i: usize) -> Option<&desktop::ChangeLine> {
        self.difference.as_ref()?.rows.get(i)
    }
    pub fn toggle_order(&mut self) {
        self.allocated = !self.allocated;
        self.filter(self.filter);
    }
    pub fn coverage(&self) -> String {
        let s = &self.data.stats;
        let scan = &self.data.scan;
        let mut result = format!(
            "{}\n\n已查看 {} 项，跳过 {} 项，用时 {}。\n文件长度合计 {}，NTFS 分配量 {}。\n其中依赖 {}，大归档 {}。\n\n",
            self.path.display(),
            count(s.entries_seen),
            count(scan.skipped_entries as usize),
            duration(s.elapsed_ms),
            size(scan.logical_bytes),
            amount(s.allocated_bytes),
            size(s.dependency_bytes),
            size(s.archive_bytes)
        );
        if self.limited() {
            result.push_str(&format!(
                "本次共有 {} 个位置，排行和筛选仅展示前 {TOP} 个，顶部总量涵盖全部已观察文件。\n\n",
                count(s.location_count.unwrap_or_default())
            ));
        }
        for (code, n) in &s.protected_by_reason {
            result.push_str(&format!("{}    {}\n", explain(code), size(*n)));
        }
        result.push('\n');
        for w in &scan.warnings {
            result.push_str(explain(w));
            if let Some(n) = s.skipped_by_reason.get(w.as_str()) {
                result.push_str(&format!("（{n} 项）"))
            }
            result.push('\n');
        }
        if !scan.complete {
            result.push_str("仅统计已观察到的文件，实际可能更多。\n");
        }
        result.push_str("\n按卷和文件 ID 去重，仅计默认数据流。扫描不读取文件内容。类型来自文件名和目录结构，无法确认创建者或安全删除量。");
        result
    }
}

pub struct Plan {
    pub id: Uuid,
    pub from: Page,
    pub workspace: Option<PathBuf>,
    pub items: Vec<Decision>,
}

pub enum Request {
    Scan(PathBuf, bool, Option<desktop::Previous>),
    Inspect(PathBuf, Arc<Inventory>, usize),
    Timeline,
    Commands,
    Resource(Uuid, bool),
    Focus(Uuid),
    Bill(Uuid),
    Vault,
    Verify(Uuid),
    Plan {
        id: Uuid,
        workspace: Option<PathBuf>,
        held: Option<String>,
    },
    Change {
        id: Uuid,
        workspace: Option<PathBuf>,
        request: Manage,
    },
}
pub enum ResultData {
    Scanned(Box<Snapshot>),
    Checked(usize, LocationProbe),
    History(Timeline, Option<Box<desktop::Resources>>),
    Resource(Box<desktop::Row>, Option<Box<desktop::Resources>>),
    Bill(String),
    Vault(Vault),
    Verified(Comparison),
    Planned(Plan),
    Changed(bool),
}
fn denied(d: Denied) -> String {
    match d {
        Denied::History => "本地记录缺失或无法核验。请保留原目录。".into(),
        Denied::Holds(holds) => holds
            .iter()
            .map(|s| explain(s))
            .collect::<Vec<_>>()
            .join(" · "),
        Denied::Check(code) => explain(code).into(),
    }
}
impl Request {
    pub fn execute(self, progress: &Progress) -> Result<ResultData, String> {
        match self {
            Self::Scan(path, allocated, previous) => {
                if input_path(path.to_str().unwrap_or_default()).as_deref() != Some(&path) {
                    return Err("请指定本地目录的完整路径。".into());
                }
                let data=disk::interactive(&path,progress).map_err(|e| match e.kind(){
                    std::io::ErrorKind::NotFound=>"目录不存在或已改名。请重新选择。",
                    std::io::ErrorKind::Interrupted=>"已取消扫描。",
                    std::io::ErrorKind::PermissionDenied=>"所选目录没有读取权限，未扫描其他位置。",
                    _=>"请选择本机 NTFS 上的普通目录。盘根、用户主目录、系统目录和重解析路径均不支持。",
                })?;
                Ok(ResultData::Scanned(Box::new(Snapshot::new(
                    path, data, allocated, previous,
                ))))
            }
            Self::Inspect(path, data, index) => {
                let probe = safety::probe_location(&path, &data, index, progress);
                Ok(ResultData::Checked(index, probe))
            }
            Self::Timeline | Self::Commands => {
                let mut rows =
                    desktop::recent(100).map_err(|_| "无法安全读取本机任务记录。".to_string())?;
                if matches!(self, Self::Commands) {
                    rows.rows.retain(|t| t.source == desktop::Source::Command)
                }
                let data = rows
                    .rows
                    .first()
                    .and_then(|t| desktop::resources(t.run_id, false, None).ok())
                    .map(Box::new);
                Ok(ResultData::History(rows, data))
            }
            Self::Resource(id, _) | Self::Focus(id) => {
                desktop::tracking(id, matches!(self, Self::Resource(_, true)), progress)
                    .map(|(row, data)| ResultData::Resource(Box::new(row), data))
                    .map_err(|_| "找不到这份账单，或原始记录无法核实。".into())
            }
            Self::Bill(id) => desktop::historical(id)
                .map(|h| ResultData::Bill(super::details::bill(&h)))
                .map_err(|_| "任务记录已变化或无法核实，请刷新后再试。".into()),
            Self::Vault => desktop::vault_records()
                .map(ResultData::Vault)
                .map_err(|_| "无法安全读取隔离区。".into()),
            Self::Verify(id) => desktop::verify(id)
                .map(ResultData::Verified)
                .map_err(|_| "记录缺失或身份无法核实，不能比较。".into()),
            Self::Plan {
                id,
                workspace,
                held,
            } => {
                let mut items =
                    desktop::decide(id, &Manage::Plan, workspace.as_deref()).map_err(denied)?;
                let from = if let Some(held) = held {
                    items.retain(|i| i.path == held && i.state != "eligible");
                    Page::Vault
                } else {
                    Page::History
                };
                if items.is_empty() {
                    return Err("没有通过核验的缓存。请保留现状，刷新账单或隔离区。".into());
                }
                Ok(ResultData::Planned(Plan {
                    id,
                    from,
                    workspace,
                    items,
                }))
            }
            Self::Change {
                id,
                workspace,
                request,
            } => {
                let restoring = matches!(request, Manage::Restore(_));
                let expected = if restoring { "restored" } else { "isolated" };
                let values = desktop::decide(id, &request, workspace.as_deref()).map_err(denied)?;
                match values.as_slice() {
                    [d] if d.state == expected && d.confirmation.is_some() => {
                        Ok(ResultData::Changed(restoring))
                    }
                    [d] => Err(format!("{}\n请重新核对隔离区和原位置。", explain(d.state))),
                    _ => Err("未能核实操作结果。请保留两处内容并刷新。".into()),
                }
            }
        }
    }
}

pub struct Running {
    pub quiet: bool,
    pub changing: bool,
    pub title: &'static str,
    pub start: Instant,
    pub progress: Arc<Progress>,
    pub interruptible: bool,
    pub rx: mpsc::Receiver<Result<ResultData, String>>,
}
impl Running {
    pub fn begin(req: Request, ready: impl FnOnce() + Send + 'static) -> std::io::Result<Self> {
        let (title, interruptible) = match &req {
            Request::Scan(..) => ("正在扫描目录", true),
            Request::Inspect(..) => ("正在检查所选位置的占用", true),
            Request::Timeline | Request::Commands => ("正在读取任务记录", false),
            Request::Resource(_, true) => ("正在复测任务的临时和工作目录", true),
            Request::Resource(_, false) => ("正在读取资源采样", false),
            Request::Bill(_) | Request::Focus(_) => ("正在核对历史账单", false),
            Request::Vault => ("正在核对隔离区", false),
            Request::Verify(..) => ("正在复测专用临时目录", false),
            Request::Plan { .. } => ("正在核验缓存与保护条件", false),
            Request::Change { .. } => ("正在复核并执行本次确认", false),
        };
        let changing = matches!(&req, Request::Change { .. });
        let quiet = matches!(&req, Request::Resource(_, false));
        let (tx, rx) = mpsc::sync_channel(1);
        let progress = Arc::new(Progress::default());
        let token = progress.clone();
        thread::Builder::new()
            .name("taskfoot-work".into())
            .spawn(move || {
                let result = req.execute(&token);
                if tx.send(result).is_ok() {
                    ready();
                }
            })?;
        Ok(Self {
            quiet,
            changing,
            title,
            start: Instant::now(),
            progress,
            interruptible,
            rx,
        })
    }
}

#[derive(Default)]
pub struct Model {
    pub page: Page,
    pub masked: bool,
    pub snapshot: Option<Box<Snapshot>>,
    pub timeline: Option<Timeline>,
    pub requested: Option<Uuid>,
    pub focused: Option<Box<desktop::Row>>,
    pub resources: Option<Box<desktop::Resources>>,
    pub process: usize,
    pub group_memory: bool,
    pub working_set: bool,
    pub allocation: bool,
    pub commands_only: bool,
    pub vault: Option<Vault>,
    pub plan: Option<Plan>,
    pub history_cursor: Cursor,
    pub vault_cursor: Cursor,
    pub plan_cursor: Cursor,
    pub running: Option<Running>,
    pub notice: Option<(String, bool)>,
    pub allocated: bool,
    pub ascending: bool,
}

pub fn caution(probe: &LocationProbe) -> Option<&'static str> {
    if probe.warnings.contains("identity_changed") {
        return Some("位置已变化，请重新扫描。");
    }
    if probe.warnings.contains("named_stream") {
        return Some("含附加数据流，请保留。");
    }
    if probe.warnings.contains("special_attributes") {
        return Some("含特殊属性文件，请保留。");
    }
    if probe.warnings.contains("shared_file") {
        return Some("存在共享硬链接，请保留。");
    }
    if !probe.complete() || probe.checked_paths == 0 {
        return Some("占用未完整核实，请保留。");
    }
    None
}

fn comparison_conclusion(c: &Comparison) -> &'static str {
    if !c.comparable || !c.warnings.is_empty() {
        "无法确认目录变化"
    } else if c.decrease_bytes.is_some_and(|v| v > 0) {
        "目录内容减少"
    } else if c.decrease_bytes.is_some_and(|v| v < 0) {
        "目录内容增加"
    } else {
        "目录内容未变化"
    }
}

fn comparison_step(c: &Comparison) -> &'static str {
    if !c.warnings.is_empty() || !c.comparable {
        "先解决警告并确认原目录身份，再把变化当作证据"
    } else if c.decrease_bytes.is_some_and(|v| v > 0) {
        "先确认减少的是可重建缓存，再人工处理剩余复核项"
    } else if c.decrease_bytes.is_some_and(|v| v < 0) {
        "目录变大，先查看新增文件和运行中的进程"
    } else {
        "没有观察到目录变化，无需按这次结果处理"
    }
}

impl Model {
    pub fn live(&self) -> Option<Uuid> {
        let data = self.evidence()?;
        (self.page == Page::History && data.collecting).then_some(data.run_id)
    }
    pub fn evidence(&self) -> Option<&desktop::Resources> {
        let row = self.selected_task()?;
        self.resources
            .as_deref()
            .filter(|v| v.run_id == row.run_id && v.label == row.label && v.source == row.source)
    }
    pub fn next_process(&mut self) {
        let count = self
            .evidence()
            .and_then(|v| v.summary.as_ref())
            .map_or(0, |a| a.signals.len());
        self.process = (self.process + 1) % count.max(1);
    }
    pub fn selection_request(&mut self) -> Option<Request> {
        if self.page != Page::History || self.evidence().is_some() {
            return None;
        }
        self.resources = None;
        self.process = 0;
        self.group_memory = false;
        Some(Request::Resource(self.selected_task()?.run_id, false))
    }
    pub fn selected_task(&self) -> Option<&desktop::Row> {
        if let Some(id) = self.requested {
            return self.focused.as_deref().filter(|row| row.run_id == id);
        }
        self.timeline
            .as_ref()?
            .rows
            .get(self.history_cursor.selected)
    }
    pub fn history_request(&mut self) -> Request {
        self.timeline = None;
        self.focused = None;
        self.resources = None;
        self.process = 0;
        self.group_memory = false;
        self.requested.map_or(
            if self.commands_only {
                Request::Commands
            } else {
                Request::Timeline
            },
            Request::Focus,
        )
    }
    pub fn scan_request(&mut self, path: PathBuf) -> Request {
        let prev = self
            .snapshot
            .take()
            .filter(|s| s.path == path)
            .map(|s| desktop::Previous::capture(&s.data));
        Request::Scan(path, self.allocated, prev)
    }
    pub fn cursor(&self) -> Option<(&Cursor, usize)> {
        match self.page {
            Page::Scan => self.snapshot.as_ref().map(|v| (&v.cursor, v.indices.len())),
            Page::History => self
                .timeline
                .as_ref()
                .map(|v| (&self.history_cursor, v.rows.len())),
            Page::Vault => self
                .vault
                .as_ref()
                .map(|v| (&self.vault_cursor, v.entries.len())),
            Page::Plan => self
                .plan
                .as_ref()
                .map(|v| (&self.plan_cursor, v.items.len())),
            Page::Guide => None,
        }
    }
    fn cursor_mut(&mut self) -> Option<&mut Cursor> {
        Some(match self.page {
            Page::Scan => &mut self.snapshot.as_mut()?.cursor,
            Page::History => &mut self.history_cursor,
            Page::Vault => &mut self.vault_cursor,
            Page::Plan => &mut self.plan_cursor,
            Page::Guide => return None,
        })
    }
    pub fn page_by(&mut self, next: bool, visible: usize) {
        let Some((_, len)) = self.cursor() else {
            return;
        };
        if let Some(cursor) = self.cursor_mut() {
            cursor.page(next, len, visible);
        }
    }
    pub fn select(&mut self, n: usize, visible: usize) {
        let Some((_, len)) = self.cursor() else {
            return;
        };
        if let Some(cursor) = self.cursor_mut() {
            cursor.select(n, len, visible);
        }
    }
    pub fn done(&mut self, data: ResultData) -> Option<String> {
        match data {
            ResultData::Scanned(mut s) => {
                if self.ascending != s.ascending {
                    s.reverse();
                }
                self.allocated = s.allocated;
                self.snapshot = Some(s);
            }
            ResultData::Checked(index, probe) => {
                if let Some(entry) = self.snapshot.as_mut().and_then(|s| s.probes.get_mut(index)) {
                    *entry = Some(probe);
                    if let Some(s) = &mut self.snapshot {
                        s.expanded = true;
                    }
                }
            }
            ResultData::Resource(row, data) => {
                // Preserve selection by instance, not by the current size ranking.
                let instance = self
                    .evidence()
                    .and_then(|v| v.summary.as_ref())
                    .and_then(|a| a.signals.get(self.process))
                    .map(|s| s.instance);
                if self.page != Page::History {
                    return None;
                }
                if self.requested == Some(row.run_id) {
                    self.focused = Some(row);
                } else if self.requested.is_none()
                    && let Some(item) = self
                        .timeline
                        .as_mut()
                        .and_then(|t| t.rows.get_mut(self.history_cursor.selected))
                    && item.run_id == row.run_id
                {
                    *item = *row;
                } else {
                    return None;
                }
                self.process = data
                    .as_ref()
                    .and_then(|v| v.summary.as_ref())
                    .and_then(|s| s.signals.iter().position(|p| Some(p.instance) == instance))
                    .unwrap_or(0);
                if let Some(measured) = data
                    .as_ref()
                    .filter(|v| v.collecting)
                    .and_then(|v| v.current.as_ref())
                {
                    // The next automatic preview has no manual measurement.
                    // Keep this explicitly requested result in the notice bar.
                    self.notice = Some((
                        format!(
                            "本次复测    文件 {}   ·   NTFS 分配 {}   ·   观测未结束",
                            amount(measured.logical_bytes),
                            amount(measured.allocated_bytes)
                        ),
                        !measured.complete(),
                    ));
                }
                self.resources = data;
            }
            ResultData::History(rows, resources) => {
                self.timeline = Some(rows);
                self.resources = resources;
                self.history_cursor = Cursor::default();
            }
            ResultData::Bill(body) => return Some(body),
            ResultData::Vault(rows) => {
                self.vault = Some(rows);
                self.vault_cursor = Cursor::default();
            }
            ResultData::Planned(items) => {
                self.page = Page::Plan;
                self.plan = Some(items);
                self.plan_cursor = Cursor::default();
            }
            ResultData::Changed(restored) => {
                self.plan = None;
                self.vault = None;
                self.page = Page::Vault;
                self.notice = Some((
                    if restored {
                        "已恢复到原位置。"
                    } else {
                        "已同卷隔离，可在这里恢复。释放 0 B。"
                    }
                    .into(),
                    false,
                ));
            }
            ResultData::Verified(c) => {
                let delta = match c.decrease_bytes {
                    Some(d) if d > 0 => format!("目录留存减少 {}", size(d as u64)),
                    Some(d) if d < 0 => format!("目录留存增加 {}", size((-d) as u64)),
                    Some(_) => "目录留存未变".into(),
                    None => "无法比较，请保留原目录".into(),
                };
                let warnings = c
                    .warnings
                    .iter()
                    .map(|s| explain(s))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Some(format!(
                    "复测结论  {}\n{delta}\n\n任务编号  {}\n首次  {}\n本次  {}\n\n{}\n处理建议  {}\n仅复测任务专用 tmp。变化不能证明磁盘已释放。",
                    comparison_conclusion(&c),
                    c.run_id,
                    amount(c.before_bytes),
                    amount(c.after_bytes),
                    warnings,
                    comparison_step(&c)
                ));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_is_explicit_and_cannot_escape() {
        assert_eq!(
            input_path(r#""D:\中文 目录""#).unwrap(),
            Path::new(r"D:\中文 目录")
        );
        for path in [
            "",
            r"C:relative",
            r"\\host\share",
            r"\\?\C:\tmp",
            r"D:\a\..\b",
            "D:\\dir\u{202e}zip",
        ] {
            assert!(input_path(path).is_none());
        }
    }
    #[test]
    fn small_lists_clamp_and_unknown_is_not_zero() {
        let mut c = Cursor::default();
        c.select(97, 9, 4);
        assert_eq!((c.selected, c.first), (8, 5));
        c.select(2, 4, 6);
        assert_eq!((c.selected, c.first), (2, 0));
        c.select(0, 0, 0);
        assert_eq!((c.selected, c.first), (0, 0));
        assert_eq!(size(1 << 30), "1 GiB");
        assert_eq!(size(100 * 1024), "100 KiB");
        assert_eq!(amount(None), "未知");
        assert_eq!(count(358015), "358,015");
    }
}
