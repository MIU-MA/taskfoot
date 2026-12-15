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
struct Row {
    run_id: Uuid,
    label: String,
    started_at: String,
    source: Source,
    outcome: Outcome,
    scope: &'static str,
    elapsed_ms: Option<u64>,
    exit_code: Option<u32>,
    cpu_ms: Option<u64>,
    peak_commit_bytes: Option<u64>,
    tool_memory: Option<taskfoot::memory::ToolMemory>,
    remaining: Option<usize>,
    temp: Option<Usage>,
    work: Option<Usage>,
    git_before: Option<String>,
    git_after: Option<String>,
    holds: Vec<String>,
    reasons: Vec<String>,
    recoverable_count: usize,
}
#[derive(Serialize)]
struct Timeline {
    schema_version: u32,
    generated_at: String,
    found: usize,
    invalid: usize,
    truncated: bool,
    rows: Vec<Row>,
}

fn row(id: Uuid) -> io::Result<Row> {
    let h = store::load(id)?;
    let mut out = Row {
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
        holds: vec![],
        reasons: vec![],
        recoverable_count: 0,
    };
    match ledger::get(&h) {
        Ok(b) => {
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
            out.holds = b.holds;
            out.recoverable_count = b.recoverable_count;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(report) = h.report {
                out.elapsed_ms = Some(report.elapsed_ms);
                out.exit_code = report.process.exit_code;
                out.outcome = match report.process.exit_code {
                    Some(0) => Outcome::Succeeded,
                    Some(_) => Outcome::Failed,
                    None => Outcome::Unfinished,
                };
                out.cpu_ms = report.process.cpu_ms;
                out.peak_commit_bytes = report.process.peak_commit_bytes;
                out.remaining = report.process.remaining.map(|v| v.len());
                out.holds = report.holds;
                out.holds.push("legacy_report".into());
                out.scope = "legacy_report";
                out.temp = Some(Usage::from(&report.scan));
            } else {
                if let Ok(ctx) = ledger::context(&h) {
                    out.source = ctx.origin;
                    out.git_before = Some(ctx.git_before.summary());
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

fn recent(limit: usize) -> io::Result<Timeline> {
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
        if let Ok(r) = row(id) {
            data.rows.push(r)
        } else {
            data.invalid += 1;
        }
    }
    Ok(data)
}

fn html(data: &Timeline) -> String {
    // Data is text, never a fragment of HTML or executable JavaScript. Keep
    // the inert script node unclosable even for manually edited state files.
    let json = serde_json::to_string(data)
        .unwrap()
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    include_str!("dashboard.html")
        .replacen("__TASKFOOT_VERSION__", taskfoot::contracts::VERSION, 1)
        .replacen("__TASKFOOT_JSON__", &json, 1)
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
            let value = r
                .temp
                .as_ref()
                .map(|t| size(t.review_bytes))
                .unwrap_or("未知".into());
            println!(
                "\n{}  {}  {}  {}\n  临时 {} · 复核 {} · 工作 {} · {}\n  {}",
                r.started_at,
                ledger::source(r.source),
                r.label,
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
        }
        if data.invalid > 0 {
            println!("另有 {} 条记录无法核验。", data.invalid)
        }
        println!("\n查看详情用 taskfoot bill <任务编号>，原始记录用 taskfoot show <任务编号>。");
    }
    if data.invalid == 0 { 0 } else { 4 }
}
