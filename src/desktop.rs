//! Typed entry points shared with the Windows desktop. No JSON round trips,
//! subprocess wrappers, implicit scans or global chdir. Guard writes require an explicit save.
use crate::{contracts::Comparison, disk::SpaceRow, locations, report, store};
use std::io;
use uuid::Uuid;

// Local-only compact series, fetched only for the activity view. Times share a
// task-local origin. null samples and gaps are preserved for discontinuities.
#[derive(serde::Serialize)]
struct Reading(u64, Option<u64>, Option<u64>, bool);

pub fn activity(limit: usize) -> io::Result<serde_json::Value> {
    let mut series = std::collections::BTreeMap::new();
    let mut patterns = std::collections::BTreeMap::new();
    let book = crate::timeline::recent_with(limit, |history| {
        let t = crate::trace::preview_trace(history)?;
        let summary = t.summary();
        // A sampled total can drop just because one process exited. Use
        // the existing per-instance analysis, with no names or PIDs.
        let mut labels = Vec::new();
        for s in &summary.signals {
            if s.trend != Trend::Insufficient && !labels.contains(&s.trend) {
                labels.push(s.trend);
            }
        }
        patterns.insert(t.run_id, labels);
        let readings: Vec<_> = t
            .points
            .iter()
            .map(|p| {
                Reading(
                    if p.after_exit {
                        t.root_elapsed_ms.saturating_add(p.offset_ms)
                    } else {
                        p.offset_ms
                    },
                    p.memory.as_ref().and_then(|m| m.private_bytes),
                    p.disk.logical_bytes,
                    p.gap_before,
                )
            })
            .collect();
        series.insert(t.run_id, readings);
        crate::trace::synopsis(&t, &summary)
    })?;
    let mut value = serde_json::to_value(book)?;
    value["series"] = serde_json::to_value(series)?;
    value["patterns"] = serde_json::to_value(patterns)?;
    Ok(value)
}

/// Local-only evidence, requested for a single row. Never add absolute paths or
/// the process list to the serializable timeline.
pub struct Historical {
    pub row: Row,
    pub tmp: Option<std::path::PathBuf>,
    pub processes: Vec<crate::contracts::Remaining>,
    pub further_processes: bool,
    pub recorded_after_ms: Option<u64>,
    pub prevention: Option<serde_json::Value>,
    pub closeout: Option<serde_json::Value>,
}

pub fn historical(id: Uuid) -> io::Result<Historical> {
    let history = store::load(id)?;
    let row = crate::timeline::row(&history)?;
    let bill = crate::ledger::get(&history).ok();
    let tmp = match crate::ledger::context(&history) {
        Ok(ctx) if ctx.origin == row.source && ctx.owner != id => {
            store::load(ctx.owner).ok().map(|v| v.tmp)
        }
        Ok(ctx) if ctx.origin == row.source => Some(history.tmp),
        _ if row.scope == "legacy_report" => Some(history.tmp),
        _ => None,
    };
    let mut processes = Vec::new();
    let mut recorded_after_ms = None;
    if let Some(r) = history.report {
        if r.process.remaining.as_ref().map(Vec::len) != row.remaining
            || r.process.exit_code != row.exit_code
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        recorded_after_ms = r.process.observed_after_ms;
        processes = r.process.remaining.unwrap_or_default();
    }
    let further_processes = processes.len() > 64;
    processes.truncate(64);
    Ok(Historical {
        row,
        tmp,
        processes,
        further_processes,
        recorded_after_ms,
        prevention: bill
            .as_ref()
            .and_then(|b| b.prevention.as_ref())
            .map(|v| serde_json::json!(v)),
        closeout: bill
            .as_ref()
            .and_then(|b| b.closeout.as_ref())
            .map(|v| serde_json::json!(v)),
    })
}

pub use crate::{
    baseline::{ChangeLine, Difference, Previous},
    cli::Manage,
    ledger::{Outcome, Source, Usage, explain, outcome, source},
    locations::{Advice, summary},
    operations::{Decision, Denied, Vault, decide, vault_records},
    timeline::{Row, Timeline, recent},
    trace::{
        Disk, Point, Resources, Signal, Summary, Trace, Trend, inspect as resources,
        render as render_resources, warning as resource_warning,
    },
};

/// Reload only the selected record. A bad optional sample file cannot hide
/// or modify the underlying receipt, workspace checks or process holds.
pub fn tracking(
    id: Uuid,
    now: bool,
    progress: &crate::disk::Progress,
) -> io::Result<(Row, Option<Box<Resources>>)> {
    let h = store::load(id)?;
    let mut row = crate::timeline::row(&h)?;
    let data = crate::trace::for_history(&h, &row, now, Some(progress), now.then_some(8))
        .ok()
        .map(Box::new);
    if let Some(v) = &data
        && let (Some(t), Some(a)) = (&v.trace, &v.summary)
    {
        row.resources = crate::trace::synopsis(t, a);
    }
    Ok((row, data))
}

