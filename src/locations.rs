//! Match review decisions to the same top-level locations as scan --space.
//! Never use a manual review to authorize removal, even on a clean probe.
use crate::{
    baseline::{self, History, Summary},
    cli::LocationOptions,
    failure, ledger,
    report::{self, size},
};
use serde::Serialize;
use serde_json::json;
use taskfoot::{
    contracts::Budget,
    disk::{
        self, Hint, Inventory, SpaceRow,
        safety::{LocationProbe, probe_locations},
    },
};

#[derive(Serialize)]
struct Item<'a> {
    #[serde(flatten)]
    location: &'a SpaceRow,
    probe: &'a LocationProbe,
    sharing: &'static str,
    probe_complete: bool,
    status: &'static str,
    next_step: &'static str,
    reasons: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history: Option<History>,
}

/// A concise, read-only interpretation of metadata shared by the terminal
/// and the desktop. Neither this hint nor a clean probe authorizes removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    Incomplete,
    Keep(&'static str),
    Review(&'static str),
    Other(&'static str),
}
impl Advice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Incomplete => "有遗漏，请保留",
            Self::Keep(text) | Self::Review(text) | Self::Other(text) => text,
        }
    }
}

pub fn summary(row: &SpaceRow) -> Advice {
    use Hint::*;
    let has = |key| row.protected_by_reason.contains_key(key);
    if row.warnings.contains(&"shared_file") || has("shared_file") {
        return Advice::Keep("硬链接共享，保留");
    }
    if row.warnings.iter().any(|&w| w != "project_detected") {
        return Advice::Incomplete;
    }
    if has("database") || has("postgres_data") {
        return Advice::Keep(if has("environment") {
            "保留数据库和配置"
        } else {
            "保留数据库及伴随文件"
        });
    }
    if has("credentials") || has("environment") {
        return Advice::Keep("保留凭据和配置");
    }
    if has("git") {
        return Advice::Keep("保留 Git 项目");
    }
    if has("docker_data") || has("virtual_disk") {
        return Advice::Keep("保留磁盘或数据卷");
    }
    if has("backup") {
        return Advice::Keep("保留备份");
    }
    if has("outputs") {
        return Advice::Keep("保留交付文件");
    }
    if has("source") || row.warnings.contains(&"project_detected") {
        return Advice::Keep(if row.dependency_bytes > 0 {
            "保留项目，复核依赖"
        } else {
            "保留源码和清单"
        });
    }
    if !row.protected_by_reason.is_empty() {
        return Advice::Keep("含保护项，保留");
    }
    if row.archive_bytes > 0 {
        return Advice::Review("先确认有其他副本");
    }
    if row.dependency_bytes > 0 {
        return Advice::Review("核对依赖能否重装");
    }
    let tip = match row.other_types.first().map(|b| b.kind) {
        Some(ExtensionPackage | Installer | SetupProgram) => "核对安装状态",
        Some(Log | Dump) => "核对排错需求",
        Some(Archive) => "核对其他副本",
        Some(Program | Library) => "核对程序来源",
        Some(BuildObject | Symbols | RustIncremental) => "核对构建产物",
        Some(Download) => "检查下载是否完成",
        Some(Media) => "确认媒体用途",
        Some(Document | Structured) => "保留并核对来源",
        _ => "用途未知，先保留",
    };
    Advice::Other(tip)
}

