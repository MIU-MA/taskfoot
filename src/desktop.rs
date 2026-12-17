//! Typed entry points shared with the Windows desktop. No JSON round trips,
//! subprocess wrappers, implicit scans, persistent preferences or global chdir.
use crate::{contracts::Comparison, disk::SpaceRow, locations, report, store};
use std::io;
use uuid::Uuid;

/// Local-only evidence, requested for a single row. Never add absolute paths or
/// the process list to the serializable timeline.
pub struct Historical {
    pub row: Row,
    pub tmp: Option<std::path::PathBuf>,
    pub processes: Vec<crate::contracts::Remaining>,
    pub further_processes: bool,
    pub recorded_after_ms: Option<u64>,
}

pub fn historical(id: Uuid) -> io::Result<Historical> {
    let history = store::load(id)?;
    let row = crate::timeline::row(&history)?;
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
    let data = crate::trace::for_history(&h, &row, now, Some(progress), None)
        .ok()
        .map(Box::new);
    if let Some(v) = &data
        && let (Some(t), Some(a)) = (&v.trace, &v.summary)
    {
        row.resources = crate::trace::synopsis(t, a);
    }
    Ok((row, data))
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
