use super::{
    Budget, Directories, DirectoryTrend, Disk, FileRanking, Serialize, Summary, Trace, Usage, Uuid,
    analysis::delta, disk, disk_sample, io, ledger, store,
};
use crate::{
    failure,
    ledger::Source,
    report::size,
    timeline::{self, Row},
};
use std::{fmt::Write as _, io::Write as _};

#[derive(Serialize)]
pub struct Resources {
    pub schema_version: u32,
    pub run_id: Uuid,
    pub source: Source,
    pub label: String,
    pub complete: bool,
    pub collecting: bool,
    pub peak_commit_bytes: Option<u64>,
    pub remaining_at_grace: Option<usize>,
    pub recorded_temp: Option<ledger::Usage>,
    pub recorded_work: Option<ledger::Usage>,
    pub holds: Vec<String>,
    pub trace: Option<Trace>,
    pub summary: Option<Summary>,
    pub current: Option<Disk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_ranking: Option<FileRanking>,
    pub logical_delta_bytes: Option<i128>,
    pub allocated_delta_bytes: Option<i128>,
    pub temp_delta_bytes: Option<i128>,
    pub work_delta_bytes: Option<i128>,
    pub directory_delta: Option<Directories<Usage<i128>>>,
    pub warnings: Vec<String>,
}

fn remeasure(
    h: &store::History,
    source: Source,
    turns: bool,
    progress: Option<&disk::Progress>,
    ranking: Option<&mut FileRanking>,
) -> io::Result<Disk> {
    let (owner, registered) = ledger::observation_owner(h, source, turns)?;
    let dir = store::checked(&owner.start)?;
    let ids = [owner.start.data_id(), owner.start.temp, registered.work];
    let data = owner.start.pin_data(&dir)?;
    Ok(disk_sample(
        data.path(),
        ids,
        Budget::default(),
        progress,
        ranking,
    ))
}

pub fn inspect(id: Uuid, now: bool, progress: Option<&disk::Progress>) -> io::Result<Resources> {
    inspect_with_files(id, now, None, progress)
}

fn inspect_with_files(
    id: Uuid,
    now: bool,
    top: Option<usize>,
    progress: Option<&disk::Progress>,
) -> io::Result<Resources> {
    let h = store::load(id)?;
    let row = timeline::row(&h)?;
    for_history(&h, &row, now, progress, top)
}

pub(crate) fn for_history(
    h: &store::History,
    row: &Row,
    now: bool,
    progress: Option<&disk::Progress>,
    top: Option<usize>,
) -> io::Result<Resources> {
    if h.start.started_at != row.started_at || h.start.label != row.label {
        return Err(ledger::invalid());
    }
    let (trace, collecting) = if row.source == Source::Command {
        match super::load(h)? {
            Some(saved) => (Some(saved), false),
            None => match super::live::active(h) {
                Some(channel) => (super::live::read(h, &channel), true),
                None => (None, false),
            },
        }
    } else {
        (None, false)
    };
    let summary = trace.as_ref().map(Trace::summary);
    let mut file_ranking = top.map(|limit| FileRanking {
        limit,
        order: "allocated_bytes",
        files: None,
    });
    let current = now.then(|| {
        remeasure(
            h,
            row.source,
            row.codex_turns,
            progress,
            file_ranking.as_mut(),
        )
        .unwrap_or_else(|_| Disk::unknown("unverified_registration"))
    });
    let mut warnings = std::collections::BTreeSet::new();
    if row.source != Source::Command {
        warnings.insert("observer_only".to_owned());
    }
    if collecting {
        warnings.insert("collecting".to_owned());
    }
    if let Some(t) = &trace {
        if t.sampler_failed {
            warnings.insert("sampler_failed".to_owned());
        }
        if t.coarsened {
            warnings.insert("coarsened".to_owned());
        }
        for p in &t.points {
            match p.memory.as_ref() {
                None => {
                    warnings.insert("memory_unavailable".into());
                }
                Some(m) if !m.complete() => {
                    warnings.insert("partial_memory".into());
                }
                _ => {}
            }
            warnings.extend(p.disk.warnings.iter().cloned());
        }
    } else if !collecting {
        warnings.insert("no_samples".to_owned());
    }
    if let Some(d) = &current {
        warnings.extend(d.warnings.iter().cloned());
    }
    let complete =
        trace.as_ref().is_some_and(Trace::complete) && current.as_ref().is_none_or(Disk::complete);
    let endpoints = trace
        .as_ref()
        .filter(|t| row.source == Source::Command && !t.provisional)
        .and_then(|t| t.points.last())
        .map(|p| &p.disk)
        .zip(current.as_ref());
    let compare = |get: fn(&Disk) -> Option<u64>| {
        let (before, after) = endpoints?;
        delta(get(before), get(after))
    };
    Ok(Resources {
        schema_version: 1,
        run_id: row.run_id,
        label: row.label.clone(),
        source: row.source,
        peak_commit_bytes: row.peak_commit_bytes,
        remaining_at_grace: row.remaining,
        recorded_temp: row.temp.clone(),
        recorded_work: row.work.clone(),
        complete,
        collecting,
        logical_delta_bytes: compare(|d| d.logical_bytes),
        allocated_delta_bytes: compare(|d| d.allocated_bytes),
        temp_delta_bytes: compare(|d| d.temp_bytes),
        work_delta_bytes: compare(|d| d.work_bytes),
        directory_delta: endpoints.and_then(|(a, b)| Some(a.breakdown?.change(&b.breakdown?))),
        trace,
        summary,
        current,
        file_ranking,
        holds: row.holds.clone(),
        warnings: warnings.into_iter().collect(),
    })
}