pub(crate) fn step(row: &SpaceRow, archive: bool, busy: bool) -> &'static str {
    if busy {
        return "wait_for_writer";
    }
    if row
        .protected_by_reason
        .keys()
        .any(|&k| ledger::sensitive_reason(k) || k == "git")
    {
        return "preserve_protected";
    }
    if archive {
        return "check_archive_copy";
    }
    if row.review_bytes() > row.other_bytes() {
        return "check_project";
    }
    if row.protected_bytes() > row.other_bytes() {
        return "preserve_protected";
    }
    let Some(primary) = row.other_types.first() else {
        return "keep_unknown";
    };
    match primary.kind {
        Hint::ExtensionPackage | Hint::Installer | Hint::SetupProgram => "use_installer",
        Hint::Log | Hint::Dump => "check_log_retention",
        Hint::Archive => "check_archive_copy",
        Hint::Program | Hint::Library => "check_software_origin",
        Hint::BuildObject | Hint::Symbols => "check_build",
        Hint::RustIncremental => "check_incremental",
        Hint::Download => "check_download",
        Hint::Media | Hint::Document | Hint::Structured => "preserve_personal",
        _ => "keep_unknown",
    }
}
pub(crate) fn guidance(key: &str) -> &'static str {
    match key {
        "wait_for_writer" => "有打开的文件。等待相关程序正常结束后再复核。",
        "check_project" => "先在可信项目根核对 Git、清单和同级锁文件，确认依赖能重装。保留项目。",
        "use_installer" => {
            "先核对安装或更新是否完成、是否还需离线修复。优先通过软件自己的安装器管理。"
        }
        "check_log_retention" => {
            "核对日志或转储是否仍在写入、是否需要排错。优先检查原软件的日志保留设置。"
        }
        "check_archive_copy" => "核实归档用途和其他可用副本。可能是唯一成果，请保留。",
        "check_software_origin" => "先确认所属软件和使用状态。不要运行未知来源的程序。",
        "check_build" => "先核对构建配置、发布产物和调试符号能否重建。",
        "check_incremental" => {
            "核对对应的 Rust 工作区和构建目标。等待编译结束，一次性验证可考虑仅在当前构建中关闭增量编译。"
        }
        "check_download" => "先在原下载程序核对是否仍可续传。",
        "preserve_protected" => "包含受保护内容。保留原位置，核实相应项目或数据的用途。",
        "preserve_personal" => "可能有个人文件或配置。核对原始来源和备份。",
        _ => "缺少来源或重建证据。不要仅按扩展名或时间处理。",
    }
}

struct ReviewPage<'a> {
    items: &'a [Item<'a>],
    complete: bool,
    hold: bool,
    seconds: u64,
    baseline: Option<&'a Summary>,
}

fn view_row(row: &SpaceRow, reviewed: Option<&Item<'_>>) -> serde_json::Value {
    let protections: Vec<_> = row
        .protected_by_reason
        .iter()
        .map(|(k, b)| json!({"label":ledger::explain(k),"bytes":b}))
        .collect();
    let types: Vec<_> = row
        .other_types
        .iter()
        .map(|t| json!({"label":t.kind.label(),"bytes":t.bytes,"files":t.files}))
        .collect();
    let why: Vec<_> = if let Some(item) = reviewed {
        item.reasons
            .iter()
            .filter(|&&s| {
                !matches!(
                    s,
                    "unknown_origin"
                        | "protected_present"
                        | "in_use"
                        | "incomplete_review"
                        | "changed_since_baseline"
                )
            })
            .map(|k| ledger::explain(k))
            .collect()
    } else {
        row.warnings.iter().map(|k| ledger::explain(k)).collect()
    };
    let next = reviewed.map_or_else(|| step(row, row.archive_bytes > 0, false), |r| r.next_step);
    let mut result = json!({
        "path": row.path, "kind": row.kind, "logical": row.logical_bytes(), "files": row.file_count,
        "modified": row.modified_at, "review": row.review_bytes(), "dependency": row.dependency_bytes,
        "archive": row.archive_bytes, "allocated": row.allocated_bytes,
        "sparse": row.allocation().sparse_files, "compressed": row.allocation().compressed_files,
        "protected": row.protected_bytes(), "other": row.other_bytes(), "types": types,
        "protections": protections, "why": why, "advice": guidance(next)
    });
    if let Some(item) = reviewed {
        let p = item.probe;
        result["checked"] = json!(p.checked_paths);
        result["busy"] = json!(p.busy_files);
        result["examples"] = json!(p.busy_examples);
        result["busy_bytes"] = json!(p.busy_logical_bytes);
        result["checked_all"] = json!(item.probe_complete);
        result["sharing"] = json!(ledger::explain(item.sharing));
        result["history"] = json!(item.history.as_ref().map(History::describe));
        result["changed"] = json!(item.history.as_ref().is_some_and(History::changed));
        result["hold"] = json!(item.status == "hold");
    }
    result
}

