//! Historical snapshots only. Never rescan real workspaces or sum different
//! turns of the same session. Export a bounded, path-free projection.
use crate::{
    failure,
    ledger::{self, Outcome, Source, Usage},
    report::size,
    store,
};
use serde::Serialize;
use std::{io, path::Path};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

#[derive(Serialize)]
pub struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<crate::trace::Preview>,
    pub codex_turns: bool,
    pub run_id: Uuid,
    pub label: String,
    pub started_at: String,
    pub source: Source,
    pub outcome: Outcome,
    pub scope: &'static str,
    pub elapsed_ms: Option<u64>,
    pub exit_code: Option<u32>,
    pub cpu_ms: Option<u64>,
    pub peak_commit_bytes: Option<u64>,
    pub tool_memory: Option<taskfoot::memory::ToolMemory>,
    pub remaining: Option<usize>,
    pub temp: Option<Usage>,
    pub work: Option<Usage>,
    pub git_before: Option<String>,
    pub git_after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<crate::git_check::GitRef>,
    pub holds: Vec<String>,
    pub reasons: Vec<String>,
    pub recoverable_count: usize,
}
#[derive(Serialize)]
pub struct Timeline {
    pub schema_version: u32,
    pub generated_at: String,
    pub found: usize,
    pub invalid: usize,
    pub truncated: bool,
    pub rows: Vec<Row>,
}

pub(crate) fn row(h: &store::History) -> io::Result<Row> {
    let id = h.start.run_id;
    let mut out = Row {
        resources: None,
        codex_turns: false,
        run_id: id,
        label: h.start.label.clone(),
        started_at: h.start.started_at.clone(),
        source: Source::Command,
        outcome: Outcome::Unfinished,
        scope: "unfinished",
        elapsed_ms: None,
        exit_code: None,
        cpu_ms: None,
        peak_commit_bytes: None,
        tool_memory: None,
        remaining: None,
        temp: None,
        work: None,
        git_before: None,
        git_after: None,
        git_ref: None,
        holds: vec![],
        reasons: vec![],
        recoverable_count: 0,
    };
    match ledger::get(h) {
        Ok(b) => {
            out.codex_turns = b.codex_turns;
            out.source = b.source;
            out.outcome = b.outcome;
            out.elapsed_ms = b.elapsed_ms;
            out.scope = b.source.scope();
            out.exit_code = b.exit_code;
            out.cpu_ms = b.cpu_ms;
            out.peak_commit_bytes = b.peak_commit_bytes;
            out.tool_memory = b.tool_memory;
            out.remaining = b.remaining;
            out.temp = b.temp;
            out.work = b.work;
            out.git_before = Some(b.git_before.summary());
            out.git_after = Some(b.git_after.summary());
            out.git_ref = b.git_ref;
            out.holds = b.holds;
            out.recoverable_count = b.recoverable_count;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(report) = &h.report {
                out.elapsed_ms = Some(report.elapsed_ms);
                out.exit_code = report.process.exit_code;
                out.outcome = match report.process.exit_code {
                    Some(0) => Outcome::Succeeded,
                    Some(_) => Outcome::Failed,
                    None => Outcome::Unfinished,
                };
                out.cpu_ms = report.process.cpu_ms;
                out.peak_commit_bytes = report.process.peak_commit_bytes;
                out.remaining = report.process.remaining.as_ref().map(Vec::len);
                out.holds = report.holds.clone();
                out.holds.push("legacy_report".into());
                out.scope = "legacy_report";
                out.temp = Some(Usage::from(&report.scan));
            } else {
                if let Ok(ctx) = ledger::context(h) {
                    out.codex_turns = ctx.codex_turns;
                    out.source = ctx.origin;
                    out.git_before = Some(ctx.git_before.summary());
                    out.git_ref = ctx.git_ref;
                }
                out.holds.push("unfinished".into());
            }
        }
        Err(e) => return Err(e),
    }
    out.reasons = out
        .holds
        .iter()
        .map(|s| ledger::explain(s).to_owned())
        .collect();
    Ok(out)
}

pub fn recent(limit: usize) -> io::Result<Timeline> {
    recent_with(limit, crate::trace::preview)
}