pub fn warning(code: &str) -> &str {
    match code {
        "collecting" => "正在采样，仅显示最近读数，结束前请保留任务目录",
        "disk_backoff" => "磁盘采样达到预算，暂停重复扫描 30 秒，进程采样继续",
        "scan_failed" => "未能取得目录读数",
        "no_samples" => "没有进程采样记录，无法判断内存走势",
        "partial_memory" => "部分读数缺失或进程数超过 64，合计未知",
        "memory_unavailable" => "无法核实作业成员或进程读数",
        "sampler_failed" => "采样中断，部分时段缺失",
        "coarsened" => "长任务的早期样本已抽稀",
        "observer_only" => "宿主事件仅登记目录，无法确认单次任务的写入者或进程归属",
        "linked_storage" => "含硬链接，两目录合并去重，无法独立分摊",
        "unverified_registration" => "目录登记无法核实，未复测",
        "allocation_unavailable" => "无法获取完整的 NTFS 分配量",
        "cancelled" => "用户取消了复测",
        _ => ledger::explain(code),
    }
}
fn amount(v: Option<u64>) -> String {
    v.map(size).unwrap_or_else(|| "未知".into())
}
fn change(v: Option<i128>) -> String {
    match v {
        None => "不可比较".into(),
        Some(0) => "无变化".into(),
        Some(n) if n > 0 => format!("增加 {}", size(n as u64)),
        Some(n) => format!("减少 {}", size(n.unsigned_abs() as u64)),
    }
}
fn count(v: Option<usize>) -> String {
    v.map(|n| format!("{n} 个"))
        .unwrap_or_else(|| "未知".into())
}
fn storage(d: &Disk) -> String {
    format!(
        "文件 {} · NTFS 分配 {} · 临时 {} · 工作 {}",
        amount(d.logical_bytes),
        amount(d.allocated_bytes),
        amount(d.temp_bytes),
        amount(d.work_bytes)
    )
}
fn composition(s: &mut String, dirs: &Directories<Usage<u64>>) {
    for (name, row) in [("临时 tmp", &dirs.temp), ("工作 work", &dirs.work)] {
        if row.file_count == 0 {
            continue;
        }
        let _ = write!(
            s,
            "  {name}    {} 个文件 · NTFS 分配 {}",
            row.file_count,
            amount(row.allocated_bytes)
        );
        for (label, bytes) in [
            ("依赖", row.dependency_bytes),
            ("归档", row.archive_bytes),
            ("保护", row.protected_bytes),
            ("其他", row.other_bytes),
        ] {
            if bytes > 0 {
                let _ = write!(s, " · {label} {}", size(bytes));
            }
        }
        s.push('\n');
    }
}

fn difference(row: &Usage<i128>) -> String {
    let mut line = format!(
        "文件 {} · NTFS 分配 {}",
        change(Some(row.logical_bytes)),
        change(row.allocated_bytes)
    );
    if row.file_count != 0 {
        let _ = write!(line, " · 文件数 {:+}", row.file_count);
    }
    for (label, bytes) in [
        ("依赖", row.dependency_bytes),
        ("归档", row.archive_bytes),
        ("保护", row.protected_bytes),
        ("其他", row.other_bytes),
    ] {
        if bytes != 0 {
            let _ = write!(line, " · {label}{}", change(Some(bytes)));
        }
    }
    line
}

