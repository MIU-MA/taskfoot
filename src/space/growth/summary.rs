use super::*;
use std::cmp::Reverse;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

// This is a subset of objects still visible in the bin. A shell deletion
// timestamp dates the move, not file creation or new disk allocation.
#[derive(Clone, Copy, Debug, Serialize)]
struct Arrivals {
    items: usize,
    logical_bytes: Option<u64>,
    first_ms: i64,
    last_ms: i64,
}

#[derive(Debug, Serialize)]
pub(in crate::space) struct CopyBin {
    area: Area,
    drive: char,
    items: usize,
    logical_bytes: Option<u64>,
    today: Option<Arrivals>,
    possible_matches: usize,
    partial: bool,
}

fn plausible(item: &recycle::Item, parent: DirectoryId, samples: &[&Sample]) -> bool {
    let Some(when) = item.deleted_at_ms else {
        return false;
    };
    let name = fingerprint(&item.name);
    // Use only the most recent observation of this name. A later, partial
    // observation must not let an older exact length produce a match.
    samples
        .iter()
        .rev()
        .find_map(|s| {
            s.rows.iter().find(|r| r.name == Some(name)).map(|r| {
                s.temp == Some(parent)
                    && r.area.temporary()
                    && Some(r.area) == family(&item.name)
                    && r.exact()
                    && r.logical > 0
                    && s.time <= when
                    && when - s.time <= 7 * DAY_MS
                    && item.logical_bytes == Some(r.logical)
            })
        })
        .unwrap_or(false)
}

fn bin_groups(
    bin: &mut recycle::Recycled,
    drive: char,
    samples: &[&Sample],
    absent: Option<(DirectoryId, &HashSet<String>)>,
    observed_at_ms: i64,
) -> Vec<CopyBin> {
    let day = local_day(observed_at_ms);
    let mut result = vec![];
    let mut names = std::collections::HashMap::new();
    for item in &bin.items {
        *names.entry(item.name.to_lowercase()).or_insert(0usize) += 1;
    }
    for area in [Area::Review, Area::Build, Area::Dependencies] {
        let mut row = CopyBin {
            area,
            drive,
            items: 0,
            logical_bytes: Some(0),
            today: None,
            possible_matches: 0,
            partial: bin.partial,
        };
        for item in &mut bin.items {
            if !item.directory || family(&item.name) != Some(area) {
                continue;
            }
            row.items += 1;
            row.logical_bytes = row
                .logical_bytes
                .zip(item.logical_bytes)
                .and_then(|(a, b)| a.checked_add(b));
            if let Some(when) = item.deleted_at_ms
                && when <= observed_at_ms
                && local_day(when) == day
            {
                let today = row.today.get_or_insert(Arrivals {
                    items: 0,
                    logical_bytes: Some(0),
                    first_ms: when,
                    last_ms: when,
                });
                today.items += 1;
                today.first_ms = today.first_ms.min(when);
                today.last_ms = today.last_ms.max(when);
                today.logical_bytes = today
                    .logical_bytes
                    .zip(item.logical_bytes)
                    .and_then(|(a, b)| a.checked_add(b));
            }
            let unique = !bin.partial && names[&item.name.to_lowercase()] == 1;
            let name = fingerprint(&item.name);
            let observed = samples
                .iter()
                .any(|s| s.rows.iter().any(|r| r.name == Some(name)));
            // A newer, partial hook observation supersedes a previous manual match.
            item.possible_match = unique
                && if observed {
                    absent.is_some_and(|(parent, unseen)| {
                        unseen.contains(&item.name) && plausible(item, parent, samples)
                    })
                } else {
                    item.possible_match
                };
            if item.possible_match {
                row.possible_matches += 1
            }
        }
        if row.items > 0 {
            result.push(row)
        }
    }
    result
}