fn page(data: &Inventory, review: Option<ReviewPage<'_>>) -> String {
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};
    let observed = OffsetDateTime::now_utc().format(&Rfc3339).expect("UTC");
    let checks = review.as_ref();
    let baseline = checks.and_then(|r| r.baseline);
    let rows: Vec<_> = data
        .space
        .iter()
        .enumerate()
        .map(|(i, row)| view_row(row, checks.map(|r| &r.items[i])))
        .collect();
    let warnings: Vec<_> = data
        .scan
        .warnings
        .iter()
        .map(|w| ledger::explain(w))
        .collect();
    let view = json!({
        "observed":observed, "locations":data.stats.location_count.unwrap_or_default(),
        "probed":checks.is_some(), "complete":checks.map_or(data.scan.complete, |r|r.complete),
        "scan_complete":data.scan.complete, "warnings":warnings, "skipped":data.scan.skipped_entries,
        "allocated":data.stats.allocated_bytes, "space_order":data.stats.space_order,
        "entries":data.stats.entries_seen, "logical":data.scan.logical_bytes, "review":data.scan.review_bytes,
        "hold":checks.map(|r|r.hold), "other":data.scan.other_bytes, "protected":data.scan.protected_bytes,
        "since":baseline.map(|b| &b.observed_at), "prior_complete":baseline.map(|b| b.complete),
        "seconds":checks.map(|r|r.seconds), "items":rows
    });
    crate::offline::html(include_str!("locations.html"), &view)
}

fn write_page(
    data: &Inventory,
    root: &std::path::Path,
    path: &std::path::Path,
    review: Option<ReviewPage<'_>>,
    as_json: bool,
) -> Result<(), i32> {
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("html"))
        || disk::write_new_outside(
            path,
            page(data, review).as_bytes(),
            Some((root, data.root_id)),
        )
        .is_err()
    {
        return Err(failure(
            as_json,
            3,
            "output_unavailable",
            "请指定盘点范围外的本机新 .html 文件。不能覆盖文件或写入重解析目录。",
        ));
    }
    if !as_json {
        println!(
            "离线报告    {} · 含相对名称，请在分享前复核。",
            path.display()
        );
    }
    Ok(())
}

/// Use only the existing inventory. A metadata-only export must not take
/// exclusive test handles, open a Git repository or invent sharing results.
pub fn write_inventory(
    data: &Inventory,
    root: &std::path::Path,
    path: &std::path::Path,
    as_json: bool,
) -> Result<(), i32> {
    write_page(data, root, path, None, as_json)
}

