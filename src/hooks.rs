//! Host event adapters. No transcripts, prompts or shell commands are stored.
//! Unknown fields are skipped by serde. No event can trigger quarantine.
use crate::{
    ledger::{self, Outcome, Source},
    store,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::PathBuf,
};
use taskfoot::disk;
use uuid::Uuid;

#[derive(Deserialize)]
struct Input {
    hook_event_name: String,
    session_id: String,
    turn_id: String,
    cwd: PathBuf,
    #[serde(default)]
    outcome: Option<String>,
}
const MAX: u64 = 4 * 1024 * 1024;
fn task_id(source: Source, session: &str, turn: &str) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"taskfoot:v3:hook");
    hash.update(match source {
        Source::Codex => b"codex",
        Source::Orca => b"orca!",
        _ => unreachable!(),
    });
    for value in [session, turn] {
        hash.update((value.len() as u32).to_be_bytes());
        hash.update(value.as_bytes());
    }
    let mut id = [0u8; 16];
    id.copy_from_slice(&hash.finalize()[..16]);
    id[6] = (id[6] & 15) | 0x80;
    id[8] = (id[8] & 63) | 0x80;
    Uuid::from_bytes(id)
}

fn start(
    source: Source,
    input: &Input,
    id: Uuid,
    owner: Uuid,
    registration: Option<Uuid>,
    codex_turns: bool,
) -> io::Result<Value> {
    let base = disk::directory_id(&input.cwd)?;
    if owner != id {
        let first = store::load(owner)?;
        let c = ledger::context(&first)?;
        if c.origin != Source::Orca
            || c.codex_turns != codex_turns
            || c.cwd != Some(base)
            || c.owner != owner
            || c.registration != registration
        {
            return Err(ledger::invalid());
        }
    }
    // This is an advisory interface. Only an explicit run owns command launch.
    // Never block a host session or retry a user's command on an unavailable drive.
    let plan = if id == owner {
        match crate::guard::prepare(&input.cwd, &Default::default(), false) {
            Ok(p) => p,
            Err(e) => {
                let low = e.starts_with(crate::guard::LOW);
                let warning = if low {
                    "TaskFoot 检测到存储盘余量低于门槛，未分配专用目录。请先核对空间，暂缓大批量写入。"
                } else {
                    "TaskFoot 存储位置不可用，本轮未分配专用目录。请先核对防护设置。"
                };
                return Ok(if source == Source::Codex {
                    json!({"systemMessage":warning,"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":warning}})
                } else {
                    json!({"guard_warning":if low{"low_space"}else{"storage_unavailable"}})
                });
            }
        }
    } else {
        None
    };
    let created = if plan.is_some() {
        store::begin_with(id, ledger::source(source).to_owned(), plan.as_ref())
    } else {
        store::begin(id, ledger::source(source).to_owned())
    };
    let h = match created {
        Ok(h) => {
            ledger::register(
                &h,
                source,
                owner,
                &input.cwd,
                false,
                registration,
                codex_turns,
            )?;
            h
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let existing = store::load(id)?;
            let ctx = ledger::context(&existing)?;
            if ctx.origin != source
                || ctx.codex_turns != codex_turns
                || ctx.owner != owner
                || ctx.registration != registration
                || ctx.cwd != Some(base)
            {
                return Err(ledger::invalid());
            }
            match ledger::get(&existing) {
                Ok(_) => return Ok(json!({})),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            if disk::directory_id(&existing.tmp)? != existing.start.temp
                || disk::directory_id(&existing.tmp.with_file_name("work"))? != ctx.work
            {
                return Err(ledger::invalid());
            }
            existing
        }
        Err(e) => return Err(e),
    };
    let _data = h.start.pin_data(&store::checked(&h.start)?)?;
    if source == Source::Codex {
        // A command hook cannot set the parent process environment. Keep the
        // additional context independent of untrusted files, labels and paths.
        let message = crate::guard::suggestion(&h).unwrap_or_else(||format!(
            r#"TaskFoot 已登记本轮 {id}。本轮如需临时文件，在合适的 Windows PowerShell 构建或测试进程内可使用以下进程级环境，保留原工作目录。$env:TASKFOOT_RUN_ID='{id}'; $env:TASKFOOT_WORK_DIR=Join-Path $env:LOCALAPPDATA 'TaskFoot\runs\{id}\work'; $env:TEMP=$env:TMP=Join-Path $env:LOCALAPPDATA 'TaskFoot\runs\{id}\tmp'。保持项目配置不变。"#
        ));
        return Ok(
            json!({"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":message}}),
        );
    }
    let mut out = json!({"run_id":id});
    if codex_turns {
        out["completion_trigger"] = json!("codex_hooks");
    }
    if owner == id {
        let ctx = ledger::context(&h)?;
        let work = h.tmp.with_file_name("work");
        if disk::directory_id(&work)? != ctx.work || disk::directory_id(&h.tmp)? != h.start.temp {
            return Err(ledger::invalid());
        }
        // Only the local Orca bridge receives env values, never report exports.
        out["env"] =
            json!({"TEMP":h.tmp,"TMP":h.tmp,"TASKFOOT_WORK_DIR":work,"TASKFOOT_RUN_ID":id});
        if let Some(g) = &h.start.guard
            && let Some(cache) = g.cache()?
        {
            out["env"]["CARGO_TARGET_DIR"] = json!(cache);
        }
    }
    Ok(out)
}