pub(super) fn recycled(
    root: &Path,
    bin: &mut recycle::Recycled,
    samples: &[&Sample],
    observed_at_ms: i64,
    progress: &Progress,
) -> Vec<CopyBin> {
    let Some(drive) = folders::drive(root) else {
        return vec![];
    };
    let watch: HashSet<_> = bin
        .items
        .iter()
        .filter(|i| i.directory && family(&i.name).is_some())
        .map(|i| i.name.clone())
        .collect();
    if watch.is_empty() {
        return vec![];
    }
    let listing = if !bin.partial
        && samples
            .iter()
            .any(|s| s.rows.iter().any(|r| r.area.temporary()))
    {
        discovery::list(root, progress, watch, false)
            .ok()
            .filter(|l| !l.truncated)
    } else {
        None
    };
    bin_groups(
        bin,
        drive,
        samples,
        listing.as_ref().map(|l| (l.parent, &l.unseen)),
        observed_at_ms,
    )
}

#[derive(Serialize)]
struct Change {
    #[serde(skip)]
    id: DirectoryId,
    area: Area,
    label: &'static str,
    drive: char,
    as_of_ms: i64,
    since_ms: Option<i64>,
    previous_allocated_bytes: Option<u64>,
    allocated_bytes: u64,
    change_bytes: Option<i128>,
    state: &'static str,
    protected: bool,
}

#[derive(Serialize)]
struct Copies {
    area: Area,
    label: &'static str,
    drive: char,
    seen_today: usize,
    sampled_now: usize,
    sampled_allocated_bytes: u64,
    protected: bool,
    recycled_items: usize,
    recycled_logical_bytes: Option<u64>,
    recycled_today: Option<Arrivals>,
    possible_matches: usize,
    partial: bool,
}

#[derive(Serialize)]
struct Interval {
    run_id: Uuid,
    source: Source,
    from_ms: i64,
    to_ms: i64,
    free_change_bytes: Option<i128>,
    limited: bool,
    locations: Vec<Change>,
}

#[derive(Serialize)]
struct Advice {
    area: Option<Area>,
    label: String,
    drive: char,
    bytes: u64,
    basis: &'static str,
    change_bytes: Option<i128>,
    risk: &'static str,
    note: String,
    action: &'static str,
}

#[derive(Serialize)]
pub(in crate::space) struct Today {
    day: String,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
    observations: usize,
    preview: bool,
    started: usize,
    finished: usize,
    latest_pair: Option<Interval>,
    system_drive: Option<char>,
    free_change_bytes: Option<i128>,
    limited: bool,
    trimmed: bool,
    bin_complete: bool,
    locations: Vec<Change>,
    copies: Vec<Copies>,
    suggestions: Vec<Advice>,
}

fn interval(samples: &[&Sample]) -> Option<Interval> {
    for end in samples.iter().rev().filter(|s| s.phase == Phase::End) {
        let Some(start) = samples.iter().rev().find(|s| {
            s.phase == Phase::Start
                && s.run_id == end.run_id
                && s.source == end.source
                && s.time <= end.time
        }) else {
            continue;
        };
        return Some(Interval {
            run_id: end.run_id?,
            source: end.source?,
            from_ms: start.time,
            to_ms: end.time,
            free_change_bytes: (start.drive == end.drive && start.serial == end.serial)
                .then(|| diff(end.free, start.free)),
            limited: start.limited || end.limited,
            locations: changes(&[start, end])
                .into_iter()
                .filter(|c| c.change_bytes.is_some_and(|v| v != 0))
                .collect(),
        });
    }
    None
}

