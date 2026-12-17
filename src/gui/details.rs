use super::{
    model::*,
    records::{elapsed, label, usage},
    view::moment,
};
use std::fmt::Write;
use taskfoot::{
    desktop::{self, explain},
    disk,
};

pub fn copy(m: &Model) -> Option<String> {
    match m.page {
        Page::Scan => {
            let s = m.snapshot.as_ref()?;
            let name = &s.data.space.get(s.current()?)?.path;
            if !disk::valid_location(name) {
                return None;
            }
            Some(s.path.join(name).to_str()?.into())
        }
        Page::History => Some(m.selected_task()?.run_id.to_string()),
        Page::Plan => Some(m.plan.as_ref()?.id.to_string()),
        Page::Vault => Some(
            m.vault
                .as_ref()?
                .entries
                .get(m.vault_cursor.selected)?
                .0
                .to_string(),
        ),
        Page::Guide => None,
    }
}
pub fn message(m: &Model, action: Action) -> Option<(&'static str, String)> {
    let (title, text) = evidence(m, action)?;
    if m.masked
        && m.page == Page::Scan
        && let Some(s) = &m.snapshot
        && let Some(suffix) = text.strip_prefix(s.path.to_str()?)
    {
        return Some((title, format!("（已隐藏路径）{suffix}")));
    }
    Some((title, text))
}
fn evidence(m: &Model, action: Action) -> Option<(&'static str, String)> {
    if action == Action::Changes {
        let s = m.snapshot.as_ref()?;
        let d = s.difference.as_ref()?;
        let mut out = format!("{}\n\n", s.path.display());
        if let Some(reason) = d.reason {
            out.push_str(reason);
            out.push_str("\n无法比较目录变化，请以本次扫描为准。");
        } else {
            let _ = writeln!(
                out,
                "与同一窗口内上次扫描相比\n文件长度  {}    NTFS 分配量  {}\n",
                delta(d.total),
                delta(d.allocated)
            );
            let mut found = 0;
            for (row, line) in s
                .data
                .space
                .iter()
                .zip(&d.rows)
                .filter(|(_, line)| line.changed)
            {
                if found == 0 {
                    out.push_str("两种排行中可核对的变化\n");
                }
                let _ = writeln!(out, "{}\n  {}", row.path, line.detail);
                found += 1;
            }
            if found == 0 {
                out.push_str("两次排行中未发现可确认的单处变化。\n");
            }
            if d.unmatched > 0 {
                let _ = writeln!(
                    out,
                    "\n上次有 {} 处身份未出现在本次保留的排行中。可能已移走、改名或跌出排行，不能推断已删除。",
                    d.unmatched
                );
            }
            out.push_str("\n总量涵盖完整扫描。单处只对比两次排行中收录的位置，同名替换、改名和共享硬链接不计算单处增减。文件内容未经比对，目录减少不能证明磁盘已释放。");
        }
        return Some(("本次变化", out));
    }
    if action == Action::Coverage {
        return Some(("扫描范围与遗漏", m.snapshot.as_ref()?.coverage()));
    }
    match m.page {
        Page::Scan => Some(("位置详情与判断依据", location(m.snapshot.as_ref()?)?)),
        _ => None,
    }
}
pub fn delta(value: Option<i128>) -> String {
    match value {
        Some(0) => "未变".into(),
        Some(n) if n > 0 => format!("减少 {}", size(n as u64)),
        Some(n) => format!("增加 {}", size(n.unsigned_abs() as u64)),
        None => "无法比较".into(),
    }
}
fn location(s: &Snapshot) -> Option<String> {
    let i = s.current()?;
    let row = s.data.space.get(i)?;
    let probe = s.probes[i].as_ref();
    let busy = probe.is_some_and(|p| p.busy_files > 0);
    let mut out = format!(
        "{}\n最近修改  {}    ·    共 {} 个文件\n\n{}\n",
        s.path.join(&row.path).display(),
        moment(row.modified_at.as_deref()),
        count(row.file_count as usize),
        desktop::guidance(row, busy)
    );
    if let Some(line) = s.change(i) {
        let _ = writeln!(out, "与上次扫描相比    {}", line.detail);
    }
    if !s.data.scan.complete {
        out.push_str("本次扫描有遗漏，下列数据只代表已观察部分。\n")
    }
    let _ = writeln!(
        out,
        "\n空间构成\n文件长度  {}（{} 字节）    ·    NTFS 分配量  {}\n值得复核  {}    ·    受保护  {}    ·    未分类  {}",
        size(row.logical_bytes()),
        row.logical_bytes(),
        amount(row.allocated_bytes),
        size(row.review_bytes()),
        size(row.protected_bytes()),
        size(row.other_bytes())
    );
    if row.dependency_bytes > 0 {
        let _ = writeln!(
            out,
            "依赖目录  {}    按最外层 node_modules 归组，尚未验证能否重装。",
            size(row.dependency_bytes)
        );
    }
    if row.archive_bytes > 0 {
        let _ = writeln!(
            out,
            "大归档  {}    至少 64 MiB，可能包含唯一成果。",
            size(row.archive_bytes)
        );
    }
    if !row.protected_by_reason.is_empty() {
        out.push_str("\n保护原因\n");
    }
    for (key, n) in &row.protected_by_reason {
        let _ = writeln!(out, "{}    {}", explain(key), size(*n));
    }
    if !row.other_types.is_empty() {
        out.push_str("\n未分类文件的类型线索\n");
    }
    for t in &row.other_types {
        let _ = writeln!(
            out,
            "{}    {} 个    {}    单个最大 {}",
            t.kind.label(),
            count(t.files as usize),
            size(t.bytes),
            size(t.largest_bytes)
        );
    }
    if let Some(group) = s.data.review_groups.iter().find(|v| v.path == row.path)
        && let Some(f) = &group.largest_finding
    {
        let _ = writeln!(out, "\n最大复核项\n{}    {}", f.path, size(f.bytes));
    }
    let mut others = s
        .data
        .other_files
        .iter()
        .filter(|f| f.path.split('/').next() == Some(row.path.as_str()))
        .take(5)
        .peekable();
    if others.peek().is_some() {
        out.push_str("\n未分类示例（来自全局大文件排行，最多 5 个）\n");
        for f in others {
            let _ = writeln!(out, "{}    {}    {}", f.path, size(f.bytes), f.kind.label());
        }
    }
    out.push_str("\n占用检查\n");
    if let Some(p) = probe {
        let _ = writeln!(
            out,
            "{}    检查 {} 条路径，发现 {} 条共享冲突。",
            explain(p.sharing()),
            p.checked_paths,
            p.busy_files
        );
        for path in &p.busy_examples {
            let _ = writeln!(out, "  {path}");
        }
        for code in &p.warnings {
            let _ = writeln!(out, "{}", explain(code));
        }
    } else {
        out.push_str("尚未检查。选中此位置后可单独检查文件共享冲突。\n")
    }
    for code in &row.warnings {
        let _ = writeln!(out, "{}", explain(code));
    }
    out.push_str("\n手动扫描无法确认归属。未见冲突不能证明无人使用，复核量也不等于可释放空间。");
    Some(out)
}
pub fn bill(h: &desktop::Historical) -> String {
    let t = &h.row;
    let mut out = format!(
        "{}    ·    {}    ·    {}\n任务编号  {}\n开始时间  {}\n\n根进程耗时  {}    退出码  {}\n作业 CPU  {}    峰值提交内存  {}\n当时仍在运行  {}    仅为历史快照\n",
        label(t),
        desktop::source(t.source),
        desktop::outcome(t.outcome),
        t.run_id,
        moment(Some(&t.started_at)),
        elapsed(t.elapsed_ms),
        t.exit_code.map_or("未知".into(), |n| n.to_string()),
        elapsed(t.cpu_ms),
        amount(t.peak_commit_bytes),
        t.remaining.map_or("未知".into(), |n| format!("{n} 个进程"))
    );
    if let Some(at) = h.recorded_after_ms {
        let _ = writeln!(out, "采样点在根进程退出 {} 后。", elapsed(Some(at)));
    }
    for p in &h.processes {
        let _ = writeln!(
            out,
            "  {}    PID {}（历史）",
            p.name.as_deref().unwrap_or("名称未知"),
            p.pid
        );
    }
    if h.further_processes {
        out.push_str("仅显示前 64 个历史进程。\n");
    }
    if let Some(mem) = &t.tool_memory {
        let _ = writeln!(
            out,
            "当时包装器峰值工作集  {}    峰值提交  {}",
            size(mem.peak_working_set_bytes),
            size(mem.peak_commit_bytes)
        );
    }
    out.push_str(match t.source {
        desktop::Source::Command => "\n范围    命令专用目录。目录外的写入未统计。\n",
        desktop::Source::Codex => "\n范围    本轮建议目录，命令可能未采用。未观测作业资源。\n",
        desktop::Source::Orca => {
            "\n范围    会话目录快照，多轮可能共用，请勿相加。未观测作业资源。\n"
        }
    });
    if let Some(path) = &h.tmp {
        let _ = writeln!(out, "登记路径（历史）\n{}", path.display());
        if t.scope != "legacy_report" {
            let _ = writeln!(out, "{}", path.with_file_name("work").display());
        }
    }
    for (name, u) in [("临时目录", t.temp.as_ref()), ("工作目录", t.work.as_ref())] {
        let _ = writeln!(out, "\n{name}    {}", usage(u));
        if let Some(u) = u {
            let _ = writeln!(
                out,
                "值得复核  {}    受保护  {}    未分类  {}\n跳过 {} 项",
                size(u.review_bytes),
                size(u.protected_bytes),
                size(u.other_bytes),
                u.skipped_entries
            );
            for code in &u.warnings {
                let _ = writeln!(out, "{}", explain(code));
            }
        }
    }
    let _ = writeln!(
        out,
        "\nGit 开始时  {}    结束时  {}\n缓存凭据  {} 处",
        t.git_before.as_deref().unwrap_or("未知"),
        t.git_after.as_deref().unwrap_or("未知"),
        t.recoverable_count
    );
    for why in &t.reasons {
        let _ = writeln!(out, "{why}");
    }
    out.push_str("\n只统计登记范围内的观测结果，项目、共享缓存等其他位置未自动计入。");
    out
}