fn finish(
    source: Source,
    input: &Input,
    id: Uuid,
    owner: Uuid,
    outcome: Outcome,
    registration: Option<Uuid>,
    codex_turns: bool,
) -> io::Result<Value> {
    let h = store::load(id)?;
    let ctx = ledger::context(&h)?;
    if ctx.origin != source
        || ctx.codex_turns != codex_turns
        || ctx.owner != owner
        || ctx.registration != registration
        || ctx.cwd != Some(disk::directory_id(&input.cwd)?)
    {
        return Err(ledger::invalid());
    }
    match ledger::get(&h) {
        Ok(_) if source == Source::Orca => return Ok(json!({"run_id":id})),
        Ok(_) => return Ok(json!({})),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let bill = ledger::account(&h, &ctx, outcome, &input.cwd, None)?;
    let scope = if source == Source::Codex {
        "建议目录"
    } else {
        "会话快照"
    };
    let summary = format!(
        "TaskFoot {} · {scope} · 临时 {} · 工作 {} · {} · taskfoot bill {id}",
        ledger::outcome(bill.outcome),
        ledger::amount(bill.temp.as_ref()),
        ledger::amount(bill.work.as_ref()),
        bill.git_after.summary()
    );
    let summary = if let Some(p) = &bill.prevention {
        format!("{summary}\n{}", p.describe())
    } else {
        summary
    };
    Ok(if source == Source::Codex {
        json!({"systemMessage":summary})
    } else {
        json!({"run_id":id,"summary":summary})
    })
}

/// A project hook may also run inside an Orca terminal or an explicit
/// 'taskfoot run'. An environment variable alone is not a binding. Compare
/// all four values, both recorded directories and the workspace identity.
/// Never resolve or read a path supplied by those environment variables.
fn inherited(workspace: &std::path::Path) -> Option<(store::History, ledger::Context)> {
    let id = crate::contracts::parse_id(&std::env::var_os("TASKFOOT_RUN_ID")?)?;
    let h = store::load(id).ok()?;
    let ctx = ledger::context(&h).ok()?;
    let work = h.tmp.with_file_name("work");
    if !matches!(ctx.origin, Source::Command | Source::Orca)
        || ctx.owner != id
        || ctx.origin == Source::Command && h.report.is_some()
        || std::env::var_os("TEMP")? != h.tmp.as_os_str()
        || std::env::var_os("TMP")? != h.tmp.as_os_str()
        || std::env::var_os("TASKFOOT_WORK_DIR")? != work.as_os_str()
        || ctx.cwd != Some(disk::directory_id(workspace).ok()?)
        || ctx.work != disk::directory_id(&work).ok()?
        || h.start.temp != disk::directory_id(&h.tmp).ok()?
    {
        return None;
    }
    if let Some(previous) = ctx.registration
        && crate::connect::orca::current_registration(workspace)? != previous
    {
        return None;
    }
    Some((h, ctx))
}

/// One terminal owns one pair of directories. Only a verified prompt may
/// claim its first snapshot. Keep hashes, never the provider's session id.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FirstTurn {
    owner: Uuid,
    session: Uuid,
    turn: Uuid,
}

pub(crate) fn valid_claim(dir: &store::StateDir, owner: Uuid) -> bool {
    dir.read_limited::<FirstTurn>("codex-first.json", 4096)
        .is_ok_and(|v| {
            v.owner == owner && v.turn.get_version_num() == 8 && v.session.get_version_num() == 8
        })
}

