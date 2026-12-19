use crate::store::Start;
use std::fmt::Write;
use taskfoot::contracts::*;
use uuid::Uuid;
mod manual;
pub use manual::inventory;

pub fn assemble(
    start: &Start,
    process: RunObservation,
    elapsed_ms: u64,
    scan: ScanResult,
) -> ReportV1 {
    let mut holds = vec![];
    match &process.remaining {
        Some(list) if !list.is_empty() => holds.push("live_descendant".into()),
        None => holds.push("unknown_processes".into()),
        _ => (),
    }
    if !scan.complete {
        holds.push("incomplete_scan".into())
    }
    if scan.warnings.iter().any(|x| x == "project_detected") {
        holds.push("project_detected".into())
    }
    let complete = scan.complete
        && process.coverage == Coverage::Job
        && process.exit_code.is_some()
        && process.remaining.is_some()
        && process.cpu_ms.is_some()
        && process.peak_commit_bytes.is_some()
        && process.observed_after_ms.is_some();
    ReportV1 {
        schema_version: 1,
        run_id: start.run_id,
        label: start.label.clone(),
        started_at: start.started_at.clone(),
        elapsed_ms,
        status: if complete {
            Status::Complete
        } else {
            Status::Partial
        },
        process,
        scan,
        holds,
    }
}

pub fn compare(
    run_id: Uuid,
    before: Option<&ReportV1>,
    after: Result<ScanResult, &str>,
) -> Comparison {
    let mut warnings = vec![];
    if let Some(r) = before {
        warnings.extend(r.holds.clone());
        warnings.extend(r.process.warnings.clone());
        if r.status != Status::Complete {
            warnings.push("history_partial".into())
        }
        if !r.scan.complete {
            warnings.extend(r.scan.warnings.clone())
        }
    } else {
        warnings.push("interrupted".into())
    }
    match &after {
        Ok(s) => {
            warnings.extend(s.warnings.clone());
            if !s.complete {
                warnings.push("incomplete_scan".into())
            }
        }
        Err(code) => warnings.push(code.to_string()),
    }
    warnings.sort();
    warnings.dedup();
    let before_bytes = before.map(|r| r.scan.logical_bytes);
    let after_bytes = after.as_ref().ok().map(|s| s.logical_bytes);
    let decrease_bytes = match (before, after) {
        (Some(r), Ok(s))
            if r.status != Status::Interrupted
                && r.scan.complete
                && s.complete
                && r.scan.scope == s.scope =>
        {
            Some(i128::from(r.scan.logical_bytes) - i128::from(s.logical_bytes))
        }
        _ => None,
    };
    Comparison {
        schema_version: 1,
        run_id,
        comparable: decrease_bytes.is_some(),
        before_bytes,
        after_bytes,
        decrease_bytes,
        warnings,
    }
}

pub(crate) fn size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let (unit, k) = if n >= 1024 * 1024 * 1024 {
        ("GiB", 1024 * 1024 * 1024)
    } else if n >= 1024 * 1024 {
        ("MiB", 1024 * 1024)
    } else {
        ("KiB", 1024)
    };
    if n.is_multiple_of(k) {
        format!("{} {unit}", n / k)
    } else {
        format!("{:.2} {unit}", n as f64 / k as f64)
    }
}
pub fn tool_memory(m: Option<taskfoot::memory::ToolMemory>) -> String {
    match m {
        Some(v) => format!(
            "TaskFoot    自身峰值工作集 {} · 峰值提交 {}（不含子进程）",
            size(v.peak_working_set_bytes),
            size(v.peak_commit_bytes)
        ),
        None => "TaskFoot    自身内存读数未知".into(),
    }
}

