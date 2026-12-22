use crate::{
    cli::Manage,
    failure, git_check,
    ledger::{self, Outcome, Source},
    report::size,
    store,
};
use serde::Serialize;
use serde_json::json;
use std::path::Path;
use taskfoot::{
    contracts::{Budget, Coverage, Status},
    disk::{
        self,
        safety::{self, Intent, Seal},
    },
};
use uuid::Uuid;

pub fn review(root: &Path, top: usize, json: bool) -> i32 {
    let Ok(mut data) = disk::inventory(root, Budget::DEEP) else {
        return failure(json, 2, "invalid_root", "请指定可读取的本地 NTFS 普通目录");
    };
    let git = git_check::inspect(root);
    let (review, _) = safety::inspect(root, &data.scan, top);
    data.stats.tool_memory = taskfoot::memory::ToolMemory::current();
    let complete = data.scan.complete
        && !review.truncated
        && git.state != git_check::State::Unknown
        && review.items.iter().all(|row| {
            matches!(
                row.sharing.as_str(),
                "no_conflict_observed"
                    | "in_use"
                    | "shared_file"
                    | "unexpected_entry"
                    | "named_stream"
                    | "special_attributes"
            )
        });
    // A readable lock is a hint only. No manual path can be certified safe
    // to remove based on name, age or a negative sharing probe.
    let mut reasons = vec!["unknown_origin"];
    if !complete {
        reasons.push("incomplete_review");
    }
    if git.holds() {
        reasons.push(git.hold_code());
    }
    if !data.scan.protections.is_empty() {
        reasons.push("protected_present");
    }
    if data.scan.warnings.iter().any(|w| w == "project_detected") {
        reasons.push("project_detected");
    }
    if data.scan.other_bytes > 0 {
        reasons.push("unknown_contents");
    }
    if data.stats.archive_count > 0 {
        reasons.push("unique_archive_possible");
    }
    if review
        .items
        .iter()
        .any(|r| r.sharing != "no_conflict_observed")
    {
        reasons.push("reference_unresolved");
    }
    if review.items.iter().any(|r| r.sharing == "probe_limit") {
        reasons.push("probe_limit");
    }
    if review
        .items
        .iter()
        .any(|r| r.kind == "dependency" && r.lockfile.is_none())
    {
        reasons.push("rebuild_unknown");
    }
    let hold = reasons.len() > 1;
    let deletion = json!({"scope":"whole_root","status":if hold {"hold"}else{"not_proven"},"permanent_delete_supported":false,
        "safe_bytes":null,"reasons":reasons});
    if json {
        println!(
            "{}",
            json!({"schema_version":1,"scope":"manual_root","attribution":"unknown","read_only":true,"complete":complete,"git":git,"scan":ledger::Usage::from(&data.scan),"checks":review,"stats":data.stats,"deletion":deletion})
        );
    } else {
        println!(
            "整目录删除  {} · 可安全删除的大小未知\n依据        {}",
            if hold {
                "暂缓处理"
            } else {
                "无法确认可安全删除"
            },
            reasons
                .iter()
                .map(|key| ledger::explain(key))
                .collect::<Vec<_>>()
                .join(" · ")
        );
        println!(
            "范围        指定目录 · 归属未知 · 只读复核 · {}\nGit         {}\n复核项      {}，下列 {} / {} 项按单项大小排名，缓存不重复相加\n{}",
            if complete {
                "计量完整"
            } else {
                "检查不完整"
            },
            git.summary(),
            size(data.scan.review_bytes),
            top.min(data.stats.finding_count),
            data.stats.finding_count,
            ledger::checks_text(&review)
        );
        if reasons.contains(&"probe_limit") {
            println!("下一步      如需单独核实，请选中某一项的可信项目根再运行 review --top 1。");
        }
        println!("{}", crate::report::tool_memory(data.stats.tool_memory));
        for warning in &data.scan.warnings {
            println!("注意        {}", ledger::explain(warning));
        }
        println!(
            "Git 仅检查所选根。未见共享冲突不能排除所有活动引用。未验证锁文件内容或可下载性。手动盘点路径不能隔离。"
        );
    }
    if complete { 0 } else { 4 }
}