fn paired_turn(
    input: &Input,
    turn: Uuid,
    history: &store::History,
    ctx: &ledger::Context,
) -> io::Result<Value> {
    const NAME: &str = "codex-first.json";
    let owner = ctx.owner;
    let session = task_id(Source::Codex, &input.session_id, &input.session_id);
    let submit = input.hook_event_name == "UserPromptSubmit";
    let dir = store::checked(&history.start)?;
    let read = || dir.read_limited::<FirstTurn>(NAME, 4096);
    let first = match read() {
        Ok(first) => first,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !submit {
                return Ok(json!({}));
            }
            let value = FirstTurn {
                owner,
                session,
                turn,
            };
            match dir.publish(NAME, &value) {
                Ok(()) => value,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => read()?,
                Err(e) => return Err(e),
            }
        }
        Err(e) => return Err(e),
    };
    if first.owner != owner || first.session != session {
        // A different nested Codex session is not this terminal's next turn.
        return Ok(json!({}));
    }
    let id = if first.turn == turn {
        owner
    } else {
        task_id(Source::Orca, &owner.to_string(), &turn.to_string())
    };
    if submit {
        if id != owner {
            start(Source::Orca, input, id, owner, ctx.registration, true)?;
        }
        return Ok(json!({}));
    }
    let outcome = match input.hook_event_name.as_str() {
        "Stop" => Outcome::Stopped,
        "Interrupt" => Outcome::Interrupted,
        _ => return Err(ledger::invalid()),
    };
    let response = finish(
        Source::Orca,
        input,
        id,
        owner,
        outcome,
        ctx.registration,
        true,
    )?;
    Ok(match response.get("summary") {
        Some(text) => json!({"systemMessage":text}),
        None => json!({}),
    })
}

fn accept(source: Source, bound: bool) -> io::Result<Value> {
    let mut bytes = Vec::new();
    io::stdin().take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Err(ledger::invalid());
    }
    let input: Input = serde_json::from_slice(&bytes).map_err(|_| ledger::invalid())?;
    drop(bytes);
    if !input.cwd.is_absolute()
        || [&input.session_id, &input.turn_id]
            .iter()
            .any(|s| s.is_empty() || s.len() > 512 || s.chars().any(char::is_control))
    {
        return Err(ledger::invalid());
    }
    // Keep an authorized root pinned until the event has been handled.
    let workspace = if bound {
        match crate::connect::orca::authorized(&input.cwd)? {
            Some(project) => Some(project),
            None => return Ok(json!({})),
        }
    } else {
        None
    };
    let registration = workspace.as_ref().map(|(_, id)| *id);
    let id = task_id(source, &input.session_id, &input.turn_id);
    if source == Source::Codex
        && let Some((history, ctx)) = inherited(&input.cwd)
        && matches!(store::registration(id),Err(e) if e.kind()==io::ErrorKind::NotFound)
    {
        if ctx.codex_turns {
            return paired_turn(&input, id, &history, &ctx);
        }
        return Ok(json!({}));
    }
    let owner = if source == Source::Orca {
        task_id(source, &input.session_id, &input.session_id)
    } else {
        id
    };
    match (source, input.hook_event_name.as_str()) {
        (Source::Orca, "codex_launch") if bound && id == owner => {
            let paired = workspace
                .as_ref()
                .is_some_and(|(p, _)| crate::connect::codex_ready(p));
            start(source, &input, id, owner, registration, paired)
        }
        (Source::Codex, "UserPromptSubmit") | (Source::Orca, "start") => {
            start(source, &input, id, owner, registration, false)
        }
        (Source::Codex, "Stop") => finish(
            source,
            &input,
            id,
            owner,
            Outcome::Stopped,
            registration,
            false,
        ),
        (Source::Codex, "Interrupt") => finish(
            source,
            &input,
            id,
            owner,
            Outcome::Interrupted,
            registration,
            false,
        ),
        (Source::Orca, "done") => {
            let outcome = match input.outcome.as_deref() {
                Some("success") => Outcome::Succeeded,
                Some("failure") => Outcome::Failed,
                Some("cancellation" | "superseded" | "interruption") => Outcome::Interrupted,
                _ => Outcome::Stopped,
            };
            finish(source, &input, id, owner, outcome, registration, false)
        }
        _ => Err(ledger::invalid()),
    }
}

pub fn handle(source: Source, bound: bool) -> i32 {
    match accept(source, bound) {
        Ok(v) => {
            println!("{v}");
            0
        }
        Err(_) => {
            // Never send a blocking decision or a continuation to Codex.
            eprintln!("TaskFoot 未能登记或结算该事件，未记录事件原文。");
            if source == Source::Codex {
                println!("{{}}");
                0
            } else {
                println!("{{}}");
                4
            }
        }
    }
}