pub fn allocation(data: taskfoot::disk::Allocation) -> String {
    let value = match data.bytes() {
        Some(bytes) => size(bytes),
        None => format!(
            "未知（已计 {}，另有 {} 个文件无法核验）",
            size(data.known_bytes),
            data.unknown_files
        ),
    };
    if data.sparse_files + data.compressed_files == 0 {
        value
    } else {
        format!(
            "{value} · 稀疏 {} 个 · 压缩 {} 个",
            data.sparse_files, data.compressed_files
        )
    }
}
pub fn space_sizes(row: &taskfoot::disk::SpaceRow, by_allocated: bool) -> (String, String) {
    let logical = size(row.logical_bytes());
    let allocated = format!("NTFS 分配 {}", allocation(row.allocation()));
    if by_allocated {
        (allocated, format!("文件长度 {logical}，分类按长度"))
    } else {
        (logical, allocated)
    }
}
pub fn explain(code: &str) -> &str {
    match code {
        "unknown_processes" => "作业内进程状态未知",
        "live_descendant" => "观测时仍有进程运行，可能是有意保留",
        "incomplete_scan" => "扫描不完整，字节数仅为下界",
        "project_detected" => "发现项目标志，禁止整体处理上层目录",
        "job_unavailable" => "作业关联不可用，作业指标未知",
        "cpu_unavailable" => "作业 CPU 时间读取失败",
        "peak_commit_unavailable" => "峰值提交内存读取失败",
        "remaining_unavailable" => "作业进程快照读取失败",
        "permission_denied" => "权限不足，已跳过",
        "reparse_skipped" => "已跳过重解析点",
        "scan_limit" => "扫描达到预算上限",
        "entry_limit" => "达到条目上限，后续项未统计",
        "time_limit" => "达到扫描时间上限",
        "depth_limit" => "子目录层级过深，已跳过",
        "sharing_violation" => "共享或锁定冲突，已跳过",
        "identity_unavailable" => "无法获取文件身份，已跳过",
        "invalid_name" => "无法安全表示路径，已跳过",
        "incomplete_tree" => "条目不完整，可能遗漏保护标志",
        "identity_changed" => "原目录缺失、不可访问或身份发生变化",
        "scan_failed" => "目录无法计量",
        "allocation_unavailable" => "部分文件分配量未知，分配量排行可能不完整",
        "history_partial" => "原任务观测不完整，请核对首次报告",
        "interrupted" => "任务未完成或收集中断，尚无最终报告",
        "dependency_tree" => "最外层 node_modules 目录中的依赖文件",
        "large_archive" => "至少 64 MiB 的归档，可能含唯一成果",
        "shared_file" => "共享硬链接，按身份只计一次",
        "database" => "数据库或伴随文件",
        "source" => "项目源码或依赖清单",
        "credentials" => "可能含密钥、证书或凭据",
        "backup" => "疑似备份或数据库导出",
        "output" | "outputs" => "交付目录",
        "environment" => "环境配置文件",
        "git" => "Git 项目数据",
        "docker_data" => "容器或数据卷目录",
        "virtual_disk" => "虚拟磁盘",
        "postgres_data" | "postgres" => "发现 PG_VERSION 的数据库目录",
        "cloud_skipped" => "已跳过云占位文件",
        _ => code,
    }
}
fn notes(out: &mut String, warnings: &[String]) {
    for w in warnings {
        let _ = writeln!(out, "提示        {}", explain(w));
    }
}

/// Turn the evidence already present in a report into one short, actionable
/// next step. This deliberately avoids calling anything safe to delete.
pub fn next_step(
    holds: &[String],
    complete: bool,
    review_bytes: u64,
    protected_bytes: u64,
    other_bytes: u64,
) -> &'static str {
    if holds
        .iter()
        .any(|v| v == "live_descendant" || v == "unknown_processes")
    {
        "先保留目录，确认仍运行进程的用途，再运行 recheck"
    } else if !complete || holds.iter().any(|v| v == "incomplete_scan") {
        "扫描不完整，先重新扫描或扩大预算，再处理任何文件"
    } else if review_bytes > 0 {
        "打开复核清单，逐项确认可重建性后再人工处理"
    } else if protected_bytes > 0 || other_bytes > 0 {
        "先保留受保护和未分类内容，定位最大文件后再复测"
    } else {
        "没有发现可复核内容，若仍有占用请检查项目目录和共享缓存"
    }
}

pub fn conclusion(
    holds: &[String],
    complete: bool,
    review_bytes: u64,
    protected_bytes: u64,
    other_bytes: u64,
) -> &'static str {
    if !complete || !holds.is_empty() {
        "先保留，当前证据不足以处理目录"
    } else if review_bytes > 0 {
        "发现可复核内容，但不等于可以直接删除"
    } else if protected_bytes > 0 || other_bytes > 0 {
        "发现受保护或未分类内容，建议保留"
    } else {
        "未发现值得复核的内容"
    }
}