pub fn bill(id: Uuid, json: bool) -> i32 {
    let Ok(history) = store::load(id) else {
        return failure(json, 3, "invalid_history", "记录缺失或无法核验");
    };
    match ledger::get(&history) {
        Ok(b) => {
            if json {
                println!("{}", serde_json::to_string(&b).unwrap())
            } else {
                print!("{}", ledger::render(&b));
                if let Ok(ctx) = ledger::context(&history)
                    && let Ok(owner) = store::load(ctx.owner)
                {
                    println!(
                        "登记位置    {}\n工作位置    {}",
                        owner.tmp.display(),
                        owner.tmp.with_file_name("work").display()
                    );
                }
            }
            0
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let old = history.report.is_some();
            if json {
                println!(
                    "{}",
                    json!({"schema_version":1,"run_id":id,"outcome":if old{"legacy_report"}else{"unfinished"},"temp":null,"work":null,"holds":["bill_missing"]})
                )
            } else if old {
                println!("此记录仅含原始报告，请用 taskfoot show {id} 查看。")
            } else {
                println!("任务尚未结算，可能正在执行或已经中断。请保留目录。")
            }
            4
        }
        _ => failure(json, 3, "invalid_bill", "账单格式或身份无效"),
    }
}

#[derive(Serialize)]
pub struct Decision {
    pub path: String,
    pub bytes: u64,
    pub kind: String,
    pub state: &'static str,
    pub confirmation: Option<String>,
}

fn rejected(json: bool, code: &'static str) -> i32 {
    failure(
        json,
        4,
        code,
        &format!("无法处理。{}", ledger::explain(code)),
    )
}

/// Discover isolated items even after closing the terminal. Read only the
/// controlled run directories, with no walk of cache contents or workspaces.
/// Counts and sizes are explicitly historical until plan rechecks the seal.
pub struct Vault {
    pub entries: Vec<(Uuid, Option<Seal>)>,
    pub uncertain: usize,
}
pub fn vault_records() -> std::io::Result<Vault> {
    let ids = store::list_ids()?;
    let mut entries = vec![];
    let mut uncertain = 0usize;
    for id in ids {
        let Ok((dir, start)) = store::registration(id) else {
            uncertain += 1;
            continue;
        };
        let Ok(data) = start.pin_data(&dir) else {
            uncertain += 1;
            continue;
        };
        let Ok(children) = std::fs::read_dir(data.path()) else {
            uncertain += 1;
            continue;
        };
        let mut tokens = Vec::new();
        for item in children {
            let Ok(item) = item else {
                uncertain += 1;
                continue;
            };
            let file = item.file_name();
            let Some(t) = file.to_str().and_then(|s| s.strip_prefix("held-")) else {
                continue;
            };
            if t.len() == 24 && t.bytes().all(|b| b.is_ascii_hexdigit()) && tokens.len() < 128 {
                tokens.push(t.to_owned());
            } else {
                uncertain += 1;
            }
        }
        if tokens.is_empty() {
            continue;
        }
        let receipts = dir.read::<Vec<Seal>>("receipts.json").unwrap_or_default();
        for token in tokens {
            let receipt = (receipts.len() <= 128)
                .then(|| receipts.iter().find(|s| s.token(id) == token))
                .flatten();
            if let Some(proof) = receipt.filter(|s| s.held_at(data.path(), id)) {
                entries.push((id, Some(proof.clone())));
            } else {
                entries.push((id, None));
                uncertain += 1;
            }
        }
    }
    entries.sort_by(|(a, p), (b, q)| {
        (a, p.as_ref().map(|s| &s.path)).cmp(&(b, q.as_ref().map(|s| &s.path)))
    });
    Ok(Vault { entries, uncertain })
}
pub fn vault(json: bool) -> i32 {
    let Ok(Vault { entries, uncertain }) = vault_records() else {
        return failure(json, 3, "invalid_history", "无法安全读取任务历史");
    };
    if json {
        let items: Vec<_> = entries.iter().map(|(id, p)| match p {
            Some(s) => json!({"run_id":id,"state":"directory_matched","path":s.path,"kind":s.kind,"recorded_bytes":s.bytes}),
            None => json!({"run_id":id,"state":"unverified","path":null,"kind":null,"recorded_bytes":null}),
        }).collect();
        println!(
            "{}",
            json!({"schema_version":1,"items":items,"unverified":uncertain,"released_bytes":0})
        );
    } else {
        println!(
            "隔离区      发现 {} 处 · 同卷移动不释放空间。以下为原记录大小，未重扫内容。",
            entries.len()
        );
        for (id, receipt) in &entries {
            if let Some(s) = receipt {
                println!(
                    "  {}  {}\n    重新核验并查看恢复命令    taskfoot plan {id}",
                    size(s.bytes),
                    s.path
                );
            } else {
                println!("  {id}  身份或凭据无法核验，请保留。");
            }
        }
        if uncertain > 0 {
            println!("有 {uncertain} 条记录或位置无法核验，清单可能不完整。");
        }
    }
    if uncertain == 0 { 0 } else { 4 }
}

