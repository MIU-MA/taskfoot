//! Per-run ledger, independent of the immutable v1 report. Only context and
//! recovery receipts contain local file identities. No commands or prompts.
use crate::{
    git_check::{self, Git, GitRef, State},
    report::size,
    store::{self, History},
};
use serde::{Deserialize, Serialize};
use std::{fmt::Write, io, path::Path};
use taskfoot::{
    contracts::{Budget, DirectoryId, ReportV1, ScanResult, Status},
    disk::{
        self,
        safety::{self, Review, Seal},
    },
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Command,
    Codex,
    Orca,
}

impl Source {
    pub fn scope(self) -> &'static str {
        match self {
            Self::Command => "run_temp",
            Self::Codex => "suggested_directories",
            Self::Orca => "session_snapshot",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    Failed,
    Stopped,
    Interrupted,
    Running,
    Unfinished,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Context {
    #[serde(default)]
    pub codex_turns: bool,
    #[serde(default)]
    pub cargo_target: bool,
    pub run_id: Uuid,
    pub origin: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration: Option<Uuid>,
    pub owner: Uuid,
    pub work: DirectoryId,
    pub cwd: Option<DirectoryId>,
    pub git_before: Git,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<GitRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub complete: bool,
    pub logical_bytes: u64,
    pub review_bytes: u64,
    pub protected_bytes: u64,
    pub other_bytes: u64,
    pub skipped_entries: u64,
    pub warnings: Vec<String>,
}
impl From<&ScanResult> for Usage {
    fn from(s: &ScanResult) -> Self {
        Self {
            complete: s.complete,
            logical_bytes: s.logical_bytes,
            review_bytes: s.review_bytes,
            protected_bytes: s.protected_bytes,
            other_bytes: s.other_bytes,
            skipped_entries: s.skipped_entries,
            warnings: s.warnings.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Advice {
    Keep,
    Empty,
    Review,
    CheckCache,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Closeout {
    pub advice: Advice,
    pub cache_review_bytes: u64,
    pub protected_bytes: u64,
}

impl Closeout {
    fn summary(&self, id: Uuid) -> String {
        let cache = crate::report::size(self.cache_review_bytes);
        let protected = crate::report::size(self.protected_bytes);
        match self.advice {
            Advice::CheckCache => {
                format!("收尾检查    {cache} 可复核缓存 · 先核验 taskfoot plan {id}")
            }
            Advice::Empty => "收尾检查    两个专用目录没有文件留存。".into(),
            Advice::Keep => format!("收尾检查    先保留，核对保护原因 · 受保护 {protected}"),
            Advice::Review => format!(
                "收尾检查    保留成果及未知文件 · 受保护 {protected} · 复测 taskfoot audit {id}"
            ),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Bill {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prevention: Option<crate::guard::Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closeout: Option<Closeout>,
    #[serde(default)]
    pub codex_turns: bool,
    #[serde(default)]
    pub cargo_target: bool,
    pub schema_version: u32,
    pub run_id: Uuid,
    pub label: String,
    pub source: Source,
    pub scope: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub outcome: Outcome,
    pub exit_code: Option<u32>,
    pub cpu_ms: Option<u64>,
    pub peak_commit_bytes: Option<u64>,
    #[serde(default)]
    pub tool_memory: Option<taskfoot::memory::ToolMemory>,
    pub remaining: Option<usize>,
    pub temp: Option<Usage>,
    pub work: Option<Usage>,
    pub git_before: Git,
    pub git_after: Git,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<GitRef>,
    pub checks: Review,
    pub work_checks: Review,
    pub holds: Vec<String>,
    pub recoverable_count: usize,
}

pub fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub fn sensitive_reason(reason: &str) -> bool {
    matches!(
        reason,
        "credentials"
            | "backup"
            | "environment"
            | "database"
            | "postgres_data"
            | "virtual_disk"
            | "docker_data"
    )
}

/// Always apply current protections to a fresh scan before isolation, including
/// caches recorded by older versions. Returning an intact cache remains possible.
pub fn contains_sensitive(s: &ScanResult) -> bool {
    s.protections.iter().any(|p| sensitive_reason(&p.reason))
}
pub fn register(
    h: &History,
    origin: Source,
    owner: Uuid,
    workspace: &Path,
    cargo_target: bool,
    registration: Option<Uuid>,
    codex_turns: bool,
) -> io::Result<Context> {
    let state = store::checked(&h.start)?;
    let cwd = disk::directory_id(workspace).ok();
    let (git_before, git_ref) = if origin == Source::Orca {
        (Git::new(State::NotChecked), None)
    } else {
        (
            git_check::inspect(workspace),
            git_check::ref_snapshot(workspace),
        )
    };
    let ctx = Context {
        codex_turns,
        cargo_target,
        run_id: h.start.run_id,
        origin,
        registration,
        owner,
        work: disk::directory_id(&h.tmp.with_file_name("work"))?,
        cwd,
        git_before,
        git_ref,
    };
    state.publish("context.json", &ctx)?;
    crate::space::event(ctx.run_id, ctx.origin, false);
    Ok(ctx)
}
pub fn context(h: &History) -> io::Result<Context> {
    let dir = store::checked(&h.start)?;
    let ctx: Context = dir.read("context.json")?;
    if ctx.run_id != h.start.run_id
        || (ctx.codex_turns && (ctx.origin != Source::Orca || ctx.registration.is_none()))
        || (ctx.origin != Source::Orca && (ctx.owner != ctx.run_id || ctx.registration.is_some()))
        || (ctx.origin != Source::Command && ctx.cargo_target)
    {
        return Err(invalid());
    }
    Ok(ctx)
}
pub fn get(h: &History) -> io::Result<Bill> {
    let b: Bill = store::checked(&h.start)?.read("bill.json")?;
    if b.schema_version != 1
        || b.prevention.as_ref().is_some_and(|p| !p.valid())
        || b.closeout.as_ref().is_some_and(|c| {
            (c.advice == Advice::CheckCache) != (b.recoverable_count > 0)
                || (!b.holds.is_empty() && c.advice != Advice::Keep)
                || c.cache_review_bytes > b.temp.as_ref().map_or(0, |t| t.review_bytes)
        })
        || (b.codex_turns && b.source != Source::Orca)
        || b.run_id != h.start.run_id
        || b.label != h.start.label
        || b.started_at != h.start.started_at
        || b.scope != b.source.scope()
        || b.recoverable_count > 128
        || (b.recoverable_count > 0 && (!b.holds.is_empty() || b.checks.truncated))
        || (b.source == Source::Command) != h.report.is_some()
        || (b.source != Source::Command
            && (b.tool_memory.is_some()
                || b.cargo_target
                || b.cpu_ms.is_some()
                || b.peak_commit_bytes.is_some()
                || b.remaining.is_some()
                || b.exit_code.is_some()
                || b.recoverable_count != 0
                || !b.holds.iter().any(|v| v == "observer_only")))
        || h.report.as_ref().is_some_and(|r| {
            b.exit_code != r.process.exit_code
                || b.elapsed_ms != Some(r.elapsed_ms)
                || b.cpu_ms != r.process.cpu_ms
                || b.peak_commit_bytes != r.process.peak_commit_bytes
                || b.remaining != r.process.remaining.as_ref().map(Vec::len)
                || b.temp.as_ref().is_none_or(|s| {
                    s.complete != r.scan.complete
                        || s.logical_bytes != r.scan.logical_bytes
                        || s.review_bytes != r.scan.review_bytes
                        || s.protected_bytes != r.scan.protected_bytes
                        || s.other_bytes != r.scan.other_bytes
                })
        })
        || b.ended_at
            .as_ref()
            .is_none_or(|s| OffsetDateTime::parse(s, &Rfc3339).is_err())
        || !b.holds.iter().all(|s| store::code(s))
        || b.git_ref.as_ref().is_some_and(|g| {
            g.head.is_empty()
                || g.head.len() > 64
                || !taskfoot::contracts::safe_display(&g.head)
                || g.branch.as_deref().is_some_and(|s| {
                    s.is_empty() || s.len() > 240 || !taskfoot::contracts::safe_display(s)
                })
                || g.base.as_deref().is_some_and(|s| {
                    s.is_empty() || s.len() > 240 || !taskfoot::contracts::safe_display(s)
                })
        })
    {
        return Err(invalid());
    }
    for u in [&b.temp, &b.work].into_iter().flatten() {
        if !u.warnings.iter().all(|s| store::code(s))
            || (u.complete && u.skipped_entries != 0)
            || u.review_bytes
                .checked_add(u.protected_bytes)
                .and_then(|n| n.checked_add(u.other_bytes))
                != Some(u.logical_bytes)
        {
            return Err(invalid());
        }
    }
    for checks in [&b.checks, &b.work_checks] {
        if checks.items.len() > 3 * 64
            || checks.items.iter().any(|row| {
                !store::valid_path(&row.path)
                    || !matches!(
                        row.kind.as_str(),
                        "dependency" | "archive" | "vite" | "prisma"
                    )
                    || !store::code(&row.sharing)
                    || !store::code(&row.basis)
                    || row
                        .lockfile
                        .as_deref()
                        .is_some_and(|n| !store::valid_path(n) || n.contains('/'))
            })
        {
            return Err(invalid());
        }
    }
    Ok(b)
}

fn scan_at(root: &Path, expected: DirectoryId, budget: Budget) -> Option<ScanResult> {
    if disk::directory_id(root).ok() != Some(expected) {
        return None;
    }
    let scan = disk::scan(root, budget).ok()?;
    (disk::directory_id(root).ok() == Some(expected)).then_some(scan)
}

pub fn account(
    h: &History,
    ctx: &Context,
    outcome: Outcome,
    root: &Path,
    record: Option<&ReportV1>,
) -> io::Result<Bill> {
    let dir = store::checked(&h.start)?;
    let instant = OffsetDateTime::now_utc();
    let elapsed = record.map(|r| r.elapsed_ms).or_else(|| {
        let start = OffsetDateTime::parse(&h.start.started_at, &Rfc3339).ok()?;
        (instant - start).whole_milliseconds().try_into().ok()
    });
    let skip = outcome == Outcome::Interrupted;
    let (git_after, git_ref) = if skip {
        (Git::new(State::NotChecked), ctx.git_ref.clone())
    } else if ctx.cwd.is_some() && disk::directory_id(root).ok() == ctx.cwd {
        (
            git_check::inspect(root),
            git_check::ref_snapshot(root).or_else(|| ctx.git_ref.clone()),
        )
    } else {
        (Git::new(State::Unknown), ctx.git_ref.clone())
    };
    let owner = store::load(ctx.owner)?;
    let original = context(&owner)?;
    if original.run_id != original.owner
        || original.origin != ctx.origin
        || original.codex_turns != ctx.codex_turns
        || original.registration != ctx.registration
        || ctx.run_id != h.start.run_id
        || (ctx.owner != ctx.run_id && (ctx.origin != Source::Orca || original.cwd != ctx.cwd))
    {
        return Err(invalid());
    }
    let pinned = store::checked(&owner.start)
        .and_then(|d| owner.start.pin_data(&d))
        .ok();
    let temp_path = &owner.tmp;
    let work_path = owner.tmp.with_file_name("work");
    let mut limit = Budget::default();
    if ctx.origin != Source::Command {
        limit.max_duration = std::time::Duration::from_secs(6);
    }
    let observed = if record.is_none() && !skip && pinned.is_some() {
        scan_at(temp_path, owner.start.temp, limit)
    } else {
        None
    };
    let temp = record.map(|r| &r.scan).or(observed.as_ref());
    let work = if skip || pinned.is_none() {
        None
    } else {
        scan_at(&work_path, original.work, limit)
    };
    let (checks, seals) = temp
        .filter(|_| {
            pinned.is_some() && disk::directory_id(temp_path).ok() == Some(owner.start.temp)
        })
        .map(|s| safety::inspect(temp_path, s, 64))
        .unwrap_or_default();
    let (work_checks, _) = work
        .as_ref()
        .map(|s| safety::inspect(&work_path, s, 24))
        .unwrap_or_default();
    let p = record.map(|r| &r.process);
    let mut holds = Vec::<String>::new();
    if ctx.origin != Source::Command {
        holds.push("observer_only".into())
    }
    if !matches!(outcome, Outcome::Succeeded | Outcome::Stopped) {
        holds.push("task_not_successful".into())
    }
    if temp.is_none_or(|s| !s.complete) || work.as_ref().is_none_or(|s| !s.complete) {
        holds.push("incomplete_scan".into())
    }
    if record.is_some_and(|r| r.status != Status::Complete) {
        holds.push("history_partial".into())
    }
    if p.and_then(|p| p.remaining.as_ref()).is_none() {
        holds.push("unknown_processes".into())
    }
    if p.and_then(|p| p.remaining.as_ref())
        .is_some_and(|v| !v.is_empty())
    {
        holds.push("live_descendant".into())
    }
    if git_after.holds() || (ctx.origin != Source::Orca && ctx.git_before.holds()) {
        holds.push(
            if git_after.state == State::Dirty || ctx.git_before.state == State::Dirty {
                "git_dirty"
            } else {
                "git_unknown"
            }
            .into(),
        )
    }
    if checks.truncated {
        holds.push("probe_limit".into())
    }
    if checks
        .items
        .iter()
        .any(|r| r.sharing != "no_conflict_observed")
    {
        holds.push("reference_unresolved".into())
    }
    if temp.is_some_and(|s| {
        s.protections
            .iter()
            .any(|p| p.reason == "git" || p.reason == "shared_file")
    }) {
        holds.push("shared_or_git".into())
    }
    if temp.is_some_and(contains_sensitive) {
        holds.push("sensitive_present".into());
    }
    if pinned.is_none()
        || disk::directory_id(temp_path).ok() != Some(owner.start.temp)
        || disk::directory_id(&work_path).ok() != Some(original.work)
    {
        holds.push("identity_changed".into())
    }
    let proofs: Vec<Seal> = if holds.is_empty() { seals } else { vec![] };
    let advice = if !holds.is_empty() {
        Advice::Keep
    } else if !proofs.is_empty() {
        Advice::CheckCache
    } else if temp.is_some_and(|s| s.logical_bytes == 0)
        && work.as_ref().is_some_and(|s| s.logical_bytes == 0)
    {
        Advice::Empty
    } else {
        Advice::Review
    };
    let b = Bill {
        prevention: owner
            .start
            .guard
            .as_ref()
            .map(|g| g.complete(owner.start.temp.volume)),
        closeout: Some(Closeout {
            advice,
            cache_review_bytes: proofs.iter().map(|p| p.bytes).sum(),
            protected_bytes: temp
                .map_or(0, |s| s.protected_bytes)
                .saturating_add(work.as_ref().map_or(0, |s| s.protected_bytes)),
        }),
        codex_turns: ctx.codex_turns,
        cargo_target: ctx.cargo_target,
        schema_version: 1,
        run_id: h.start.run_id,
        label: h.start.label.clone(),
        source: ctx.origin,
        scope: ctx.origin.scope().into(),
        started_at: h.start.started_at.clone(),
        ended_at: Some(instant.format(&Rfc3339).map_err(|_| invalid())?),
        elapsed_ms: elapsed,
        outcome,
        exit_code: p.and_then(|p| p.exit_code),
        cpu_ms: p.and_then(|p| p.cpu_ms),
        peak_commit_bytes: p.and_then(|p| p.peak_commit_bytes),
        tool_memory: if ctx.origin == Source::Command {
            taskfoot::memory::ToolMemory::current()
        } else {
            None
        },
        remaining: p.and_then(|p| p.remaining.as_ref()).map(Vec::len),
        temp: temp.map(Usage::from),
        work: work.as_ref().map(Usage::from),
        git_before: ctx.git_before,
        git_after,
        git_ref,
        checks,
        work_checks,
        holds,
        recoverable_count: proofs.len(),
    };
    if !proofs.is_empty() {
        dir.publish("receipts.json", &proofs)?;
    }
    dir.publish("bill.json", &b)?;
    crate::space::event(ctx.run_id, ctx.origin, true);
    Ok(b)
}

pub fn source(s: Source) -> &'static str {
    match s {
        Source::Command => "命令",
        Source::Codex => "Codex",
        Source::Orca => "Orca",
    }
}
pub fn outcome(o: Outcome) -> &'static str {
    match o {
        Outcome::Succeeded => "成功",
        Outcome::Failed => "失败",
        Outcome::Stopped => "已结束",
        Outcome::Running => "待结算",
        Outcome::Interrupted => "已中断",
        Outcome::Unfinished => "未完成",
    }
}
pub fn amount(u: Option<&Usage>) -> String {
    u.map(|x| {
        format!(
            "{}{}",
            if x.complete { "" } else { "至少 " },
            size(x.logical_bytes)
        )
    })
    .unwrap_or_else(|| "未知".into())
}
pub fn explain(code: &str) -> &str {
    match code {
        "observer_only" => "仅观察事件，不能隔离",
        "unknown_origin" => "手动指定的位置缺少任务归属证据",
        "incomplete_review" => "复核未覆盖全部对象",
        "changed_since_baseline" => "对照基线发现变化，请核实来源和用途",
        "incomplete_baseline" => "基线有遗漏，无法计算变化量",
        "protected_present" => "范围内有受保护文件",
        "unknown_contents" => "仍有未分类文件，保留",
        "task_not_successful" => "任务未成功结束",
        "git_dirty" => "有未提交或未跟踪的文件",
        "git_unknown" => "无法确认 Git 状态",
        "git_submodules" => "仓库登记了子模块，未进入子模块检查修改",
        "git_index_exclusions" => "Git 索引存在跳过检查的文件，可能遗漏本地修改",
        "git_index_unavailable" => "当前根的 Git 索引不可核实或超过检查上限",
        "git_custom_configuration" => "无法确认仓库配置或存在自定义过滤、引用等设置",
        "shared_or_git" => "临时目录包含 Git 数据或共享文件",
        "sensitive_present" => "专用临时目录中有凭据、配置、备份或数据文件的迹象，暂缓隔离",
        "probe_limit" => "复核检查达到上限",
        "reference_unresolved" => "有文件占用或无法完成复核",
        "cache_layout" => "匹配缓存布局，可尝试重新生成",
        "manifest_and_lock" => "发现清单及锁文件，未验证能否重新安装",
        "manifest_only" => "仅确认同级清单，未见可用的同级锁文件",
        "rebuild_unknown" => "没有足够的同级依赖锁定证据",
        "unique_archive_possible" => "归档可能包含唯一成果，请保留",
        "hold" => "内容未通过复核，保留",
        "no_conflict_observed" => "未见共享冲突",
        "in_use" => "检测到占用",
        "access_denied" => "权限不足",
        "missing" => "位置缺失",
        "occupied_or_changed" => "同名位置已占用或已替换",
        "unexpected_entry" => "出现未识别的文件或目录",
        "named_stream" => "发现 NTFS 附加数据流，保留",
        "streams_unverified" => "无法核验 NTFS 数据流，保留",
        "special_attributes" => "发现只读、隐藏、系统或加密属性，保留",
        "unverified" => "无法核实",
        "eligible" => "可确认隔离",
        "isolated" => "已隔离，可恢复",
        "restored" => "已恢复",
        "wrong_state" => "与当前状态不符",
        "workspace_changed" => "请从启动任务时的原目录复核",
        "review_changed" => "目录含保护标志、发生变化或无法完整复核",
        "not_managed" => "只有通过完整观测的命令专用临时目录可以隔离",
        "unfinished" => "尚无最终记录，可能仍在运行或已中断",
        "legacy_report" => "仅有原始报告，没有隔离凭据",
        "invalid_evidence" => "隔离凭据缺失或无法核验",
        "verify_destination" => "移动后无法核实目标，保留现状并检查两处路径",
        "invalid_confirmation" => "确认码不匹配或无此缓存",
        _ => crate::report::explain(code),
    }
}
pub fn checks_text(review: &Review) -> String {
    let mut out = String::new();
    for row in &review.items {
        let label = match row.kind.as_str() {
            "archive" => "归档",
            "dependency" => "依赖",
            "prisma" => "Prisma 缓存",
            _ => "Vite 缓存",
        };
        let bytes = row.bytes.map(size).unwrap_or_else(|| "未知".into());
        let _ = writeln!(
            out,
            "  {label}  {bytes}  {}\n    {} · {}  {}",
            row.path,
            explain(&row.sharing),
            explain(&row.basis),
            row.lockfile.as_deref().unwrap_or("")
        );
    }
    if review.truncated {
        out.push_str("复核未覆盖全部对象，未能核实的内容请保留。\n");
    }
    out
}

/// Require the same registration, origin and workspace as the receipt.
pub(crate) fn observation_owner(
    h: &History,
    source: Source,
    turns: bool,
) -> io::Result<(History, Context)> {
    let ctx = context(h)?;
    if ctx.origin != source || ctx.codex_turns != turns {
        return Err(invalid());
    }
    let owner = store::load(ctx.owner)?;
    let registered = context(&owner)?;
    if registered.owner != ctx.owner
        || registered.origin != source
        || registered.cwd != ctx.cwd
        || registered.registration != ctx.registration
        || registered.codex_turns != turns
    {
        return Err(invalid());
    }
    Ok((owner, registered))
}
/// A bounded receipt for interactive builds. Only a durable bill gets a
/// desktop hint. Never resolve, launch or pass a path to another executable.
pub fn receipt(b: &Bill) -> String {
    let exit = b
        .exit_code
        .map_or_else(|| "未知".to_string(), |n| n.to_string());
    let remaining = b
        .remaining
        .map_or_else(|| "未知".to_string(), |n| format!("{n} 个"));
    let mut text = format!(
        "TaskFoot    退出码 {exit} · 观察时仍运行 {remaining} · 仅计专用目录，记录和文件保留\n目录留存    临时 {} · 工作 {}",
        amount(b.temp.as_ref()),
        amount(b.work.as_ref())
    );
    if let Some(p) = &b.prevention {
        let _ = write!(text, "\n{}", p.describe());
    }
    // Keep the short form bounded. The detailed bill carries each reason,
    // the original checks and the measurements behind the recommendation.
    if !b.holds.is_empty() {
        let reasons = b
            .holds
            .iter()
            .map(|s| explain(s))
            .collect::<Vec<_>>()
            .join(" · ");
        let _ = write!(text, "\n暂缓隔离    {reasons} · 请保留文件");
    } else if let Some(c) = &b.closeout {
        let _ = write!(text, "\n{}", c.summary(b.run_id));
    }
    let _ = write!(
        text,
        "\n终端账单    taskfoot bill {id}\n桌面账单    taskfoot-gui --bill {id}",
        id = b.run_id
    );
    text
}

fn finish_lines(b: &Bill, out: &mut String) {
    if let Some(p) = &b.prevention {
        let _ = writeln!(out, "{}", p.describe());
    }
    if let Some(c) = &b.closeout {
        let _ = writeln!(out, "{}", c.summary(b.run_id));
    }
}
pub fn brief(b: &Bill) -> String {
    let mut out = format!(
        "工作目录    {} · Git {}\n",
        amount(b.work.as_ref()),
        b.git_after.summary()
    );
    let _ = writeln!(out, "{}", crate::report::tool_memory(b.tool_memory));
    if b.cargo_target {
        out.push_str("编译目录    已指定 work/cargo-target，工作产物保留。\n");
    }
    if [&b.temp, &b.work].iter().all(|u| {
        u.as_ref()
            .is_some_and(|s| s.complete && s.logical_bytes == 0)
    }) {
        out.push_str("计量边界    专用目录为空，项目和共享缓存等位置仍可能有写入。\n");
    }
    if !b.holds.is_empty() {
        let _ = writeln!(
            out,
            "暂缓隔离    {}",
            b.holds
                .iter()
                .map(|v| explain(v))
                .collect::<Vec<_>>()
                .join(" · ")
        );
    } else if b.recoverable_count > 0 {
        let _ = writeln!(
            out,
            "复核缓存    {} 处 · taskfoot plan {}",
            b.recoverable_count, b.run_id
        );
    }
    let complete =
        b.temp.as_ref().is_some_and(|u| u.complete) && b.work.as_ref().is_none_or(|u| u.complete);
    let review = b.temp.as_ref().map_or(0, |u| u.review_bytes);
    let protected = b.temp.as_ref().map_or(0, |u| u.protected_bytes);
    let other = b.temp.as_ref().map_or(0, |u| u.other_bytes);
    let _ = writeln!(
        out,
        "诊断结论    {}",
        crate::report::conclusion(&b.holds, complete, review, protected, other)
    );
    let _ = writeln!(
        out,
        "处理建议    {}",
        crate::report::next_step(&b.holds, complete, review, protected, other)
    );
    finish_lines(b, &mut out);
    let _ = writeln!(out, "资源账单    taskfoot bill {}", b.run_id);
    out
}
pub fn render(b: &Bill) -> String {
    let scope = match b.source {
        Source::Command => "本次专用目录",
        Source::Codex => "本轮建议目录，命令可能未采用",
        Source::Orca if b.codex_turns => "Orca 专用目录，按 Codex 回合结算。多轮共用，请勿相加",
        Source::Orca => "终端状态快照，启动时也可能触发。多条记录可能共用目录，请勿相加",
    };
    let mut out = format!(
        "{}    {} · {} · {}\n任务编号    {}\n范围        {}\n临时目录    {}\n",
        b.label,
        source(b.source),
        outcome(b.outcome),
        b.elapsed_ms
            .map(|n| format!("{:.2} 秒", n as f64 / 1000.))
            .unwrap_or_else(|| "时长未知".into()),
        b.run_id,
        scope,
        amount(b.temp.as_ref())
    );
    if let Some(s) = &b.temp {
        let _ = writeln!(
            out,
            "临时内容    复核 {} · 保护 {} · 其他 {}",
            size(s.review_bytes),
            size(s.protected_bytes),
            size(s.other_bytes)
        );
    }
    let _ = writeln!(
        out,
        "工作目录    {}（单独计量）\nGit 开始    {}\nGit 结束    {}",
        amount(b.work.as_ref()),
        b.git_before.summary(),
        b.git_after.summary()
    );
    if let Some(gref) = &b.git_ref {
        let _ = writeln!(out, "分支基准    {}", gref.summary());
    }
    let _ = writeln!(
        out,
        "作业进程    退出 {} · CPU {} · 峰值提交 {} · 当时仍运行 {}",
        b.exit_code.map(|v| v.to_string()).unwrap_or("未知".into()),
        b.cpu_ms.map(|v| format!("{v} ms")).unwrap_or("未知".into()),
        b.peak_commit_bytes.map(size).unwrap_or("未知".into()),
        b.remaining.map(|v| v.to_string()).unwrap_or("未知".into())
    );
    if b.source == Source::Command {
        let _ = writeln!(out, "{}", crate::report::tool_memory(b.tool_memory));
        if b.cargo_target {
            out.push_str(
                "编译目录    已为子进程指定 work/cargo-target，命令可覆盖该设置。工作产物保留。\n",
            );
        }
    }
    if !b.holds.is_empty() {
        let _ = writeln!(
            out,
            "暂缓隔离    {}",
            b.holds
                .iter()
                .map(|v| explain(v))
                .collect::<Vec<_>>()
                .join(" · ")
        );
    }
    if b.recoverable_count > 0 {
        let _ = writeln!(out, "复核缓存    taskfoot plan {}", b.run_id);
    } else if b.source == Source::Command && b.holds.is_empty() {
        out.push_str("复核缓存    没有符合隔离条件的缓存。请保留工作产物和其他文件。\n");
    }
    for (name, checks) in [("临时目录", &b.checks), ("工作目录", &b.work_checks)] {
        if !checks.items.is_empty() {
            let _ = writeln!(
                out,
                "\n{name}复核（缓存已包含在依赖中）\n{}",
                checks_text(checks)
            );
        }
    }
    finish_lines(b, &mut out);
    out.push_str("仅为结束时快照。未见共享冲突不保证无人使用，隔离不会释放磁盘空间。\n");
    let complete =
        b.temp.as_ref().is_some_and(|u| u.complete) && b.work.as_ref().is_none_or(|u| u.complete);
    let review = b.temp.as_ref().map_or(0, |u| u.review_bytes);
    let protected = b.temp.as_ref().map_or(0, |u| u.protected_bytes);
    let other = b.temp.as_ref().map_or(0, |u| u.other_bytes);
    let _ = writeln!(
        out,
        "\n\u{8bca}\u{65ad}\u{7ed3}\u{8bba}    {}",
        crate::report::conclusion(&b.holds, complete, review, protected, other)
    );
    let _ = writeln!(
        out,
        "\n\u{5904}\u{7406}\u{5efa}\u{8bae}    {}",
        crate::report::next_step(&b.holds, complete, review, protected, other)
    );
    out
}