fn directory_changes(s: &mut String, dirs: &Directories<Usage<i128>>) {
    for (name, row) in [("临时 tmp", &dirs.temp), ("工作 work", &dirs.work)] {
        if row.file_count != 0
            || row.allocated_bytes.is_some_and(|v| v != 0)
            || [
                row.dependency_bytes,
                row.archive_bytes,
                row.protected_bytes,
                row.other_bytes,
            ]
            .iter()
            .any(|&v| v != 0)
        {
            let _ = writeln!(s, "  {name}    {}", difference(row));
        }
    }
}

fn growth_intervals(s: &mut String, trends: &Directories<DirectoryTrend>) {
    for (name, trend) in [("临时 tmp", &trends.temp), ("工作 work", &trends.work)] {
        let file = trend.largest_file_growth.as_ref();
        let allocation = trend.largest_allocation_growth.as_ref();
        let same = file
            .zip(allocation)
            .is_some_and(|(a, b)| a.from_ms == b.from_ms && a.to_ms == b.to_ms);
        for (label, interval) in [
            (if same { "文件和分配" } else { "文件" }, file),
            ("分配", allocation.filter(|_| !same)),
        ] {
            if let Some(i) = interval {
                let _ = writeln!(
                    s,
                    "  {name} {label}增量最大    启动后 {:.1}–{:.1} 秒 · {}",
                    i.from_ms as f64 / 1000.,
                    i.to_ms as f64 / 1000.,
                    difference(&i.change)
                );
            }
        }
    }
}

fn render_ranking(s: &mut String, ranking: &FileRanking) {
    let Some(files) = &ranking.files else {
        s.push_str("文件排行不可用    登记目录或 NTFS 分配量未能完整核实。\n");
        return;
    };
    let _ = writeln!(
        s,
        "当前文件    按 NTFS 分配量取前 {} 项 · 隐藏保护项和硬链接",
        ranking.limit
    );
    if files.is_empty() {
        s.push_str("  没有符合排行条件的文件。\n");
    }
    for (i, f) in files.iter().enumerate() {
        let category = match f.kind {
            "dependency" => "依赖",
            "archive" => "归档",
            _ => "其他",
        };
        let _ = writeln!(
            s,
            "  {}. {}    分配 {} · 文件 {} · {}    {}",
            i + 1,
            f.path,
            size(f.allocated_bytes),
            size(f.logical_bytes),
            category,
            f.modified_at.as_deref().unwrap_or("时间未知")
        );
    }
    s.push_str("文件名仅供定位，归档可能含唯一成果。排行不能证明文件由本任务写入或可以删除。\n");
}

