use super::{Project, codex, orca};
use crate::{
    ledger::{self, Outcome, Source},
    store,
};
use serde::Serialize;
use std::{
    io,
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

/// Evidence is the latest local registration for this exact workspace, not an
/// inference about a live session, host settings or the state of user consent.
#[derive(Serialize)]
struct Event {
    completion_trigger: &'static str,
    run_id: Uuid,
    started_at: String,
    outcome: Outcome,
    temp_bytes: Option<u64>,
    work_bytes: Option<u64>,
    complete: bool,
}
impl Event {
    fn read(id: Uuid, source: Source, project: &Project) -> io::Result<Self> {
        let h = store::load(id)?;
        let ctx = ledger::context(&h)?;
        if ctx.origin != source || ctx.cwd != Some(project.id()) {
            return Err(ledger::invalid());
        }
        let mut event = Self {
            completion_trigger: if source == Source::Codex || ctx.codex_turns {
                "codex_hooks"
            } else {
                "terminal_status"
            },
            run_id: id,
            started_at: h.start.started_at.clone(),
            outcome: Outcome::Unfinished,
            temp_bytes: None,
            work_bytes: None,
            complete: false,
        };
        match ledger::get(&h) {
            Ok(b) if b.source == source && b.codex_turns == ctx.codex_turns => {
                event.outcome = b.outcome;
                event.complete = b.temp.as_ref().is_some_and(|t| t.complete)
                    && b.work.as_ref().is_some_and(|w| w.complete);
                event.temp_bytes = b.temp.map(|u| u.logical_bytes);
                event.work_bytes = b.work.map(|u| u.logical_bytes);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(ledger::invalid()),
        }
        Ok(event)
    }
}

#[derive(Default)]
struct Evidence {
    codex: Option<Event>,
    orca: Option<Event>,
    partial: bool,
}
fn history(project: &Project) -> Evidence {
    let mut evidence = Evidence::default();
    let Ok(ids) = store::list_ids() else {
        evidence.partial = true;
        return evidence;
    };
    let begin = Instant::now();
    let mut recent = [None, None];
    for (i, id) in ids.into_iter().enumerate() {
        if i >= 4096 || begin.elapsed() >= Duration::from_secs(2) {
            evidence.partial = true;
            break;
        }
        let Ok((dir, start)) = store::registration(id) else {
            evidence.partial = true;
            continue;
        };
        if !matches!(start.label.as_str(), "Codex" | "Orca") {
            continue;
        }
        let Ok(ctx) = dir.read_limited::<ledger::Context>("context.json", 32 * 1024) else {
            evidence.partial = true;
            continue;
        };
        if ctx.origin == Source::Command || ctx.cwd != Some(project.id()) {
            continue;
        }
        let Ok(t) = OffsetDateTime::parse(&start.started_at, &Rfc3339) else {
            evidence.partial = true;
            continue;
        };
        let latest = &mut recent[usize::from(ctx.origin == Source::Orca)];
        if latest.is_none_or(|old| (t, id) > old) {
            *latest = Some((t, id));
        }
    }
    for (index, source, slot) in [
        (0, Source::Codex, &mut evidence.codex),
        (1, Source::Orca, &mut evidence.orca),
    ] {
        if let Some((_, id)) = recent[index] {
            match Event::read(id, source, project) {
                Ok(e) => *slot = Some(e),
                Err(_) => evidence.partial = true,
            }
        }
    }
    evidence
}
fn print_event(event: Option<&Event>) {
    match event {
        None => println!("  暂未查到本项目的事件记录"),
        Some(e) => {
            let suffix = if e.outcome == Outcome::Unfinished {
                "已登记，尚无结束记录"
            } else {
                ledger::outcome(e.outcome)
            };
            println!("  {}  {}  taskfoot bill {}", e.started_at, suffix, e.run_id);
            if e.completion_trigger == "terminal_status" {
                println!("  依据为终端状态，启动时也可能触发。多条快照可能属于同一会话。");
            } else if e.outcome == Outcome::Unfinished {
                println!("  等待 Codex 回调。若任务已结束，请在 /hooks 核对三条项目定义。");
            } else {
                println!("  依据为 Codex 回合事件。");
            }
            if let (Some(t), Some(w)) = (e.temp_bytes, e.work_bytes) {
                let note = if !e.complete {
                    "（计量不完整）"
                } else if t == 0 && w == 0 {
                    "（仅这两处未见留存）"
                } else {
                    ""
                };
                println!(
                    "  临时目录 {} · 工作目录 {}{}",
                    crate::report::size(t),
                    crate::report::size(w),
                    note
                )
            }
        }
    }
}
pub(super) fn show(project: &Project, json: bool) -> i32 {
    use codex::State;
    let codex = codex::state(project);
    let orca = orca::state(project);
    let evidence = history(project);
    let partial = evidence.partial
        || matches!(orca, orca::State::Unsafe | orca::State::Stale)
        || matches!(
            codex,
            State::Unsafe | State::Conflict | State::Partial | State::Previous
        );
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"scope":"current_workspace","partial":partial,
            "history_partial":evidence.partial,
            "codex":{"configuration":codex,"trust":"unknown","latest":evidence.codex},
            "orca":{"configuration":orca,"trust":"unknown","latest":evidence.orca}})
        );
    } else {
        println!("当前工作区    {}", project.path().display());
        let state = match codex {
            State::Ready => "已配置 3 项，在 Codex 用 /hooks 检查信任状态",
            State::Missing => "未配置。可用 taskfoot connect codex --install",
            State::Other => "已有其他配置。先审阅，再用 taskfoot connect codex --merge",
            State::Partial | State::Previous => {
                "配置不完整或使用旧启动语法。审阅后用 taskfoot connect codex --merge"
            }
            State::Conflict => "定义重复或命令有变化，请用 /hooks 复核",
            State::Unsafe => "配置无法安全核验，已保留原件",
        };
        println!("Codex 项目钩子    {state}");
        print_event(evidence.codex.as_ref());
        let text = match orca {
            orca::State::Missing => "未登记。可用 taskfoot connect orca --prepare",
            orca::State::Prepared => "工作区已登记，接入包校验通过。请在 Orca 核对启用状态",
            orca::State::Disabled => "已停用当前工作区的接入包",
            orca::State::Stale => {
                "工作区或程序已变化，请确认后重新运行 taskfoot connect orca --prepare"
            }
            orca::State::Unsafe => "无法核验登记或插件包。请检查文件和权限",
        };
        println!("Orca 终端插件    {text}");
        print_event(evidence.orca.as_ref());
        if evidence.partial {
            println!("历史读取不完整，仅列已核验的记录。");
        }
        println!("记录取自同一目录身份，无法确认宿主当前是否授权。两类事件只观察，不提供隔离。");
    }
    if partial { 4 } else { 0 }
}