pub fn run(options: &LocationOptions, as_json: bool) -> i32 {
    let root = options.root.as_path();
    let out = options.out.as_deref();
    let LocationOptions {
        top,
        seconds,
        by_allocated,
        since,
        ..
    } = *options;
    let start = std::time::Instant::now();
    let saved = match since
        .map(|id| baseline::resolve(root, id, as_json))
        .transpose()
    {
        Ok(record) => record,
        Err(code) => return code,
    };
    let summary = saved.as_ref().map(baseline::Saved::summary);
    let invalid_root = || {
        failure(
            as_json,
            4,
            "identity_changed",
            "复核目录丢失、身份不符或无法核验，无法对照基线。",
        )
    };
    let changed = || {
        saved
            .as_ref()
            .is_some_and(|s| !disk::directory_id(root).is_ok_and(|id| s.matches(id)))
    };
    if changed() {
        return invalid_root();
    }
    let scan = if by_allocated {
        disk::inventory_by_allocation
    } else {
        disk::inventory_with_space
    };
    let Ok(mut data) = scan(root, Budget::DEEP, top) else {
        if saved.is_some() {
            return invalid_root();
        }
        return failure(
            as_json,
            2,
            "invalid_root",
            "请指定可读取的本地 NTFS 普通目录",
        );
    };
    if saved.as_ref().is_some_and(|s| !s.matches(data.root_id)) {
        return invalid_root();
    }
    let probes = probe_locations(root, &data, seconds);
    if changed() {
        return invalid_root();
    }
    let total = data.stats.location_count.unwrap_or(0);
    let mut items = Vec::new();
    for (row, probe) in data.space.iter().zip(&probes) {
        let archive = row.archive_bytes > 0;
        let mut reasons = vec!["unknown_origin"];
        let history = saved.as_ref().map(|s| {
            if probe.warnings.contains("identity_changed") {
                History::unstable()
            } else {
                s.history(row, &data)
            }
        });
        if history.as_ref().is_some_and(History::changed) {
            reasons.push("changed_since_baseline");
        }
        if probe.busy_files > 0 {
            reasons.push("in_use");
        }
        if !probe.complete() {
            reasons.push("incomplete_review");
        }
        if !row.protected_by_reason.is_empty() {
            reasons.push("protected_present");
        }
        if archive {
            reasons.push("unique_archive_possible");
        }
        for &s in row.warnings.iter().chain(&probe.warnings) {
            if !reasons.contains(&s) {
                reasons.push(s);
            }
        }
        let next = step(row, archive, probe.busy_files > 0);
        items.push(Item {
            location: row,
            probe,
            sharing: probe.sharing(),
            probe_complete: probe.complete(),
            status: if reasons.len() > 1 {
                "hold"
            } else {
                "not_proven"
            },
            next_step: next,
            reasons,
            history,
        });
    }
    let truncated = total > items.len();
    let partial = items.iter().any(|item| !item.probe.complete());
    let incomplete_baseline = summary.as_ref().is_some_and(|s| !s.complete);
    let complete = data.scan.complete && !partial && !truncated && !incomplete_baseline;
    let busy = probes.iter().map(|p| p.busy_files).sum::<u64>();
    let mut holds = vec!["unknown_origin"];
    if incomplete_baseline {
        holds.push("incomplete_baseline");
    }
    if !complete {
        holds.push("incomplete_review");
    }
    if busy > 0 {
        holds.push("in_use");
    }
    if !data.scan.protections.is_empty() {
        holds.push("protected_present");
    }
    if data.scan.warnings.iter().any(|s| s == "project_detected") {
        holds.push("project_detected");
    }
    if data.stats.archive_count > 0 {
        holds.push("unique_archive_possible");
    }
    if data.scan.other_bytes > 0 {
        holds.push("unknown_contents");
    }
    if items.iter().any(|r| r.status == "hold") {
        holds.push("location_hold");
    }
    let hold = holds.len() > 1;
    if let Some(path) = out {
        let review = ReviewPage {
            items: &items,
            complete,
            hold,
            seconds,
            baseline: summary.as_ref(),
        };
        if let Err(code) = write_page(&data, root, path, Some(review), as_json) {
            return code;
        }
    }
    let memory = taskfoot::memory::ToolMemory::current();
    data.stats.tool_memory = memory;
    if as_json {
        println!(
            "{}",
            json!({
                "schema_version":1,"scope":"manual_root","attribution":"unknown","read_only":true,
                "mode":"space","complete":complete,"written":out.is_some(),"git":{"state":"not_checked"},
                "baseline":summary,
                "elapsed_ms":start.elapsed().as_millis(),"scan":ledger::Usage::from(&data.scan),"stats":data.stats,
                "checks":{"items":items,"truncated":truncated,"busy_files":busy,"probe_partial":partial,"probe_seconds":seconds,"max_entries":200000},
                "deletion":{"scope":"whole_root","status":if hold{"hold"}else{"not_proven"},"permanent_delete_supported":false,"safe_bytes":null,"reasons":holds}
            })
        );
    } else {
        println!(
            "整目录删除  {} · 归属未知 · 可安全删除的大小未知",
            if hold {
                "暂缓处理"
            } else {
                "无法确认可安全删除"
            }
        );
        println!(
            "范围        已观察 {} · 按{}检查 {} / {} 处 · {} · {:.2} 秒",
            size(data.scan.logical_bytes),
            if by_allocated {
                "NTFS 分配量"
            } else {
                "文件长度"
            },
            items.len(),
            total,
            if complete {
                "复核完整"
            } else {
                "仅部分复核"
            },
            start.elapsed().as_secs_f64()
        );
        if let Some(a) = data.stats.allocation {
            println!("NTFS 分配   {} · 不能推算可释放量", report::allocation(a));
        }
        println!("已见占用    {busy} 个文件路径 · 未运行 Git · 手动盘点位置不能隔离");
        if let Some(b) = &summary {
            println!(
                "对照基线    {}  ·  {}  ·  按当前排行",
                b.baseline_id, b.observed_at
            );
            if !b.complete || !data.scan.complete {
                println!("变化限制    至少一次扫描有遗漏，不计算变化量。");
            }
            println!("提示        元数据相同不能证明内容未变。复查原排行请用 changes。");
        }
        if truncated {
            let rest = data.scan.logical_bytes
                - data.space.iter().map(SpaceRow::logical_bytes).sum::<u64>();
            println!(
                "排行之外    另有 {} 处共 {}，已计入总量，未检查占用。",
                total - items.len(),
                size(rest)
            );
        }
        if partial {
            println!(
                "检查不完整  未核实的文件请保留。可另选较小范围，或用 --probe-seconds 调整共享检查时间（当前 {seconds} 秒，上限 30 秒）。"
            );
        }
        for w in &data.scan.warnings {
            println!("注意        {}", ledger::explain(w));
        }
        for (i, item) in items.iter().enumerate() {
            let r = item.location;
            let p = item.probe;
            let (primary, detail) = report::space_sizes(r, by_allocated);
            println!(
                "\n{:>2}. {}  {}  · {}",
                i + 1,
                primary,
                r.path,
                if item.status == "hold" {
                    "暂缓处理"
                } else {
                    "无法确认可安全删除"
                }
            );
            println!(
                "    复核 {} · 保护 {} · 未分类 {}",
                size(r.review_bytes()),
                size(r.protected_bytes()),
                size(r.other_bytes())
            );
            println!("    {detail}");
            if let Some(h) = &item.history {
                println!("    基线对照  {}", h.describe());
            }
            if !r.other_types.is_empty() {
                let labels = r
                    .other_types
                    .iter()
                    .take(3)
                    .map(|t| format!("{} {}（{} 个）", t.kind.label(), size(t.bytes), t.files))
                    .collect::<Vec<_>>()
                    .join(" · ");
                println!("    类型线索  {labels}");
            }
            if r.review_bytes() > 0 {
                println!(
                    "    复核构成  依赖 {} · 归档 {}",
                    size(r.dependency_bytes),
                    size(r.archive_bytes)
                );
            }
            println!(
                "    共享检查  {} · 已检查 {} 条路径 · 原计量 {} 个去重文件 · 占用 {} 条",
                ledger::explain(item.sharing),
                p.checked_paths,
                r.file_count,
                p.busy_files
            );
            if p.busy_files > 0 {
                let affected = p
                    .busy_logical_bytes
                    .map(size)
                    .unwrap_or_else(|| "未知".to_owned());
                println!("    冲突文件  文件长度合计 {affected} · 请保留，等待占用方正常退出");
            }
            for path in &p.busy_examples {
                println!("    占用示例  {path}");
            }
            if !r.protected_by_reason.is_empty() {
                println!(
                    "    保护类别  {}",
                    r.protected_by_reason
                        .keys()
                        .map(|k| ledger::explain(k))
                        .collect::<Vec<_>>()
                        .join("、")
                );
            }
            if item.reasons.len() > 1 {
                println!(
                    "    暂缓原因  {}",
                    item.reasons[1..]
                        .iter()
                        .map(|s| ledger::explain(s))
                        .collect::<Vec<_>>()
                        .join(" · ")
                );
            }
            println!("    下一步    {}", guidance(item.next_step));
        }
        println!(
            "\n{}\n共享冲突仅代表检查时刻。未见冲突不能证明无人使用，名称和时间不能证明可以删除。",
            report::tool_memory(memory)
        );
    }
    if complete { 0 } else { 4 }
}