pub fn comparison_conclusion(c: &Comparison) -> &'static str {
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

pub fn comparison_step(c: &Comparison) -> &'static str {
    if !c.warnings.is_empty() || !c.comparable {
        "先解决警告并确认原目录身份，再把变化当作证据"
    } else if c.decrease_bytes.is_some_and(|v| v > 0) {
        "先确认减少的是可重建缓存而非成果，再人工处理剩余复核项"
    } else if c.decrease_bytes.is_some_and(|v| v < 0) {
        "目录变大，先查看新增文件和运行中的进程"
    } else {
        "没有观察到目录变化，无需按这次结果处理"
    }
}

pub fn render_scan(s: &ScanResult, top: usize, run: Option<&ReportV1>) -> String {
    let mut out = String::new();
    let scope = match s.scope {
        Scope::RunTemp => "仅本次专用 TEMP/TMP，不含目录外写入，无法证明写入者",
        Scope::ManualRoot => "仅指定目录，归属未知",
    };
    let state = if s.complete {
        "扫描完整"
    } else {
        "扫描不完整，以下为已观察下界"
    };
    let _ = writeln!(
        out,
        "范围        {scope} · {state} · 跳过 {} 项",
        s.skipped_entries
    );
    let _ = writeln!(
        out,
        "目录留存    {} 文件内容，按文件身份去重",
        size(s.logical_bytes)
    );
    let deps = s
        .findings
        .iter()
        .filter(|f| f.kind == Kind::Dependency)
        .map(|f| f.bytes)
        .sum::<u64>();
    let _ = writeln!(
        out,
        "值得复核    {}    依赖 {} · 归档 {}",
        size(s.review_bytes),
        size(deps),
        size(s.review_bytes.saturating_sub(deps))
    );
    let _ = writeln!(
        out,
        "保留        已保护 {} · 未分类 {}",
        size(s.protected_bytes),
        size(s.other_bytes)
    );
    if let Some(r) = run {
        let p = &r.process;
        let cpu = p
            .cpu_ms
            .map(|ms| format!("{:.3} 秒", ms as f64 / 1000.0))
            .unwrap_or("未知".into());
        let peak = p.peak_commit_bytes.map(size).unwrap_or("未知".into());
        let count = p
            .remaining
            .as_ref()
            .map(|l| format!("{} 个", l.len()))
            .unwrap_or("未知".into());
        let when = match p.observed_after_ms {
            Some(0) => "根进程退出时".to_owned(),
            Some(ms) => format!("根进程退出后 {:.2} 秒", ms as f64 / 1000.0),
            None => "采样时刻未知".into(),
        };
        let _ = writeln!(
            out,
            "作业快照    {when} · 当时仍运行 {count}\n资源累计    CPU {cpu} · 峰值提交内存 {peak}"
        );
        for hold in &r.holds {
            let _ = writeln!(out, "暂缓处理    {}", explain(hold));
        }
        if let Some(list) = &p.remaining {
            for item in list {
                let _ = writeln!(
                    out,
                    "历史进程    {}  PID {}（仅代表观测时刻）",
                    item.name.as_deref().unwrap_or("名称未知"),
                    item.pid
                );
            }
        }
        notes(&mut out, &p.warnings);
        let _ = writeln!(
            out,
            "诊断结论    {}",
            conclusion(
                &r.holds,
                s.complete,
                s.review_bytes,
                s.protected_bytes,
                s.other_bytes
            )
        );
        let _ = writeln!(
            out,
            "处理建议    {}",
            next_step(
                &r.holds,
                s.complete,
                s.review_bytes,
                s.protected_bytes,
                s.other_bytes
            )
        );
        let _ = writeln!(
            out,
            "查看账单    taskfoot show {}\n一键复测    taskfoot recheck {}",
            r.run_id, r.run_id
        );
    }
    for warning in &s.warnings {
        if run.is_none_or(|r| !r.holds.contains(warning)) {
            let _ = writeln!(out, "提示        {}", explain(warning));
        }
    }
    out.push_str("复核量不等于可释放空间。请保留受保护文件，勿整体处理上层目录。\n");
    if !s.findings.is_empty() {
        let _ = writeln!(
            out,
            "\n复核清单    前 {} / {} 组 · 最新修改时间 UTC",
            top.min(s.findings.len()),
            s.findings.len()
        );
    }
    for f in s.findings.iter().take(top) {
        let _ = writeln!(
            out,
            "  {}  {}  {}\n    {}",
            size(f.bytes),
            f.path,
            f.modified_at.as_deref().unwrap_or("时间未知"),
            explain(&f.reason)
        );
    }
    if s.protections.len() > top {
        let _ = writeln!(
            out,
            "\n保护清单    前 {top} / {} 组，完整原因见 --json",
            s.protections.len()
        );
    }
    for p in s.protections.iter().take(top) {
        let _ = writeln!(
            out,
            "保护        {}  {}  {}",
            size(p.bytes),
            p.path,
            explain(&p.reason)
        );
    }
    out
}
pub fn render(r: &ReportV1) -> String {
    let status = match r.status {
        Status::Complete => "观测完整",
        Status::Partial => "观测部分可用",
        Status::Interrupted => "观测中断",
    };
    format!(
        "{}   退出码 {}   根进程耗时 {:.3} 秒   {status}\n任务编号    {}   {}\n{}",
        r.label,
        r.process
            .exit_code
            .map(|v| v.to_string())
            .unwrap_or("未知".into()),
        r.elapsed_ms as f64 / 1000.0,
        r.run_id,
        r.started_at,
        render_scan(&r.scan, 10, Some(r))
    )
}
pub fn difference(c: &Comparison) -> String {
    let mut out = format!(
        "任务编号    {}\n范围        原专用临时目录，按文件身份去重\n",
        c.run_id
    );
    match c.decrease_bytes {
        Some(d) => {
            let _ = writeln!(
                out,
                "首次 {} → 本次 {}，目录留存{} {}（{} 字节）",
                size(c.before_bytes.unwrap()),
                size(c.after_bytes.unwrap()),
                if d < 0 { "增加" } else { "减少" },
                size(d.unsigned_abs() as u64),
                d.unsigned_abs()
            );
            out.push_str("仅比较文件内容长度，无法推断物理空间释放量。\n");
        }
        None => out.push_str("无法比较，目录变化量未知。\n"),
    }
    notes(&mut out, &c.warnings);
    let _ = writeln!(out, "复测结论    {}", comparison_conclusion(c));
    let _ = writeln!(out, "处理建议    {}", comparison_step(c));
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> ReportV1 {
        serde_json::from_str(include_str!("../../fixtures/contracts/report-v1.json")).unwrap()
    }
    #[test]
    fn historical_snapshot() {
        let mut r = sample();
        assert!(render(&r).contains("helper.exe"));
        r.process.exit_code = Some(7);
        assert!(render(&r).contains("退出码 7"));
        r.status = Status::Partial;
        r.process.remaining = None;
        assert!(render(&r).contains("当时仍运行 未知"));
    }
    #[test]
    fn signed_delta_and_unknown() {
        let r = sample();
        let mut s = r.scan.clone();
        s.logical_bytes += 2;
        s.other_bytes += 2;
        assert_eq!(
            compare(r.run_id, Some(&r), Ok(s.clone())).decrease_bytes,
            Some(-2)
        );
        s.complete = false;
        assert!(!compare(r.run_id, Some(&r), Ok(s)).comparable);
        assert!(
            compare(r.run_id, Some(&r), Err("identity_changed"))
                .decrease_bytes
                .is_none()
        );
    }

    #[test]
    fn advice_prioritizes_holds_and_explains_recheck() {
        assert!(next_step(&["live_descendant".into()], true, 1, 0, 0).contains("recheck"));
        assert!(next_step(&[], false, 1, 0, 0).contains("扫描"));
        assert!(next_step(&[], true, 1, 0, 0).contains("复核"));
        assert!(next_step(&[], true, 0, 0, 0).contains("没有发现"));

        let c = Comparison {
            schema_version: 1,
            run_id: Uuid::nil(),
            comparable: true,
            before_bytes: Some(10),
            after_bytes: Some(5),
            decrease_bytes: Some(5),
            warnings: vec![],
        };
        assert_eq!(comparison_conclusion(&c), "目录内容减少");
        assert!(comparison_step(&c).contains("可重建缓存"));
    }
}