// Checked again on every invocation, including a direct --confirm command.
// A receipt applies only to a single, known cache under this exact run's tmp.
pub enum Denied {
    History,
    Holds(Vec<String>),
    Check(&'static str),
}

pub fn decide(
    id: Uuid,
    request: &Manage,
    workspace: Option<&Path>,
) -> Result<Vec<Decision>, Denied> {
    let h = store::load(id).map_err(|_| Denied::History)?;
    let bill = ledger::get(&h);
    if let Ok(b) = &bill
        && !b.holds.is_empty()
    {
        return Err(Denied::Holds(b.holds.clone()));
    }
    let (Ok(ctx), Ok(dir), Ok(b), Some(report)) = (
        ledger::context(&h),
        store::checked(&h.start),
        bill,
        h.report.as_ref(),
    ) else {
        return Err(Denied::Check("not_managed"));
    };
    if ctx.origin != Source::Command
        || ctx.owner != id
        || b.source != Source::Command
        || b.outcome != Outcome::Succeeded
        || report.status != Status::Complete
        || report.process.coverage != Coverage::Job
        || report.process.exit_code != Some(0)
        || report
            .process
            .remaining
            .as_ref()
            .is_none_or(|p| !p.is_empty())
        || !report.scan.complete
        || b.git_before.holds()
        || b.git_after.holds()
        || b.work.as_ref().is_none_or(|w| !w.complete)
        || b.temp
            .as_ref()
            .is_none_or(|t| !t.complete || t.logical_bytes != report.scan.logical_bytes)
    {
        return Err(Denied::Check("not_managed"));
    }
    let proofs: Vec<Seal> = if b.recoverable_count == 0 {
        vec![]
    } else {
        let Ok(items) = dir.read::<Vec<Seal>>("receipts.json") else {
            return Err(Denied::Check("invalid_evidence"));
        };
        if items.len() != b.recoverable_count
            || items.len() > 128
            || items.iter().any(|s| {
                !safety::valid_receipt(s)
                    || !b.checks.items.iter().any(|r| {
                        r.path == s.path
                            && r.kind == s.kind
                            && r.bytes == Some(s.bytes)
                            && r.basis == "cache_layout"
                    })
                    || !report.scan.findings.iter().any(|f| {
                        f.kind == taskfoot::contracts::Kind::Dependency
                            && s.path.starts_with(&format!("{}/", f.path))
                            && f.bytes >= s.bytes
                    })
            })
        {
            return Err(Denied::Check("invalid_evidence"));
        }
        items
    };
    let (intent, token) = match request {
        Manage::Plan => (Intent::Preview, None),
        Manage::Hold(t) => (Intent::Hold, Some(t)),
        Manage::Restore(t) => (Intent::Restore, Some(t)),
    };
    if let Some(t) = token
        && proofs.iter().filter(|s| s.token(id) == *t).count() != 1
    {
        return Err(Denied::Check("invalid_confirmation"));
    }

    // A change to the user's repository prevents isolation, but not a return
    // to an empty, identity-verified original location.
    let gate = (|| {
        if intent == Intent::Restore || proofs.is_empty() {
            return Ok(());
        }
        let cwd = workspace.ok_or("workspace_changed")?;
        if ctx.cwd.is_none() || disk::directory_id(cwd).ok() != ctx.cwd {
            return Err("workspace_changed");
        }
        let now = git_check::inspect(cwd);
        if now.holds() || now.state != b.git_after.state {
            return Err(now.hold_code());
        }
        if disk::directory_id(&h.tmp.with_file_name("work")).ok() != Some(ctx.work) {
            return Err("identity_changed");
        }
        let fresh = store::measure(&h)?;
        if ledger::contains_sensitive(&fresh) {
            return Err("sensitive_present");
        }
        if !fresh.complete
            || fresh
                .protections
                .iter()
                .any(|p| matches!(p.reason.as_str(), "shared_file" | "git" | "postgres_data"))
        {
            return Err("review_changed");
        }
        // Re-evaluate sharing beyond the cache itself. A dev server may
        // have opened a sibling module since the original observation.
        let (checks, _) = safety::inspect(&h.tmp, &fresh, 64);
        if checks.truncated {
            return Err("probe_limit");
        }
        if checks.items.iter().any(|row| row.sharing == "in_use") {
            return Err("in_use");
        }
        for reason in [
            "named_stream",
            "streams_unverified",
            "special_attributes",
            "review_changed",
            "unexpected_entry",
        ] {
            if checks.items.iter().any(|row| row.sharing == reason) {
                return Err(reason);
            }
        }
        if checks
            .items
            .iter()
            .any(|row| row.sharing != "no_conflict_observed")
        {
            return Err("reference_unresolved");
        }
        Ok(())
    })();
    let data = h
        .start
        .pin_data(&dir)
        .map_err(|_| Denied::Check("identity_changed"))?;
    let mut decisions = Vec::new();
    for proof in &proofs {
        let confirmation = proof.token(id);
        if token.is_some_and(|t| t != &confirmation) {
            continue;
        }
        let apply = |what| safety::apply(data.path(), h.start.temp, id, proof, what);
        let result = match intent {
            Intent::Preview => apply(intent).and_then(|s| {
                if s == "eligible" {
                    gate.map(|_| s)
                } else {
                    Ok(s)
                }
            }),
            Intent::Hold => gate.and_then(|_| apply(intent)),
            Intent::Restore => apply(intent),
        };
        decisions.push(Decision {
            path: proof.path.clone(),
            bytes: proof.bytes,
            kind: proof.kind.clone(),
            state: result.unwrap_or_else(|why| why),
            confirmation: result.ok().map(|_| confirmation),
        });
    }
    Ok(decisions)
}

pub fn manage(id: Uuid, request: Manage, json: bool) -> i32 {
    let cwd = std::env::current_dir().ok();
    let decisions = match decide(id, &request, cwd.as_deref()) {
        Ok(items) => items,
        Err(Denied::History) => return failure(json, 3, "invalid_history", "记录缺失或无法核验"),
        Err(Denied::Check(code)) => return rejected(json, code),
        Err(Denied::Holds(holds)) => {
            if json {
                println!(
                    "{}",
                    json!({"schema_version":1,"error":"not_managed","run_id":id,
                "holds":holds,"items":[],"released_bytes":0})
                );
            } else {
                let why = holds
                    .iter()
                    .map(|s| ledger::explain(s))
                    .collect::<Vec<_>>()
                    .join(" · ");
                println!("暂缓隔离    {why}\n核对依据    taskfoot bill {id}");
            }
            return 4;
        }
    };
    let ok = decisions.iter().all(|d| d.confirmation.is_some());
    if json {
        println!(
            "{}",
            json!({"schema_version":1,"run_id":id,"preview":request==Manage::Plan,"items":decisions,"released_bytes":0})
        );
    } else {
        println!(
            "任务编号    {id}\n{}    只限本次专用 tmp 下的缓存，同卷隔离不释放磁盘空间。",
            if request == Manage::Plan {
                "只读预览"
            } else {
                "本次结果"
            }
        );
        if decisions.is_empty() {
            println!("没有符合规则的缓存，保留其他内容。");
        }
        for item in &decisions {
            println!(
                "{}  {}  {}",
                ledger::explain(item.state),
                size(item.bytes),
                item.path
            );
            if let Some(t) = &item.confirmation {
                match item.state {
                    "eligible" => println!(
                        "  确认该缓存可重建且无人使用后执行 taskfoot quarantine {id} --confirm {t}"
                    ),
                    "isolated" => {
                        println!("  恢复到原位置可执行 taskfoot restore {id} --confirm {t}")
                    }
                    _ => (),
                }
            }
        }
    }
    if ok { 0 } else { 4 }
}