fn changes(day: &[&Sample]) -> Vec<Change> {
    let Some(end) = day.last() else {
        return vec![];
    };
    let mut rows = vec![];
    let mut areas = HashSet::new();
    for (i, sample) in day.iter().enumerate().rev() {
        for last in sample
            .rows
            .iter()
            .filter(|r| !r.area.temporary() && areas.insert(r.area))
        {
            let prior = || {
                day[..i].iter().filter_map(|s| {
                    s.rows
                        .iter()
                        .find(|r| r.area == last.area)
                        .map(|r| (s.time, r))
                })
            };
            let prev = prior().find(|(_, r)| r.exact()).or_else(|| prior().next());
            let (state, before) = match prev {
                _ if i + 1 < day.len() => ("not_sampled", None),
                _ if !last.complete => ("partial", None),
                _ if last.shared => ("shared", None),
                None => ("first_seen", None),
                _ if prior().any(|(_, r)| r.id != last.id || r.drive != last.drive) => {
                    ("replaced", None)
                }
                Some((_, r)) if !r.exact() => ("no_baseline", None),
                Some((time, _)) if time >= end.time => ("no_baseline", None),
                Some((_, r)) => ("comparable", Some(r.bytes)),
            };
            rows.push(Change {
                id: last.id,
                area: last.area,
                label: last.area.label(),
                drive: last.drive,
                as_of_ms: sample.time,
                since_ms: prev.map(|(t, _)| t),
                previous_allocated_bytes: before,
                allocated_bytes: last.bytes,
                change_bytes: before.map(|b| diff(last.bytes, b)),
                state,
                protected: last.protected,
            });
        }
    }
    rows.sort_by_key(|r| Reverse((r.change_bytes.unwrap_or(0).max(0), r.allocated_bytes)));
    rows
}

fn copies(day: &[&Sample], bins: &[CopyBin]) -> Vec<Copies> {
    let mut result = vec![];
    for area in [Area::Review, Area::Build, Area::Dependencies] {
        let mut drives: Vec<_> = day
            .iter()
            .flat_map(|s| &s.rows)
            .filter(|r| r.area == area)
            .map(|r| r.drive)
            .chain(bins.iter().filter(|b| b.area == area).map(|b| b.drive))
            .collect();
        drives.sort_unstable();
        drives.dedup();
        for drive in drives {
            let select = |r: &&Reading| r.area == area && r.drive == drive;
            let seen: HashSet<_> = day
                .iter()
                .flat_map(|s| &s.rows)
                .filter(select)
                .map(|r| r.id)
                .collect();
            let current: Vec<_> = day
                .last()
                .into_iter()
                .flat_map(|s| &s.rows)
                .filter(select)
                .collect();
            let bin = bins.iter().find(|b| b.area == area && b.drive == drive);
            result.push(Copies {
                area,
                drive,
                label: area.label(),
                seen_today: seen.len(),
                sampled_now: current.len(),
                sampled_allocated_bytes: current
                    .iter()
                    .filter(|r| !r.shared)
                    .fold(0u64, |a, r| a.saturating_add(r.bytes)),
                protected: current.iter().any(|r| r.protected || r.shared),
                recycled_items: bin.map_or(0, |b| b.items),
                recycled_logical_bytes: bin.and_then(|b| b.logical_bytes),
                recycled_today: bin.and_then(|b| b.today),
                possible_matches: bin.map_or(0, |b| b.possible_matches),
                partial: bin.is_some_and(|b| b.partial) || current.iter().any(|r| !r.exact()),
            });
        }
    }
    result
}