/// The launch form may query one explicitly selected directory. Changes
/// stay in this account's private registry and never touch the workspace.
pub fn storage_policy(
    cwd: &std::path::Path,
    action: &str,
    storage: Option<std::path::PathBuf>,
    minimum: Option<u64>,
    reuse_cargo: bool,
) -> Result<serde_json::Value, String> {
    use crate::guard::{Action, Options, configure};
    let change = match action {
        "guard_status" => Action::Status,
        "guard_off" => Action::Off,
        "guard_save" if minimum.is_some() => Action::Set(Options {
            storage,
            min_free_gib: minimum,
            reuse_cargo,
        }),
        _ => return Err("请填写有效的启动门槛".into()),
    };
    configure(cwd, change, true)
}

pub fn check_storage(cwd: &std::path::Path) -> Result<(), String> {
    crate::guard::prepare(cwd, &Default::default(), false).map(|_| ())
}

pub fn guidance(row: &SpaceRow, busy: bool) -> &'static str {
    locations::guidance(locations::step(row, row.archive_bytes > 0, busy))
}

pub fn verify(id: Uuid) -> io::Result<Comparison> {
    let h = store::load(id)?;
    let after = if h.report.is_some() {
        store::measure(&h)
    } else {
        Err("interrupted")
    };
    Ok(report::compare(id, h.report.as_ref(), after))
}

/// Private GUI subprocess. Reuse the CLI parser and create-only registration
/// so a closed window cannot tear down the sampler or orphan redirected pipes.
pub fn run_tracked(id: Uuid, args: Vec<std::ffi::OsString>) -> i32 {
    let Some((crate::cli::Action::Run(label, mut spec, options), false)) = crate::cli::parse(args)
    else {
        return 2;
    };
    if options.watch.is_none() || !options.brief || id.get_version_num() != 4 {
        return 2;
    }
    spec.run_id = id;
    crate::command::run(label, spec, options)
}

/// Only a still-isolated cache with its original receipt can leave the vault.
/// Plan verifies the layout, contents metadata, identities and sharing again.
pub fn isolated(
    id: Uuid,
    key: &str,
) -> io::Result<(std::path::PathBuf, crate::disk::safety::Seal)> {
    let denied = || io::Error::from(io::ErrorKind::InvalidData);
    let history = store::load(id)?;
    let home = store::checked(&history.start)?;
    let data = history.start.pin_data(&home)?;
    let seals = home.read::<Vec<crate::disk::safety::Seal>>("receipts.json")?;
    let proof = seals
        .into_iter()
        .find(|s| s.token(id) == key && s.held_at(data.path(), id))
        .ok_or_else(denied)?;
    if !decide(id, &Manage::Plan, None)
        .map_err(|_| denied())?
        .iter()
        .any(|d| d.state == "isolated" && d.confirmation.as_deref() == Some(key))
    {
        return Err(denied());
    }
    Ok((data.path().join(format!("held-{key}")), proof))
}

/// Keep the web engine's own state separate from task records and reject
/// redirects before handing a writable profile path to the system engine.
pub fn browser_profile() -> io::Result<std::path::PathBuf> {
    let dir = store::StateDir::browser()?;
    let profile = dir.path.join("EBWebView");
    match std::fs::create_dir(&profile) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    crate::disk::directory_id(&profile)?;
    Ok(dir.path)
}

pub use crate::worktrees::WorktreeReport;

pub fn is_git_root(path: &std::path::Path) -> bool {
    crate::git_check::valid_git_root(path)
}

pub fn worktrees(
    root: &std::path::Path,
    progress: Option<&crate::disk::Progress>,
) -> io::Result<WorktreeReport> {
    crate::worktrees::inspect(root, progress)
}

/// Historical identifiers, never a path supplied by the web page.
pub fn task_location(
    id: Uuid,
    work: bool,
) -> io::Result<(std::path::PathBuf, crate::contracts::DirectoryId)> {
    let h = store::load(id)?;
    let row = crate::timeline::row(&h)?;
    if row.scope == "legacy_report" && !work {
        return Ok((h.tmp, h.start.temp));
    }
    let (owner, registered) = crate::ledger::observation_owner(&h, row.source, row.codex_turns)?;
    let _pin = owner.start.pin_data(&store::checked(&owner.start)?)?;
    Ok(if work {
        (owner.tmp.with_file_name("work"), registered.work)
    } else {
        (owner.tmp, owner.start.temp)
    })
}
