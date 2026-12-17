use super::{explain, size};
use crate::cli::ScanOptions;
use std::{fmt::Write, path::Path};
use taskfoot::{
    contracts::{Budget, Finding, Kind},
    disk::Inventory,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTimeEx};

fn local(stamp: Option<&str>) -> String {
    let Some(raw) = stamp else {
        return "时间未知".into();
    };
    let Ok(time) = OffsetDateTime::parse(raw, &Rfc3339) else {
        return raw.to_owned();
    };
    let utc = SYSTEMTIME {
        wYear: time.year() as u16,
        wMonth: time.month() as u16,
        wDay: time.day() as u16,
        wHour: time.hour() as u16,
        wMinute: time.minute() as u16,
        wSecond: time.second() as u16,
        ..Default::default()
    };
    let mut converted = SYSTEMTIME::default();
    // SAFETY: both system-time buffers live through this call. Null chooses
    // the machine's active time zone, including historical daylight rules.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut converted) } == 0 {
        return raw.to_owned();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        converted.wYear, converted.wMonth, converted.wDay, converted.wHour, converted.wMinute
    )
}

fn quoted(path: &Path) -> Option<String> {
    let s = path.to_str()?;
    if !taskfoot::contracts::safe_display(s)
        || s.chars()
            .any(|c| c.is_control() || matches!(c, '\u{2018}'..='\u{201b}'))
    {
        return None;
    }
    Some(format!("'{}'", s.replace('\'', "''")))
}

fn retry(options: &ScanOptions, report: &Inventory) -> Option<String> {
    let hit = |code: &str| report.scan.warnings.iter().any(|w| w == code);
    let budget = options.budget;
    if !hit("entry_limit") && !hit("time_limit") {
        return None;
    }
    if (hit("entry_limit") && budget.max_entries >= Budget::DEEP.max_entries)
        || (hit("time_limit") && budget.max_duration.as_secs() >= Budget::MAX_SECONDS)
    {
        return Some("已到可调上限。可另选较小的子目录复核，避免将有重叠的结果相加。".into());
    }
    let mut flags = String::from("--deep");
    if budget.max_duration >= Budget::DEEP.max_duration && hit("time_limit") {
        let _ = write!(flags, " --max-seconds {}", Budget::MAX_SECONDS);
    } else if budget.max_duration > Budget::DEEP.max_duration {
        let _ = write!(flags, " --max-seconds {}", budget.max_duration.as_secs());
    }
    if options.top != 10 {
        let _ = write!(flags, " --top {}", options.top);
    }
    if options.details {
        flags.push_str(" --details");
    }
    if options.space {
        flags.push_str(" --space");
    }
    if options.by_allocated {
        flags.push_str(" --by-allocated");
    }
    let Some((exe, root)) = std::env::current_exe()
        .ok()
        .and_then(|exe| quoted(&exe))
        .zip(quoted(&options.root))
    else {
        return Some(format!("可提高上限后重新扫描，参数 {flags}。"));
    };
    Some(format!(
        "可用更高上限重新扫描，结果单独计量。PowerShell 命令\n  & {exe} scan --root {root} {flags}"
    ))
}

fn category(f: &Finding) -> &'static str {
    match f.kind {
        Kind::Dependency => "依赖",
        Kind::Archive => "归档",
    }
}

fn scan_warning(code: &str) -> &str {
    match code {
        "identity_changed" => "扫描期间有文件或目录发生变化，或无法确认原身份",
        "project_detected" => "发现项目标志，请保留项目目录",
        _ => explain(code),
    }
}

