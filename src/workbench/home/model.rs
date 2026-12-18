use super::super::monitor::{Reading, Snapshot};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use taskfoot::{
    contracts::{DirectoryId, safe_display},
    desktop,
    disk::{self, DirectoryOverview, Progress, selection},
};

pub fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1048576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        1048576..1073741824 => format!("{:.1} MiB", bytes as f64 / 1048576.),
        _ => format!("{:.2} GiB", bytes as f64 / 1073741824.),
    }
}
pub fn display(s: &str) -> &str {
    if safe_display(s) {
        s
    } else {
        "名称含特殊字符"
    }
}
pub fn app_name(s: &str) -> &str {
    s.get(..s.len().saturating_sub(4))
        .filter(|stem| s[stem.len()..].eq_ignore_ascii_case(".exe"))
        .unwrap_or(s)
}

#[derive(Default)]
struct Line {
    members: Vec<(u32, u64)>,
    points: VecDeque<(Instant, u64)>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Ai,
    Dev,
    Web,
    Rising,
}
impl Filter {
    pub fn accepts(self, item: &App) -> bool {
        match self {
            Self::All => true,
            Self::Ai => item.family == "ai",
            Self::Web => item.family == "web",
            Self::Dev => !matches!(item.family, "web" | "ai"),
            Self::Rising => item.rising,
        }
    }
}

impl Line {
    // A live working-set clue only. Per-task private memory signals have
    // separate evidence (trace::analysis) and are never inferred here.
    fn rising(&self) -> bool {
        let Some(((from, low), (to, high))) = self.points.front().zip(self.points.back()) else {
            return false;
        };
        to.duration_since(*from) >= Duration::from_secs(16)
            && high.saturating_sub(*low) >= 8 * 1024 * 1024
            && self.points.len() >= 5
            && self
                .points
                .iter()
                .rev()
                .zip(self.points.iter().rev().skip(1))
                .take(4)
                .all(|(new, old)| new.1 > old.1)
    }
}