pub fn render(data: &Resources) -> String {
    let mut s = format!(
        "{}  ·  {}  ·  {}\n",
        data.label,
        ledger::source(data.source),
        data.run_id
    );
    if data.collecting && data.trace.is_none() {
        s.push_str("正在等待采样读数，暂时无法判断内存走势。\n");
    } else if data.collecting {
        s.push_str("采样进行中，以下为该任务最近一次可用的预览。\n");
    }
    if data.source == Source::Command
        && !(data.collecting && data.trace.is_none())
        && data
            .summary
            .as_ref()
            .is_none_or(|a| a.last_after_ms.is_some())
    {
        let when = data
            .summary
            .as_ref()
            .and_then(|a| a.last_after_ms)
            .map_or_else(
                || "观测时刻未知".to_owned(),
                |ms| {
                    if ms == 0 {
                        "根命令退出时".to_owned()
                    } else {
                        format!("根命令退出约 {:.1} 秒后", ms as f64 / 1000.)
                    }
                },
            );
        let _ = writeln!(
            s,
            "作业快照    峰值提交 {} · {when}仍运行 {}",
            amount(data.peak_commit_bytes),
            count(data.remaining_at_grace)
        );
    }
    if let (Some(t), Some(a)) = (&data.trace, &data.summary) {
        let last = t.points.last().expect("validated trace");
        let when = if let Some(ms) = a.last_after_ms {
            format!("退出后 {:.1} 秒", ms as f64 / 1000.)
        } else {
            format!("启动后 {:.1} 秒", last.offset_ms as f64 / 1000.)
        };
        let _ = writeln!(
            s,
            "末次观测    {when} · 仍运行 {} · 私有提交 {} · 工作集合计 {}",
            count(a.last_process_count),
            amount(a.last_private_bytes),
            amount(a.last_working_set_sum_bytes)
        );
        let _ = writeln!(s, "目录留存    {}", storage(&last.disk));
        if let Some(dirs) = &last.disk.breakdown {
            composition(&mut s, dirs);
        }
        if a.samples > 1 {
            let _ = writeln!(
                s,
                "目录采样最高    文件 {} · NTFS 分配 {}（仅计有效读数）",
                amount(a.max_sampled_logical_bytes),
                amount(a.max_sampled_allocated_bytes)
            );
        }
        if a.signals.len() > 1 {
            let _ = writeln!(
                s,
                "采样最高    同时运行 {} · 私有提交合计 {} · 工作集合计 {}（各自最高值）",
                count(a.max_sampled_process_count),
                amount(a.max_sampled_private_bytes),
                amount(a.max_sampled_working_set_sum_bytes)
            );
        }
        if a.samples > a.post_samples {
            let _ = writeln!(
                s,
                "首末采样    文件 {} · NTFS 分配 {}",
                change(a.observed_logical_delta_bytes),
                change(a.observed_allocated_delta_bytes)
            );
            if let Some(dirs) = &a.observed_directory_delta {
                directory_changes(&mut s, dirs);
            }
        }
        if a.post_samples > 1 {
            let _ = writeln!(
                s,
                "退出后变化  文件 {} · NTFS 分配 {}",
                change(a.post_logical_delta_bytes),
                change(a.post_allocated_delta_bytes)
            );
            if let Some(dirs) = &a.post_directory_delta {
                directory_changes(&mut s, dirs);
            }
        }
        if let Some(trends) = &a.directory_trends {
            growth_intervals(&mut s, trends);
        }
        if a.growing_at_end > 0 {
            let _ = writeln!(
                s,
                "建议排查    {} 个进程在末次采样时仍持续增长。缓存和正常工作也可能引起增长。",
                a.growing_at_end
            );
        }
        if a.rising_floor_at_end > 0 {
            let _ = writeln!(
                s,
                "建议排查    {} 个进程分段最低私有提交逐步抬升，建议复现后对比。",
                a.rising_floor_at_end
            );
        }
        if a.slow_rise_at_end > 0 {
            let _ = writeln!(
                s,
                "建议复查    {} 个进程的私有提交最低值和中位数都在缓慢抬升。请重复同一负载观察是否回落。",
                a.slow_rise_at_end
            );
        }
        if a.high_plateau_at_end > 0 {
            let _ = writeln!(
                s,
                "高位趋稳    {} 个进程已停止连续增长。请核对缓存预热和任务结束时的读数。",
                a.high_plateau_at_end
            );
        }
        for p in a.signals.iter().take(12) {
            let state = match p.present_at_end {
                Some(true) => "末次仍在",
                Some(false) => "末次已离开作业",
                None => "末次状态未知",
            };
            let _ = writeln!(
                s,
                "  {}  PID {}  #{} · {} · {} · {} 次 · 私有提交 {} → {}",
                p.name.as_deref().unwrap_or("未知进程"),
                p.pid,
                p.instance,
                state,
                p.label(),
                p.samples,
                size(p.first_bytes),
                size(p.last_bytes)
            );
            if let (Some(bytes), Some(ms)) = (p.growth_bytes, p.growth_span_ms) {
                let _ = writeln!(
                    s,
                    "    同一进程在 {:.1} 秒内连续增加 {}",
                    ms as f64 / 1000.,
                    size(bytes)
                );
            }
            if let Some(r) = &p.recent_rise
                && r.after_samples > 0
            {
                let _ = writeln!(
                    s,
                    "    启动后 {:.1}–{:.1} 秒连续增长    {} → {} · 随后 {} 次读数，末次较增长前{}",
                    r.from_ms as f64 / 1000.,
                    r.to_ms as f64 / 1000.,
                    size(r.from_bytes),
                    size(r.to_bytes),
                    r.after_samples,
                    change(delta(Some(r.from_bytes), Some(p.last_bytes)))
                );
            }
            if let Some(e) = &p.floor_rise {
                let _ = writeln!(
                    s,
                    "    最近 {:.1} 秒的分段最低值    {}",
                    e.span_ms as f64 / 1000.,
                    e.minima_bytes.map(size).join(" → ")
                );
            }
            if let Some(e) = &p.slow_rise {
                let _ = writeln!(
                    s,
                    "    最近 {:.1} 秒分段最低值    {}\n                    中位数    {}",
                    e.span_ms as f64 / 1000.,
                    e.minima_bytes.map(size).join(" → "),
                    e.medians_bytes.map(size).join(" → ")
                );
            }
        }
        if a.signals.len() > 12 {
            s.push_str("  仅列前 12 个进程。完整采样见 --json。\n")
        }
        let _ = writeln!(
            s,
            "\n采样时点       进程       私有提交       工作集合计       目录文件       NTFS 分配"
        );
        for p in &t.points {
            let m = p.memory.as_ref();
            let _ = writeln!(
                s,
                "{}{:.1}s    {}    {}    {}    {}    {}",
                if p.after_exit {
                    "退出后 +"
                } else {
                    "启动后 +"
                },
                p.offset_ms as f64 / 1000.,
                count(m.map(|m| m.process_count)),
                amount(m.and_then(|m| m.private_bytes)),
                amount(m.and_then(|m| m.working_set_sum_bytes)),
                amount(p.disk.logical_bytes),
                amount(p.disk.allocated_bytes)
            );
        }
        let rule = &a.growth_rule;
        let _ = writeln!(
            s,
            "\n判断依据    同一进程私有提交连续增加至少 {} 次，每次至少 {}，累计至少 {}，跨度至少 {:.1} 秒。",
            rule.consecutive_steps,
            size(rule.min_step_bytes),
            size(rule.min_growth_bytes),
            rule.min_duration_ms as f64 / 1000.
        );
        let _ = writeln!(
            s,
            "低位抬升    最近 {} 组连续读数，每组 {} 次，总跨度至少 {} 秒。分组最低值每组至少增加 {}，累计至少 {}。",
            rule.floor_groups,
            rule.samples_per_group,
            rule.min_floor_duration_ms / 1000,
            size(rule.min_floor_step_bytes),
            size(rule.min_growth_bytes)
        );
        if a.signals.iter().any(|v| v.recent_rise.is_some()) {
            let _ = writeln!(
                s,
                "高位趋稳    连续增长后再观察至少 {} 次，跨度至少 {:.1} 秒，含增长终点在内的极差小于 {}。",
                rule.plateau_followup_samples,
                rule.min_plateau_duration_ms as f64 / 1000.,
                size(rule.plateau_range_below_bytes)
            );
        }
        if a.samples >= rule.floor_groups * rule.slow_samples_per_group {
            let _ = writeln!(
                s,
                "缓慢抬升    连续 {} 组，每组 {} 次，跨度至少 {} 秒。最低值与中位数都须逐组增加至少 {}，首末组相差至少 {}。",
                rule.floor_groups,
                rule.slow_samples_per_group,
                rule.min_slow_duration_ms / 1000,
                size(rule.min_slow_step_bytes),
                size(rule.min_slow_growth_bytes)
            );
        }
        s.push_str(
            "分组判断要求相邻间隔不超过观察跨度的四分之一。上述趋势是排查线索，不能据此确认内存泄漏。工作集合计可能重复计算共享页。\n",
        );
    } else {
        let _ = writeln!(
            s,
            "历史快照    临时 {} · 工作 {}",
            ledger::amount(data.recorded_temp.as_ref()),
            ledger::amount(data.recorded_work.as_ref())
        );
    }
    if let Some(d) = &data.current {
        let _ = writeln!(s, "本次复测    {}", storage(d));
        if let Some(dirs) = &d.breakdown {
            composition(&mut s, dirs);
        }
        let _ = writeln!(
            s,
            "相对末次    文件 {} · NTFS 分配 {}",
            change(data.logical_delta_bytes),
            change(data.allocated_delta_bytes)
        );
        if let Some(dirs) = &data.directory_delta {
            directory_changes(&mut s, dirs);
        } else if data.temp_delta_bytes.is_some() && data.work_delta_bytes.is_some() {
            let _ = writeln!(
                s,
                "分目录变化  临时 {} · 工作 {}",
                change(data.temp_delta_bytes),
                change(data.work_delta_bytes)
            );
        }
    }
    if let Some(ranking) = &data.file_ranking {
        render_ranking(&mut s, ranking);
    }
    for w in &data.warnings {
        let _ = writeln!(s, "提示        {}", warning(w));
    }
    if let Some(h) = data.holds.first() {
        let _ = writeln!(s, "原始保护    {}", ledger::explain(h));
    }
    s.push_str("范围仅含登记的 tmp 与 work。数值变化不代表可释放空间。进程均为历史快照。\n");
    s
}
pub(crate) fn run(id: Uuid, now: bool, top: Option<usize>, json: bool) -> i32 {
    let Ok(data) = inspect_with_files(id, now, top, None) else {
        return failure(
            json,
            3,
            "invalid_history",
            "任务记录缺失或采样数据无法核实，未按历史 PID 查询进程。",
        );
    };
    let mut out = io::stdout().lock();
    let ok = if json {
        serde_json::to_writer(&mut out, &data).is_ok() && writeln!(out).is_ok()
    } else {
        out.write_all(render(&data).as_bytes()).is_ok()
    };
    if ok && data.complete { 0 } else { 4 }
}