fn suggest(rows: &[Change], groups: &[Copies], drives: &[VolumeReading], at: i64) -> Vec<Advice> {
    const MIB: u64 = 1 << 20;
    let weight = |bytes: u64| u64::from(bytes.max(1).ilog2().saturating_sub(16)) * 4;
    let mut ranked = vec![];
    for row in rows {
        let growth = row.change_bytes.unwrap_or_default().max(0) as u64;
        if row.state == "not_sampled" || row.allocated_bytes < 64 * MIB && growth < MIB {
            continue;
        }
        let mins = (at.saturating_sub(row.since_ms.unwrap_or(at)) / 60_000).max(1) as u64;
        // Rank, don't extrapolate. The rate weight saturates to keep a
        // single brief write from crowding out large stable occupants.
        let rate = growth / mins;
        let mut score = weight(row.allocated_bytes);
        if growth >= MIB {
            score += 24 + u64::from((rate / 1024).max(1).ilog2().min(16)) * 2;
        }
        let risky = row.protected
            || matches!(row.area, Area::Docker | Area::Codex | Area::Claude)
            || matches!(row.state, "partial" | "shared" | "replaced");
        if risky {
            score = score.saturating_sub(5)
        }
        let note = match row.area {
            Area::Docker => "去 Docker Desktop 核对镜像与卷，保留虚拟盘",
            Area::Claude => "在 Claude 内核对本地环境，保留会话和虚拟盘",
            Area::Codex => "在 Codex 核对旧会话，保留置顶和在用记录",
            _ if risky => "含保护项或未量完，保留目录并复测",
            Area::DockerUpdate | Area::CodeUpdate => "确认更新完成后，通过应用核对旧安装包",
            Area::Node => "等构建结束后复测编译缓存",
            Area::OrcaLogs => "核对 Orca 的日志保留设置",
            _ => "安装结束后用包管理器核对缓存",
        };
        ranked.push((
            score,
            Advice {
                area: Some(row.area),
                label: row.label.into(),
                drive: row.drive,
                bytes: row.allocated_bytes,
                basis: if row.state == "partial" {
                    "lower_bound"
                } else {
                    "allocated"
                },
                change_bytes: row.change_bytes,
                risk: if risky { "keep" } else { "review" },
                note: note.into(),
                action: "discover",
            },
        ));
    }
    for g in groups {
        if g.sampled_allocated_bytes > 0
            && (g.seen_today >= 2 || g.sampled_allocated_bytes >= 32 * MIB)
        {
            ranked.push((
                weight(g.sampled_allocated_bytes) + if g.protected || g.partial { 0 } else { 7 },
                Advice {
                    area: Some(g.area),
                    label: format!("{} · 抽查 {} 份", g.label, g.sampled_now),
                    drive: g.drive,
                    bytes: g.sampled_allocated_bytes,
                    basis: if g.partial {
                        "lower_bound"
                    } else {
                        "allocated"
                    },
                    change_bytes: None,
                    risk: if g.protected || g.partial {
                        "keep"
                    } else {
                        "review"
                    },
                    note: if g.protected || g.partial {
                        "保留原目录，核对源码、共享文件和占用"
                    } else {
                        "核对临时副本是否仍在使用，任务结束后复测"
                    }
                    .into(),
                    action: "discover",
                },
            ))
        }
    }
    for v in drives.iter().filter(|d| d.system) {
        if let Some(b) = v.recycle
            && b.items > 0
        {
            let copies = groups
                .iter()
                .filter(|c| c.drive == v.drive)
                .map(|c| c.recycled_items)
                .sum::<usize>();
            // Repeated large arrivals deserve attention even on first use.
            // Never treat the size of the entire bin as today's increase.
            let recent = groups
                .iter()
                .filter(|g| g.drive == v.drive)
                .filter_map(|g| Some((g.label, g.recycled_today?)))
                .max_by_key(|(_, r)| (r.logical_bytes.unwrap_or_default(), r.items));
            let repeated = recent.is_some_and(|(_, r)| {
                r.items >= 2 && r.logical_bytes.is_some_and(|n| n >= 64 * MIB)
            });
            let note = match recent {
                Some((label, r)) => format!(
                    "今天移入的{}仍有 {} 份{}。先核对再处理",
                    label,
                    r.items,
                    r.logical_bytes
                        .map(|n| format!("，共 {}", size(n)))
                        .unwrap_or_default()
                ),
                None => "仍占原盘。先核对来源，有用的文件请还原".into(),
            };
            ranked.push((
                weight(b.logical_bytes)
                    + if repeated {
                        20
                    } else if copies > 0 {
                        6
                    } else {
                        0
                    },
                Advice {
                    area: None,
                    label: if copies > 0 {
                        format!("回收站 · 含 {} 份开发副本线索", copies)
                    } else {
                        "回收站".into()
                    },
                    drive: v.drive,
                    bytes: b.logical_bytes,
                    basis: "logical",
                    change_bytes: None,
                    risk: "review",
                    note,
                    action: "bin",
                },
            ));
        }
    }
    ranked.sort_by_key(|(score, r)| Reverse((*score, r.bytes)));
    ranked.into_iter().take(3).map(|(_, row)| row).collect()
}