#[derive(Default)]
pub struct Live {
    pub filter: Filter,
    pub apps: Vec<App>,
    pub totals: Option<Snapshot>,
    lines: HashMap<String, Line>,
    pub recent: VecDeque<f32>,
    pub cpu: VecDeque<f32>,
    pub picked: Option<String>,
    pub cpu_first: bool,
    pub paused: bool,
}
#[derive(Default)]
pub struct App {
    pub rising: bool,
    family: &'static str,
    pub name: String,
    pub members: Vec<(u32, u64)>,
    pub bytes: u64,
    pub cpu: Option<f32>,
    pub change: Option<i128>,
}
impl App {
    fn add(&mut self, r: &Reading) {
        self.bytes = self.bytes.saturating_add(r.bytes);
        self.cpu = if self.members.is_empty() {
            r.cpu
        } else {
            self.cpu.zip(r.cpu).map(|(a, b)| (a + b).min(100.))
        };
        self.members.push((r.pid, r.started));
    }
}
impl Live {
    pub fn sample(&mut self, data: Snapshot, now: Instant) {
        let mut by_name = BTreeMap::<String, App>::new();
        for row in &data.rows {
            let name = app_name(&row.name);
            let app = by_name
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| App {
                    name: name.to_string(),
                    family: row.group,
                    ..Default::default()
                });
            app.add(row);
        }
        let mut next = HashMap::new();
        for (key, app) in &mut by_name {
            app.members.sort_unstable();
            let mut line = self.lines.remove(key).unwrap_or_default();
            if line.members != app.members
                || app.members.iter().any(|m| m.1 == 0)
                || line
                    .points
                    .back()
                    .is_some_and(|(at, _)| now.duration_since(*at) > Duration::from_secs(6))
            {
                line.points.clear();
                line.members = app.members.clone();
            }
            while line
                .points
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(60))
                || line.points.len() >= 31
            {
                line.points.pop_front();
            }
            app.change = line
                .points
                .back()
                .map(|(_, n)| i128::from(app.bytes) - i128::from(*n));
            line.points.push_back((now, app.bytes));
            app.rising = line.rising();
            next.insert(key.clone(), line);
        }
        self.lines = next;
        self.apps = by_name.into_values().collect();
        self.sort();
        for (queue, val) in [
            (&mut self.recent, Some(data.used as f32)),
            (&mut self.cpu, data.cpu),
        ] {
            if let Some(val) = val {
                if queue.len() >= 31 {
                    queue.pop_front();
                }
                queue.push_back(val);
            }
        }
        self.totals = Some(data);
    }
    pub fn sort(&mut self) {
        self.apps.sort_by(|a, b| {
            let order = if self.cpu_first {
                b.cpu.unwrap_or(-1.).total_cmp(&a.cpu.unwrap_or(-1.))
            } else {
                std::cmp::Ordering::Equal
            };
            order
                .then_with(|| b.bytes.cmp(&a.bytes))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    pub fn wave(&self, name: &str) -> impl Iterator<Item = f32> + '_ {
        self.lines
            .get(&name.to_ascii_lowercase())
            .into_iter()
            .flat_map(|l| l.points.iter().map(|v| v.1 as f32))
    }
    pub fn children(&self) -> Vec<&Reading> {
        let Some(name) = &self.picked else {
            return vec![];
        };
        let mut rows = self
            .totals
            .iter()
            .flat_map(|s| s.rows.iter())
            .filter(|r| app_name(&r.name).eq_ignore_ascii_case(name))
            .collect::<Vec<_>>();
        if self.cpu_first {
            rows.sort_by(|a, b| b.cpu.unwrap_or(-1.).total_cmp(&a.cpu.unwrap_or(-1.)))
        }
        rows
    }
    pub fn gap(&mut self) {
        self.lines.clear();
        self.recent.clear();
        self.cpu.clear();
        for app in &mut self.apps {
            app.change = None;
            app.rising = false;
            app.cpu = None
        }
        if let Some(s) = &mut self.totals {
            s.cpu = None;
            for r in &mut s.rows {
                r.cpu = None;
                r.delta = None;
            }
        }
    }
}
#[derive(Clone)]
pub struct Place(pub PathBuf, pub DirectoryId);
pub struct Folder {
    pub place: Place,
    pub items: DirectoryOverview,
}
impl Folder {
    pub fn read(path: &Path, expected: Option<DirectoryId>, p: &Progress) -> Result<Self, String> {
        let open = "无法盘点。请选择可读取的本机 NTFS 子目录，避开系统目录和链接。";
        let changed = "目录已变化，无法继续。请重新选择文件夹。";
        let pinned = expected
            .map(|id| selection::directory(path, id).map_err(|_| changed))
            .transpose()?;
        let path = std::path::absolute(path).map_err(|_| open)?;
        let items = disk::overview(&path, p).map_err(|_| open)?;
        if expected.is_some_and(|id| items.root_id != id) {
            return Err(changed.into());
        }
        drop(pinned);
        if p.cancelled() {
            return Err("本次已停止，未写入文件".into());
        }
        Ok(Self {
            place: Place(path, items.root_id),
            items,
        })
    }
    pub fn child(&self, index: usize) -> Option<Place> {
        let row = self.items.space.get(index)?;
        (row.kind == "directory" && disk::valid_location(&row.path))
            .then(|| Place(self.place.0.join(&row.path), row.identity))
    }
    pub fn reveal(&self, index: usize) -> Result<(), String> {
        let item = self.items.locate(&self.place.0, index)?;
        super::super::platform::reveal(item.path())
    }
}

pub struct Receipt {
    pub id: uuid::Uuid,
    pub label: String,
    pub status: &'static str,
    pub source: &'static str,
    pub bytes: Option<u64>,
    pub partial: bool,
    pub when: String,
}
fn local_when(stamp: &str) -> String {
    use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTimeEx,
    };
    let Ok(t) = OffsetDateTime::parse(stamp, &Rfc3339) else {
        return "时间未知".into();
    };
    let t = t.to_offset(UtcOffset::UTC);
    let utc = SYSTEMTIME {
        wYear: t.year() as u16,
        wMonth: t.month() as u16,
        wDay: t.day() as u16,
        wHour: t.hour() as u16,
        wMinute: t.minute() as u16,
        wSecond: t.second() as u16,
        ..Default::default()
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: Windows uses local time-zone rules for this UTC timestamp.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) } == 0 {
        return "时间未知".into();
    }
    format!(
        "{:04}-{:02}-{:02}  {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    )
}
pub fn recent() -> Result<Vec<Receipt>, String> {
    let records = desktop::recent(64).map_err(|_| "暂时无法读取本机记录")?;
    Ok(records
        .rows
        .into_iter()
        .map(|r| {
            let reported = r.resources.as_ref();
            let sizes = [r.temp.as_ref(), r.work.as_ref()];
            let all = sizes.iter().flatten().copied().collect::<Vec<_>>();
            let bytes = reported.and_then(|p| p.logical_bytes).or_else(|| {
                (!all.is_empty()).then(|| {
                    all.iter()
                        .fold(0u64, |n, d| n.saturating_add(d.logical_bytes))
                })
            });
            let partial = all.iter().any(|s| !s.complete) || reported.is_some_and(|p| !p.complete);
            let status = if matches!(
                r.outcome,
                desktop::Outcome::Failed
                    | desktop::Outcome::Interrupted
                    | desktop::Outcome::Stopped
            ) {
                desktop::outcome(r.outcome)
            } else if let Some(preview) = reported {
                preview.state()
            } else {
                desktop::outcome(r.outcome)
            };
            let when = local_when(&r.started_at);
            Receipt {
                id: r.run_id,
                label: r.label,
                source: desktop::source(r.source),
                status,
                bytes,
                partial,
                when,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shot(started: u64, bytes: u64) -> Snapshot {
        Snapshot {
            skipped: 0,
            rows: vec![Reading {
                name: "node.exe".into(),
                pid: 1,
                started,
                parent: None,
                bytes,
                group: "node",
                delta: None,
                cpu: None,
            }],
            total: 100,
            used: 50,
            cores: 4,
            cpu: Some(20.),
            count: 1,
            sum: bytes as u128,
        }
    }
    #[test]
    fn reuse_and_pause_do_not_look_like_growth() {
        let now = Instant::now();
        let mut live = Live::default();
        for i in 0..90 {
            live.sample(shot(1, 100 + i), now + Duration::from_secs(2 * i));
        }
        assert_eq!(live.wave("node").count(), 31);
        assert_eq!(live.apps[0].change, Some(1));
        live.sample(shot(3, 1000), now + Duration::from_secs(180));
        assert_eq!(live.apps[0].change, None);
        assert_eq!(live.wave("node").count(), 1);
        live.gap();
        assert_eq!(live.wave("node").count(), 0);
        assert_eq!(live.totals.unwrap().cpu, None);
    }
    #[test]
    fn live_filter_needs_identity_time_size_and_recent_growth() {
        let now = Instant::now();
        let mut live = Live::default();
        for i in 0..=8 {
            live.sample(shot(2, (i + 1) << 20), now + Duration::from_secs(i * 2));
            let app = &live.apps[0];
            assert!(Filter::Dev.accepts(app));
            assert!(!Filter::Ai.accepts(app) && !Filter::Web.accepts(app));
            assert_eq!(Filter::Rising.accepts(app), i == 8);
        }
        live.sample(shot(2, 9 << 20), now + Duration::from_secs(18));
        assert!(!live.apps[0].rising);
        live.sample(shot(3, 28 << 20), now + Duration::from_secs(20));
        assert!(!live.apps[0].rising);
        assert_eq!(live.apps[0].change, None);
    }
    #[test]
    fn composite_app_hides_incomplete_cpu_and_keeps_member_identity() {
        let mut live = Live::default();
        let mut s = shot(1, 20);
        let mut other = shot(2, 17).rows.pop().unwrap();
        other.pid = 9;
        other.cpu = Some(23.);
        other.name = "Node.EXE".to_owned();
        s.rows.push(other);
        live.sample(s, Instant::now());
        assert_eq!(live.apps.len(), 1);
        assert_eq!((live.apps[0].cpu, live.apps[0].bytes), (None, 37));
        live.picked = Some("NODE".into());
        assert_eq!(live.children().len(), 2);
        assert_eq!(display("\u{202E}txt.exe"), "名称含特殊字符");
    }
}