/// One line per ranked location. Name comes last so even a very long
/// filename cannot push the warning past the end of a clipped line.
fn brief(report: &Inventory, options: &ScanOptions, status: &str) -> String {
    let s = &report.scan;
    let stats = &report.stats;
    let mut out = format!(
        "仅指定目录 · 归属未知 · {status} · 已查看 {} 项，跳过 {} 项\n文件长度 {} · 待复核 {} · 受保护 {} · 未分类 {}\n",
        stats.entries_seen,
        s.skipped_entries,
        size(s.logical_bytes),
        size(s.review_bytes),
        size(s.protected_bytes),
        size(s.other_bytes)
    );
    for warning in &s.warnings {
        if warning != "scan_limit" {
            let _ = writeln!(out, "注意  {}", scan_warning(warning));
        }
    }
    if let Some(a) = stats.allocation
        && options.by_allocated
        && a.unknown_files > 0
    {
        let _ = writeln!(
            out,
            "注意  {} 个文件的 NTFS 分配量未知，不能按零计。",
            a.unknown_files
        );
    }
    if !report.space.is_empty() {
        let metric = if options.by_allocated {
            "按 NTFS 分配量"
        } else {
            "按文件长度"
        };
        let _ = writeln!(out, "{metric}排序 · 前 {} 处", report.space.len());
        for (i, row) in report.space.iter().enumerate() {
            let bytes = if options.by_allocated {
                row.allocated_bytes
            } else {
                Some(row.logical_bytes())
            };
            let amount = bytes.map_or_else(|| "未知".into(), size);
            let tip = crate::locations::summary(row).label();
            // The translated hints only use Han and ASCII characters.
            let columns = tip
                .chars()
                .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                .sum::<usize>();
            let pad = " ".repeat(21usize.saturating_sub(columns));
            let _ = writeln!(
                out,
                "{:>2}.  {amount:>11}   {tip}{pad} 「{}」",
                i + 1,
                row.path
            );
        }
    } else if options.top > 0 {
        out.push_str("已观察范围内没有可列出的位置。\n");
    }
    out.push_str("未检查占用。复核量不等于可释放空间，请勿整目录删除。\n");
    if !s.complete {
        out.push_str("结果不完整，请保留现状。去掉 --brief 并加 --space 查看详细依据。\n");
    }
    out
}