pub(super) fn build(
    samples: &[&Sample],
    report: &Report,
    trimmed_day: Option<&str>,
    preview: bool,
) -> Today {
    let day = local_day(report.observed_at_ms);
    let pts: Vec<_> = samples.iter().copied().filter(|p| p.day == day).collect();
    let locations = changes(&pts);
    let copies = copies(&pts, &report.copy_bin);
    let from = pts.first();
    let to = pts.last();
    let suggestions = suggest(
        &locations,
        &copies,
        &report.drives,
        to.map_or(0, |p| p.time),
    );
    Today {
        trimmed: trimmed_day == Some(&day),
        day,
        preview,
        bin_complete: report.bin_complete,
        from_ms: from.map(|p| p.time),
        to_ms: to.map(|p| p.time),
        observations: pts.len(),
        started: pts.iter().filter(|p| p.phase == Phase::Start).count(),
        finished: pts.iter().filter(|p| p.phase == Phase::End).count(),
        latest_pair: interval(&pts),
        system_drive: to.map(|p| p.drive),
        free_change_bytes: from
            .zip(to)
            .filter(|(a, b)| {
                a.time < b.time
                    && pts
                        .iter()
                        .all(|s| a.serial == s.serial && a.drive == s.drive)
            })
            .map(|(a, b)| diff(b.free, a.free)),
        limited: pts.iter().any(|s| s.limited),
        locations,
        copies,
        suggestions,
    }
}