pub(crate) fn recent_with(
    limit: usize,
    mut preview: impl FnMut(&store::History) -> Option<crate::trace::Preview>,
) -> io::Result<Timeline> {
    let ids = store::list_ids()?;
    let mut data = Timeline {
        schema_version: 1,
        generated_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| ledger::invalid())?,
        found: ids.len(),
        invalid: 0,
        truncated: false,
        rows: vec![],
    };
    let mut starts = vec![];
    for id in ids {
        if let Ok((_, s)) = store::registration(id)
            && let Ok(t) = OffsetDateTime::parse(&s.started_at, &Rfc3339)
        {
            starts.push((t, id))
        } else {
            data.invalid += 1;
        }
    }
    starts.sort_unstable_by(|a, b| b.cmp(a));
    for (_, id) in starts {
        if data.rows.len() == limit {
            data.truncated = true;
            break;
        }
        if let Ok(h) = store::load(id)
            && let Ok(mut r) = row(&h)
        {
            if r.source == Source::Command {
                r.resources = preview(&h)
            }
            data.rows.push(r)
        } else {
            data.invalid += 1;
        }
    }
    Ok(data)
}

fn html(data: &Timeline) -> String {
    crate::offline::html(include_str!("dashboard.html"), data)
}

pub fn run(limit: usize, out: Option<&Path>, json: bool) -> i32 {
    let Ok(data) = recent(limit) else {
        return failure(json, 3, "invalid_history", "无法安全读取任务历史");
    };
    if let Some(path) = out {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("html"))
            || taskfoot::disk::write_new(path, html(&data).as_bytes()).is_err()
        {
            return failure(
                json,
                3,
                "output_unavailable",
                "请指定本地普通目录下新的 .html 文件。已有文件不会被覆盖。",
            );
        }
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version":1,"written":true,"rows":data.rows.len(),"invalid":data.invalid,"truncated":data.truncated})
            )
        } else {
            println!(
                "离线账单    {}\n已导出 {} 条，跳过 {} 条无效记录。包含任务标签，请在分享前复核。",
                path.display(),
                data.rows.len(),
                data.invalid
            )
        }
    } else if json {
        println!("{}", serde_json::to_string(&data).unwrap())
    } else {
        println!(
            "最近 {} / {} 条 · 退出时留存快照 · 不同轮次不累计",
            data.rows.len(),
            data.found
        );
        if data.rows.is_empty() {
            println!("暂无可用记录。使用 taskfoot run 启动命令后再查看。")
        }
        for r in &data.rows {
            let title = match r.source {
                Source::Command => format!("命令  {}", r.label),
                Source::Codex => "Codex 回合 · 建议目录".to_owned(),
                Source::Orca if r.codex_turns => "Orca 终端 · Codex 回合".to_owned(),
                Source::Orca => "Orca 状态快照 · 启动时也可能触发".to_owned(),
            };
            let value = r
                .temp
                .as_ref()
                .map(|t| size(t.review_bytes))
                .unwrap_or("未知".into());
            println!(
                "\n{}  {}  {}\n  临时 {} · 复核 {} · 工作 {} · {}\n  {}",
                r.started_at,
                title,
                ledger::outcome(r.outcome),
                ledger::amount(r.temp.as_ref()),
                value,
                ledger::amount(r.work.as_ref()),
                if r.holds.is_empty() {
                    format!("可预览 {} 处缓存", r.recoverable_count)
                } else {
                    r.reasons.join(" · ")
                },
                r.run_id
            );
            if let Some(v) = &r.resources {
                println!(
                    "  {} · 末次文件 {} · NTFS 分配 {} · {} 次采样",
                    v.state(),
                    v.logical_bytes.map(size).unwrap_or_else(|| "未知".into()),
                    v.allocated_bytes.map(size).unwrap_or_else(|| "未知".into()),
                    v.samples
                );
            }
        }
        if data.invalid > 0 {
            println!("另有 {} 条记录无法核验。", data.invalid)
        }
        println!(
            "\n资源走势用 taskfoot trace <任务编号>，查看详情用 taskfoot bill <任务编号>，原始记录用 taskfoot show <任务编号>。"
        );
    }
    if data.invalid == 0 { 0 } else { 4 }
}