pub fn inventory(report: &Inventory, options: &ScanOptions) -> String {
    let s = &report.scan;
    let stats = &report.stats;
    let mut out = String::new();
    let top = options.top;
    let truncated = s
        .warnings
        .iter()
        .any(|w| w == "time_limit" || w == "entry_limit");
    let status = if s.complete {
        "扫描完整"
    } else if truncated {
        "达到上限，以下仅为已观察下界"
    } else {
        "扫描不完整，以下仅为已观察下界"
    };
    if options.brief {
        return brief(report, options, status);
    }
    let _ = writeln!(out, "范围        仅指定目录 · 归属未知 · {status}");
    let _ = writeln!(
        out,
        "扫描        已枚举 {} 项 · 已知跳过 {} 项 · {:.2} 秒",
        stats.entries_seen,
        s.skipped_entries,
        stats.elapsed_ms as f64 / 1000.
    );
    let _ = writeln!(out, "{}", super::tool_memory(stats.tool_memory));
    let _ = writeln!(
        out,
        "目录留存    {} 文件内容，按文件身份去重",
        size(s.logical_bytes)
    );
    if let Some(a) = stats.allocation {
        let _ = writeln!(
            out,
            "NTFS 分配   {} · 仅计已观察的默认数据流，不能推算可释放量",
            super::allocation(a)
        );
    }
    let _ = writeln!(
        out,
        "值得复核    {}    依赖 {}（{} 组） · 归档 {}（{} 个）",
        size(s.review_bytes),
        size(stats.dependency_bytes),
        stats.dependency_count,
        size(stats.archive_bytes),
        stats.archive_count
    );
    let _ = writeln!(
        out,
        "保留        已保护 {} · 未分类 {}",
        size(s.protected_bytes),
        size(s.other_bytes)
    );
    if !stats.protected_by_reason.is_empty() {
        let mut reasons: Vec<_> = stats.protected_by_reason.iter().collect();
        reasons.sort_by(|a, b| b.1.cmp(a.1));
        let excess = reasons.len().saturating_sub(3);
        let labels = reasons
            .iter()
            .take(3)
            .map(|(k, v)| format!("{} {}", explain(k), size(**v)))
            .collect::<Vec<_>>();
        let _ = write!(out, "保护类别    {}", labels.join(" · "));
        if excess > 0 {
            let _ = write!(out, " · 另 {excess} 类");
        }
        out.push('\n');
    }
    for warning in &s.warnings {
        if warning == "scan_limit" {
            continue;
        }
        let _ = write!(out, "提示        {}", scan_warning(warning));
        if let Some(n) = stats.skipped_by_reason.get(warning.as_str()) {
            let _ = write!(out, "（{n} 项）");
        }
        out.push('\n');
    }
    if let Some(hint) = retry(options, report) {
        let _ = writeln!(out, "重扫        {hint}");
    }
    if stats.archive_count > 0 {
        out.push_str("归档        至少 64 MiB，可能含唯一成果，请先核对其他副本。\n");
    }
    out.push_str("复核量不等于可释放空间。未检查进程占用，请勿整体处理上层目录。\n");
    out.push_str("删除判断    归属和用途无法由扫描证明，不能确认可安全删除的大小。\n");
    if !stats.other_types.is_empty() {
        let n = stats.other_types.iter().map(|t| t.files).sum::<u64>();
        let vague = stats
            .other_types
            .iter()
            .filter(|t| t.kind.ambiguous())
            .map(|t| t.bytes)
            .sum();
        let _ = writeln!(
            out,
            "\n未分类构成  {n} 个文件 · 其中 {} 缺少明确类型线索。仅据名称推测，全部保留。",
            size(vague)
        );
        for t in stats
            .other_types
            .iter()
            .take(if options.details { usize::MAX } else { 4 })
        {
            let _ = writeln!(
                out,
                "  {}  {} · {} 个 · 最大 {}",
                t.kind.label(),
                size(t.bytes),
                t.files,
                size(t.largest_bytes)
            );
        }
    }
    if options.space && !report.space.is_empty() {
        let _ = writeln!(
            out,
            "\n留存排行    按{}排序的前 {} 处 · 含复核项，不能与下方清单相加。未分类及受保护内容请保留。",
            if options.by_allocated {
                "NTFS 分配量"
            } else {
                "文件长度"
            },
            report.space.len()
        );
        for (i, row) in report.space.iter().enumerate() {
            let (primary, detail) = super::space_sizes(row, options.by_allocated);
            let _ = writeln!(
                out,
                "{:>2}. {}  {}  · {} 个文件 · 最近修改 {}\n    复核 {} · 保护 {} · 未分类 {}",
                i + 1,
                primary,
                row.path,
                row.file_count,
                local(row.modified_at.as_deref()),
                size(row.review_bytes()),
                size(row.protected_bytes()),
                size(row.other_bytes())
            );
            let _ = writeln!(out, "    {detail}");
            if !row.other_types.is_empty() {
                let labels = row
                    .other_types
                    .iter()
                    .take(3)
                    .map(|t| format!("{} {}（{} 个）", t.kind.label(), size(t.bytes), t.files))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let _ = writeln!(out, "    未分类构成  {labels}");
            }
            if !row.protected_by_reason.is_empty() {
                let reasons = row
                    .protected_by_reason
                    .keys()
                    .map(|code| explain(code))
                    .collect::<Vec<_>>()
                    .join("、");
                let _ = writeln!(out, "    保留  {reasons}");
            }
            if !row.warnings.is_empty() {
                let _ = writeln!(
                    out,
                    "    注意  {}",
                    row.warnings
                        .iter()
                        .map(|code| scan_warning(code))
                        .collect::<Vec<_>>()
                        .join(" · ")
                );
            }
        }
    } else if s.other_bytes > 0 && !options.space {
        out.push_str("查看未分类内容集中在哪些位置，可加 --space 显示全部留存的排行。\n");
    }

    if report.review_groups.is_empty() {
        out.push_str("\n在已观察范围内未发现符合规则的复核项。\n");
    } else if top > 0 {
        let count = top.min(stats.review_group_count);
        let rows = &report.review_groups[..count];
        let bytes = rows.iter().map(|r| r.review_bytes).sum::<u64>();
        let _ = write!(
            out,
            "\n优先复核    前 {count} / {} 处 · {}",
            stats.review_group_count,
            size(bytes)
        );
        if s.review_bytes > 0 {
            let _ = write!(
                out,
                " · 占已观察复核量 {:.1}%",
                (bytes as f64 * 100.) / s.review_bytes as f64
            );
        }
        out.push_str("\n按顶层目录汇总，根下归档单列。时间为复核项最后修改的本机时间。\n");

        for (i, row) in rows.iter().enumerate() {
            let _ = writeln!(
                out,
                "\n{:>2}. {}    {}",
                i + 1,
                size(row.review_bytes),
                row.path
            );
            let _ = write!(out, "    ");
            if row.dependency_bytes > 0 || row.archive_bytes == 0 {
                let _ = write!(out, "依赖 {}", size(row.dependency_bytes));
                if row.archive_bytes > 0 {
                    out.push_str(" · ");
                }
            }
            if row.archive_bytes > 0 {
                let _ = write!(out, "归档 {}", size(row.archive_bytes));
            }
            let _ = writeln!(
                out,
                " · {} 项 · {}",
                row.finding_count,
                local(row.modified_at.as_deref())
            );
            if let Some(f) = &row.largest_finding {
                let label = if row.finding_count > 1 {
                    "最大项"
                } else {
                    "位置"
                };
                let _ = writeln!(out, "    {label}  {}  {}", f.path, size(f.bytes));
            }
            if !row.protected_by_reason.is_empty() {
                let reasons = row
                    .protected_by_reason
                    .keys()
                    .map(|w| explain(w))
                    .collect::<Vec<_>>()
                    .join("、");
                let _ = writeln!(
                    out,
                    "    保留  {}（{}）",
                    size(row.protected_bytes),
                    reasons
                );
            }
            let warnings = row
                .warnings
                .iter()
                .filter(|&&w| {
                    w != "scan_limit"
                        && !(w == "shared_file" && row.protected_by_reason.contains_key(w))
                })
                .map(|w| scan_warning(w))
                .collect::<Vec<_>>();
            if !warnings.is_empty() {
                let _ = write!(out, "    注意  {}", warnings.join(" · "));
                if row.skipped_entries > 0 {
                    let _ = write!(out, "（本处跳过 {} 项）", row.skipped_entries);
                }
                out.push('\n');
            }
        }
    }
    if top == 0 {
        if !s.findings.is_empty() || !s.protections.is_empty() {
            let _ = writeln!(
                out,
                "\n仅显示摘要  {} 处复核位置 · {} 个复核项 · {} 组保护记录。去掉 --top 0 可查看位置。",
                stats.review_group_count,
                stats.finding_count,
                s.protections.len()
            );
        }
    } else if options.details {
        if !report.other_files.is_empty() {
            let _ = writeln!(
                out,
                "\n未分类大文件  前 {} 项 · 已计入总量，仅供定位",
                report.other_files.len()
            );
            for f in &report.other_files {
                let _ = writeln!(
                    out,
                    "  {}  {}  {}  {}",
                    size(f.bytes),
                    f.path,
                    f.kind.label(),
                    local(f.modified_at.as_deref())
                );
            }
        }
        if !s.findings.is_empty() {
            let _ = writeln!(
                out,
                "\n单项明细    前 {} / {} 项，已计入上方汇总",
                top.min(stats.finding_count),
                stats.finding_count
            );
        }
        for f in s.findings.iter().take(top) {
            let _ = writeln!(
                out,
                "  {}  {}  {}  {}\n    {}",
                category(f),
                size(f.bytes),
                f.path,
                local(f.modified_at.as_deref()),
                explain(&f.reason)
            );
        }
        if !s.protections.is_empty() {
            let _ = writeln!(
                out,
                "\n保护明细    前 {} / {} 组",
                top.min(s.protections.len()),
                s.protections.len()
            );
        }
        // Preserve v1 path order in JSON while showing the largest protections first.
        let mut protected = s.protections.iter().collect::<Vec<_>>();
        protected.sort_by_key(|p| std::cmp::Reverse(p.bytes));
        for p in protected.iter().take(top) {
            let _ = writeln!(
                out,
                "  {}  {}  {}",
                size(p.bytes),
                p.path,
                explain(&p.reason)
            );
        }
    } else if !s.findings.is_empty() || !s.protections.is_empty() || !report.other_files.is_empty()
    {
        out.push_str("\n查看单项和保护明细可加 --details，导出可加 --json。\n");
    }
    out
}