impl Today {
    pub(in crate::space) fn add_targets(
        &self,
        value: &mut serde_json::Value,
        targets: &mut std::collections::HashMap<Uuid, CacheTarget>,
    ) {
        let Some(local) = sample::local_root() else {
            return;
        };
        let temp = if value["scope"] == "discover" {
            Some(sample::discovery_temp(&local))
        } else {
            sample::temporary_root()
        };
        for (i, row) in self.locations.iter().enumerate() {
            if row.state == "not_sampled" {
                continue;
            }
            let Some(path) = sample::known_path(row.area, &local, temp.as_deref()) else {
                continue;
            };
            if disk::outside_state(&path, &local).ok() != Some(row.id) {
                continue;
            }
            let key = Uuid::new_v4();
            value["today"]["locations"][i]["key"] = serde_json::json!(key);
            targets.insert(key, CacheTarget::fixed(path, row.id));
        }
    }
    pub(in crate::space) fn headline(&self) -> Option<String> {
        if let Some(top) = self.suggestions.first()
            && top.action == "bin"
            && self
                .copies
                .iter()
                .any(|g| g.drive == top.drive && g.recycled_today.is_some())
        {
            return Some(format!(
                "{} 盘回收站 · {}。移入回收站仍占原盘。",
                top.drive, top.note
            ));
        }
        let row = self
            .locations
            .iter()
            .find(|r| r.change_bytes.is_some_and(|v| v > 0))?;
        Some(format!(
            "今日已测位置中，{}{}。盘符余量也会受其他程序影响。",
            row.label,
            delta(row.change_bytes)
        ))
    }
    pub(in crate::space) fn render(&self, details: bool) {
        let clock = |ms: i64| {
            let t = local_time(ms);
            format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
        };
        if self.observations == 0 {
            println!(
                "今日尚无任务读数。运行 taskfoot space --discover 留下起点，或用新版钩子自动记录。"
            );
        } else {
            println!(
                "今日记录    {} · {} 至 {} · {} 次采样{} · 开始 {} 次，结束 {} 次",
                self.day,
                clock(self.from_ms.unwrap()),
                clock(self.to_ms.unwrap()),
                self.observations,
                if self.preview {
                    "（含本次未保存的读数）"
                } else {
                    ""
                },
                self.started,
                self.finished
            );
            if let Some(d) = self.system_drive
                && self.observations > 1
            {
                println!(
                    "采样期间    {d} 盘余量{}，仅比较今天首末读数",
                    delta(self.free_change_bytes)
                );
            } else {
                println!("目前只有一个时间点，下次采样后才能判断增长。");
            }
        }
        if !self.suggestions.is_empty() {
            println!("优先查看")
        }
        for (i, s) in self.suggestions.iter().enumerate() {
            let detail = match s.basis {
                "logical" => "文件内容".to_owned(),
                "lower_bound" => "部分结果".to_owned(),
                _ if s.change_bytes.is_some() => delta(s.change_bytes),
                _ => "当前分配量".to_owned(),
            };
            println!(
                "  {}. {} 盘 · {} · {}（{}）  {} · {}",
                i + 1,
                s.drive,
                s.label,
                size(s.bytes),
                detail,
                if s.risk == "keep" { "保留" } else { "复核" },
                s.note
            )
        }
        if details && !self.locations.is_empty() {
            println!("已测目录    按分配量分别比较，不相加");
            for r in &self.locations {
                let state = match r.state {
                    "not_sampled" => format!("最后见于 {}，本次未测到", clock(r.as_of_ms)),
                    "partial" => "仅部分".into(),
                    "shared" => "含共享文件".into(),
                    "replaced" => "同名目录已换，无法比较".into(),
                    "first_seen" => "首次看到".into(),
                    "no_baseline" => "缺少完整起点".into(),
                    _ => format!(
                        "从 {} 起{}",
                        clock(r.since_ms.unwrap()),
                        delta(r.change_bytes)
                    ),
                };
                println!(
                    "  {} 盘 · {} · {} · {}",
                    r.drive,
                    r.label,
                    size(r.allocated_bytes),
                    state
                )
            }
        }
        if details && let Some(pair) = &self.latest_pair {
            println!(
                "最近一轮    {} · {} 至 {} · 同期系统盘余量{}",
                crate::ledger::source(pair.source),
                clock(pair.from_ms),
                clock(pair.to_ms),
                delta(pair.free_change_bytes)
            );
            for row in &pair.locations {
                println!(
                    "  {} 盘 · {}{}",
                    row.drive,
                    row.label,
                    delta(row.change_bytes)
                );
            }
            println!(
                "  只能说明同时发生。查看专用目录用 taskfoot bill {}",
                pair.run_id
            );
        }
        for g in &self.copies {
            if let Some(r) = g.recycled_today {
                let when = if r.first_ms == r.last_ms {
                    clock(r.first_ms)
                } else {
                    format!("{} 至 {}", clock(r.first_ms), clock(r.last_ms))
                };
                println!(
                    "  {} 盘 · {} · 今天 {} 移入且仍在回收站的有 {} 份{}，不代表新增占用",
                    g.drive,
                    g.label,
                    when,
                    r.items,
                    r.logical_bytes
                        .map(|n| format!(" · {} 文件内容", size(n)))
                        .unwrap_or_default()
                );
            }
            if self.observations == 0 {
                println!(
                    "  {} 盘 · {} · 回收站已见 {} 份{} · 今日尚未采样",
                    g.drive,
                    g.label,
                    g.recycled_items,
                    g.recycled_logical_bytes
                        .map(|n| format!(" · {} 文件内容", size(n)))
                        .unwrap_or_default()
                );
                continue;
            }
            println!(
                "  {} 盘 · {} · 今日见过 {} 个目录 · 最近抽查 {} 份{} · 回收站{} {} 份{} · 可能对应 {} 份",
                g.drive,
                g.label,
                g.seen_today,
                g.sampled_now,
                if g.sampled_now == 0 {
                    String::new()
                } else {
                    format!(
                        "（{}{}）",
                        if g.partial { "已计 " } else { "" },
                        size(g.sampled_allocated_bytes)
                    )
                },
                if !self.bin_complete { "已见" } else { "" },
                g.recycled_items,
                g.recycled_logical_bytes
                    .map(|n| format!(" · {} 文件内容", size(n)))
                    .unwrap_or_default(),
                g.possible_matches
            )
        }
        if !self.bin_complete {
            println!("  临时目录的回收站来源未能完整核对。")
        }
        if self.limited || self.trimmed {
            println!("  采样有上限，仅比较完整且身份一致的读数。")
        }
    }
}
