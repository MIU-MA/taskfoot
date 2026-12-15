//! Host event adapters. No transcripts, prompts or shell commands are stored.
//! Unknown fields are skipped by serde. No event can trigger quarantine.
use crate::{
    failure,
    ledger::{self, Outcome, Source},
    store,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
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

fn start(source: Source, input: &Input, id: Uuid, owner: Uuid) -> io::Result<Value> {
    let base = disk::directory_id(&input.cwd)?;
    if owner != id {
        let first = store::load(owner)?;
        let c = ledger::context(&first)?;
        if c.origin != Source::Orca || c.cwd != Some(base) || c.owner != owner {
            return Err(ledger::invalid());
        }
    }
    let h = match store::begin(id, ledger::source(source).to_owned()) {
        Ok(h) => {
            ledger::register(&h, source, owner, &input.cwd, false)?;
            h
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let existing = store::load(id)?;
            let ctx = ledger::context(&existing)?;
            if ctx.origin != source || ctx.owner != owner || ctx.cwd != Some(base) {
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
    if source == Source::Codex {
        // A command hook cannot set the parent process environment. Keep the
        // additional context independent of untrusted files, labels and paths.
        let message = format!(
            r#"TaskFoot 已登记本轮 {id}。本轮如需临时文件，在合适的 Windows PowerShell 构建或测试进程内可使用以下进程级环境，保留原工作目录。$env:TASKFOOT_RUN_ID='{id}'; $env:TASKFOOT_WORK_DIR=Join-Path $env:LOCALAPPDATA 'TaskFoot\runs\{id}\work'; $env:TEMP=$env:TMP=Join-Path $env:LOCALAPPDATA 'TaskFoot\runs\{id}\tmp'。保持项目配置不变。"#
        );
        return Ok(
            json!({"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":message}}),
        );
    }
    let mut out = json!({"run_id":id});
    if owner == id {
        let ctx = ledger::context(&h)?;
        let work = h.tmp.with_file_name("work");
        if disk::directory_id(&work)? != ctx.work || disk::directory_id(&h.tmp)? != h.start.temp {
            return Err(ledger::invalid());
        }
        // Only the local Orca bridge receives env values, never report exports.
        out["env"] =
            json!({"TEMP":h.tmp,"TMP":h.tmp,"TASKFOOT_WORK_DIR":work,"TASKFOOT_RUN_ID":id});
    }
    Ok(out)
}

fn finish(
    source: Source,
    input: &Input,
    id: Uuid,
    owner: Uuid,
    outcome: Outcome,
) -> io::Result<Value> {
    let h = store::load(id)?;
    let ctx = ledger::context(&h)?;
    if ctx.origin != source || ctx.owner != owner {
        return Err(ledger::invalid());
    }
    match ledger::get(&h) {
        Ok(_) => return Ok(json!({})),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let bill = ledger::account(&h, &ctx, outcome, &input.cwd, None)?;
    let summary = format!(
        "TaskFoot {} · 临时目录 {} · 工作目录 {} · {} · taskfoot bill {id}",
        ledger::outcome(bill.outcome),
        ledger::amount(bill.temp.as_ref()),
        ledger::amount(bill.work.as_ref()),
        bill.git_after.summary()
    );
    Ok(if source == Source::Codex {
        json!({"systemMessage":summary})
    } else {
        json!({"run_id":id,"summary":summary})
    })
}

fn accept(source: Source) -> io::Result<Value> {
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
    let id = task_id(source, &input.session_id, &input.turn_id);
    let owner = if source == Source::Orca {
        task_id(source, &input.session_id, &input.session_id)
    } else {
        id
    };
    match (source, input.hook_event_name.as_str()) {
        (Source::Codex, "UserPromptSubmit") | (Source::Orca, "start") => {
            start(source, &input, id, owner)
        }
        (Source::Codex, "Stop") => finish(source, &input, id, owner, Outcome::Stopped),
        (Source::Codex, "Interrupt") => finish(source, &input, id, owner, Outcome::Interrupted),
        (Source::Orca, "done") => {
            let outcome = match input.outcome.as_deref() {
                Some("success") => Outcome::Succeeded,
                Some("failure") => Outcome::Failed,
                Some("cancellation" | "superseded" | "interruption") => Outcome::Interrupted,
                _ => Outcome::Stopped,
            };
            finish(source, &input, id, owner, outcome)
        }
        _ => Err(ledger::invalid()),
    }
}

pub fn handle(source: Source) -> i32 {
    match accept(source) {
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

fn write_config(cwd: &Path, config: &str) -> io::Result<()> {
    let initial = disk::directory_id(cwd)?;
    let dir = cwd.join(".codex");
    if let Err(e) = fs::create_dir(&dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let dir_id = disk::directory_id(&dir)?;
    if disk::directory_id(cwd)? != initial || dir_id.volume != initial.volume {
        return Err(ledger::invalid());
    }
    disk::write_new(&dir.join("hooks.json"), config.as_bytes())
}

pub fn connect(install: bool) -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        return 2;
    };
    let Some(path) = exe.to_str().filter(|p| {
        !p.contains([
            '%', '!', '"', '\n', '\r', '$', '\x60', '^', ';', '|', '<', '>',
        ])
    }) else {
        return failure(
            false,
            2,
            "unsupported_path",
            "请将程序放在不含 shell 特殊字符的固定路径。",
        );
    };
    let command = if path
        .chars()
        .any(|c| c.is_whitespace() || "&()'".contains(c))
    {
        format!("\"{path}\" hook codex")
    } else {
        format!("{path} hook codex")
    };
    let mut hooks = json!({});
    for (event, limit) in [("UserPromptSubmit", 8), ("Stop", 45), ("Interrupt", 3)] {
        hooks[event] = json!([{"hooks":[{"type":"command","command":command,"timeout":limit}]}])
    }
    let config = serde_json::to_string_pretty(&json!({"hooks":hooks})).unwrap();
    if install {
        if std::env::current_dir()
            .and_then(|p| write_config(&p, &config))
            .is_err()
        {
            return failure(
                false,
                3,
                "config_preserved",
                "配置已存在或目录无法核验，未覆盖已有文件。运行 taskfoot connect codex 查看配置。",
            );
        }
        println!(
            "已在当前目录新建 .codex/hooks.json。在可信项目中使用 /hooks 检查并信任三项定义。"
        );
    } else {
        println!("{config}")
    }
    0
}
